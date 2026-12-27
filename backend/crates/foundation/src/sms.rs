use super::*;
use axum::{Extension, extract::ConnectInfo};
use std::net::SocketAddr;

type Peer = Option<Extension<ConnectInfo<SocketAddr>>>;

#[derive(Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
struct SmsPhone {
    phone: String,
}

#[derive(Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
struct SmsVerification {
    phone: String,
    code: String,
}

#[utoipa::path(
    post, path = "/api/v1/auth/sms/send", request_body = SmsPhone,
    responses((status = 200, body = Success), (status = "default", body = Failure))
)]
async fn sms_send(
    State(app): State<App>,
    h: HeaderMap,
    peer: Peer,
    Json(input): Json<SmsPhone>,
) -> Reply {
    check_origin(&app, &h)?;
    send(&app, &input.phone, peer, None).await
}

#[utoipa::path(
    post, path = "/api/v1/auth/sms/login", request_body = SmsVerification,
    responses((status = 200, body = CurrentUser), (status = "default", body = Failure))
)]
async fn sms_login(
    State(app): State<App>,
    h: HeaderMap,
    peer: Peer,
    Json(input): Json<SmsVerification>,
) -> Result<Response, ApiError> {
    check_origin(&app, &h)?;
    redeem(&app, &h, input, peer, None).await
}

#[utoipa::path(
    post, path = "/api/v1/me/phone/send", request_body = SmsPhone,
    responses((status = 200, body = Success), (status = "default", body = Failure))
)]
async fn phone_send(
    State(app): State<App>,
    user: User,
    h: HeaderMap,
    peer: Peer,
    Json(input): Json<SmsPhone>,
) -> Reply {
    send(
        &app,
        &input.phone,
        peer,
        Some(Binding::new(&app, user, &h)?),
    )
    .await
}

#[utoipa::path(
    post, path = "/api/v1/me/phone/bind", request_body = SmsVerification,
    responses((status = 200, body = Success), (status = "default", body = Failure))
)]
async fn phone_bind(
    State(app): State<App>,
    user: User,
    h: HeaderMap,
    peer: Peer,
    Json(input): Json<SmsVerification>,
) -> Result<Response, ApiError> {
    redeem(&app, &h, input, peer, Some(Binding::new(&app, user, &h)?)).await
}

#[utoipa::path(
    delete, path = "/api/v1/me/phone",
    responses((status = 200, body = Success), (status = "default", body = Failure))
)]
async fn phone_unbind(State(app): State<App>, user: User, h: HeaderMap) -> Reply {
    unbind(&app, Binding::new(&app, user, &h)?).await
}

pub(super) fn routes() -> Router<App> {
    Router::new()
        .route("/auth/sms/send", post(sms_send))
        .route("/auth/sms/login", post(sms_login))
        .route("/me/phone/send", post(phone_send))
        .route("/me/phone/bind", post(phone_bind))
        .route("/me/phone", delete(phone_unbind))
}

pub(super) fn openapi() -> utoipa::openapi::OpenApi {
    use utoipa::OpenApi;
    #[derive(OpenApi)]
    #[openapi(
        paths(sms_send, sms_login, phone_send, phone_bind, phone_unbind),
        components(schemas(SmsPhone, SmsVerification))
    )]
    struct Doc;
    Doc::openapi()
}

struct Binding {
    uid: Uuid,
    session: String,
}

impl Binding {
    fn new(app: &App, user: User, h: &HeaderMap) -> Result<Self, ApiError> {
        Ok(Self {
            uid: user.id,
            session: session_key(app, h)?,
        })
    }
}

mod aliyun;
mod limits;

use rand::Rng;
use subtle::ConstantTimeEq;

#[derive(sqlx::FromRow)]
struct Settings {
    version: i64,
    sms_registration: bool,
    sms_sign_name: String,
    sms_template_code: String,
    sms_code_param: String,
    sms_access_key_id_cipher: String,
    sms_access_key_secret_cipher: String,
}

fn disabled() -> ApiError {
    ApiError::forbidden("短信登录未开启")
}

fn invalid() -> ApiError {
    ApiError::bad("验证码错误、已使用或已过期")
}

