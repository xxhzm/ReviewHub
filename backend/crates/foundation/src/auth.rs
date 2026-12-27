use super::*;
use argon2::{Argon2, PasswordHash, PasswordHasher, PasswordVerifier, password_hash::SaltString};
use lettre::{
    AsyncSmtpTransport, AsyncTransport, Message, Tokio1Executor,
    transport::smtp::authentication::Credentials,
};
use rand::Rng;
use std::time::Duration;
use subtle::ConstantTimeEq;
use tokio::sync::Semaphore;

static PASSWORD_SLOTS: Semaphore = Semaphore::const_new(4);

pub(super) fn normalize(email: &str) -> Result<String, ApiError> {
    let email = email.trim().to_ascii_lowercase();
    if email.len() > 254 || !email.is_ascii() || email.parse::<lettre::Address>().is_err() {
        return Err(ApiError::bad("请填写有效邮箱"));
    }
    Ok(email)
}
pub(super) async fn limit(
    app: &App,
    domain: &str,
    name: &str,
    max: i64,
    seconds: u32,
) -> Result<(), ApiError> {
    let key = format!("{}:limit:{domain}:{}", app.prefix, app.digest(domain, name));
    let err = |_: redis::RedisError| ApiError::unavailable("限流服务暂不可用");
    let mut c = app
        .redis
        .get_multiplexed_async_connection()
        .await
        .map_err(err)?;
    let count:i64=redis::Script::new("local n=redis.call('INCR',KEYS[1]); if n==1 then redis.call('EXPIRE',KEYS[1],ARGV[1]) end; return n")
 .key(key).arg(seconds).invoke_async(&mut c).await.map_err(err)?;
    if count > max {
        return Err(ApiError(
            StatusCode::TOO_MANY_REQUESTS,
            "尝试次数过多，请稍后重试".into(),
        ));
    }
    Ok(())
}
pub(super) async fn mail(
    app: &App,
    email: &str,
    subject: &str,
    body: String,
) -> Result<(), ApiError> {
    let err = || ApiError::unavailable("邮件服务暂不可用，请联系管理员");
    let host = env::var("SMTP_HOST")
        .ok()
        .filter(|s| !s.is_empty())
        .ok_or_else(err)?;
    let port = env::var("SMTP_PORT")
        .unwrap_or_else(|_| "587".to_owned())
        .parse::<u16>()
        .map_err(|_| err())?;
    let msg = Message::builder()
        .from(
            env::var("SMTP_FROM")
                .map_err(|_| err())?
                .parse()
                .map_err(|_| err())?,
        )
        .to(email.parse().map_err(|_| err())?)
        .subject(subject)
        .body(body)
        .map_err(|_| err())?;
    type Smtp = AsyncSmtpTransport<Tokio1Executor>;
    let mut builder = if port == 465 {
        Smtp::relay(&host).map_err(|_| err())?
    } else if app.profile == "demo" && port != 587 {
        Smtp::builder_dangerous(&host)
    } else {
        Smtp::starttls_relay(&host).map_err(|_| err())?
    };
    if let Ok(user) = env::var("SMTP_USER")
        && !user.is_empty()
    {
        builder = builder.credentials(Credentials::new(
            user,
            env::var("SMTP_PASSWORD").map_err(|_| err())?,
        ));
    }
    builder
        .port(port)
        .timeout(Some(Duration::from_secs(10)))
        .build()
        .send(msg)
        .await
        .map_err(|_| err())?;
    Ok(())
}

async fn hash(password: String) -> Result<String, ApiError> {
    if !(12..=256).contains(&password.len()) || password.trim().is_empty() {
        return Err(ApiError::bad("密码长度须为 12 至 256 字节"));
    }
    let slot = PASSWORD_SLOTS
        .acquire()
        .await
        .map_err(|_| ApiError::unavailable("资源不足"))?;
    tokio::task::spawn_blocking(move || {
        let _slot = slot;
        let salt = SaltString::generate(&mut rand::rngs::OsRng);
        Argon2::default()
            .hash_password(password.as_bytes(), &salt)
            .map(|h| h.to_string())
            .map_err(|_| ApiError::internal("密码处理失败"))
    })
    .await
    .map_err(|_| ApiError::internal("密码处理失败"))?
}

