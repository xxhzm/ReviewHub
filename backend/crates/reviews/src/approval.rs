//! Shared, fenced decision service for web requests and signed PR comments.
use super::*;
use engine::{Snap, aggregate, changed, current};

pub async fn approved(c: &mut Conn, s: &Snap, failures: &[Uuid]) -> Result<bool> {
    if failures.is_empty() {
        return Ok(false);
    }
    let policy: Policy = parse(s.policy.clone())?;
    if !policy.exceptions {
        return Ok(false);
    }
    Ok(sqlx::query_scalar(
        "
        select exists(select 1
        from exceptions e
        join repositories r on r.id=e.repo_id
        join repo_members rm on rm.repo_id=r.id
        and rm.user_id=e.approver_id
        join memberships m on m.space_id=r.space_id
        and m.user_id=rm.user_id
        join users u on u.id=m.user_id
        join auth_identities i on i.instance_id=r.instance_id
        and i.user_id=e.applicant_id
        join repo_members applicant on applicant.repo_id=r.id
        and applicant.user_id=e.applicant_id
        join memberships am on am.space_id=r.space_id
        and am.user_id=e.applicant_id
        join users au on au.id=e.applicant_id
        where applicant.active
        and rh_can(r.id, applicant.role, 'request')
        and am.active
        and au.active
        and e.snapshot_id=$1
        and e.failure_digest=$2
        and e.status='APPROVED'
        and e.expires_at>clock_timestamp()
        and r.mode='team'
        and rm.active
        and m.active
        and u.active
        and rh_can(r.id, rm.role, 'approve')
        and i.external_id=$3
        and e.approver_id=any($4))
        ",
    )
    .bind(s.id)
    .bind(digest(json!(failures).to_string()))
    .bind(&s.author_id)
    .bind(policy.approvers)
    .fetch_one(c)
    .await?)
}
pub async fn verify_live(app: &App, rid: Uuid, id: Uuid) -> Result<()> {
    let s: Snap = sqlx::query_as(
        "select * from review_snapshots where id=$1 and repo_id=$2 and current and not dirty",
    )
    .bind(id)
    .bind(rid)
    .fetch_optional(&app.db)
    .await?
    .ok_or_else(stale)?;
    if !s
        .live(app)
        .await
        .map_err(|_| Error::unavailable("无法核对远端版本"))?
    {
        return Err(stale());
    }
    Ok(())
}
pub async fn verify_gate(
    app: &App,
    rid: Uuid,
    snapshot: Uuid,
    version: i64,
    gate: &str,
) -> Result<bool> {
    verify_live(app, rid, snapshot).await?;
    let owner = if gate == "PERSONAL_OVERRIDE" {
        let identity: Option<(Uuid, String)> = sqlx::query_as(
            "
            select r.owner_id, i.external_id
            from repositories r
            join auth_identities i on r.instance_id=i.instance_id
            and i.user_id=r.owner_id
            join review_snapshots s on s.repo_id=r.id
            and s.author_id=i.external_id
            where r.id=$1
            and s.id=$2
            and r.mode='personal'
            ",
        )
        .bind(rid)
        .bind(snapshot)
        .fetch_optional(&app.db)
        .await?;
        if let Some((uid, actor)) = identity {
            require_repo(app, uid, rid, "merge").await.is_ok()
                && forge::native_merge(app, rid, &actor).await.unwrap_or(false)
        } else {
            false
        }
    } else {
        false
    };
    let mut tx = app.db.begin().await?;
    let s = current(&mut tx, rid, snapshot).await?;
    if s.version != version {
        return Ok(false);
    }
    if matches!(gate, "APPROVED_EXCEPTION" | "PERSONAL_OVERRIDE" | "ALLOWED") {
        let facts = aggregate(&mut tx, &s).await?;
        let valid = approved(&mut tx, &s, &facts.failures).await?;
        if facts.gate(valid, owner) != gate {
            return Ok(false);
        }
    }
    tx.commit().await?;
    Ok(true)
}
pub struct Request {
    pub rid: Uuid,
    pub uid: Uuid,
    pub snapshot: Uuid,
    pub exception: Option<Uuid>,
    pub action: Action,
    pub input: Input,
    pub comment: Option<String>,
}
pub async fn decide(c: &mut Conn, req: Request) -> Result<Value> {
    let Request {
        rid,
        uid,
        snapshot,
        exception,
        action,
        input,
        comment,
    } = req;
    let s = current(c, rid, snapshot).await?;
    let p: Policy = parse(s.policy.clone())?;
    let number = s.number.ok_or_else(bad)?;
    let reviewer = matches!(action, Action::Approve | Action::Reject | Action::Revoke);
    let deny = || Error::forbidden("该操作需要当前 PR 作者或指定审批人权限");
    if !p.exceptions || reviewer && !p.approvers.contains(&uid) {
        return Err(deny());
    }
    let external: Option<String> = sqlx::query_scalar(
        "
        select i.external_id
        from repositories r
        join repo_members rm on r.id=rm.repo_id
        join memberships m on m.space_id=r.space_id
        and m.user_id=rm.user_id
        join users u on u.id=m.user_id
        left
        join auth_identities i on i.instance_id=r.instance_id
        and i.user_id=m.user_id
        where r.id=$1
        and m.user_id=$2
        and r.mode='team'
        and rm.active
        and m.active
        and u.active
        and rh_can(r.id, rm.role, $3) for share of rm, m, u
        ",
    )
    .bind(rid)
    .bind(uid)
    .bind(if reviewer { "approve" } else { "request" })
    .fetch_optional(&mut *c)
    .await?
    .ok_or_else(deny)?;
    if !reviewer && external.as_deref() != Some(&s.author_id) {
        return Err(deny());
    }
    if [&input.plan, &input.reason, &input.opinion]
        .iter()
        .any(|s| s.len() > 2048 || s.contains('\0'))
    {
        return Err(bad());
    }
    let a = aggregate(c, &s).await?;
    let failures = json!(a.failures);
    let hash = digest(failures.to_string());
    let result: Value = if action == Action::Request {
        if input.reason.trim().is_empty() || input.plan.trim().is_empty() || p.approvers.is_empty()
        {
            return Err(bad());
        }
        let gate: String = sqlx::query_scalar("select gate from review_snapshots where id=$1")
            .bind(snapshot)
            .fetch_one(&mut *c)
            .await?;
        if a.gate(false, false) != "BLOCKED" || gate != "BLOCKED" {
            return Err(stale());
        }
        let ttl = std::env::var("EXCEPTION_TTL_HOURS")
            .ok()
            .and_then(|s| s.parse::<i32>().ok())
            .unwrap_or(24)
            .clamp(1, 24);
        sqlx::query_scalar("
            insert into exceptions as e(space_id, repo_id, snapshot_id, number, applicant_id, head, base, failures,
            failure_digest, reason, plan, expires_at)
            values($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, now()+make_interval(hours=>$12))
            returning to_jsonb(e)
            ")
 .bind(s.space_id).bind(rid).bind(snapshot).bind(number).bind(uid).bind(&s.head).bind(&s.base).bind(failures).bind(hash).bind(input.reason.trim()).bind(input.plan.trim()).bind(ttl).fetch_one(&mut *c).await?
    } else {
        let id = exception.ok_or_else(bad)?;
        let (status, applicant, version): (String, Uuid, i64) = sqlx::query_as(
            "
            select status, applicant_id, version
            from exceptions
            where id=$1
            and repo_id=$2
            and snapshot_id=$3
            and head=$4
            and base=$5
            and failure_digest=$6
            and expires_at>clock_timestamp()
            for update
            ",
        )
        .bind(id)
        .bind(rid)
        .bind(snapshot)
        .bind(&s.head)
        .bind(&s.base)
        .bind(hash)
        .fetch_optional(&mut *c)
        .await?
        .ok_or_else(stale)?;
        if reviewer == (uid == applicant) {
            return Err(deny());
        }
        if comment.is_none() && input.version != Some(version) {
            return Err(stale());
        }
        if matches!(action, Action::Approve | Action::Reject) {
            if input.opinion.trim().is_empty()
                || input.head.len() < 7
                || !s.head.starts_with(&input.head)
            {
                return Err(stale());
            }
            let collision = s
                .commits
                .iter()
                .chain(std::iter::once(&s.base))
                .any(|sha| sha != &s.head && sha.starts_with(&input.head));
            if collision {
                return Err(stale());
            }
            if action == Action::Approve && a.gate(false, false) != "BLOCKED" {
                return Err(stale());
            }
        }
        let next = action.next(&status).ok_or_else(stale)?;
        sqlx::query_scalar("
            update exceptions e
            set status=$2, opinion=case when $2 in ('APPROVED', 'REJECTED') then $3 else opinion end,
            approver_id=case when $2 in ('APPROVED', 'REJECTED') then $4 else approver_id end, version=version+1,
            updated_at=now()
            where id=$1
            and version=$5
            and status=$6
            and expires_at>clock_timestamp()
            returning to_jsonb(e)
            ")
 .bind(id).bind(next).bind(input.opinion.trim()).bind(uid).bind(version).bind(status).fetch_optional(&mut *c).await?.ok_or_else(stale)?
    };
    let eid = uuid(&result["id"])?;
    sqlx::query("
        insert into exception_events(space_id, repo_id, exception_id, actor_id, status, opinion, comment_id)
        values($1, $2, $3, $4, $5, $6, $7)
        ").bind(s.space_id).bind(rid).bind(eid).bind(uid).bind(result["status"].as_str()).bind(input.opinion).bind(&comment).execute(&mut *c).await?;
    audit(c,s.space_id,Some(rid),Some(uid),"exception.decide",json!({"snapshot_id":snapshot,"exception_id":eid,"status":result["status"],"comment_id":comment})).await?;
    changed(c, &s).await?;
    Ok(result)
}
pub async fn manual(
    c: &mut Conn,
    uid: Uuid,
    rid: Uuid,
    id: Uuid,
    snapshot: Uuid,
    v: &Value,
) -> Result<Value> {
    let s = current(c, rid, snapshot).await?;
    let p: Policy = parse(s.policy.clone())?;
    let status = match v["decision"].as_str() {
        Some("approve") => "APPROVED",
        Some("reject") => "REJECTED",
        _ => return Err(bad()),
    };
    let opinion = v["opinion"]
        .as_str()
        .filter(|s| !s.trim().is_empty() && s.len() <= 2048)
        .ok_or_else(bad)?;
    let allowed: bool = sqlx::query_scalar(
        "
        select exists(select 1
        from repo_members rm
        join memberships m using(space_id, user_id)
        join users u on u.id=m.user_id
        where rm.repo_id=$1
        and m.user_id=$2
        and m.active
        and rm.active
        and u.active
        and rh_can(rm.repo_id, rm.role, 'approve'))
        ",
    )
    .bind(rid)
    .bind(uid)
    .fetch_one(&mut *c)
    .await?;
    if !allowed || !p.approvers.is_empty() && !p.approvers.contains(&uid) {
        return Err(Error::forbidden("需要指定复核人"));
    }
    let result = sqlx::query_scalar(
        "
        update manual_reviews m
        set reviewer_id=$2, status=$3, opinion=$4, version=version+1, updated_at=now()
        where id=$1
        and status='PENDING'
        and version=$5
        and snapshot_id=$6
        returning to_jsonb(m)
        ",
    )
    .bind(id)
    .bind(uid)
    .bind(status)
    .bind(opinion)
    .bind(v["version"].as_i64())
    .bind(snapshot)
    .fetch_optional(&mut *c)
    .await?
    .ok_or_else(stale)?;
    audit(
        c,
        s.space_id,
        Some(rid),
        Some(uid),
        "manual.decide",
        json!({"id":id,"status":status}),
    )
    .await?;
    changed(c, &s).await?;
    Ok(result)
}
pub async fn comment(app: &App, j: &Job, e: &forge::Event) -> anyhow::Result<()> {
    let (Some((action, code, input)), Some(n), Some(comment)) =
        (parse_comment(&e.body), e.number, e.comment_id.as_ref())
    else {
        return Ok(());
    };
    let rid = j.repo_id;
    let Some((uid, snapshot)) = sqlx::query_as::<_, (Uuid, Uuid)>(
        "
        select i.user_id, s.id
        from repositories r
        join auth_identities i on r.instance_id=i.instance_id
        join review_snapshots s on s.repo_id=r.id
        where r.id=$1
        and i.external_id=$2
        and s.number=$3
        and s.current
        and not s.dirty
        ",
    )
    .bind(rid)
    .bind(&e.actor_id)
    .bind(n)
    .fetch_optional(&app.db)
    .await?
    else {
        return Ok(());
    };
    let exception: Option<Uuid> = sqlx::query_scalar(
        "select id from exceptions where code=$1 and snapshot_id=$2 and repo_id=$3",
    )
    .bind(code)
    .bind(snapshot)
    .bind(rid)
    .fetch_optional(&app.db)
    .await?;
    if code.is_some() && exception.is_none() {
        return Ok(());
    }
    verify_live(app, rid, snapshot).await?;
    let mut tx = app.db.begin().await?;
    fence(&mut tx, j).await?;
    let receipt=sqlx::query("insert into review_receipts(space_id,repo_id,receipt) values($1,$2,$3) on conflict do nothing").bind(j.space_id).bind(rid).bind(format!("comment:{comment}")).execute(&mut *tx).await?;
    if receipt.rows_affected() == 0 {
        return Ok(());
    }
    let request = Request {
        rid,
        uid,
        snapshot,
        exception,
        action,
        input,
        comment: Some(comment.clone()),
    };
    use sqlx::Acquire;
    let mut savepoint = tx.begin().await?;
    match decide(&mut savepoint, request).await {
        Ok(_) => savepoint.commit().await?,
        Err(err) => {
            savepoint.rollback().await?;
            if err.to_string().starts_with('5') {
                return Err(err.into());
            }
            audit(
                &mut tx,
                j.space_id,
                Some(rid),
                Some(uid),
                "exception.denied",
                json!({"snapshot_id":snapshot,"comment_id":comment}),
            )
            .await?;
        }
    }
    tx.commit().await?;
    Ok(())
}