async fn enabled(conn: &mut PgConnection) -> Result<Settings, ApiError> {
    sqlx::query_as(
        "SELECT version,sms_registration,sms_sign_name,sms_template_code,sms_code_param,
                sms_access_key_id_cipher,sms_access_key_secret_cipher
         FROM quick_login_settings
         WHERE singleton AND sms_enabled AND sms_sign_name<>'' AND sms_template_code<>''
             AND sms_code_param<>'' AND sms_access_key_id_cipher IS NOT NULL
             AND sms_access_key_secret_cipher IS NOT NULL
         FOR SHARE",
    )
    .fetch_optional(conn)
    .await?
    .ok_or_else(disabled)
}

fn normalize(input: &str) -> Result<&str, ApiError> {
    let phone = input.strip_prefix("+86").unwrap_or(input);
    if phone.len() != 11
        || !matches!(phone.as_bytes(), [b'1', b'3'..=b'9', ..])
        || !phone.bytes().all(|b| b.is_ascii_digit())
    {
        return Err(ApiError::bad("请填写有效的中国大陆手机号"));
    }
    Ok(phone)
}

// The long-lived identity must survive rotation of SESSION_SECRET. Derive a
// dedicated HMAC key from the same durable root as the encrypted settings.
fn phone_digest(phone: &str) -> Result<String, ApiError> {
    let key = secret("APP_MASTER_KEY").map_err(|_| ApiError::internal("密钥不可用"))?;
    let mut derive = <Hmac<sha2::Sha256> as Mac>::new_from_slice(&key)
        .map_err(|_| ApiError::internal("密钥不可用"))?;
    derive.update(b"reviewhub:sms:phone-index:v1");
    let mut mac = <Hmac<sha2::Sha256> as Mac>::new_from_slice(&derive.finalize().into_bytes())
        .map_err(|_| ApiError::internal("密钥不可用"))?;
    mac.update(phone.as_bytes());
    Ok(hex::encode(mac.finalize().into_bytes()))
}

// Serialize identity transitions even when no identity exists yet.
async fn lock_phone(conn: &mut PgConnection, digest: &str) -> Result<(), ApiError> {
    sqlx::query("SELECT pg_advisory_xact_lock(hashtextextended($1, 8008))")
        .bind(digest)
        .execute(conn)
        .await?;
    Ok(())
}

impl Binding {
    // Take locks in the same order as session issuance. Recheck ownership
    // under lock, including revocation since extraction of the User.
    async fn lock(&self, conn: &mut PgConnection) -> Result<bool, ApiError> {
        let can_unbind = sqlx::query_scalar(
            "SELECT email IS NOT NULL AND email<>'' AND password_hash IS NOT NULL AND password_hash<>''
             FROM users WHERE id=$1 AND active AND verified_at IS NOT NULL FOR UPDATE",
        ).bind(self.uid).fetch_optional(&mut *conn).await?.ok_or_else(ApiError::unauthorized)?;
        sqlx::query(
            "SELECT id FROM sessions WHERE user_id=$1 AND digest=$2
             AND expires_at>clock_timestamp() FOR SHARE",
        )
        .bind(self.uid)
        .bind(&self.session)
        .fetch_optional(conn)
        .await?
        .ok_or_else(ApiError::unauthorized)?;
        Ok(can_unbind)
    }
}

fn purpose(binding: Option<&Binding>) -> &'static str {
    if binding.is_some() { "bind" } else { "login" }
}

fn code_digest(
    app: &App,
    id: Uuid,
    phone: &str,
    binding: Option<&Binding>,
    version: i64,
    code: &str,
) -> String {
    let scope = binding
        .map(|b| format!("{}:{}", b.uid, b.session))
        .unwrap_or_default();
    app.digest(
        &format!("sms:{}:{id}:{phone}:{scope}:{version}", purpose(binding)),
        code,
    )
}