async fn check(password: String, stored: String) -> Result<(), ApiError> {
    let slot = PASSWORD_SLOTS
        .acquire()
        .await
        .map_err(|_| ApiError::unavailable("资源不足"))?;
    tokio::task::spawn_blocking(move || {
        let _slot = slot;
        let hash = PasswordHash::new(&stored).map_err(|_| ApiError::unauthorized())?;
        Argon2::default()
            .verify_password(password.as_bytes(), &hash)
            .map_err(|_| ApiError::unauthorized())
    })
    .await
    .map_err(|_| ApiError::internal("密码处理失败"))?
}
pub(super) async fn new_space(
    conn: &mut PgConnection,
    uid: Uuid,
    name: &str,
    kind: &str,
    key: Option<Uuid>,
) -> Result<Uuid, ApiError> {
    let id =
        sqlx::query_scalar("
            INSERT INTO spaces(name,kind,owner_id,id) VALUES($1,$2,$3,coalesce($4,gen_random_uuid()))
            ON CONFLICT(id) DO NOTHING
            RETURNING id
        ")
            .bind(name.trim())
            .bind(kind)
            .bind(uid).bind(key)
            .fetch_optional(&mut *conn)
            .await?;
    let Some(id) = id else {
        return sqlx::query_scalar(
            "SELECT id FROM spaces WHERE id=$1 AND owner_id=$2 AND name=$3 AND kind=$4",
        )
        .bind(key)
        .bind(uid)
        .bind(name.trim())
        .bind(kind)
        .fetch_optional(conn)
        .await?
        .ok_or_else(|| ApiError::conflict("幂等键已被使用"));
    };
    sqlx::query("INSERT INTO memberships(space_id,user_id,role) VALUES($1,$2,'owner')")
        .bind(id)
        .bind(uid)
        .execute(&mut *conn)
        .await?;
    audit(
        conn,
        id,
        None,
        Some(uid),
        "space.created",
        json!({"kind":kind}),
    )
    .await?;
    Ok(id)
}

async fn create_user(
    conn: &mut PgConnection,
    email: &str,
    hash: &str,
    admin: bool,
) -> Result<(), ApiError> {
    let id = sqlx::query_scalar(
        "
        INSERT INTO users(email,password_hash,is_admin,verified_at) VALUES($1,$2,$3,now())
        RETURNING id
    ",
    )
    .bind(email)
    .bind(hash)
    .bind(admin)
    .fetch_one(&mut *conn)
    .await?;
    let sid = new_space(conn, id, "个人空间", "personal", None).await?;
    audit(
        conn,
        sid,
        None,
        Some(id),
        if admin {
            "admin.initialized"
        } else {
            "account.verified"
        },
        json!({}),
    )
    .await
}

pub async fn init_admin(app: &App, email: &str, password: &str) -> Result<(), ApiError> {
    let email = normalize(email)?;
    let password = hash(password.to_string()).await?;
    let mut tx = app.db.begin().await?;
    sqlx::query("SELECT singleton FROM system_settings FOR UPDATE")
        .execute(&mut *tx)
        .await?;
    if sqlx::query("SELECT id FROM users WHERE is_admin")
        .fetch_optional(&mut *tx)
        .await?
        .is_some()
    {
        return Err(ApiError::conflict("系统管理员已初始化"));
    }
    create_user(&mut tx, &email, &password, true).await?;
    tx.commit().await?;
    Ok(())
}

fn default_mode() -> String {
    if env::var("REGISTRATION_MODE").as_deref() == Ok("open") {
        "open"
    } else {
        "invite"
    }
    .to_owned()
}

pub(super) async fn mode(conn: &mut PgConnection) -> Result<String, ApiError> {
    Ok(
        sqlx::query_scalar("SELECT coalesce(registration_mode,$1) FROM system_settings")
            .bind(default_mode())
            .fetch_one(conn)
            .await?,
    )
}

#[derive(Deserialize, ToSchema)]
struct Register {
    email: String,
    password: String,
    invitation_id: Option<Uuid>,
    token: Option<String>,
}

#[derive(Deserialize, ToSchema)]
struct CredentialsInput {
    email: String,
    password: String,
}

#[derive(Deserialize, ToSchema)]
struct Verify {
    email: String,
    code: String,
}

#[derive(Deserialize, ToSchema)]
struct Reset {
    email: String,
    code: String,
    password: String,
}

#[derive(Deserialize, ToSchema)]
struct Email {
    email: String,
}

async fn challenge(
    app: &App,
    email: &str,
    purpose: &str,
    hash: Option<String>,
    invitation: Option<Uuid>,
) -> Reply {
    let code = format!("{:08}", rand::rngs::OsRng.gen_range(0..100_000_000));
    let digest = app.digest(&format!("{purpose}:{email}"), &code);
    sqlx::query("
        INSERT INTO verification_tokens(email,purpose,digest,password_hash,invitation_id,expires_at)
            VALUES($1,$2,$3,$4,$5,now()+interval '10 minutes')
        ON CONFLICT(email,purpose) DO UPDATE SET
            digest=excluded.digest,password_hash=excluded.password_hash,invitation_id=excluded.invitation_id,expires_at=excluded.expires_at,attempts=0,used_at=NULL,updated_at=now()
    ")
 .bind(email).bind(purpose).bind(digest).bind(hash).bind(invitation).execute(&app.db).await?;
    let title = if purpose == "reset" {
        "ReviewHub 密码重置"
    } else {
        "ReviewHub 注册验证"
    };
    mail(
        app,
        email,
        title,
        format!("验证码 {code}，10 分钟内有效。请仅在您本人发起的页面输入，不要分享此验证码。"),
    )
    .await?;
    ok()
}

fn invalid() -> ApiError {
    ApiError::bad("验证码错误、已使用或已过期")
}

async fn redeem(app: &App, email: String, code: String, password: Option<String>) -> Reply {
    let email = normalize(&email)?;
    let purpose = if password.is_some() {
        "reset"
    } else {
        "verify"
    };
    limit(app, purpose, &email, 12, 600).await?;
    let new_hash = if let Some(p) = password {
        Some(hash(p).await?)
    } else {
        None
    };
    let mut tx = app.db.begin().await?;
    let (stored, registration_hash, invitation): (String, Option<String>, Option<Uuid>) =
        sqlx::query_as(
            "
        UPDATE verification_tokens SET attempts=attempts+1,updated_at=now()
        WHERE email=$1 AND purpose=$2 AND used_at IS NULL AND expires_at>clock_timestamp() AND
            attempts<5
        RETURNING digest,password_hash,invitation_id
    ",
        )
        .bind(&email)
        .bind(purpose)
        .fetch_optional(&mut *tx)
        .await?
        .ok_or_else(invalid)?;
    if !bool::from(
        stored
            .as_bytes()
            .ct_eq(app.digest(&format!("{purpose}:{email}"), &code).as_bytes()),
    ) {
        tx.commit().await?;
        return Err(invalid());
    }
    if let Some(password_hash) = new_hash {
        let uid: Uuid = sqlx::query_scalar(
            "
            UPDATE users SET password_hash=$2,updated_at=now()
            WHERE email=$1 AND active AND verified_at IS NOT NULL
            RETURNING id
        ",
        )
        .bind(&email)
        .bind(password_hash)
        .fetch_optional(&mut *tx)
        .await?
        .ok_or_else(invalid)?;
        sqlx::query("DELETE FROM sessions WHERE user_id=$1")
            .bind(uid)
            .execute(&mut *tx)
            .await?;
        account_audit(&mut tx, uid, "account.reset").await?;
    } else {
        if invitation.is_some() || mode(&mut tx).await? == "invite" {
            sqlx::query("
                SELECT id
                FROM invitations
                WHERE id=$1 AND email=$2 AND revoked_at IS NULL AND used_at IS NULL AND attempts<5 AND
                    expires_at>clock_timestamp()
                FOR UPDATE
            ")
 .bind(invitation).bind(&email).fetch_optional(&mut *tx).await?.ok_or_else(denied)?;
        }
        create_user(
            &mut tx,
            &email,
            &registration_hash.ok_or_else(invalid)?,
            false,
        )
        .await?;
    }
    sqlx::query(
        "
        UPDATE verification_tokens SET used_at=now(),password_hash=NULL
        WHERE email=$1 AND purpose=$2
    ",
    )
    .bind(email)
    .bind(purpose)
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    ok()
}
pub(super) async fn account_audit(
    conn: &mut PgConnection,
    uid: Uuid,
    action: &str,
) -> Result<(), ApiError> {
    account_audit_detail(conn, uid, action, json!({})).await
}

pub(super) async fn account_audit_detail(
    conn: &mut PgConnection,
    uid: Uuid,
    action: &str,
    detail: Value,
) -> Result<(), ApiError> {
    let sid = sqlx::query_scalar("SELECT id FROM spaces WHERE owner_id=$1 AND kind='personal'")
        .bind(uid)
        .fetch_one(&mut *conn)
        .await?;
    audit(conn, sid, None, Some(uid), action, detail).await
}

#[utoipa::path(
    post, path = "/api/v1/auth/register",
    request_body = Register,
    responses((status = 200, body = Success), (status = "default", body = Failure))
)]
async fn register(State(app): State<App>, Json(r): Json<Register>) -> Reply {
    let email = normalize(&r.email)?;
    limit(&app, "register", &email, 5, 900).await?;
    if r.invitation_id.is_some() || mode(&mut *app.db.acquire().await?).await? == "invite" {
        sqlx::query(
            "
            SELECT id
            FROM invitations
            WHERE id=$1 AND email=$2 AND digest=$3 AND revoked_at IS NULL AND used_at IS NULL AND
                attempts<5 AND expires_at>now()
        ",
        )
        .bind(r.invitation_id)
        .bind(&email)
        .bind(app.digest("invitation", r.token.as_deref().unwrap_or_default()))
        .fetch_optional(&app.db)
        .await?
        .ok_or_else(|| ApiError::forbidden("需要有效邀请"))?;
    }
    let password = hash(r.password).await?;
    if sqlx::query("SELECT id FROM users WHERE email=$1")
        .bind(&email)
        .fetch_optional(&app.db)
        .await?
        .is_some()
    {
        return ok();
    }
    challenge(&app, &email, "verify", Some(password), r.invitation_id).await
}

#[utoipa::path(
    post, path = "/api/v1/auth/verify",
    request_body = Verify,
    responses((status = 200, body = Success), (status = "default", body = Failure))
)]
async fn verify(State(app): State<App>, Json(r): Json<Verify>) -> Reply {
    redeem(&app, r.email, r.code, None).await
}

