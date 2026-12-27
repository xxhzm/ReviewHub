use super::*;
use anyhow::{Context, ensure};
use forge::Pull;
use sqlx::FromRow;
use std::collections::HashSet;

pub const REPORT: &str = "仅报告，未强制保护；按源、目标快照检查，未测试合并结果";
#[derive(FromRow, Debug)]
pub struct Snap {
    pub id: Uuid,
    pub repo_id: Uuid,
    pub space_id: Uuid,
    pub number: Option<i64>,
    pub head: String,
    pub base: String,
    pub source: String,
    pub target_branch: String,
    pub target: String,
    pub policy: Value,
    pub commits: Vec<String>,
    pub version: i64,
    pub author_id: String,
}
impl Snap {
    pub fn matches(&self, p: &Pull) -> bool {
        self.number == Some(p.number)
            && self.head == p.head
            && self.base == p.base
            && self.source == p.source
            && self.target_branch == p.target
            && self.author_id == p.author_id
    }
    pub async fn live(&self, app: &App) -> anyhow::Result<bool> {
        let Some(n) = self.number else {
            return Ok(true);
        };
        let p = forge::pull(app, self.repo_id, n).await?;
        Ok(p.state == "open" && self.matches(&p) && self.commits == p.commits)
    }
    pub async fn queue(&self, c: &mut Conn, purpose: &str) -> Result<()> {
        let marker = format!(
            "reviewhub-{}-{}-{}",
            self.repo_id,
            self.target,
            if purpose == "pending" {
                "summary"
            } else {
                purpose
            }
        );
        let id: Uuid = sqlx::query_scalar(
            "
            insert into writebacks(space_id, repo_id, snapshot_id, target, marker, purpose, version)
            values($1, $2, $3, $4, $5, $6, $7)
            on conflict(snapshot_id, version, purpose) do update
            set version=excluded.version
            returning id
            ",
        )
        .bind(self.space_id)
        .bind(self.repo_id)
        .bind(self.id)
        .bind(&self.target)
        .bind(marker)
        .bind(purpose)
        .bind(self.version)
        .fetch_one(&mut *c)
        .await?;
        enqueue(
            c,
            self.space_id,
            self.repo_id,
            "writebacks",
            &format!("write:{id}"),
            json!({"writeback_id":id}),
        )
        .await?;
        Ok(())
    }
}
pub async fn current(c: &mut Conn, rid: Uuid, id: Uuid) -> Result<Snap> {
    sqlx::query_as(
        "
        select s.*
        from review_snapshots s
        join repositories r on s.repo_id=r.id
        where s.id=$1
        and s.repo_id=$2
        and s.current
        and not s.dirty
        and r.status='active'
        for update of s
        ",
    )
    .bind(id)
    .bind(rid)
    .fetch_optional(c)
    .await?
    .ok_or_else(stale)
}
pub async fn builtins(c: &mut Conn, sid: Uuid) -> Result<Policy> {
    use Mode::*;
    let mut policy = Policy::default();
    for (kind, name, commit, pr, premerge) in [
        ("license", "开源协议", Hint, Manual, Required),
        ("security", "代码安全规范", Hint, Hint, Required),
        ("dependency", "依赖风险复核", Off, Hint, Required),
        ("quality", "代码质量", Hint, Hint, Off),
        ("architecture", "架构规范", Off, Hint, Off),
        ("tests", "单元测试", Off, Hint, Off),
    ] {
        let config =
            json!({"kind":kind,"instructions":model::instructions(kind),"require_evidence":true});
        sqlx::query("insert into agents(space_id,name,builtin,draft) values($1,$2,$3,$4) on conflict do nothing").bind(sid).bind(name).bind(kind).bind(&config).execute(&mut *c).await?;
        sqlx::query(
            "
            insert into agent_versions(space_id, agent_id, version, config)
            select space_id, id, 1, draft
            from agents
            where space_id=$1
            and builtin=$2
            on conflict do nothing
            ",
        )
        .bind(sid)
        .bind(kind)
        .execute(&mut *c)
        .await?;
        let agent_version_id = sqlx::query_scalar(
            "
            select v.id
            from agent_versions v
            join agents a on v.agent_id=a.id
            where v.space_id=$1
            and a.builtin=$2
            and v.version=1
            ",
        )
        .bind(sid)
        .bind(kind)
        .fetch_one(&mut *c)
        .await?;
        policy.bindings.push(Binding {
            agent_version_id,
            commit,
            pr,
            premerge,
            ..Binding::default()
        });
    }
    Ok(policy)
}
pub async fn policy(c: &mut Conn, sid: Uuid, rid: Uuid) -> Result<(i64, Policy)> {
    let p:Option<(i64,Value)>=sqlx::query_as("select version,config from policy_versions where repo_id=$1 and space_id=$2 order by version desc limit 1").bind(rid).bind(sid).fetch_optional(&mut *c).await?;
    if let Some((v, cfg)) = p {
        Ok((v, parse(cfg)?))
    } else {
        Ok((0, builtins(c, sid).await?))
    }
}
pub async fn refresh(c: &mut Conn, sid: Uuid, rid: Uuid, n: i64, key: &str) -> Result<()> {
    enqueue(
        c,
        sid,
        rid,
        "events",
        &format!("refresh:{n}:{key}"),
        json!({"number":n}),
    )
    .await?;
    Ok(())
}
pub async fn invalidate(c: &mut Conn, sid: Uuid, rid: Uuid) -> Result<()> {
    let rows: Vec<i64> = sqlx::query_scalar(
        "
        update review_snapshots
        set dirty=true, gate='PENDING', updated_at=now()
        where current
        and repo_id=$1
        and number is not null
        returning number
        ",
    )
    .bind(rid)
    .fetch_all(&mut *c)
    .await?;
    for n in rows {
        refresh(c, sid, rid, n, &Uuid::new_v4().to_string()).await?
    }
    Ok(())
}
async fn archive(c: &mut Conn, id: Uuid, gate: &str, merged: bool) -> Result<()> {
    sqlx::query("update review_snapshots set current=false,gate=$2,updated_at=now() where id=$1")
        .bind(id)
        .bind(gate)
        .execute(&mut *c)
        .await?;
    sqlx::query("update review_runs set status='SUPERSEDED',updated_at=now() where snapshot_id=$1 and status='PENDING'").bind(id).execute(&mut *c).await?;
    sqlx::query(
        "
        update writebacks
        set status='SUPERSEDED', updated_at=now()
        where snapshot_id=$1
        and status in ('PENDING', 'ERROR')
        ",
    )
    .bind(id)
    .execute(&mut *c)
    .await?;
    sqlx::query(
        "
        update manual_reviews
        set status='EXPIRED', version=version+1, updated_at=now()
        where snapshot_id=$1
        and status='PENDING'
        ",
    )
    .bind(id)
    .execute(&mut *c)
    .await?;
    sqlx::query(
        "
        with e as (update exceptions
        set status=case when $2
        and status='APPROVED'
        and expires_at>now() then 'USED' else 'EXPIRED' end, version=version+1, updated_at=now()
        where snapshot_id=$1
        and status in ('PENDING', 'APPROVED')
        returning *) insert into exception_events(space_id, repo_id, exception_id, status)
        select space_id, repo_id, id, status
        from e
        ",
    )
    .bind(id)
    .bind(merged)
    .execute(c)
    .await?;
    Ok(())
}
struct Candidate {
    target: String,
    number: Option<i64>,
    source: String,
    target_branch: String,
    head: String,
    base: String,
    author: String,
    url: String,
    commits: Vec<String>,
    delivery: Option<Uuid>,
}
impl Candidate {
    async fn create(&self, c: &mut Conn, sid: Uuid, rid: Uuid, pv: i64, p: &Policy) -> Result<()> {
        let hash = digest(
            json!([
                rid,
                self.target,
                self.source,
                self.target_branch,
                self.head,
                self.base,
                self.commits,
                self.author,
                pv,
                p
            ])
            .to_string(),
        );
        let old: Option<(Uuid, bool)> = sqlx::query_as(
            "
            select id, (not dirty
            and input_digest=$3)
            from review_snapshots
            where repo_id=$1
            and target=$2
            and current
            for update
            ",
        )
        .bind(rid)
        .bind(&self.target)
        .bind(&hash)
        .fetch_optional(&mut *c)
        .await?;
        if let Some((id, same)) = old {
            if same {
                sqlx::query("update review_snapshots set checked_at=now() where id=$1")
                    .bind(id)
                    .execute(c)
                    .await?;
                return Ok(());
            }
            archive(c, id, "SUPERSEDED", false).await?;
        }
        let s:Snap=sqlx::query_as("
            insert into review_snapshots(space_id, repo_id, target, number, head, base, source, target_branch,
            author_id, url, commits, delivery_id, policy_version, policy, input_digest, epoch)
            values($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12, $13, $14, $15, (select coalesce(max(epoch),
            0)+1
            from review_snapshots
            where repo_id=$2
            and target=$3))
            returning *
            ")
 .bind(sid).bind(rid).bind(&self.target).bind(self.number).bind(&self.head).bind(&self.base).bind(&self.source).bind(&self.target_branch).bind(&self.author).bind(&self.url).bind(&self.commits).bind(self.delivery).bind(pv).bind(json!(p)).bind(hash).fetch_one(&mut *c).await?;
        let (bindings, _) = p.select(&self.source, &self.target_branch);
        for b in bindings {
            for (stage, mode) in [("commit", b.commit), ("pr", b.pr), ("premerge", b.premerge)] {
                if mode == Mode::Off || self.number.is_none() && stage != "commit" {
                    continue;
                }
                let shas = if stage == "commit" {
                    if p.commit_mode == Scope::Each {
                        &s.commits[..]
                    } else {
                        std::slice::from_ref(&s.head)
                    }
                } else {
                    std::slice::from_ref(&s.head)
                };
                sqlx::query("
                    insert into review_runs(space_id, repo_id, snapshot_id, stage, sha, agent_version_id, agent_name,
                    agent_version, mode)
                    select $1, $2, $3, $4, sha, v.id, a.name, v.version, $5
                    from agent_versions v
                    join agents a on a.id=v.agent_id
                    cross
                    join unnest($6::text[]) sha
                    where v.id=$7
                    and v.space_id=$1
                    on conflict do nothing
                    ")
 .bind(sid).bind(rid).bind(s.id).bind(stage).bind(json!(mode).as_str().ok_or_else(bad)?).bind(shas).bind(b.agent_version_id).execute(&mut *c).await?;
            }
        }
        s.queue(c, "pending").await
    }
}
async fn begin(app: &App, j: &Job) -> Result<sqlx::Transaction<'static, sqlx::Postgres>> {
    let mut tx = app.db.begin().await?;
    fence(&mut tx, j).await?;
    Ok(tx)
}
async fn lock_repo(c: &mut Conn, j: &Job) -> Result<()> {
    sqlx::query(
        "select id from repositories where id=$1 and space_id=$2 and status='active' for update",
    )
    .bind(j.repo_id)
    .bind(j.space_id)
    .fetch_optional(c)
    .await?
    .ok_or_else(stale)?;
    Ok(())
}
async fn pull_event(app: &App, j: &Job, n: i64, d: Option<Uuid>) -> anyhow::Result<()> {
    let rid = j.repo_id;
    let target = format!("pr-{n}");
    // Compare epoch before and after HTTP, so a delayed answer cannot resurrect an older head.
    let sql = "
        select coalesce(max(epoch), 0)*2+case when bool_or(current) then 1 else 0 end
        from review_snapshots
        where repo_id=$1
        and target=$2
        ";
    let epoch: i64 = sqlx::query_scalar(sql)
        .bind(rid)
        .bind(&target)
        .fetch_one(&app.db)
        .await?;
    let p = forge::pull(app, rid, n).await?;
    ensure!(p.number == n, "pull mismatch");
    // Gitea may report the new target tip once a PR is merged. Accept the
    // transition only if the range from the approved base contains exactly
    // the approved commits and optionally the final merge commit.
    let mut merged_snapshot = None;
    if p.state == "merged"
        && let Some(old) = sqlx::query_as::<_, Snap>(
            "
        select *
        from review_snapshots
        where repo_id=$1
        and target=$2
        and current
        and not dirty
        and gate='APPROVED_EXCEPTION'
        ",
        )
        .bind(rid)
        .bind(&target)
        .fetch_optional(&app.db)
        .await?
    {
        let mut approved_pull = p.clone();
        approved_pull.base = old.base.clone();
        if old.matches(&approved_pull) {
            let exact = if old.base == p.base {
                true
            } else {
                let actual = forge::commits(app, rid, &old.base, &p.base).await?;
                let mut expected = old.commits.iter().collect::<HashSet<_>>();
                expected.insert(&p.base);
                actual.iter().collect::<HashSet<_>>() == expected
            };
            if exact {
                merged_snapshot = Some(old.id)
            }
        }
    }
    let mut tx = begin(app, j).await?;
    lock_repo(&mut tx, j).await?;
    let now: i64 = sqlx::query_scalar(sql)
        .bind(rid)
        .bind(&target)
        .fetch_one(&mut *tx)
        .await?;
    ensure!(epoch == now, "concurrent update");
    if p.state != "open" {
        if let Some(old) = sqlx::query_as::<_, Snap>(
            "select * from review_snapshots where repo_id=$1 and target=$2 and current for update",
        )
        .bind(rid)
        .bind(&target)
        .fetch_optional(&mut *tx)
        .await?
        {
            let merged = p.state == "merged";
            let used: bool = sqlx::query_scalar(
                "select not dirty and gate='APPROVED_EXCEPTION' from review_snapshots where id=$1",
            )
            .bind(old.id)
            .fetch_one(&mut *tx)
            .await?;
            archive(
                &mut tx,
                old.id,
                if merged { "MERGED" } else { "CLOSED" },
                merged && used && merged_snapshot == Some(old.id),
            )
            .await?;
        }
    } else {
        ensure!(
            valid_sha(&p.head)
                && valid_sha(&p.base)
                && !p.commits.is_empty()
                && p.commits.contains(&p.head)
                && p.commits.iter().all(|s| valid_sha(s)),
            "incomplete PR"
        );
        let (pv, policy) = policy(&mut tx, j.space_id, rid).await?;
        Candidate {
            target,
            number: Some(n),
            head: p.head,
            base: p.base,
            source: p.source,
            target_branch: p.target,
            author: p.author_id,
            url: p.url,
            commits: p.commits,
            delivery: d,
        }
        .create(&mut tx, j.space_id, rid, pv, &policy)
        .await?;
    }
    tx.commit().await?;
    Ok(())
}
async fn events(app: &App, j: &Job, local: bool) -> anyhow::Result<()> {
    if local && (j.payload["discover"] == true || j.payload["number"].is_i64()) {
        return Ok(());
    }
    if j.payload["discover"] == true {
        let numbers = forge::open_pulls(app, j.repo_id, "").await?;
        let mut tx = begin(app, j).await?;
        for n in numbers {
            refresh(&mut tx, j.space_id, j.repo_id, n, &j.id.to_string()).await?;
        }
        tx.commit().await?;
        return Ok(());
    }
    if let Some(n) = j.payload["number"].as_i64() {
        return pull_event(app, j, n, None).await;
    }
    let rid = j.repo_id;
    let d = uuid(&j.payload["delivery_id"])?;
    let e = forge::event(app, rid, d).await?;
    ensure!(!local || e.kind == "push", "该平台仅支持提交评审");
    match e.kind.as_str() {
        "pull" | "closed" | "merged" => {
            pull_event(app, j, e.number.context("pull number")?, Some(d)).await?
        }
        "comment" => approval::comment(app, j, &e).await?,
        "push" if !e.branch.is_empty() => {
            let prs = if local {
                Ok(Vec::new())
            } else {
                forge::open_pulls(app, rid, &e.branch).await
            };
            if let Ok(numbers) = &prs
                && !local
            {
                let mut tx = begin(app, j).await?;
                let previous: Vec<i64> = sqlx::query_scalar(
                    "
                    select number
                    from review_snapshots
                    where repo_id=$1
                    and current
                    and number is not null
                    and (source=$2
                    or target_branch=$2)
                    ",
                )
                .bind(rid)
                .bind(&e.branch)
                .fetch_all(&mut *tx)
                .await?;
                let affected: std::collections::BTreeSet<_> =
                    numbers.iter().chain(previous.iter()).copied().collect();
                for n in affected {
                    refresh(&mut tx, j.space_id, rid, n, &d.to_string()).await?
                }
                tx.commit().await?;
            }
            if valid_sha(&e.after) && e.before != e.after {
                let mut commits = forge::commits(app, rid, &e.before, &e.after).await?;
                let mut seen = HashSet::new();
                commits.retain(|s| seen.insert(s.clone()));
                ensure!(
                    commits.contains(&e.after) && commits.iter().all(|s| valid_sha(s)),
                    "incomplete push"
                );
                // Provider graph order can differ. The webhook after SHA is authoritative.
                commits.retain(|v| v != &e.after);
                commits.push(e.after.clone());
                let mut tx = begin(app, j).await?;
                lock_repo(&mut tx, j).await?;
                let (pv, p) = policy(&mut tx, j.space_id, rid).await?;
                for sha in commit_set(&p.commit_mode, &commits) {
                    let batch = p.commit_mode == Scope::Push;
                    Candidate {
                        target: format!("sha-{sha}"),
                        number: None,
                        source: e.branch.clone(),
                        target_branch: e.branch.clone(),
                        head: sha.clone(),
                        base: if batch {
                            e.before.clone()
                        } else {
                            String::new()
                        },
                        author: String::new(),
                        url: String::new(),
                        commits: if batch {
                            commits.clone()
                        } else {
                            vec![sha.clone()]
                        },
                        delivery: Some(d),
                    }
                    .create(&mut tx, j.space_id, rid, pv, &p)
                    .await?;
                }
                tx.commit().await?;
            }
            prs?;
        }
        _ => (),
    }
    Ok(())
}

#[derive(FromRow)]
struct Task {
    snapshot_id: Uuid,
    stage: String,
    sha: String,
    config: Value,
    active: bool,
    agent_version_id: Uuid,
    usage: sqlx::types::Json<metrics::Usage>,
}
async fn snapshot(app: &App, j: &Job, id: Uuid) -> Result<Option<Snap>> {
    Ok(sqlx::query_as(
        "
        select s.*
        from review_snapshots s
        join repositories r on s.repo_id=r.id
        where s.id=$1
        and s.repo_id=$2
        and s.current
        and not s.dirty
        and r.status='active'
        ",
    )
    .bind(id)
    .bind(j.repo_id)
    .fetch_optional(&app.db)
    .await?)
}
async fn obsolete(app: &App, j: &Job, s: &Snap) -> anyhow::Result<bool> {
    if s.live(app).await? {
        return Ok(false);
    }
    let mut tx = begin(app, j).await?;
    sqlx::query("update review_snapshots set dirty=true,gate='PENDING' where id=$1 and current")
        .bind(s.id)
        .execute(&mut *tx)
        .await?;
    if let Some(n) = s.number {
        refresh(&mut tx, s.space_id, s.repo_id, n, &j.id.to_string()).await?
    }
    tx.commit().await?;
    Ok(true)
}
async fn review(app: &App, j: &Job) -> anyhow::Result<()> {
    let ticket = billing::Ticket::run(uuid(&j.payload["run_id"])?, j);
    let result = review_inner(app, j, &ticket).await;
    // Covers obsolete snapshots and early errors. Lost processes are covered by expiry.
    ticket.release(&mut *app.db.acquire().await?).await?;
    result
}
async fn review_inner(app: &App, j: &Job, ticket: &billing::Ticket<'_>) -> anyhow::Result<()> {
    let id = ticket.id;
    // The running transition timestamps the claim. Capture it before Git or
    // model I/O: lease renewal also updates outbox_events.updated_at. Later
    // deliveries must not count a prior evaluation/backoff as queue wait.
    let Some(t) = sqlx::query_as::<_, Task>(
        "
        update review_runs r
        set usage=coalesce(r.usage, case when o.attempt=1 and o.updated_at>=o.created_at
            then jsonb_build_object('queue_wait_ms',
                floor(extract(epoch from o.updated_at-o.created_at)*1000)::bigint)
            else '{}'::jsonb end)
        from outbox_events o, agent_versions v join agents a on v.agent_id=a.id
        where r.id=$1 and r.repo_id=$2 and r.status='PENDING' and r.agent_version_id=v.id
          and o.id=$3 and o.repo_id=r.repo_id and o.space_id=r.space_id
          and o.kind='reviews' and o.payload->>'run_id'=r.id::text
          and o.attempt=$4 and o.status='running' and o.lease_until>clock_timestamp()
        returning r.*, v.config, a.active
        ",
    )
    .bind(id)
    .bind(j.repo_id)
    .bind(j.id)
    .bind(j.attempt)
    .fetch_optional(&app.db)
    .await?
    else {
        return Ok(());
    };
    let Some(s) = snapshot(app, j, t.snapshot_id).await? else {
        return Ok(());
    };
    if obsolete(app, j, &s).await? {
        return Ok(());
    }
    let p: Policy = parse(s.policy.clone())?;
    let b = p
        .select(&s.source, &s.target_branch)
        .0
        .iter()
        .find(|b| b.agent_version_id == t.agent_version_id)
        .context("binding")?;
    let is_commit = t.stage == "commit";
    let scope = if is_commit && p.commit_mode == Scope::Push {
        &s.commits[..]
    } else {
        std::slice::from_ref(&t.sha)
    };
    let context = model::Context {
        ticket,
        sid: s.space_id,
        rid: Some(s.repo_id),
        sha: &t.sha,
        number: if is_commit { None } else { s.number },
        scope,
        binding: b,
        sample: None,
    };
    let outcome = if t.active {
        model::evaluate(app, parse(t.config)?, context).await?
    } else {
        model::Outcome::error("智能体已停用")
    };
    // Record actual, completed work even if the subsequent remote snapshot
    // check fails and the worker legitimately has to evaluate again. If a
    // snapshot was replaced in flight, preserve usage only, never a decision.
    let mut usage = t.usage.0;
    usage.record(j.attempt, outcome.usage);
    let mut tx = begin(app, j).await?;
    sqlx::query(
        "update review_runs set usage=$2 where id=$1 and status in ('PENDING','SUPERSEDED')
        and coalesce((usage->>'worker_attempt')::integer,0)<$3",
    )
    .bind(id)
    .bind(sqlx::types::Json(usage))
    .bind(j.attempt)
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    if obsolete(app, j, &s).await? {
        return Ok(());
    }
    let mut tx = begin(app, j).await?;
    let s = current(&mut tx, j.repo_id, s.id).await?;
    let updated = sqlx::query(
        "
        update review_runs
        set status=$2, decision=$3, summary=$4, evidence=$5, recommendations=$6, duration_ms=$7,
        input_digest=$8, updated_at=now()
        where id=$1
        and status='PENDING'
        ",
    )
    .bind(id)
    .bind(json!(TaskState::finish(outcome.decision)).as_str())
    .bind(json!(outcome.decision).as_str())
    .bind(outcome.summary)
    .bind(outcome.evidence)
    .bind(outcome.recommendations)
    .bind(outcome.duration_ms)
    .bind(outcome.input_digest)
    .execute(&mut *tx)
    .await?;
    if updated.rows_affected() == 1 {
        ticket.finish(&mut tx, s.space_id, outcome.billable).await?;
        let mode = match t.stage.as_str() {
            "commit" => b.commit,
            "pr" => b.pr,
            _ => b.premerge,
        };
        if outcome
            .decision
            .is_some_and(|d| mode.effect(d) == Effect::Review)
        {
            sqlx::query("insert into manual_reviews(space_id,repo_id,run_id,snapshot_id) values($1,$2,$3,$4)").bind(s.space_id).bind(s.repo_id).bind(id).bind(s.id).execute(&mut *tx).await?;
        }
        changed(&mut tx, &s).await?;
    }
    tx.commit().await?;
    Ok(())
}
pub async fn aggregate(c: &mut Conn, s: &Snap) -> Result<Aggregate> {
    type ResultRow = (Uuid, String, String, Option<String>, Option<String>);
    let rows: Vec<ResultRow> = sqlx::query_as(
        "
        select r.id, r.mode, r.status, r.decision, m.status
        from review_runs r
        left
        join manual_reviews m on m.run_id=r.id
        where r.snapshot_id=$1
        order by r.id
        ",
    )
    .bind(s.id)
    .fetch_all(c)
    .await?;
    let mut a = Aggregate::default();
    if rows.is_empty() {
        a.error = true
    }
    for (id, mode, status, d, resolution) in rows {
        if status == "SKIPPED" {
            continue;
        }
        if let Some(d) = d {
            a.record(
                id,
                parse(json!(mode))?,
                parse(json!(d))?,
                resolution.as_deref(),
            )
        } else {
            a.pending = true
        }
    }
    Ok(a)
}
pub async fn changed(c: &mut Conn, s: &Snap) -> Result<()> {
    let complete: bool = sqlx::query_scalar(
        "select not exists(select 1 from review_runs where snapshot_id=$1 and status='PENDING')",
    )
    .bind(s.id)
    .fetch_one(&mut *c)
    .await?;
    if complete {
        let new:Snap=sqlx::query_as("update review_snapshots set gate='PENDING',version=version+1,updated_at=now() where id=$1 returning *").bind(s.id).fetch_one(&mut *c).await?;
        new.queue(c, "summary").await?;
    }
    Ok(())
}
async fn schedule(c: &mut Conn, s: &Snap) -> Result<()> {
    let runs: Vec<Uuid> =
        sqlx::query_scalar("select id from review_runs where snapshot_id=$1 and status='PENDING'")
            .bind(s.id)
            .fetch_all(&mut *c)
            .await?;
    if runs.is_empty() && s.version == 1 {
        changed(c, s).await?
    }
    for id in runs {
        enqueue(
            c,
            s.space_id,
            s.repo_id,
            "reviews",
            &format!("run:{id}"),
            json!({"run_id":id}),
        )
        .await?;
    }
    Ok(())
}
#[derive(FromRow)]
struct Write {
    id: Uuid,
    snapshot_id: Uuid,
    purpose: String,
    marker: String,
    version: i64,
}
fn safe(v: &str, n: usize) -> String {
    v.chars()
        .take(n)
        .map(|c| {
            if c.is_control() {
                ' '
            } else if "<>\x60@[]\\*!#_|~".contains(c) {
                '·'
            } else {
                c
            }
        })
        .collect()
}
async fn body(app: &App, s: &Snap, gate: &str, link: &str) -> Result<String> {
    let mut msg = format!(
        "### ReviewHub · {gate}\n\n{REPORT}\n\n源 {} 目标 {} · 覆盖 {} 个提交\n\n",
        s.head,
        s.base,
        s.commits.len()
    );
    let rows: Vec<Value> = sqlx::query_scalar(
        "
        select to_jsonb(r)||jsonb_build_object('manual', m.status)
        from review_runs r
        left
        join manual_reviews m on m.run_id=r.id
        where r.snapshot_id=$1
        order by r.stage, r.sha, r.agent_name
        limit 120
        ",
    )
    .bind(s.id)
    .fetch_all(&app.db)
    .await?;
    for r in rows {
        if msg.len() > 12000 {
            msg.push_str("… 更多见报告\n");
            break;
        }
        let f = |k: &str| safe(r[k].as_str().unwrap_or("-"), 160);
        msg.push_str(&format!(
            "- {} {} {} v{} / {} · {} {} 复核 {} · {}ms\n  - {} · 证据 {} · 建议 {}\n",
            f("stage"),
            f("sha"),
            f("agent_name"),
            r["agent_version"],
            f("mode"),
            f("decision"),
            f("status"),
            f("manual"),
            r["duration_ms"],
            f("summary"),
            safe(&r["evidence"].to_string(), 160),
            safe(&r["recommendations"].to_string(), 160)
        ));
    }
    let history: Vec<(i64, String, String, Option<String>)> = sqlx::query_as(
        "
        select e.code, x.status, e.reason, x.opinion
        from exception_events x
        join exceptions e on x.exception_id=e.id
        where e.snapshot_id=$1
        order by x.created_at desc
        limit 12
        ",
    )
    .bind(s.id)
    .fetch_all(&app.db)
    .await?;
    let p: Policy = parse(s.policy.clone())?;
    let mut newest = true;
    for (code, status, reason, opinion) in history {
        msg.push_str(&format!(
            "\nEX-{code} {status} · {} {}\n",
            safe(&reason, 120),
            safe(&opinion.unwrap_or_default(), 120)
        ));
        if newest && status == "PENDING" {
            for login in p.mentions.values() {
                msg.push_str(&format!("@{login} "));
            }
            msg.push_str(&format!("指定审批人可回复 \x60/reviewhub approve EX-{code} {} 意见\x60 或将 approve 改为 reject。\n",s.head))
        }
        newest = false;
    }
    msg.push_str(&format!("\n[查看授权报告]({link})"));
    Ok(msg)
}
// Use the same lease, snapshot lock and version fence as remote delivery.
// No external attempt or remote ID is recorded for a local-only report.
async fn finish_local(app: &App, j: &Job, w: &Write) -> anyhow::Result<()> {
    let mut tx = begin(app, j).await?;
    let s = current(&mut tx, j.repo_id, w.snapshot_id).await?;
    ensure!(s.number.is_none(), "本地报告仅适用于提交");
    let pending = w.purpose == "pending";
    let stale = !pending && w.version != s.version;
    let status = if stale { "SUPERSEDED" } else { "LOCAL_ONLY" };
    let updated = sqlx::query(
        "update writebacks set status=$2, last_error=null, updated_at=now()
         where id=$1 and status in ('PENDING','ERROR') and remote_id is null",
    )
    .bind(w.id)
    .bind(status)
    .execute(&mut *tx)
    .await?;
    if updated.rows_affected() == 0 {
        return Ok(());
    }
    if pending && s.version == 1 {
        schedule(&mut tx, &s).await?;
    } else if !pending && !stale {
        let gate = aggregate(&mut tx, &s).await?.gate(false, false);
        sqlx::query("update review_snapshots set gate=$2,updated_at=now() where id=$1")
            .bind(s.id)
            .bind(gate)
            .execute(&mut *tx)
            .await?;
        audit(
            &mut tx,
            s.space_id,
            Some(s.repo_id),
            None,
            "review.gate",
            json!({"snapshot_id":s.id,"gate":gate,"writeback_id":w.id,"delivery":status}),
        )
        .await?;
    }
    tx.commit().await?;
    Ok(())
}
async fn publish(app: &App, j: &Job, local: bool) -> anyhow::Result<()> {
    let id = uuid(&j.payload["writeback_id"])?;
    let Some(w) = sqlx::query_as::<_, Write>(
        "select * from writebacks where id=$1 and repo_id=$2 and status in ('PENDING','ERROR')",
    )
    .bind(id)
    .bind(j.repo_id)
    .fetch_optional(&app.db)
    .await?
    else {
        return Ok(());
    };
    let Some(s) = snapshot(app, j, w.snapshot_id).await? else {
        return Ok(());
    };
    if local {
        return finish_local(app, j, &w).await;
    }
    let pending = w.purpose == "pending";
    if (!pending && s.version != w.version) || obsolete(app, j, &s).await? {
        return Ok(());
    }
    let mut tx = begin(app, j).await?;
    let locked = current(&mut tx, s.repo_id, s.id).await?;
    if locked.version != s.version {
        return Ok(());
    }
    let a = aggregate(&mut tx, &s).await?;
    let approved = approval::approved(&mut tx, &s, &a.failures).await?;
    let owner: Option<Uuid> = sqlx::query_scalar(
        "
        select r.owner_id
        from repositories r
        join auth_identities i on i.instance_id=r.instance_id
        and i.user_id=r.owner_id
        where r.id=$1
        and r.mode='personal'
        and i.external_id=$2
        ",
    )
    .bind(s.repo_id)
    .bind(&s.author_id)
    .fetch_optional(&mut *tx)
    .await?;
    tx.commit().await?;
    let personal = if let Some(uid) = owner {
        require_repo(app, uid, s.repo_id, "merge").await.is_ok()
            && forge::native_merge(app, s.repo_id, &s.author_id)
                .await
                .unwrap_or(false)
    } else {
        false
    };
    let pending_sent:bool=sqlx::query_scalar("select exists(select 1 from writebacks where snapshot_id=$1 and purpose='pending' and status='SENT')").bind(s.id).fetch_one(&app.db).await?;
    let gate = if pending {
        "PENDING"
    } else if !pending_sent {
        "ERROR"
    } else {
        a.gate(approved, personal)
    };
    let run: Option<Uuid> =
        sqlx::query_scalar("select id from review_runs where snapshot_id=$1 order by id limit 1")
            .bind(s.id)
            .fetch_optional(&app.db)
            .await?;
    let link = run
        .map(|id| format!("{}/api/v1/runs/{id}", app.public_url))
        .unwrap_or_else(|| app.public_url.clone());
    let text = if pending {
        String::new()
    } else {
        body(app, &s, gate, &link).await?
    };
    let context = format!(
        "reviewhub/{}",
        if s.number.is_some() {
            &s.target
        } else {
            "commit"
        }
    );
    // The forge contract provides SHA-scoped statuses, no exact required candidate.
    // Never send a green status for a different PR or unverified protection.
    let state = match gate {
        "PENDING" | "REVIEW" => "pending",
        "BLOCKED" => "failure",
        _ => "error",
    };
    let description = format!("{gate} · {} 个提交 · 仅报告，未强制保护", s.commits.len());
    let mut tx = begin(app, j).await?;
    if current(&mut tx, s.repo_id, s.id).await?.version != s.version {
        return Ok(());
    }
    let attempt = sqlx::query(
        "
        insert into writeback_attempts(space_id, repo_id, writeback_id, job_id, attempt, status)
        values($1, $2, $3, $4, $5, 'PENDING')
        on conflict do nothing
        ",
    )
    .bind(s.space_id)
    .bind(s.repo_id)
    .bind(w.id)
    .bind(j.id)
    .bind(j.attempt)
    .execute(&mut *tx)
    .await?;
    if attempt.rows_affected() == 0 {
        return Ok(());
    }
    tx.commit().await?;
    let comment = if pending {
        Ok(String::new())
    } else {
        forge::comment(app, s.repo_id, s.number, &s.head, &w.marker, &text).await
    };
    let remote = comment.as_ref().ok().filter(|r| !r.is_empty());
    if obsolete(app, j, &s).await? {
        return Ok(());
    }
    let status = forge::status(
        app,
        s.repo_id,
        &s.head,
        &context,
        state,
        &description,
        &link,
    )
    .await;
    let status_ok = status.is_ok();
    let ok = status_ok && (pending || remote.is_some() || s.number.is_none());
    let mut tx = begin(app, j).await?;
    let latest = current(&mut tx, s.repo_id, s.id).await?;
    let obsolete = !pending && latest.version != s.version;
    let delivery = json!(Delivery::finish(obsolete, ok));
    let outcome = delivery.as_str().ok_or_else(bad)?;
    let note = if !status_ok {
        Some("检查投递失败")
    } else if !pending && remote.is_none() {
        Some(if s.number.is_some() {
            "评论投递失败"
        } else {
            "提交评论不可用，已降级为检查摘要"
        })
    } else {
        None
    };
    sqlx::query(
        "
        update writebacks
        set status=$2, remote_id=coalesce($3, remote_id), digest=$4, last_error=$5, updated_at=now()
        where id=$1
        ",
    )
    .bind(id)
    .bind(outcome)
    .bind(remote)
    .bind(digest(text))
    .bind(note)
    .execute(&mut *tx)
    .await?;
    sqlx::query("update writeback_attempts set status=$3 where job_id=$1 and attempt=$2")
        .bind(j.id)
        .bind(j.attempt)
        .bind(outcome)
        .execute(&mut *tx)
        .await?;
    if pending && s.version == 1 {
        schedule(&mut tx, &s).await?
    }
    if obsolete || pending && latest.version != 1 {
        changed(&mut tx, &latest).await?
    }
    if !pending && !obsolete {
        let valid = ok && (!approved || approval::approved(&mut tx, &s, &a.failures).await?);
        let result = if valid { gate } else { "ERROR" };
        sqlx::query("update review_snapshots set gate=$2,updated_at=now() where id=$1")
            .bind(s.id)
            .bind(result)
            .execute(&mut *tx)
            .await?;
        audit(
            &mut tx,
            s.space_id,
            Some(s.repo_id),
            owner,
            "review.gate",
            json!({"snapshot_id":s.id,"gate":result,"writeback_id":id}),
        )
        .await?;
    }
    tx.commit().await?;
    if !obsolete {
        status.context("status delivery failed")?;
        if s.number.is_some() {
            comment.context("PR comment delivery failed")?;
        }
    }
    Ok(())
}
pub async fn process(app: &App, j: &Job) -> anyhow::Result<()> {
    let provider: Option<String> = sqlx::query_scalar(
        "select i.provider from repositories r join git_instances i on i.id=r.instance_id
         where r.id=$1 and r.space_id=$2 and r.status='active'",
    )
    .bind(j.repo_id)
    .bind(j.space_id)
    .fetch_optional(&app.db)
    .await?;
    let Some(provider) = provider else {
        return Ok(());
    };
    let local = forge::local_only(&provider)?;
    tracing::info!(trace_id=%j.trace_id,job_id=%j.id,repo_id=%j.repo_id,kind=j.kind,"review job");
    match j.kind.as_str() {
        "events" => events(app, j, local).await,
        "reviews" => review(app, j).await,
        "writebacks" => publish(app, j, local).await,
        _ => anyhow::bail!("unknown review job"),
    }
}
pub async fn reconcile(app: &App) -> anyhow::Result<()> {
    billing::expire(app).await?;
    let mut tx = app.db.begin().await?;
    // Rebuild missed PR events without holding locks during HTTP. Multiple
    // schedulers can safely try the same time bucket.
    let bucket = chrono::Utc::now().timestamp() / 900;
    let key = format!("discover:{bucket}");
    let repositories: Vec<(Uuid, Uuid)> = sqlx::query_as(
        "
        select r.space_id, r.id
        from repositories r
        join webhooks h on h.repo_id=r.id
        join git_instances i on i.id=r.instance_id
        where r.status='active'
        and i.provider not in ('gogs','generic')
        and h.verified_at is not null
        and not exists(select 1
        from outbox_events o
        where o.repo_id=r.id
        and o.kind='events'
        and o.dedupe_key=$1)
        order by r.id
        limit 200
        ",
    )
    .bind(&key)
    .fetch_all(&mut *tx)
    .await?;
    for (sid, rid) in repositories {
        enqueue(&mut tx, sid, rid, "events", &key, json!({"discover":true})).await?;
    }
    // Timeouts can kill a worker before it writes a result. Surface exhausted
    // jobs as incomplete so that a manual retry can create a fresh snapshot.
    let stranded: Vec<Snap> = sqlx::query_as(
        "
        select s.*
        from review_snapshots s
        join repositories r on r.id=s.repo_id
        where r.status='active'
        and s.current
        and not s.dirty
        and s.gate='PENDING'
        and exists(
        select 1
        from outbox_events o
        where o.status='dead'
        and o.repo_id=s.repo_id
        and ( exists(select 1
        from review_runs a
        where a.snapshot_id=s.id
        and a.status='PENDING'
        and o.kind='reviews'
        and o.payload->>'run_id'=a.id::text)
        or exists(select 1
        from writebacks w
        where w.snapshot_id=s.id
        and w.status in ('PENDING', 'ERROR')
        and o.kind='writebacks'
        and o.payload->>'writeback_id'=w.id::text)))
        limit 50
        for update of s skip locked
        ",
    )
    .fetch_all(&mut *tx)
    .await?;
    for s in stranded {
        let retired = sqlx::query(
            "
            update review_runs a
            set status='DONE', decision='TIMEOUT', summary='执行任务已耗尽重试次数', duration_ms=0,
            usage=jsonb_build_object('review_duration_ms',null)||coalesce(a.usage,'{}'),
            recommendations='[]', evidence='[]', input_digest=$2, updated_at=now()
            where a.snapshot_id=$1
            and a.status='PENDING'
            and exists(select 1
            from outbox_events o
            where o.repo_id=a.repo_id
            and o.kind='reviews'
            and o.status='dead'
            and o.payload->>'run_id'=a.id::text)
            ",
        )
        .bind(s.id)
        .bind(digest(s.id.as_bytes()))
        .execute(&mut *tx)
        .await?;
        if retired.rows_affected() > 0 {
            changed(&mut tx, &s).await?
        }
        let failed = sqlx::query(
            "
            update writebacks w
            set status='ERROR', last_error='回写任务已耗尽重试次数', updated_at=now()
            where w.snapshot_id=$1
            and w.status='PENDING'
            and exists(select 1
            from outbox_events o
            where o.repo_id=w.repo_id
            and o.kind='writebacks'
            and o.status='dead'
            and o.payload->>'writeback_id'=w.id::text)
            and not exists(select 1
            from outbox_events o
            where o.repo_id=w.repo_id
            and o.kind='writebacks'
            and o.status not in ('done', 'dead')
            and o.payload->>'writeback_id'=w.id::text)
            ",
        )
        .bind(s.id)
        .execute(&mut *tx)
        .await?;
        if failed.rows_affected() > 0 {
            sqlx::query("update review_snapshots set gate='ERROR',updated_at=now() where id=$1")
                .bind(s.id)
                .execute(&mut *tx)
                .await?;
        }
    }
    let rows: Vec<Snap> = sqlx::query_as(
        "
        select s.*
        from review_snapshots s
        join repositories r on r.id=s.repo_id
        where r.status='active'
        and s.current
        and s.number is not null
        and (s.dirty
        or s.checked_at<now()-interval '5 minutes'
        or exists(select 1
        from exceptions e
        where e.snapshot_id=s.id
        and e.status in ('PENDING', 'APPROVED')
        and expires_at<=now()))
        order by s.checked_at
        limit 100
        for update of s skip locked
        ",
    )
    .fetch_all(&mut *tx)
    .await?;
    for s in rows {
        let expired = sqlx::query(
            "
            with e as (update exceptions
            set status='EXPIRED', version=version+1, updated_at=now()
            where snapshot_id=$1
            and status in ('PENDING', 'APPROVED')
            and (expires_at<=now()
            or (select dirty
            from review_snapshots
            where id=$1))
            returning *) insert into exception_events(space_id, repo_id, exception_id, status)
            select space_id, repo_id, id, status
            from e
            ",
        )
        .bind(s.id)
        .execute(&mut *tx)
        .await?;
        if expired.rows_affected() > 0 {
            changed(&mut tx, &s).await?
        }
        if let Some(n) = s.number {
            refresh(
                &mut tx,
                s.space_id,
                s.repo_id,
                n,
                &format!("tick:{}", chrono::Utc::now().timestamp() / 60),
            )
            .await?
        }
        sqlx::query("update review_snapshots set checked_at=now() where id=$1")
            .bind(s.id)
            .execute(&mut *tx)
            .await?;
    }
    tx.commit().await?;
    Ok(())
}

pub async fn retry_commit(c: &mut Conn, s: &Snap, uid: Uuid) -> Result<()> {
    let (pv, p) = policy(c, s.space_id, s.repo_id).await?;
    sqlx::query("update review_snapshots set dirty=true where id=$1")
        .bind(s.id)
        .execute(&mut *c)
        .await?;

    Candidate {
        target: s.target.clone(),
        number: None,
        source: s.source.clone(),
        target_branch: s.target_branch.clone(),
        head: s.head.clone(),
        base: s.base.clone(),
        author: s.author_id.clone(),
        url: String::new(),
        commits: s.commits.clone(),
        delivery: None,
    }
    .create(c, s.space_id, s.repo_id, pv, &p)
    .await?;
    audit(
        c,
        s.space_id,
        Some(s.repo_id),
        Some(uid),
        "review.retry",
        json!({"snapshot_id":s.id}),
    )
    .await
}

#[cfg(test)]
mod tests {
    #[test]
    fn local_reports_follow_the_registered_provider_only() {
        for provider in ["gogs", "generic"] {
            assert!(forge::local_only(provider).unwrap());
        }
        for provider in ["gitea", "github", "gitlab", "forgejo"] {
            assert!(!forge::local_only(provider).unwrap());
        }
        assert!(forge::local_only("unregistered").is_err());
    }
}