async fn send(app: &App, input: &str, peer: Peer, binding: Option<Binding>) -> Reply {
    let phone = normalize(input)?;
    let index = phone_digest(phone)?;
    let binding = binding.as_ref();
    let mut tx = app.db.begin().await?;
    let settings = enabled(&mut tx).await?;
    limits::reserve(app, &index, peer, binding, true).await?;
    lock_phone(&mut tx, &index).await?;
    if let Some(b) = binding {
        b.lock(&mut tx).await?;
        if sqlx::query("SELECT 1 FROM sms_identities WHERE user_id=$1")
            .bind(b.uid)
            .fetch_optional(&mut *tx)
            .await?
            .is_some()
        {
            return Err(ApiError::conflict("请先解绑当前手机"));
        }
    }
    let id = Uuid::new_v4();
    let code = format!("{:06}", rand::rngs::OsRng.gen_range(0..1_000_000));
    let digest = code_digest(app, id, &index, binding, settings.version, &code);
    sqlx::query(
        "INSERT INTO sms_challenges
            (id,phone_digest,purpose,user_id,session_digest,config_version,digest,expires_at)
         VALUES($1,$2,$3,$4,$5,$6,$7,clock_timestamp()+interval '5 minutes')
         ON CONFLICT(phone_digest) DO UPDATE SET id=excluded.id, purpose=excluded.purpose,
            user_id=excluded.user_id, session_digest=excluded.session_digest,
            config_version=excluded.config_version, digest=excluded.digest, attempts=0,
            created_at=excluded.created_at, expires_at=excluded.expires_at, sent_at=NULL, used_at=NULL
         WHERE sms_challenges.created_at <= clock_timestamp()-interval '60 seconds'
         RETURNING id",
    )
    .bind(id)
    .bind(&index)
    .bind(purpose(binding))
    .bind(binding.map(|b| b.uid))
    .bind(binding.map(|b| &b.session))
    .bind(settings.version)
    .bind(digest)
    .fetch_optional(&mut *tx)
    .await?
    .ok_or_else(|| limits::throttled(60))?;
    tx.commit().await?;

    // Never hold a database transaction across the external RPC. Until this
    // exact request succeeds the replacement is unusable, even after a crash.
    aliyun::deliver(app, &settings, phone, &code).await?;
    let mut tx = app.db.begin().await?;
    if enabled(&mut tx).await?.version != settings.version {
        return Err(invalid());
    }
    sqlx::query(
        "UPDATE sms_challenges SET sent_at=clock_timestamp()
                 WHERE id=$1 AND used_at IS NULL AND expires_at>clock_timestamp() RETURNING id",
    )
    .bind(id)
    .fetch_optional(&mut *tx)
    .await?
    .ok_or_else(invalid)?;
    tx.commit().await?;
    ok()
}

async fn attach(
    conn: &mut PgConnection,
    uid: Uuid,
    index: &str,
    phone: &str,
) -> Result<bool, ApiError> {
    let masked = format!("{}****{}", &phone[..3], &phone[7..]);
    Ok(sqlx::query(
        "INSERT INTO sms_identities(user_id,phone_digest,phone_masked)
         VALUES($1,$2,$3) ON CONFLICT DO NOTHING RETURNING user_id",
    )
    .bind(uid)
    .bind(index)
    .bind(masked)
    .fetch_optional(conn)
    .await?
    .is_some())
}