#[utoipa::path(
    post, path = "/api/v1/auth/forgot",
    request_body = Email,
    responses((status = 200, body = Success), (status = "default", body = Failure))
)]
async fn forgot(State(app): State<App>, Json(r): Json<Email>) -> Reply {
    let email = normalize(&r.email)?;
    limit(&app, "forgot", &email, 4, 900).await?;
    if sqlx::query("SELECT id FROM users WHERE email=$1 AND active AND verified_at IS NOT NULL")
        .bind(&email)
        .fetch_optional(&app.db)
        .await?
        .is_none()
    {
        return ok();
    }
    challenge(&app, &email, "reset", None, None).await
}

#[utoipa::path(
    post, path = "/api/v1/auth/reset",
    request_body = Reset,
    responses((status = 200, body = Success), (status = "default", body = Failure))
)]
async fn reset(State(app): State<App>, Json(r): Json<Reset>) -> Reply {
    redeem(&app, r.email, r.code, Some(r.password)).await
}

// This challenge can neither register an account nor reset another account's password.
fn binding_digest(app: &App, uid: Uuid, session: &str, email: &str, code: &str) -> String {
    app.digest(&format!("bind-email:{uid}:{session}:{email}"), code)
}

#[utoipa::path(
    post, path = "/api/v1/me/email/send", request_body = Email,
    responses((status = 200, body = Success), (status = "default", body = Failure))
)]
async fn send_email_binding(
    State(app): State<App>,
    user: User,
    h: HeaderMap,
    Json(input): Json<Email>,
) -> Reply {
    if !user.email.is_empty() {
        return Err(ApiError::conflict("该账号已绑定邮箱"));
    }
    let email = normalize(&input.email)?;
    let session = session_key(&app, &h)?;
    limit(&app, "bind-email-send", &user.id.to_string(), 5, 900).await?;
    limit(&app, "bind-email-to", &email, 5, 900).await?;
    if sqlx::query("SELECT id FROM users WHERE email=$1")
        .bind(&email)
        .fetch_optional(&app.db)
        .await?
        .is_some()
    {
        return ok();
    }

    let code = format!("{:08}", rand::rngs::OsRng.gen_range(0..100_000_000));
    let digest = binding_digest(&app, user.id, &session, &email, &code);
    // Reserve before SMTP without holding a connection during delivery. An in-flight
    // or failed send is never redeemable, and cannot replace a later successful send.
    let pending = random();
    sqlx::query(
        "INSERT INTO email_bind_challenges(user_id,session_digest,email,digest,attempts,expires_at)
         VALUES($1,$2,$3,$4,5,now()+interval '10 minutes')
         ON CONFLICT(user_id) DO UPDATE SET session_digest=excluded.session_digest,
         email=excluded.email,digest=excluded.digest,attempts=5,expires_at=excluded.expires_at",
    )
    .bind(user.id)
    .bind(session)
    .bind(&email)
    .bind(&pending)
    .execute(&app.db)
    .await?;
    mail(
        &app,
        &email,
        "ReviewHub 绑定邮箱",
        format!("验证码 {code}，10 分钟内有效。仅用于为当前账号绑定邮箱，请勿分享给他人。"),
    )
    .await?;
    sqlx::query(
        "UPDATE email_bind_challenges SET attempts=0,digest=$3
         WHERE user_id=$1 AND digest=$2 AND expires_at>clock_timestamp() RETURNING user_id",
    )
    .bind(user.id)
    .bind(pending)
    .bind(digest)
    .fetch_optional(&app.db)
    .await?
    .ok_or_else(|| ApiError::conflict("请使用最新发送的验证码"))?;
    ok()
}

