use super::*;
use axum::{
    Json, Router,
    extract::{MatchedPath, Path, Query, State},
    http::{HeaderMap, Method},
    routing::{get, patch, post, put},
};
use chrono::{DateTime, Utc};
use engine::{builtins, invalidate, policy};
use foundation::User;
use std::collections::HashMap;
type Params = HashMap<String, String>;
const READ: &[&str] = &[
    "/dashboard",
    "/repos/{rid}/policies",
    "/repos/{rid}/policies/history",
    "/repos/{rid}/runs",
    "/runs/{id}",
    "/repos/{rid}/pulls/{number}/gate",
    "/repos/{rid}/writebacks",
    "/repos/{rid}/manual-reviews",
    "/repos/{rid}/exceptions",
    "/agents",
    "/agents/{id}/versions",
    "/models",
    "/knowledge-bases",
    "/tools",
    "/documents",
];
const CREATE: &[&str] = &[
    "/repos/{rid}/policies/preview",
    "/repos/{rid}/policies/copy",
    "/runs/{id}/retry",
    "/writebacks/{id}/retry",
    "/manual-reviews/{id}/decide",
    "/repos/{rid}/pulls/{number}/exceptions",
    "/exceptions/{id}/approve",
    "/exceptions/{id}/reject",
    "/exceptions/{id}/withdraw",
    "/exceptions/{id}/revoke",
    "/agents",
    "/agents/{id}/test",
    "/agents/{id}/clone",
    "/agents/{id}/publish",
    "/models",
    "/tools",
    "/documents",
    "/knowledge-bases",
    "/models/{id}/test",
    "/tools/{id}/test",
    "/documents/{id}/test",
    "/knowledge-bases/{id}/test",
    "/models/{id}/disable",
    "/tools/{id}/disable",
    "/documents/{id}/disable",
    "/knowledge-bases/{id}/disable",
];
const POLICY: &str = "/repos/{rid}/policies";
const DRAFT: &str = "/agents/{id}/draft";
pub fn routes() -> Router<App> {
    let mut r = Router::new();
    for p in READ {
        r = r.route(p, get(read))
    }
    for p in CREATE {
        r = r.route(p, post(write))
    }
    r.route(POLICY, put(write))
        .route(DRAFT, patch(write))
        .merge(platform::routes())
}
pub fn openapi() -> utoipa::openapi::OpenApi {
    let mut api = utoipa::openapi::OpenApi::default();
    for (method, paths) in [
        ("get", READ),
        ("post", CREATE),
        ("patch", &[DRAFT][..]),
        ("put", &[POLICY][..]),
    ] {
        for path in paths {
            let mut params = vec![];
            for part in path.split('/').filter(|v| v.starts_with('{')) {
                let key = part.trim_matches(['{', '}']);
                params.push(json!({"in":"path","name":key,"required":true,"schema":{"type":if key=="number"{"integer"}else{"string"}}}));
            }
            if method == "get" {
                for k in [
                    "space_id",
                    "repo_id",
                    "page",
                    "page_size",
                    "q",
                    "status",
                    "from",
                    "to",
                ] {
                    params.push(
                        json!({"in":"query","required":false,"name":k,"schema":{"type":"string"}}),
                    )
                }
            }
            let mut op = json!({"tags":["reviews"],"operationId":format!("reviews_{}_{}",method,path.trim_matches('/').replace('/' ,"_").replace(['{','}','-'],"")),"parameters":params,"responses":{"200":{"description":"成功","content":{"application/json":{"schema":{"type":"object"}}}},"403":{"description":"无权访问"},"409":{"description":"状态或版本过期"}}});
            if method != "get" {
                let mut schema = json!({"type":"object"});
                match *path {
                    "/agents" | DRAFT => {
                        schema["properties"] = json!({"draft":{"type":"object",
                        "description":"model_id 和 platform_model_id 互斥，均空时使用空间默认路由",
                        "properties":{
                            "model_id":{"type":["string","null"],"format":"uuid"},
                            "platform_model_id":{"type":["string","null"],"format":"uuid"}
                        }}});
                    }
                    "/models" => {
                        schema["properties"] = json!({
                            "api_key":{"type":"string","writeOnly":true},
                            "config":{"type":"object","required":["model"],"properties":{
                                "model":{"type":"string"},"allow_private":{"type":"boolean"},
                                "base_url":{"type":"string","format":"uri"}
                            }}
                        });
                    }
                    _ => (),
                }
                op["requestBody"] = json!({"content":{"application/json":{"schema":schema}}});
            }
            let key = format!("/api/v1{path}");
            let item = api.paths.paths.entry(key).or_default();
            if let Ok(operation) = serde_json::from_value(op) {
                match method {
                    "get" => item.get = Some(operation),
                    "patch" => item.patch = Some(operation),
                    "put" => item.put = Some(operation),
                    _ => item.post = Some(operation),
                }
            }
        }
    }
    api.merge(platform::openapi());
    api
}
fn param<T: std::str::FromStr>(p: &Params, key: &str) -> Result<T> {
    p.get(key).and_then(|s| s.parse().ok()).ok_or_else(bad)
}
fn route(p: &MatchedPath) -> &str {
    p.as_str().strip_prefix("/api/v1").unwrap_or(p.as_str())
}
#[derive(Default, Deserialize)]
struct Filter {
    space_id: Option<Uuid>,
    repo_id: Option<Uuid>,
    page: Option<i64>,
    page_size: Option<i64>,
    q: Option<String>,
    status: Option<String>,
    sort: Option<String>,
    from: Option<DateTime<Utc>>,
    to: Option<DateTime<Utc>>,
}
async fn list(app: &App, q: &Filter, query: &str, scope: Uuid, uid: Uuid) -> Result<Value> {
    let limit = q.page_size.unwrap_or(30).clamp(1, 100);
    let offset = (q.page.unwrap_or(1).clamp(1, 1000000) - 1) * limit;
    let order = if q.sort.as_deref() == Some("asc") {
        "asc"
    } else {
        "desc"
    };
    // Only fixed, server-side projections go into this statement.
    let sql = format!(
        "
            with items as ({query}), filtered as (select v
            from items
            where $2::uuid is not null
            and ($3::text is null
            or v::text ilike '%'||$3||'%')
            and ($4::text is null
            or coalesce(v->>'status', v->>'decision')=$4)
            and ($7::timestamptz is null
            or (v->>'created_at')::timestamptz >= $7)
            and ($8::timestamptz is null
            or (v->>'created_at')::timestamptz < $8)), page as (select v
            from filtered
            order by (v->>'created_at')::timestamptz {order}, v->>'id'
            limit $5 offset $6)
            select jsonb_build_object('total', (select count(*)
            from filtered), 'items', coalesce(jsonb_agg(v), '[]'::jsonb))
            from page
            "
    );
    Ok(sqlx::query_scalar(&sql)
        .bind(scope)
        .bind(uid)
        .bind(q.q.as_deref().filter(|q| !q.is_empty()))
        .bind(q.status.as_deref().filter(|s| !s.is_empty()))
        .bind(limit)
        .bind(offset)
        .bind(q.from)
        .bind(q.to)
        .fetch_one(&app.db)
        .await?)
}
async fn dashboard(app: &App, uid: Uuid, sid: Uuid, q: &Filter) -> Result<Value> {
    if let Some(r) = q.repo_id
        && require_repo(app, uid, r, "view").await? != sid
    {
        return Err(missing());
    }
    Ok(sqlx::query_scalar("
        with repos as (
        select r.id
        from repositories r
        join repo_members m on r.id=m.repo_id
        where r.space_id=$1
        and m.user_id=$2
        and m.active
        and (r.mode='team'
        or r.owner_id=$2)
        and rh_can(r.id, m.role, 'view')
        and ($3::uuid is null
        or r.id=$3)), runs as (
        select a.id,a.snapshot_id,a.status,a.decision,a.duration_ms,a.usage,
          (a.usage->>'queue_wait_ms')::bigint as wait_ms,
          case when a.usage ? 'review_duration_ms' then (a.usage->>'review_duration_ms')::bigint
               else a.duration_ms end as review_ms,
          (a.usage->>'model_duration_ms')::bigint as model_ms,
          (a.usage->>'model_calls')::bigint as calls
        from review_runs a
        join repos r on a.repo_id=r.id
        where a.created_at>=coalesce($4, '-infinity'::timestamptz)
        and a.created_at<coalesce($5, 'infinity'::timestamptz)),
        charges as (
          select c->>'currency' as currency, sum((c->>'amount')::numeric)::text as amount, count(*) as priced
          from runs cross join lateral jsonb_array_elements(
            case when calls > 0 and jsonb_typeof(usage->'model_costs')='array'
                 then usage->'model_costs' else '[]'::jsonb end) as c
          where c->>'currency'=any($6::text[])
            and c->>'amount' ~ '^(0|[1-9][0-9]{0,11})([.][0-9]{1,12})?$'
          group by 1)
        select jsonb_build_object('runs', count(*), 'passed', count(*) filter(where decision='PASS'), 'pass_rate',
        coalesce(round(count(*) filter(where decision='PASS')*100.0/nullif(count(*), 0), 2), 0), 'blocked',
        (select count(*)
        from review_snapshots s
        where s.current
        and s.gate='BLOCKED'
        and s.id in (select snapshot_id
        from runs)), 'pending_reviews', (select count(*)
        from manual_reviews m
        where m.status='PENDING'
        and m.run_id in (select id
        from runs)), 'writeback_errors', (select count(*)
        from writebacks w
        join repos r on w.repo_id=r.id
        where w.status='ERROR'
        and w.created_at>=coalesce($4, '-infinity'::timestamptz)
        and w.created_at<coalesce($5, 'infinity'::timestamptz)), 'duration_ms', coalesce(sum(duration_ms), 0),
        'tokens', coalesce(sum((usage->>'total_tokens')::bigint), 0),
        'queue_wait_ms', sum(wait_ms), 'queue_samples', count(wait_ms),
        'review_duration_ms', sum(review_ms), 'review_samples', count(review_ms),
        'model_duration_ms', sum(model_ms), 'model_calls', coalesce(sum(calls),0),
        'unmetered_runs', count(*) filter(where calls is null and status<>'PENDING'),
        'priced_calls', coalesce((select sum(priced) from charges),0),
        'model_costs', coalesce((select jsonb_agg(jsonb_build_object('currency',currency,'amount',amount)
                                order by currency) from charges),'[]'::jsonb))
        from runs
        ")
 .bind(sid).bind(uid).bind(q.repo_id).bind(q.from).bind(q.to).bind(metrics::CURRENCIES).fetch_one(&app.db).await?)
}
const RUNS: &str = "
    select to_jsonb(a)||jsonb_build_object('run_id', a.id, 'number', s.number, 'url', s.url, 'gate', s.gate,
    'current', s.current, 'delivery_id', s.delivery_id, 'policy_version', s.policy_version) v
    from review_runs a
    join review_snapshots s on s.id=a.snapshot_id
    where a.repo_id=$1
    ";
async fn read(
    State(app): State<App>,
    u: User,
    mp: MatchedPath,
    Path(p): Path<Params>,
    Query(q): Query<Filter>,
) -> Result<Json<Value>> {
    let path = route(&mp);
    let uid = u.id;
    if path == "/runs/{id}" {
        let id: Uuid = param(&p, "id")?;
        let rid: Uuid = sqlx::query_scalar("select repo_id from review_runs where id=$1")
            .bind(id)
            .fetch_optional(&app.db)
            .await?
            .ok_or_else(missing)?;
        require_repo(&app, uid, rid, "view").await?;
        return Ok(Json(sqlx::query_scalar(&format!("
            select v||jsonb_build_object('snapshot', to_jsonb(s), 'manual_review', (select to_jsonb(m)
            from manual_reviews m
            where m.run_id=$2), 'writebacks', coalesce((select jsonb_agg(to_jsonb(w))
            from writebacks w
            where w.snapshot_id=s.id), '[]'))
            from ({RUNS}
            and a.id=$2) results
            join review_snapshots s on (v->>'snapshot_id')::uuid=s.id
            ")).bind(rid).bind(id).fetch_one(&app.db).await?));
    }
    if path.starts_with("/repos/") {
        let rid = param(&p, "rid")?;
        let sid = require_repo(&app, uid, rid, "view").await?;
        let query = match path {
            POLICY => {
                let (version, cfg) = policy(&mut *app.db.acquire().await?, sid, rid).await?;
                return Ok(Json(json!({"version":version,"config":cfg})));
            }
            "/repos/{rid}/pulls/{number}/gate" => {
                let n: i64 = param(&p, "number")?;
                let mut v:Value=sqlx::query_scalar("
                    select to_jsonb(s)||jsonb_build_object('strict', false, 'protection', $3::text, 'gate', case when s.dirty
                    or (s.gate='APPROVED_EXCEPTION'
                    and not exists(select 1
                    from exceptions e
                    where e.snapshot_id=s.id
                    and status='APPROVED'
                    and expires_at>now())) then 'PENDING' else s.gate end)
                    from review_snapshots s
                    where s.repo_id=$1
                    and s.number=$2
                    order by epoch desc
                    limit 1
                    ").bind(rid).bind(n).bind(engine::REPORT).fetch_optional(&app.db).await?.ok_or_else(missing)?;
                if v["current"] == true {
                    let verified = approval::verify_gate(
                        &app,
                        rid,
                        uuid(&v["id"])?,
                        v["version"].as_i64().ok_or_else(bad)?,
                        v["gate"].as_str().ok_or_else(bad)?,
                    )
                    .await
                    .unwrap_or(false);
                    if !verified {
                        v["gate"] = json!("PENDING");
                    }
                    v["verified"] = json!(verified);
                }
                return Ok(Json(v));
            }
            "/repos/{rid}/policies/history" => {
                "select to_jsonb(p) v from policy_versions p where repo_id=$1"
            }
            "/repos/{rid}/runs" => RUNS,
            "/repos/{rid}/writebacks" => {
                "
                    select to_jsonb(w)||jsonb_build_object('attempts', coalesce((select jsonb_agg(to_jsonb(a)
                    order by created_at)
                    from writeback_attempts a
                    where a.writeback_id=w.id), '[]')) v
                    from writebacks w
                    where repo_id=$1
                    "
            }
            "/repos/{rid}/manual-reviews" => {
                "
                    select to_jsonb(m)||jsonb_build_object('summary', r.summary, 'evidence', r.evidence, 'number', s.number,
                    'head', s.head, 'decision', r.decision, 'approvers', s.policy->'approvers') v
                    from manual_reviews m
                    join review_runs r on r.id=m.run_id
                    join review_snapshots s on s.id=m.snapshot_id
                    where m.repo_id=$1
                    "
            }
            "/repos/{rid}/exceptions" => {
                "
                    select to_jsonb(e)||jsonb_build_object('events', (select jsonb_agg(to_jsonb(x)
                    order by x.created_at)
                    from exception_events x
                    where x.exception_id=e.id), 'approvers', s.policy->'approvers') v
                    from exceptions e
                    join review_snapshots s on e.snapshot_id=s.id
                    where e.repo_id=$1
                    "
            }
            _ => return Err(missing()),
        };
        return Ok(Json(list(&app, &q, query, rid, uid).await?));
    }
    if path == "/agents/{id}/versions" {
        let id: Uuid = param(&p, "id")?;
        let sid: Uuid = sqlx::query_scalar("select space_id from agents where id=$1")
            .bind(id)
            .fetch_optional(&app.db)
            .await?
            .ok_or_else(missing)?;
        require_space(&app, uid, sid, "view").await?;
        return Ok(Json(
            list(
                &app,
                &q,
                "select to_jsonb(v) v from agent_versions v where agent_id=$1",
                id,
                uid,
            )
            .await?,
        ));
    }
    let sid = q.space_id.ok_or_else(bad)?;
    require_space(&app, uid, sid, "view").await?;
    match path {
        "/dashboard" => Ok(Json(dashboard(&app, uid, sid, &q).await?)),
        "/agents" => {
            builtins(&mut *app.db.acquire().await?, sid).await?;
            Ok(Json(
                list(
                    &app,
                    &q,
                    "
                select to_jsonb(a)||jsonb_build_object('latest_version_id', (select id
                from agent_versions v
                where agent_id=a.id
                order by version desc
                limit 1)) v
                from agents a
                where a.space_id=$1
                ",
                    sid,
                    uid,
                )
                .await?,
            ))
        }
        _ => {
            let kind = resource(path)?;
            let sql = format!(
                "
                    select to_jsonb(r)-'secret_ref' v
                    from review_resources r
                    where r.space_id=$1
                    and kind='{kind}'
                    and (repo_id is null
                    or exists(select 1
                    from repo_members m
                    join repositories a on a.id=m.repo_id
                    where m.user_id=$2
                    and m.repo_id=r.repo_id
                    and m.active
                    and (a.mode='team'
                    or a.owner_id=$2)
                    and rh_can(a.id, m.role, 'view')))
                    "
            );
            Ok(Json(list(&app, &q, &sql, sid, uid).await?))
        }
    }
}
fn resource(path: &str) -> Result<&str> {
    path.split('/')
        .nth(1)
        .filter(|k| matches!(*k, "tools" | "models" | "documents" | "knowledge-bases"))
        .ok_or_else(bad)
}

struct Mutation<'a> {
    app: &'a App,
    uid: Uuid,
    sid: Uuid,
    rid: Option<Uuid>,
    id: Option<Uuid>,
    snapshot: Option<Uuid>,
    path: &'a str,
    v: &'a Value,
}
impl Mutation<'_> {
    async fn apply(&self, c: &mut Conn) -> Result<Value> {
        let Self {
            app,
            uid,
            sid,
            rid,
            id,
            snapshot,
            path,
            v,
        } = *self;
        if path.starts_with("/agents") {
            return self.agent(c).await;
        }
        if let Ok(kind) = resource(path) {
            if let Some(id) = id {
                let row = sqlx::query_scalar(
                    "
                    update review_resources r
                    set active=false, updated_at=now()
                    where id=$1
                    and active
                    returning to_jsonb(r)-'secret_ref'
                    ",
                )
                .bind(id)
                .fetch_optional(&mut *c)
                .await?
                .ok_or_else(stale)?;
                dirty_resource(c, sid, id).await?;
                return Ok(row);
            }
            let name = name(v)?;
            let cfg = &v["config"];
            let valid = match kind {
                "tools" => {
                    rid.is_some()
                        && cfg["sha"].as_str().is_some_and(valid_sha)
                        && cfg["entries"].as_array().is_some_and(|a| a.len() <= 500)
                        && matches!(
                            cfg["kind"].as_str(),
                            Some(
                                "license"
                                    | "security"
                                    | "dependency"
                                    | "quality"
                                    | "architecture"
                                    | "tests"
                            )
                        )
                }
                "models" => {
                    if let Some(base) = cfg.get("base_url").filter(|v| !v.is_null()) {
                        model::endpoint(app, Some(base.as_str().ok_or_else(bad)?))?;
                    }
                    cfg["model"].as_str().is_some_and(model::valid_name)
                        && (cfg.get("allow_private").is_none() || cfg["allow_private"].is_boolean())
                        && cfg.as_object().is_some_and(|o| {
                            o.keys().all(|k| {
                                matches!(k.as_str(), "model" | "allow_private" | "base_url")
                            })
                        })
                }
                _ => cfg["text"].as_str().is_some_and(|s| !s.trim().is_empty()),
            };
            if !valid || cfg.to_string().len() > 100000 {
                return Err(bad());
            }
            let secret = if kind == "models" {
                let sealed = model::seal_key(app, v["api_key"].as_str())?;
                billing::check_creation(c, sid, sealed.is_some()).await?;
                sealed
            } else {
                None
            };
            return Ok(sqlx::query_scalar("
                insert into review_resources as r(space_id, repo_id, owner_id, name, kind, config, secret_ref, version)
                values($1, $2, $3, $4, $5, $6, $7, (select coalesce(max(version), 0)+1
                from review_resources
                where space_id=$1
                and name=$4
                and kind=$5))
                returning to_jsonb(r)-'secret_ref'
                ").bind(sid).bind(rid).bind(uid).bind(name).bind(kind).bind(cfg).bind(secret).fetch_one(c).await?);
        }
        let rid = rid.ok_or_else(bad)?;
        if path.contains("/policies") {
            return self.policies(c, rid).await;
        }
        let snapshot = snapshot.ok_or_else(stale)?;
        match path {
            "/runs/{id}/retry" => {
                let s = engine::current(c, rid, snapshot).await?;
                if let Some(n) = s.number {
                    invalidate_one(c, snapshot).await?;
                    engine::refresh(c, sid, rid, n, &Uuid::new_v4().to_string()).await?;
                } else {
                    engine::retry_commit(c, &s, uid).await?;
                }
                Ok(json!({"status":"PENDING","snapshot_id":snapshot}))
            }
            "/writebacks/{id}/retry" => {
                let s = engine::current(c, rid, snapshot).await?;
                let id = id.ok_or_else(bad)?;
                let row = sqlx::query_scalar(
                    "
                    update writebacks w
                    set status='PENDING', updated_at=now()
                    where id=$1
                    and status='ERROR'
                    and (version=$2
                    or purpose='pending')
                    returning to_jsonb(w)
                    ",
                )
                .bind(id)
                .bind(s.version)
                .fetch_optional(&mut *c)
                .await?
                .ok_or_else(stale)?;
                enqueue(
                    c,
                    sid,
                    rid,
                    "writebacks",
                    &format!("retry:{}", Uuid::new_v4()),
                    json!({"writeback_id":id}),
                )
                .await?;
                Ok(row)
            }
            "/manual-reviews/{id}/decide" => {
                approval::manual(c, uid, rid, id.ok_or_else(bad)?, snapshot, v).await
            }
            _ => {
                let input: Input = parse(v.clone())?;
                let action = if id.is_none() {
                    Action::Request
                } else {
                    parse(json!(path.rsplit('/').next()))?
                };
                approval::decide(
                    c,
                    approval::Request {
                        rid,
                        uid,
                        snapshot,
                        action,
                        exception: id,
                        input,
                        comment: None,
                    },
                )
                .await
            }
        }
    }
    async fn agent(&self, c: &mut Conn) -> Result<Value> {
        let Self {
            uid,
            sid,
            id,
            path,
            v,
            ..
        } = *self;
        let Some(id) = id else {
            let cfg: model::Config = parse(v.get("draft").cloned().unwrap_or(json!({})))?;
            cfg.validate()?;
            return Ok(sqlx::query_scalar("insert into agents as a(space_id,name,owner_id,draft) values($1,$2,$3,$4) returning to_jsonb(a)").bind(sid).bind(name(v)?).bind(uid).bind(json!(cfg)).fetch_one(c).await?);
        };
        let old: Value = sqlx::query_scalar(
            "select to_jsonb(a) from agents a where id=$1 and space_id=$2 for update",
        )
        .bind(id)
        .bind(sid)
        .fetch_one(&mut *c)
        .await?;
        if path.ends_with("/clone") {
            return Ok(sqlx::query_scalar("insert into agents as a(space_id,name,owner_id,draft) values($1,$2,$3,$4) returning to_jsonb(a)").bind(sid).bind(name(v)?).bind(uid).bind(&old["draft"]).fetch_one(c).await?);
        }
        if !old["builtin"].is_null() {
            return Err(Error::forbidden("请先复制内置模板"));
        }
        if old["version"] != v["version"] {
            return Err(stale());
        }
        if path == DRAFT {
            let mut draft = old["draft"].clone();
            if let Some(patch) = v.get("draft") {
                draft
                    .as_object_mut()
                    .ok_or_else(bad)?
                    .extend(patch.as_object().ok_or_else(bad)?.clone())
            }
            let cfg: model::Config = parse(draft)?;
            cfg.validate()?;
            let name = if v.get("name").is_some() {
                name(v)?
            } else {
                name(&old)?
            };
            let row=sqlx::query_scalar("
                update agents a
                set name=$2, draft=$3, active=coalesce($4, active), version=version+1, updated_at=now()
                where id=$1
                returning to_jsonb(a)
                ").bind(id).bind(name).bind(json!(cfg)).bind(v["active"].as_bool()).fetch_one(&mut *c).await?;
            if v["active"].as_bool().is_some() {
                dirty_resource(c, sid, id).await?
            }
            return Ok(row);
        }
        if old["active"] != true {
            return Err(stale());
        }
        let draft = if let Some(r) = v.get("rollback_id") {
            sqlx::query_scalar("select config from agent_versions where id=$1 and agent_id=$2")
                .bind(uuid(r)?)
                .bind(id)
                .fetch_optional(&mut *c)
                .await?
                .ok_or_else(missing)?
        } else {
            old["draft"].clone()
        };
        let cfg: model::Config = parse(draft.clone())?;
        cfg.validate()?;
        cfg.resources(c, sid, None).await?;
        billing::check_selection(self.app, c, sid, &cfg).await?;
        let mut row: Value = sqlx::query_scalar(
            "
            insert into agent_versions as a(space_id, agent_id, version, config)
            values($1, $2, (select coalesce(max(version), 0)+1
            from agent_versions
            where agent_id=$2), $3)
            returning to_jsonb(a)
            ",
        )
        .bind(sid)
        .bind(id)
        .bind(&draft)
        .fetch_one(&mut *c)
        .await?;
        row["agent_version"]=sqlx::query_scalar("update agents set draft=$2,version=version+1,updated_at=now() where id=$1 returning to_jsonb(version)").bind(id).bind(draft).fetch_one(&mut *c).await?;
        row["affected_repos"] = sqlx::query_scalar(
            "
            select coalesce(jsonb_agg(distinct r.id), '[]')
            from repositories r
            join repo_members m on m.repo_id=r.id
            join policy_versions p on p.repo_id=r.id
            join agent_versions a on a.agent_id=$1
            where m.user_id=$2
            and m.active
            and p.config::text like '%'||a.id::text||'%'
            and p.version=(select max(version)
            from policy_versions
            where repo_id=r.id)
            ",
        )
        .bind(id)
        .bind(uid)
        .fetch_one(c)
        .await?;
        Ok(row)
    }
    async fn policies(&self, c: &mut Conn, rid: Uuid) -> Result<Value> {
        let Self {
            uid, sid, v, path, ..
        } = *self;
        sqlx::query("select id from repositories where id=$1 for update")
            .bind(rid)
            .fetch_one(&mut *c)
            .await?;
        let (version, old) = policy(c, sid, rid).await?;
        let cfg = if path.ends_with("/copy") {
            let mut copy = policy(c, sid, uuid(&v["source_repo_id"])?).await?.1;
            copy.approvers = old.approvers;
            copy.mentions = old.mentions;
            copy.exceptions = old.exceptions;
            copy
        } else if let Some(cfg) = v.get("config") {
            parse(cfg.clone())?
        } else if path.ends_with("/preview") {
            old
        } else {
            return Err(bad());
        };
        if !cfg.valid() || cfg.exceptions && cfg.approvers.is_empty() {
            return Err(Error::bad("分支范围歧义、重复绑定或缺少审批人"));
        }
        for reviewer in &cfg.approvers {
            sqlx::query(
                "
                select 1
                from repo_members rm
                join memberships m using(space_id, user_id)
                join users u on u.id=m.user_id
                where rm.repo_id=$1
                and m.user_id=$2
                and rm.active
                and m.active
                and u.active
                and rh_can(rm.repo_id, rm.role, 'approve')
                ",
            )
            .bind(rid)
            .bind(reviewer)
            .fetch_optional(&mut *c)
            .await?
            .ok_or_else(|| Error::bad("无效审批人"))?;
        }
        for b in cfg.sets().flatten() {
            let agent: Value = sqlx::query_scalar(
                "
                select v.config
                from agent_versions v
                join agents a on v.agent_id=a.id
                where v.id=$1
                and v.space_id=$2
                and a.active
                ",
            )
            .bind(b.agent_version_id)
            .bind(sid)
            .fetch_optional(&mut *c)
            .await?
            .ok_or_else(|| Error::bad("智能体版本不存在或已停用"))?;
            let agent: model::Config = parse(agent)?;
            agent.resources(c, sid, Some(rid)).await?;
            billing::check_selection(self.app, c, sid, &agent).await?;
        }
        if path.ends_with("/preview") {
            let (bindings, reason) = cfg.select(
                v["source"].as_str().unwrap_or_default(),
                v["target"].as_str().unwrap_or_default(),
            );
            return Ok(json!({"version":version,"config":cfg,"reason":reason,"bindings":bindings}));
        }
        if v["version"] != version {
            return Err(stale());
        }
        let row = sqlx::query_scalar(
            "
            insert into policy_versions as p(space_id, repo_id, owner_id, version, config)
            values($1, $2, $3, $4, $5)
            returning to_jsonb(p)
            ",
        )
        .bind(sid)
        .bind(rid)
        .bind(uid)
        .bind(version + 1)
        .bind(json!(cfg))
        .fetch_one(&mut *c)
        .await?;
        invalidate(c, sid, rid).await?;
        Ok(row)
    }
}
fn name(v: &Value) -> Result<&str> {
    v["name"]
        .as_str()
        .map(str::trim)
        .filter(|s| !s.is_empty() && s.len() < 160)
        .ok_or_else(bad)
}
async fn dirty_resource(c: &mut Conn, sid: Uuid, id: Uuid) -> Result<()> {
    let repos: Vec<Uuid> = sqlx::query_scalar(
        "
        select distinct s.repo_id
        from review_snapshots s
        join review_runs r on r.snapshot_id=s.id
        join agent_versions a on a.id=r.agent_version_id
        where s.space_id=$1
        and s.current
        and (a.agent_id=$2
        or a.config::text like '%'||$2::uuid::text||'%')
        ",
    )
    .bind(sid)
    .bind(id)
    .fetch_all(&mut *c)
    .await?;
    for rid in repos {
        invalidate(c, sid, rid).await?
    }
    Ok(())
}
async fn invalidate_one(c: &mut Conn, id: Uuid) -> Result<()> {
    sqlx::query(
        "update review_snapshots set dirty=true,gate='PENDING',updated_at=now() where id=$1",
    )
    .bind(id)
    .execute(c)
    .await?;
    Ok(())
}

async fn test_resource(
    app: &App,
    sid: Uuid,
    uid: Uuid,
    id: Uuid,
    path: &str,
    v: &Value,
) -> Result<Value> {
    let ticket = billing::Ticket::trial(uid);
    if path.starts_with("/agents/") {
        let cfg: Value =
            sqlx::query_scalar("select draft from agents where id=$1 and space_id=$2 and active")
                .bind(id)
                .bind(sid)
                .fetch_optional(&app.db)
                .await?
                .ok_or_else(missing)?;
        let (rid, sample, sha) = if let Some(r) = v.get("repo_id") {
            let rid = uuid(r)?;
            if require_repo(app, uid, rid, "view").await? != sid {
                return Err(missing());
            }
            (
                Some(rid),
                None,
                v["sha"].as_str().filter(|s| valid_sha(s)).ok_or_else(bad)?,
            )
        } else {
            (
                None,
                Some(
                    v["sample"]
                        .as_str()
                        .filter(|s| !s.is_empty() && s.len() <= 50000)
                        .ok_or_else(bad)?,
                ),
                "sample",
            )
        };
        let cfg: model::Config = parse(cfg)?;
        let mut tx = app.db.begin().await?;
        billing::check_selection(app, &mut tx, sid, &cfg).await?;
        audit(
            &mut tx,
            sid,
            rid,
            Some(uid),
            "reviews.agent.test",
            json!({"id":id,"reference":ticket.id}),
        )
        .await?;
        tx.commit().await?;
        let input = model::Context {
            ticket: &ticket,
            sid,
            rid,
            sha,
            number: None,
            scope: &[sha.to_string()],
            sample,
            binding: &Binding::default(),
        };
        let result = model::evaluate(app, cfg, input).await;
        let mut tx = app.db.begin().await?;
        ticket
            .finish(&mut tx, sid, result.as_ref().is_ok_and(|o| o.billable))
            .await?;
        tx.commit().await?;
        return Ok(json!(result?));
    }
    if resource(path)? == "models" {
        let mut tx = app.db.begin().await?;
        audit(
            &mut tx,
            sid,
            None,
            Some(uid),
            "reviews.model.test",
            json!({"id":id,"reference":ticket.id}),
        )
        .await?;
        tx.commit().await?;
        let cfg: model::Config = parse(json!({"model_id":id}))?;
        let (request, name, managed) = ticket.prepare(app, sid, None, &cfg, false).await?;
        let r=request.timeout(std::time::Duration::from_secs(8)).json(&json!({"model":name,"messages":[{"role":"user","content":"health"}],"max_tokens":8})).send().await;
        let ok = r.is_ok_and(|r| r.status().is_success());
        let mut tx = app.db.begin().await?;
        ticket.finish(&mut tx, sid, ok && managed).await?;
        tx.commit().await?;
        return Ok(json!({"ok":ok}));
    }
    let ok: bool = sqlx::query_scalar("select active from review_resources where id=$1")
        .bind(id)
        .fetch_one(&app.db)
        .await?;
    Ok(json!({"ok":ok}))
}
async fn write(
    State(app): State<App>,
    u: User,
    mp: MatchedPath,
    method: Method,
    Path(p): Path<Params>,
    headers: HeaderMap,
    body: Option<Json<Value>>,
) -> Result<Json<Value>> {
    let v = body.map(|v| v.0).unwrap_or(json!({}));
    if !v.is_object() {
        return Err(bad());
    }
    let path = route(&mp);
    let uid = u.id;
    let id = if p.contains_key("id") {
        Some(param::<Uuid>(&p, "id")?)
    } else {
        None
    };
    let mut rid = None;
    let mut snapshot = None;
    let sid = if path.starts_with("/agents") || resource(path).is_ok() {
        let sid = if let Some(id) = id {
            if path.starts_with("/agents") {
                sqlx::query_scalar("select space_id from agents where id=$1")
                    .bind(id)
                    .fetch_optional(&app.db)
                    .await?
                    .ok_or_else(missing)?
            } else {
                let (sid, r): (Uuid, Option<Uuid>) = sqlx::query_as(
                    "select space_id,repo_id from review_resources where id=$1 and kind=$2",
                )
                .bind(id)
                .bind(resource(path)?)
                .fetch_optional(&app.db)
                .await?
                .ok_or_else(missing)?;
                rid = r;
                sid
            }
        } else {
            if resource(path).is_ok() {
                rid = v
                    .get("repo_id")
                    .filter(|r| !r.is_null())
                    .map(uuid)
                    .transpose()?
            }
            uuid(&v["space_id"])?
        };
        require_space(&app, uid, sid, "manage").await?;
        if let Some(r) = rid
            && require_repo(&app, uid, r, "manage").await? != sid
        {
            return Err(missing());
        }
        if path.ends_with("/test") {
            return Ok(Json(
                test_resource(&app, sid, uid, id.ok_or_else(bad)?, path, &v).await?,
            ));
        }
        sid
    } else if let Some(id) = id {
        let (table, perm) = match path.split('/').nth(1) {
            Some("runs") => ("review_runs", "request"),
            Some("writebacks") => ("writebacks", "manage"),
            Some("manual-reviews") => ("manual_reviews", "approve"),
            Some("exceptions") => (
                "exceptions",
                if path.ends_with("withdraw") {
                    "request"
                } else {
                    "approve"
                },
            ),
            _ => return Err(missing()),
        };
        let (r, s): (Uuid, Uuid) = sqlx::query_as(&format!(
            "select repo_id,snapshot_id from {table} where id=$1"
        ))
        .bind(id)
        .fetch_optional(&app.db)
        .await?
        .ok_or_else(missing)?;
        rid = Some(r);
        snapshot = Some(s);
        require_repo(&app, uid, r, perm).await?
    } else {
        let r = param(&p, "rid")?;
        rid = Some(r);
        let request = path.ends_with("/exceptions");
        let sid = require_repo(&app, uid, r, if request { "request" } else { "manage" }).await?;
        if request {
            let n: i64 = param(&p, "number")?;
            snapshot = Some(
                sqlx::query_scalar(
                    "select id from review_snapshots where id=$1 and repo_id=$2 and number=$3",
                )
                .bind(uuid(&v["snapshot_id"])?)
                .bind(r)
                .bind(n)
                .fetch_optional(&app.db)
                .await?
                .ok_or_else(stale)?,
            )
        }
        if path.ends_with("/copy")
            && require_repo(&app, uid, uuid(&v["source_repo_id"])?, "view").await? != sid
        {
            return Err(missing());
        }
        sid
    };
    let key = headers
        .get("idempotency-key")
        .map(|k| {
            k.to_str()
                .ok()
                .filter(|s| !s.is_empty() && s.len() <= 128)
                .ok_or_else(bad)
        })
        .transpose()?;
    let hash = digest(
        json!([
            method.as_str(),
            path,
            std::collections::BTreeMap::from_iter(p),
            v
        ])
        .to_string(),
    );
    if let Some(key) = key
        && let Some((d, out)) = sqlx::query_as::<_, (String, Value)>(
            "select digest,response from review_requests where user_id=$1 and key=$2",
        )
        .bind(uid)
        .bind(key)
        .fetch_optional(&app.db)
        .await?
    {
        return if d == hash {
            Ok(Json(out))
        } else {
            Err(stale())
        };
    }
    if let (Some(r), Some(s)) = (rid, snapshot) {
        approval::verify_live(&app, r, s).await?
    }
    let mut tx = app.db.begin().await?;
    if let Some(key) = key {
        let previous: Option<Value> = sqlx::query_scalar(
            "
            insert into review_requests as r(space_id, user_id, key, digest)
            values($1, $2, $3, $4)
            on conflict(user_id, key) do update
            set key=excluded.key
            where r.digest=excluded.digest
            returning response
            ",
        )
        .bind(sid)
        .bind(uid)
        .bind(key)
        .bind(hash)
        .fetch_optional(&mut *tx)
        .await?
        .ok_or_else(stale)?;
        if let Some(prev) = previous {
            return Ok(Json(prev));
        }
    }
    let response = Mutation {
        app: &app,
        uid,
        sid,
        rid,
        id,
        snapshot,
        path,
        v: &v,
    }
    .apply(&mut tx)
    .await?;
    if let Some(key) = key {
        sqlx::query("update review_requests set response=$3 where user_id=$1 and key=$2")
            .bind(uid)
            .bind(key)
            .bind(&response)
            .execute(&mut *tx)
            .await?;
    }
    audit(
        &mut tx,
        sid,
        rid,
        Some(uid),
        "reviews.change",
        json!({"route":path,"id":id,"result_id":response["id"]}),
    )
    .await?;
    tx.commit().await?;
    Ok(Json(response))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn operation_contract() {
        let _router = routes();
        let api = json!(openapi());
        assert_eq!(
            api["paths"]["/api/v1/agents"]["post"]["requestBody"]["content"]["application/json"]["schema"]
                ["properties"]["draft"]["properties"]["platform_model_id"]["format"],
            "uuid"
        );
        assert_eq!(
            api["paths"]["/api/v1/models"]["post"]["requestBody"]["content"]["application/json"]["schema"]
                ["properties"]["api_key"]["writeOnly"],
            true
        );
        for (method, paths) in [
            ("get", READ),
            ("post", CREATE),
            ("put", &[POLICY][..]),
            ("patch", &[DRAFT][..]),
        ] {
            for p in paths {
                assert!(
                    api["paths"][format!("/api/v1{p}")][method]["operationId"].is_string(),
                    "{method} {p}"
                )
            }
        }
    }
}
