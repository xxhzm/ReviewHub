//! Reserve before dispatch, and settle in the same transaction as the final result.
use super::*;
use model::Config;
use std::env;

#[derive(sqlx::FromRow)]
pub struct Access {
    pub managed: bool,
    pub entitled: bool,
    pub allow_byok: bool,
    pub billing_mode: Option<String>,
    balance: i64,
}
pub async fn access(c: &mut Conn, sid: Uuid) -> Result<Access> {
    Ok(sqlx::query_as(
        "SELECT managed,entitled,coalesce(allow_byok,false) AS allow_byok,
      billing_mode,coalesce(balance_fen,0) AS balance FROM saas_access WHERE space_id=$1",
    )
    .bind(sid)
    .fetch_one(c)
    .await?)
}

// PG serializes with plan changes, top-ups and other reservations. No lock spans HTTP.
async fn lock_access(c: &mut Conn, sid: Uuid) -> Result<Access> {
    sqlx::query("SELECT 1 FROM saas_settings WHERE singleton FOR SHARE")
        .fetch_one(&mut *c)
        .await?;
    sqlx::query("SELECT 1 FROM saas_companies WHERE space_id=$1 FOR UPDATE")
        .bind(sid)
        .fetch_optional(&mut *c)
        .await?;
    access(c, sid).await
}
impl Access {
    fn require(&self, byok: bool) -> Result<()> {
        if self.managed && !self.entitled {
            return Err(Error::forbidden("企业尚未开通或套餐已失效"));
        }
        if self.managed && byok && !self.allow_byok {
            return Err(Error::forbidden("当前套餐不允许企业自带模型"));
        }
        Ok(())
    }
}
pub async fn check_creation(c: &mut Conn, sid: Uuid, has_key: bool) -> Result<()> {
    let rights = lock_access(c, sid).await?;
    rights.require(true)?;
    if rights.managed && !has_key {
        return Err(Error::bad("请提供自己的模型凭据"));
    }
    Ok(())
}

#[derive(sqlx::FromRow)]
struct Route {
    id: Uuid,
    version: i64,
    model: String,
    base_url: Option<String>,
    secret_ref: Option<String>,
    allow_private: bool,
    unit_price_fen: i64,
}
impl Route {
    fn fingerprint(&self, endpoint: &str) -> String {
        // Price and default status may change during a retry. Never move a request
        // to another model, credential or destination once code has been sent.
        digest(json!([self.id, self.model, endpoint, self.secret_ref]).to_string())
    }
}