#[utoipa::path(
    post, path = "/api/v1/me/email/bind", request_body = Reset,
    responses((status = 200, body = Success), (status = "default", body = Failure))
)]
async fn bind_email(
    State(app): State<App>,
    user: User,
    h: HeaderMap,
    Json(input): Json<Reset>,
) -> Reply {
    if !user.email.is_empty() {
        return Err(ApiError::conflict("该账号已绑定邮箱"));
    }
    let email = normalize(&input.email)?;
    let session = session_key(&app, &h)?;
    limit(&app, "bind-email", &user.id.to_string(), 12, 600).await?;
    let digest = binding_digest(&app, user.id, &session, &email, &input.code);
    let password_hash = hash(input.password).await?;
    let mut tx = app.db.begin().await?;
    sqlx::query(
        "SELECT id FROM users WHERE id=$1 AND active AND verified_at IS NOT NULL
         AND email IS NULL FOR UPDATE",
    )
    .bind(user.id)
    .fetch_optional(&mut *tx)
    .await?
    .ok_or_else(|| ApiError::conflict("账号状态已改变，请刷新后重试"))?;
    sqlx::query(
        "SELECT id FROM sessions WHERE user_id=$1 AND digest=$2 AND expires_at>clock_timestamp()
         FOR SHARE",
    )
    .bind(user.id)
    .bind(&session)
    .fetch_optional(&mut *tx)
    .await?
    .ok_or_else(ApiError::unauthorized)?;
    let stored: String = sqlx::query_scalar(
        "UPDATE email_bind_challenges SET attempts=attempts+1
         WHERE user_id=$1 AND session_digest=$2 AND email=$3 AND attempts<5
         AND expires_at>clock_timestamp() RETURNING digest",
    )
    .bind(user.id)
    .bind(session)
    .bind(&email)
    .fetch_optional(&mut *tx)
    .await?
    .ok_or_else(invalid)?;
    if !bool::from(stored.as_bytes().ct_eq(digest.as_bytes())) {
        tx.commit().await?;
        return Err(invalid());
    }
    sqlx::query("UPDATE users SET email=$2,password_hash=$3,updated_at=now() WHERE id=$1")
        .bind(user.id)
        .bind(email)
        .bind(password_hash)
        .execute(&mut *tx)
        .await?;
    sqlx::query("DELETE FROM email_bind_challenges WHERE user_id=$1")
        .bind(user.id)
        .execute(&mut *tx)
        .await?;
    account_audit(&mut tx, user.id, "account.email.bound").await?;
    tx.commit().await?;
    ok()
}