async fn redeem(
    app: &App,
    h: &HeaderMap,
    input: SmsVerification,
    peer: Peer,
    binding: Option<Binding>,
) -> Result<Response, ApiError> {
    let phone = normalize(&input.phone)?;
    let index = phone_digest(phone)?;
    let binding = binding.as_ref();
    limits::reserve(app, &index, peer, binding, false).await?;
    let mut tx = app.db.begin().await?;
    let settings = enabled(&mut tx).await?;
    lock_phone(&mut tx, &index).await?;
    if let Some(b) = binding {
        b.lock(&mut tx).await?;
    }
    let (id, stored): (Uuid, String) = sqlx::query_as(
        "UPDATE sms_challenges SET attempts=attempts+1
         WHERE phone_digest=$1 AND purpose=$2 AND config_version=$3
             AND user_id IS NOT DISTINCT FROM $4 AND session_digest IS NOT DISTINCT FROM $5
             AND sent_at IS NOT NULL AND used_at IS NULL AND attempts<5 AND expires_at>clock_timestamp()
         RETURNING id,digest",
    )
    .bind(&index)
    .bind(purpose(binding))
    .bind(settings.version)
    .bind(binding.map(|b| b.uid))
    .bind(binding.map(|b| &b.session))
    .fetch_optional(&mut *tx)
    .await?
    .ok_or_else(invalid)?;
    if input.code.len() != 6
        || !input.code.bytes().all(|b| b.is_ascii_digit())
        || !bool::from(
            stored.as_bytes().ct_eq(
                code_digest(app, id, &index, binding, settings.version, &input.code).as_bytes(),
            ),
        )
    {
        tx.commit().await?;
        return Err(invalid());
    }
    sqlx::query("UPDATE sms_challenges SET used_at=clock_timestamp() WHERE id=$1")
        .bind(id)
        .execute(&mut *tx)
        .await?;
    if let Some(b) = binding {
        if !attach(&mut tx, b.uid, &index, phone).await? {
            tx.commit().await?;
            return Err(ApiError::conflict("无法绑定该手机号"));
        }
        auth::account_audit(&mut tx, b.uid, "account.phone.bound").await?;
        tx.commit().await?;
        return Ok(ok()?.into_response());
    }

    let existing: Option<(Uuid, bool)> = sqlx::query_as(
        "SELECT u.id, u.active AND u.verified_at IS NOT NULL FROM sms_identities i
         JOIN users u ON u.id=i.user_id WHERE i.phone_digest=$1 FOR UPDATE OF u,i",
    )
    .bind(&index)
    .fetch_optional(&mut *tx)
    .await?;
    let uid = match existing {
        Some((uid, true)) => uid,
        Some((_, false)) => {
            tx.commit().await?;
            return Err(ApiError::forbidden("无法使用此手机号登录或注册"));
        }
        None => {
            sqlx::query("SELECT singleton FROM system_settings WHERE singleton FOR SHARE")
                .fetch_one(&mut *tx)
                .await?;
            if !settings.sms_registration || auth::mode(&mut tx).await? != "open" {
                tx.commit().await?;
                return Err(ApiError::forbidden("无法使用此手机号登录或注册"));
            }
            let uid: Uuid =
                sqlx::query_scalar("INSERT INTO users(verified_at) VALUES(now()) RETURNING id")
                    .fetch_one(&mut *tx)
                    .await?;
            if !attach(&mut tx, uid, &index, phone).await? {
                return Err(invalid());
            }
            auth::new_space(&mut tx, uid, "个人空间", "personal", None).await?;
            auth::account_audit(&mut tx, uid, "account.sms.registered").await?;
            uid
        }
    };
    let key = random();
    let user = auth::issue(&mut tx, app, uid, None, h, &key).await?;
    let mut response = Json(user).into_response();
    auth::set_cookie(app, &mut response, "rh_session", &key, 43200)?;
    tx.commit().await?;
    Ok(response)
}

async fn unbind(app: &App, b: Binding) -> Reply {
    let mut tx = app.db.begin().await?;
    let index: String =
        sqlx::query_scalar("SELECT phone_digest FROM sms_identities WHERE user_id=$1")
            .bind(b.uid)
            .fetch_optional(&mut *tx)
            .await?
            .ok_or_else(|| ApiError::conflict("未绑定手机"))?;
    lock_phone(&mut tx, &index).await?;
    if !b.lock(&mut tx).await? {
        return Err(ApiError::forbidden("请先绑定邮箱并设置密码"));
    }
    sqlx::query(
        "DELETE FROM sms_identities WHERE user_id=$1 AND phone_digest=$2 RETURNING user_id",
    )
    .bind(b.uid)
    .bind(&index)
    .fetch_optional(&mut *tx)
    .await?
    .ok_or_else(|| ApiError::conflict("请刷新账号信息"))?;
    sqlx::query(
        "UPDATE sms_challenges SET used_at=clock_timestamp()
                 WHERE used_at IS NULL AND (phone_digest=$1 OR user_id=$2)",
    )
    .bind(&index)
    .bind(b.uid)
    .execute(&mut *tx)
    .await?;
    sqlx::query("DELETE FROM sessions WHERE user_id=$1 AND digest<>$2")
        .bind(b.uid)
        .bind(&b.session)
        .execute(&mut *tx)
        .await?;
    auth::account_audit(&mut tx, b.uid, "account.phone.unbound").await?;
    tx.commit().await?;
    ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mainland_mobile_single_recipient_only() {
        let phone = "13800000000";
        assert_eq!(normalize(phone).unwrap(), phone);
        assert_eq!(normalize("+8613800000000").unwrap(), phone);
        for bad in [
            "",
            "+86+8613800000000",
            "8613800000000",
            "13800000000,13900000000",
            "13800000000 ",
            "13800000000\n",
            "1380000000",
            "12000000000",
            "1３80000000",
            "138-0000-0000",
        ] {
            assert!(normalize(bad).is_err());
        }
    }
}