async fn resolve(
    c: &mut Conn,
    sid: Uuid,
    cfg: &Config,
    rights: &Access,
    pinned: Option<Uuid>,
) -> Result<Option<Route>> {
    rights.require(cfg.model_id.is_some())?;
    if let Some(id) = cfg.model_id {
        let route:Route=sqlx::query_as("SELECT id,version,config->>'model' AS model,config->>'base_url' AS base_url,
            secret_ref,coalesce(config->'allow_private'='true'::jsonb,false) AS allow_private,0::bigint AS unit_price_fen
            FROM review_resources WHERE id=$1 AND space_id=$2 AND kind='models' AND active FOR SHARE")
            .bind(id).bind(sid).fetch_optional(c).await?.ok_or_else(missing)?;
        if rights.managed && route.secret_ref.is_none() {
            return Err(Error::forbidden("需要绑定自己的模型凭据"));
        }
        return Ok(Some(route));
    }
    if !rights.managed {
        if cfg.platform_model_id.is_some() {
            return Err(Error::forbidden("当前空间未开通平台模型"));
        }
        return Ok(None);
    }
    let route=sqlx::query_as("SELECT id,version,model,base_url,secret_ref,allow_private,unit_price_fen
        FROM platform_models WHERE enabled AND CASE WHEN $1::uuid IS NULL THEN is_default ELSE id=$1 END FOR SHARE")
        .bind(pinned.or(cfg.platform_model_id)).fetch_optional(c).await?
        .ok_or_else(||Error::bad("平台模型不可用，请联系管理员"))?;
    Ok(Some(route))
}

pub async fn check_selection(app: &App, c: &mut Conn, sid: Uuid, cfg: &Config) -> Result<()> {
    cfg.validate()?;
    if cfg.report_only() && cfg.model_id.is_none() && cfg.platform_model_id.is_none() {
        return Ok(());
    }
    let rights = lock_access(c, sid).await?;
    if let Some(route) = resolve(c, sid, cfg, &rights, None).await?
        && (rights.managed || route.base_url.is_some())
    {
        model::endpoint(app, route.base_url.as_deref())?;
    }
    Ok(())
}

#[derive(sqlx::FromRow)]
struct Reservation {
    kind: String,
    model_id: Uuid,
    model_version: i64,
    amount_fen: i64,
    route_digest: String,
}

pub struct Ticket<'a> {
    pub id: Uuid,
    token: Uuid,
    job: Option<&'a Job>,
    actor: Option<Uuid>,
}
impl<'a> Ticket<'a> {
    pub fn run(id: Uuid, job: &'a Job) -> Self {
        Self {
            id,
            token: Uuid::new_v4(),
            job: Some(job),
            actor: None,
        }
    }
    pub fn is_trial(&self) -> bool {
        self.job.is_none()
    }
    pub fn trial(uid: Uuid) -> Self {
        Self {
            id: Uuid::new_v4(),
            token: Uuid::new_v4(),
            job: None,
            actor: Some(uid),
        }
    }
    pub async fn prepare(
        &self,
        app: &App,
        sid: Uuid,
        rid: Option<Uuid>,
        cfg: &Config,
        private: bool,
    ) -> Result<(reqwest::RequestBuilder, String, bool)> {
        let mut tx = app.db.begin().await?;
        if let Some(j) = self.job {
            fence(&mut tx, j).await?;
            sqlx::query("SELECT 1 FROM review_runs r JOIN review_snapshots s ON r.snapshot_id=s.id
                JOIN repositories p ON p.id=r.repo_id JOIN agent_versions v ON v.id=r.agent_version_id
                JOIN agents a ON a.id=v.agent_id
                WHERE r.id=$1 AND r.space_id=$2 AND r.repo_id=$3 AND r.status='PENDING'
                AND s.current AND NOT s.dirty AND p.status='active' AND a.active FOR SHARE OF r,s")
                .bind(self.id).bind(sid).bind(rid).fetch_optional(&mut *tx).await?.ok_or_else(stale)?;
        }
        if let Some(uid) = self.actor {
            // Resolve the real actor again after Git I/O and before each format retry.
            sqlx::query("SELECT 1 FROM memberships m JOIN users u ON u.id=m.user_id
                WHERE m.user_id=$1 AND m.space_id=$2 AND m.active AND u.active AND rh_can(NULL,m.role,'manage')
                  AND ($3::uuid IS NULL OR EXISTS (
                    SELECT 1 FROM repositories r JOIN repo_members rm ON rm.repo_id=r.id AND rm.space_id=r.space_id
                    WHERE r.id=$3 AND r.space_id=m.space_id AND rm.user_id=m.user_id AND rm.active
                      AND (r.mode='team' OR r.owner_id=m.user_id) AND rh_can(r.id,rm.role,'view')))
                FOR SHARE OF m,u")
                .bind(uid).bind(sid).bind(rid).fetch_optional(&mut *tx).await?
                .ok_or_else(||Error::forbidden("无试运行权限"))?;
        }
        let rights = lock_access(&mut tx, sid).await?;
        let old: Option<Reservation> = sqlx::query_as(
            "SELECT * FROM model_reservations
            WHERE id=$1 AND space_id=$2 FOR UPDATE",
        )
        .bind(self.id)
        .bind(sid)
        .fetch_optional(&mut *tx)
        .await?;
        if old.is_some() && !rights.managed {
            return Err(stale());
        }
        let route = resolve(&mut tx, sid, cfg, &rights, old.as_ref().map(|r| r.model_id)).await?;
        let endpoint = model::endpoint(app, route.as_ref().and_then(|r| r.base_url.as_deref()))?;
        let (name, secret, allow) = if let Some(route) = route {
            if rights.managed {
                let kind = match (cfg.model_id, rights.billing_mode.as_deref()) {
                    (Some(_), _) => "byok",
                    (None, Some("metered")) => "model",
                    (None, Some("fixed")) => "fixed",
                    _ => return Err(stale()),
                };
                let fingerprint = route.fingerprint(&endpoint);
                if let Some(old) = &old
                    && (old.kind != kind || old.route_digest != fingerprint)
                {
                    return Err(stale());
                }
                let price = if kind == "model" {
                    old.as_ref().map_or(route.unit_price_fen, |r| r.amount_fen)
                } else {
                    0
                };
                self.reserve(
                    &mut tx,
                    sid,
                    rid,
                    &rights,
                    Reservation {
                        model_id: route.id,
                        model_version: route.version,
                        amount_fen: price,
                        kind: kind.to_string(),
                        route_digest: fingerprint,
                    },
                )
                .await?;
            }
            (
                route.model,
                route.secret_ref.map(|s| app.open(&s)).transpose()?,
                route.allow_private,
            )
        } else {
            (
                env::var("MODEL_NAME").unwrap_or_default(),
                env::var("MODEL_API_KEY").ok(),
                app.profile == "demo",
            )
        };
        if private
            && (!allow
                || app.profile != "demo"
                    && env::var("MODEL_ALLOW_PRIVATE").as_deref() != Ok("true"))
        {
            return Err(Error::forbidden("未授权向模型发送私有内容"));
        }
        if name.trim().is_empty() {
            return Err(bad());
        }
        let mut request = model::client()?.post(endpoint);
        if let Some(key) = secret.filter(|k| !k.is_empty()) {
            request = request.bearer_auth(key);
        }
        if let Some(job) = self.job {
            fence(&mut tx, job).await?;
        }
        tx.commit().await?;
        Ok((request, name, rights.managed))
    }

    async fn reserve(
        &self,
        c: &mut Conn,
        sid: Uuid,
        rid: Option<Uuid>,
        rights: &Access,
        r: Reservation,
    ) -> Result<()> {
        let held: i64 = sqlx::query_scalar(
            "SELECT coalesce(sum(amount_fen),0)::bigint FROM model_reservations
            WHERE space_id=$1 AND id<>$2 AND state='held' AND expires_at>clock_timestamp()",
        )
        .bind(sid)
        .bind(self.id)
        .fetch_one(&mut *c)
        .await?;
        if rights.balance - held < r.amount_fen {
            return Err(Error::conflict(
                "当前空间余额不足，请充值或选择可用的自带模型",
            ));
        }
        // Each HTTP attempt commits its own counter, including interrupted attempts.
        sqlx::query("INSERT INTO model_reservations AS h
            (id,space_id,repo_id,run_id,owner_token,kind,model_id,model_version,route_digest,amount_fen,attempts,state,expires_at)
            VALUES ($1,$2,$3,$4,$5,$6,$7,$8,$9,$10,1,'held',clock_timestamp()+interval '3 minutes')
            ON CONFLICT(id) DO UPDATE SET owner_token=excluded.owner_token,attempts=h.attempts+1,
                state='held',updated_at=now(),expires_at=excluded.expires_at
            WHERE h.space_id=excluded.space_id AND h.state<>'settled' AND h.attempts<2
                AND h.run_id IS NOT DISTINCT FROM excluded.run_id AND h.route_digest=excluded.route_digest
                AND h.kind=excluded.kind AND h.amount_fen=excluded.amount_fen RETURNING id")
            .bind(self.id).bind(sid).bind(rid).bind(self.job.map(|_|self.id)).bind(self.token)
            .bind(r.kind).bind(r.model_id).bind(r.model_version).bind(r.route_digest).bind(r.amount_fen)
            .fetch_optional(c).await?.ok_or_else(||Error::conflict("该评审已结算或已达到模型重试上限"))?;
        Ok(())
    }

    pub async fn release(&self, c: &mut Conn) -> Result<()> {
        sqlx::query(
            "UPDATE model_reservations SET state='released',updated_at=now()
            WHERE id=$1 AND owner_token=$2 AND state='held'",
        )
        .bind(self.id)
        .bind(self.token)
        .execute(c)
        .await?;
        Ok(())
    }
    pub async fn finish(&self, c: &mut Conn, sid: Uuid, billable: bool) -> Result<()> {
        if !billable {
            // This transaction owns the fenced final run update, including a
            // terminal error after a previous worker died with a live hold.
            sqlx::query(
                "UPDATE model_reservations SET state='released',updated_at=now()
                WHERE id=$1 AND space_id=$2 AND state='held' AND (owner_token=$3 OR run_id=$4)",
            )
            .bind(self.id)
            .bind(sid)
            .bind(self.token)
            .bind(self.job.map(|_| self.id))
            .execute(c)
            .await?;
            return Ok(());
        }
        // Order matters: no replacement reservation may observe a released hold
        // before its debit. Expired or stolen ownership must roll back the result.
        lock_access(c, sid).await?;
        let r:Reservation=sqlx::query_as("UPDATE model_reservations SET state='settled',updated_at=now()
            WHERE id=$1 AND space_id=$2 AND owner_token=$3 AND state='held' AND expires_at>clock_timestamp()
            RETURNING *").bind(self.id).bind(sid).bind(self.token).fetch_optional(&mut *c).await?.ok_or_else(stale)?;
        let mut detail =
            json!({"model_id":r.model_id,"model_version":r.model_version,"trial":self.is_trial()});
        if self.job.is_some() {
            detail["run_id"] = json!(self.id);
        }
        if r.kind == "model" {
            detail["unit_price_fen"] = json!(r.amount_fen);
        }
        let posted: bool = sqlx::query_scalar("SELECT saas_post($1,$2,$3,$4,$5)")
            .bind(sid)
            .bind(r.kind)
            .bind(self.id.to_string())
            .bind(-r.amount_fen)
            .bind(detail)
            .fetch_one(c)
            .await?;
        if !posted {
            return Err(stale());
        }
        Ok(())
    }
}

pub async fn expire(app: &App) -> Result<()> {
    sqlx::query("UPDATE model_reservations SET state='released',updated_at=now()
        WHERE id IN (SELECT id FROM model_reservations WHERE state='held' AND expires_at<=clock_timestamp()
        ORDER BY expires_at LIMIT 1000 FOR UPDATE SKIP LOCKED)").execute(&app.db).await?;
    Ok(())
}