pub(super) fn set_cookie(
    app: &App,
    response: &mut Response,
    name: &str,
    token: &str,
    age: u32,
) -> Result<(), ApiError> {
    let secure = if app.public_url.starts_with("https://") {
        "; Secure"
    } else {
        ""
    };
    let value = format!("{name}={token}; Path=/; Max-Age={age}; HttpOnly; SameSite=Lax{secure}");
    response.headers_mut().append(
        header::SET_COOKIE,
        value.parse().map_err(|_| ApiError::internal("会话错误"))?,
    );
    Ok(())
}
pub(super) async fn start_session(
    app: &App,
    uid: Uuid,
    credential: Option<&str>,
    h: &HeaderMap,
) -> Result<Response, ApiError> {
    let key = random();
    let mut tx = app.db.begin().await?;
    let user = issue(&mut tx, app, uid, credential, h, &key).await?;
    tx.commit().await?;
    let mut response = Json(user).into_response();
    set_cookie(app, &mut response, "rh_session", &key, 43200)?;
    Ok(response)
}

#[utoipa::path(
    post, path = "/api/v1/auth/login",
    request_body = CredentialsInput,
    responses((status = 200, body = CurrentUser), (status = "default", body = Failure))
)]
async fn login(
    State(app): State<App>,
    h: HeaderMap,
    Json(r): Json<CredentialsInput>,
) -> Result<Response, ApiError> {
    check_origin(&app, &h)?;
    let email = normalize(&r.email)?;
    limit(&app, "login", &email, 15, 600).await?;
    let credentials: Option<(Uuid, String)> = sqlx::query_as(
        "
        SELECT id,password_hash
        FROM users
        WHERE email=$1 AND active AND verified_at IS NOT NULL AND password_hash IS NOT NULL
    ",
    )
    .bind(&email)
    .fetch_optional(&app.db)
    .await?;
    let Some((uid, stored)) = credentials else {
        hash(random()).await?;
        return Err(ApiError::unauthorized());
    };
    check(r.password, stored.clone()).await?;
    start_session(&app, uid, Some(&stored), &h).await
}

#[utoipa::path(
    post, path = "/api/v1/auth/logout",
    responses((status = 200, body = Success), (status = "default", body = Failure))
)]
async fn logout(State(app): State<App>, user: User, h: HeaderMap) -> Result<Response, ApiError> {
    let mut tx = app.db.begin().await?;
    sqlx::query("DELETE FROM sessions WHERE digest=$1 AND user_id=$2")
        .bind(session_key(&app, &h)?)
        .bind(user.id)
        .execute(&mut *tx)
        .await?;
    account_audit(&mut tx, user.id, "account.logout").await?;
    tx.commit().await?;
    let mut response = ok()?.into_response();
    set_cookie(&app, &mut response, "rh_session", "", 0)?;
    Ok(response)
}

#[utoipa::path(
    get, path = "/api/v1/me",
    responses((status = 200, body = CurrentUser), (status = "default", body = Failure))
)]
async fn me(State(app): State<App>, user: User) -> Reply {
    Ok(Json(
        current_user(&mut *app.db.acquire().await?, user.id).await?,
    ))
}

async fn current_user(conn: &mut PgConnection, uid: Uuid) -> Result<Value, ApiError> {
    sqlx::query_scalar(
        "SELECT jsonb_build_object(
            'id',u.id,'email',coalesce(u.email,''),'is_admin',u.is_admin,
            'phone_masked',s.phone_masked,'github_login',g.login,
            'has_password',u.password_hash IS NOT NULL)
         FROM users u
         LEFT JOIN sms_identities s ON s.user_id=u.id
         LEFT JOIN github_identities g ON g.user_id=u.id
         WHERE u.id=$1 AND u.active AND u.verified_at IS NOT NULL",
    )
    .bind(uid)
    .fetch_optional(conn)
    .await?
    .ok_or_else(ApiError::unauthorized)
}

#[utoipa::path(
    get, path = "/api/v1/auth/config",
    responses((status = 200, body = PublicConfig), (status = "default", body = Failure))
)]
async fn config(State(app): State<App>) -> Reply {
    // Read policy and channel flags in one snapshot, without loading credentials.
    let config = sqlx::query_scalar(
        "SELECT jsonb_build_object(
            'registration_mode',coalesce(s.registration_mode,$1),
            'sms_enabled',q.sms_enabled,
            'sms_registration',q.sms_enabled AND q.sms_registration AND coalesce(s.registration_mode,$1)='open',
            'github_enabled',q.github_enabled,
            'github_registration',q.github_enabled AND q.github_registration AND coalesce(s.registration_mode,$1)='open')
         FROM system_settings s JOIN quick_login_settings q USING (singleton)"
    )
    .bind(default_mode())
    .fetch_one(&app.db)
    .await?;
    Ok(Json(config))
}

#[derive(Deserialize, ToSchema)]
struct Settings {
    registration_mode: Option<String>,
    /// Days after the expiration of verification tokens, sessions and OAuth state.
    #[schema(minimum = 1, maximum = 365)]
    identity_retention_days: Option<i32>,
    version: i64,
}

#[utoipa::path(
    get, path = "/api/v1/system/settings",
    responses((status = 200, body = SystemConfig), (status = "default", body = Failure))
)]
async fn settings(State(app): State<App>, user: User) -> Reply {
    let (registration_mode, identity_retention_days, version): (String, i32, i64) = sqlx::query_as(
        "
        SELECT coalesce(registration_mode,$2),identity_retention_days,version
        FROM system_settings
        WHERE EXISTS(SELECT 1 FROM users WHERE id=$1 AND is_admin AND active)
    ",
    )
    .bind(user.id)
    .bind(default_mode())
    .fetch_optional(&app.db)
    .await?
    .ok_or_else(denied)?;
    Ok(Json(json!({
        "registration_mode": registration_mode,
        "identity_retention_days": identity_retention_days,
        "version": version,
        "profile": app.profile,
        "smtp_configured": env::var("SMTP_HOST").is_ok_and(|h| !h.is_empty()),
        "worker_concurrency": env::var("WORKER_CONCURRENCY").unwrap_or_else(|_| "4".into()),
        "task_timeout_seconds": env::var("TASK_TIMEOUT_SECONDS").unwrap_or_else(|_| "120".into())
    })))
}

#[utoipa::path(
    put, path = "/api/v1/system/settings",
    request_body = Settings,
    responses((status = 200, body = UpdatedSettings), (status = "default", body = Failure))
)]
async fn save_settings(State(app): State<App>, user: User, Json(s): Json<Settings>) -> Reply {
    let mut tx = app.db.begin().await?;
    sqlx::query("SELECT id FROM users WHERE id=$1 AND is_admin AND active FOR UPDATE")
        .bind(user.id)
        .fetch_optional(&mut *tx)
        .await?
        .ok_or_else(denied)?;
    if s.registration_mode.is_none() && s.identity_retention_days.is_none() {
        return Err(ApiError::bad("请提供注册策略或临时身份数据保留天数"));
    }
    if s.identity_retention_days
        .is_some_and(|days| !(1..=365).contains(&days))
    {
        return Err(ApiError::bad("临时身份数据保留天数须为 1 至 365 的整数"));
    }
    let (before, after): (Value, Value) = sqlx::query_as(
        "WITH previous AS (
            SELECT version, coalesce(registration_mode,$4) AS registration_mode,
                   identity_retention_days
            FROM system_settings WHERE version=$1 FOR UPDATE
        )
        UPDATE system_settings s SET
            registration_mode=coalesce($2,s.registration_mode),
            identity_retention_days=coalesce($3,s.identity_retention_days),
            version=s.version+1, updated_at=now()
        FROM previous p WHERE s.version=p.version
        RETURNING to_jsonb(p), jsonb_build_object(
            'registration_mode',coalesce(s.registration_mode,$4),
            'identity_retention_days',s.identity_retention_days,
            'version',s.version
        )",
    )
    .bind(s.version)
    .bind(s.registration_mode)
    .bind(s.identity_retention_days)
    .bind(default_mode())
    .fetch_optional(&mut *tx)
    .await?
    .ok_or_else(|| ApiError::conflict("请刷新设置"))?;
    account_audit_detail(
        &mut tx,
        user.id,
        "system.settings.changed",
        json!({"before":before,"after":after}),
    )
    .await?;
    tx.commit().await?;
    Ok(Json(after))
}

#[utoipa::path(
    get, path = "/api/v1/me/sessions",
    params(access::Page),
    responses((status = 200, body = LoginSessionPage), (status = "default", body = Failure))
)]
async fn sessions(
    State(app): State<App>,
    user: User,
    h: HeaderMap,
    Query(p): Query<access::Page>,
) -> Reply {
    let current: Uuid =
        sqlx::query_scalar("SELECT id FROM sessions WHERE digest=$1 AND user_id=$2")
            .bind(session_key(&app, &h)?)
            .bind(user.id)
            .fetch_optional(&app.db)
            .await?
            .ok_or_else(ApiError::unauthorized)?;
    p.list(
        &app,
        user.id,
        Some(current),
        None,
        "
        SELECT s.id,s.expires_at,s.created_at,s.id=a.sid AS current
        FROM sessions s,args a
        WHERE s.user_id=a.uid AND s.expires_at>now()
    ",
    )
    .await
}

#[utoipa::path(
    delete, path = "/api/v1/me/sessions/{id}",
    params(("id" = Uuid, Path)),
    responses((status = 200, body = Success), (status = "default", body = Failure))
)]
async fn forget_session(State(app): State<App>, user: User, Path(id): Path<Uuid>) -> Reply {
    let mut tx = app.db.begin().await?;
    sqlx::query("DELETE FROM sessions WHERE id=$1 AND user_id=$2 RETURNING id")
        .bind(id)
        .bind(user.id)
        .fetch_optional(&mut *tx)
        .await?
        .ok_or_else(denied)?;
    account_audit(&mut tx, user.id, "account.session.revoked").await?;
    tx.commit().await?;
    ok()
}
pub(super) fn routes() -> Router<App> {
    Router::new()
        .route("/auth/register", post(register))
        .route("/auth/verify", post(verify))
        .route("/auth/forgot", post(forgot))
        .route("/auth/reset", post(reset))
        .route("/auth/login", post(login))
        .route("/auth/logout", post(logout))
        .route("/auth/config", get(config))
        .route("/me", get(me))
        .route("/me/email/send", post(send_email_binding))
        .route("/me/email/bind", post(bind_email))
        .route("/me/sessions", get(sessions))
        .route("/me/sessions/{id}", delete(forget_session))
        .route("/system/settings", get(settings).put(save_settings))
}
pub(super) fn openapi() -> utoipa::openapi::OpenApi {
    use utoipa::OpenApi;
    #[derive(OpenApi)]
    #[openapi(
        paths(
            register,
            verify,
            forgot,
            reset,
            login,
            logout,
            config,
            me,
            send_email_binding,
            bind_email,
            settings,
            save_settings,
            sessions,
            forget_session
        ),
        components(schemas(
            LoginSession,
            LoginSessionPage,
            Register,
            Verify,
            Reset,
            Email,
            CredentialsInput,
            Settings,
            UpdatedSettings,
            Success,
            Failure,
            CurrentUser,
            PublicConfig,
            SystemConfig,
            SpaceInfo,
            MemberInfo,
            InvitationInfo,
            Joined,
            Transferred,
            RoleInfo,
            RoleList,
            Effective,
            AuditEvent,
            Notice,
            OAuthConfig,
            OAuthIdentity,
            OAuthStart,
            SpaceInfoPage,
            MemberInfoPage,
            InvitationInfoPage,
            AuditEventPage,
            NoticePage,
            OAuthIdentityPage
        ))
    )]
    struct Doc;
    Doc::openapi()
}

pub(super) async fn issue(
    tx: &mut PgConnection,
    app: &App,
    uid: Uuid,
    credential: Option<&str>,
    h: &HeaderMap,
    key: &str,
) -> Result<Value, ApiError> {
    sqlx::query(
        "SELECT id FROM users
         WHERE id=$1 AND active AND verified_at IS NOT NULL AND ($2::text IS NULL OR password_hash=$2)
         FOR UPDATE",
    )
    .bind(uid)
    .bind(credential)
    .fetch_optional(&mut *tx)
    .await?
    .ok_or_else(ApiError::unauthorized)?;
    let user = current_user(tx, uid).await?;
    sqlx::query("DELETE FROM sessions WHERE digest=$1 AND expires_at>now()")
        .bind(session_key(app, h).ok())
        .execute(&mut *tx)
        .await?;
    sqlx::query(
        "
            INSERT INTO sessions(user_id,digest,expires_at) VALUES($1,$2,now()+interval '12 hours')
        ",
    )
    .bind(uid)
    .bind(app.digest("session", key))
    .execute(&mut *tx)
    .await?;
    account_audit(tx, uid, "account.login").await?;
    Ok(user)
}
