//! Site-wide login configuration, independent of per-instance OAuth clients.
use super::*;

#[derive(Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
struct QuickUpdate {
    version: i64,
    sms_enabled: Option<bool>,
    sms_registration: Option<bool>,
    sms_sign_name: Option<String>,
    sms_template_code: Option<String>,
    sms_code_param: Option<String>,
    #[schema(write_only)]
    sms_access_key_id: Option<String>,
    #[schema(write_only)]
    sms_access_key_secret: Option<String>,
    clear_sms: Option<bool>,
    github_enabled: Option<bool>,
    github_registration: Option<bool>,
    github_client_id: Option<String>,
    #[schema(write_only)]
    github_client_secret: Option<String>,
    clear_github: Option<bool>,
}

#[derive(sqlx::FromRow)]
struct Stored {
    version: i64,
    sms_enabled: bool,
    sms_registration: bool,
    sms_sign_name: String,
    sms_template_code: String,
    sms_code_param: String,
    sms_access_key_id_cipher: Option<String>,
    sms_access_key_secret_cipher: Option<String>,
    github_enabled: bool,
    github_registration: bool,
    github_client_id: String,
    github_client_secret_cipher: Option<String>,
}

// Only this allowlist may be sent to the administrator.
#[derive(Serialize, ToSchema)]
struct QuickConfig {
    version: i64,
    sms_enabled: bool,
    sms_registration: bool,
    sms_configured: bool,
    sms_sign_name: String,
    sms_template_code: String,
    sms_code_param: String,
    github_enabled: bool,
    github_registration: bool,
    github_configured: bool,
    github_client_id: String,
    github_callback_url: String,
}

fn rotate(app: &App, cipher: &mut Option<String>, input: Option<String>) -> Result<bool, ApiError> {
    let Some(value) = input.filter(|v| !v.is_empty()) else {
        return Ok(false);
    };
    if value.len() > 512 || !value.bytes().all(|b| b.is_ascii_graphic()) {
        return Err(ApiError::bad("凭据格式无效"));
    }
    *cipher = Some(app.seal(&value)?);
    Ok(true)
}

impl Stored {
    fn view(&self, app: &App) -> QuickConfig {
        let usable = |cipher: &Option<String>| {
            cipher
                .as_deref()
                .is_some_and(|s| app.open(s).is_ok_and(|v| !v.is_empty()))
        };
        QuickConfig {
            version: self.version,
            sms_enabled: self.sms_enabled,
            sms_registration: self.sms_registration,
            sms_configured: !self.sms_sign_name.is_empty()
                && !self.sms_template_code.is_empty()
                && !self.sms_code_param.is_empty()
                && usable(&self.sms_access_key_id_cipher)
                && usable(&self.sms_access_key_secret_cipher),
            sms_sign_name: self.sms_sign_name.clone(),
            sms_template_code: self.sms_template_code.clone(),
            sms_code_param: self.sms_code_param.clone(),
            github_enabled: self.github_enabled,
            github_registration: self.github_registration,
            github_configured: !self.github_client_id.is_empty()
                && usable(&self.github_client_secret_cipher),
            github_client_id: self.github_client_id.clone(),
            github_callback_url: format!("{}/api/v1/auth/github/callback", app.public_url),
        }
    }

    fn flags(&self) -> Value {
        json!({
            "version": self.version,
            "sms_enabled": self.sms_enabled,
            "sms_registration": self.sms_registration,
            "github_enabled": self.github_enabled,
            "github_registration": self.github_registration,
        })
    }

    fn apply(&mut self, app: &App, update: QuickUpdate) -> Result<Value, ApiError> {
        let before = self.flags();
        let clear_sms = update.clear_sms.unwrap_or(false);
        let clear_github = update.clear_github.unwrap_or(false);
        let mut sms_rotated = false;
        let mut github_rotated = false;
        if clear_sms {
            self.sms_enabled = false;
            self.sms_sign_name.clear();
            self.sms_template_code.clear();
            self.sms_code_param = "code".into();
            self.sms_access_key_id_cipher = None;
            self.sms_access_key_secret_cipher = None;
        } else {
            self.sms_enabled = update.sms_enabled.unwrap_or(self.sms_enabled);
            if let Some(name) = update.sms_sign_name {
                if name.chars().any(char::is_control) || name.chars().count() > 100 {
                    return Err(ApiError::bad("短信签名格式无效"));
                }
                self.sms_sign_name = name.trim().into();
            }
            if let Some(template) = update.sms_template_code {
                let template = template.trim();
                if !template.is_empty()
                    && (template.len() > 64
                        || !template.strip_prefix("SMS_").is_some_and(|v| {
                            !v.is_empty()
                                && v.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
                        }))
                {
                    return Err(ApiError::bad("请填写 SMS_ 开头的短信模板编号"));
                }
                self.sms_template_code = template.into();
            }
            if let Some(param) = update.sms_code_param {
                let param = param.trim();
                if param.len() > 64
                    || !param
                        .bytes()
                        .all(|b| b.is_ascii_alphanumeric() || b == b'_')
                {
                    return Err(ApiError::bad("验证码变量名格式无效"));
                }
                self.sms_code_param = param.into();
            }
            sms_rotated = rotate(
                app,
                &mut self.sms_access_key_id_cipher,
                update.sms_access_key_id,
            )?;
            sms_rotated |= rotate(
                app,
                &mut self.sms_access_key_secret_cipher,
                update.sms_access_key_secret,
            )?;
        }
        self.sms_registration =
            self.sms_enabled && update.sms_registration.unwrap_or(self.sms_registration);

        if clear_github {
            self.github_enabled = false;
            self.github_client_id.clear();
            self.github_client_secret_cipher = None;
        } else {
            self.github_enabled = update.github_enabled.unwrap_or(self.github_enabled);
            if let Some(id) = update.github_client_id {
                let id = id.trim();
                if id.len() > 256
                    || !id
                        .bytes()
                        .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.'))
                {
                    return Err(ApiError::bad("GitHub Client ID 格式无效"));
                }
                self.github_client_id = id.into();
            }
            github_rotated = rotate(
                app,
                &mut self.github_client_secret_cipher,
                update.github_client_secret,
            )?;
        }
        self.github_registration = self.github_enabled
            && update
                .github_registration
                .unwrap_or(self.github_registration);
        self.version += 1;
        Ok(json!({
            "before": before, "after": self.flags(),
            "clear_sms": clear_sms, "clear_github": clear_github,
            "sms_rotated": sms_rotated, "github_rotated": github_rotated
        }))
    }
}

#[utoipa::path(
    get, path = "/api/v1/system/quick-login",
    responses((status = 200, body = QuickConfig), (status = "default", body = Failure))
)]
async fn quick_settings(State(app): State<App>, user: User) -> Result<Json<QuickConfig>, ApiError> {
    let saved: Stored = sqlx::query_as(
        "SELECT * FROM quick_login_settings WHERE singleton
         AND EXISTS (SELECT FROM users WHERE id=$1 AND active AND is_admin)",
    )
    .bind(user.id)
    .fetch_optional(&app.db)
    .await?
    .ok_or_else(denied)?;
    Ok(Json(saved.view(&app)))
}

#[utoipa::path(
    put, path = "/api/v1/system/quick-login", request_body = QuickUpdate,
    responses((status = 200, body = QuickConfig), (status = "default", body = Failure))
)]
async fn save_quick_settings(
    State(app): State<App>,
    user: User,
    Json(update): Json<QuickUpdate>,
) -> Result<Json<QuickConfig>, ApiError> {
    let mut tx = app.db.begin().await?;
    // Take locks in the same order as login and binding: configuration, then account.
    let mut saved: Stored = sqlx::query_as(
        "SELECT * FROM quick_login_settings WHERE singleton
         AND EXISTS (SELECT FROM users WHERE id=$1 AND active AND is_admin) FOR UPDATE",
    )
    .bind(user.id)
    .fetch_optional(&mut *tx)
    .await?
    .ok_or_else(denied)?;
    sqlx::query("SELECT id FROM users WHERE id=$1 AND active AND is_admin FOR SHARE")
        .bind(user.id)
        .fetch_optional(&mut *tx)
        .await?
        .ok_or_else(denied)?;
    if update.version != saved.version {
        return Err(ApiError::conflict("快捷登录设置已更新，请刷新后重试"));
    }
    let detail = saved.apply(&app, update)?;
    let view = saved.view(&app);
    if view.sms_enabled && !view.sms_configured {
        return Err(ApiError::bad(
            "请先完整配置短信签名、模板、验证码变量与访问凭据",
        ));
    }
    if view.github_enabled && !view.github_configured {
        return Err(ApiError::bad("请先完整配置 GitHub OAuth 客户端"));
    }
    sqlx::query(
        "UPDATE quick_login_settings SET version=$1, sms_enabled=$2, sms_registration=$3,
            sms_sign_name=$4, sms_template_code=$5, sms_code_param=$6,
            sms_access_key_id_cipher=$7, sms_access_key_secret_cipher=$8,
            github_enabled=$9, github_registration=$10, github_client_id=$11,
            github_client_secret_cipher=$12, updated_at=now()
         WHERE singleton",
    )
    .bind(saved.version)
    .bind(saved.sms_enabled)
    .bind(saved.sms_registration)
    .bind(saved.sms_sign_name)
    .bind(saved.sms_template_code)
    .bind(saved.sms_code_param)
    .bind(saved.sms_access_key_id_cipher)
    .bind(saved.sms_access_key_secret_cipher)
    .bind(saved.github_enabled)
    .bind(saved.github_registration)
    .bind(saved.github_client_id)
    .bind(saved.github_client_secret_cipher)
    .execute(&mut *tx)
    .await?;
    auth::account_audit_detail(&mut tx, user.id, "system.quick_login.changed", detail).await?;
    tx.commit().await?;
    Ok(Json(view))
}

pub(super) fn routes() -> Router<App> {
    Router::new().route(
        "/system/quick-login",
        get(quick_settings).put(save_quick_settings),
    )
}

pub(super) fn openapi() -> utoipa::openapi::OpenApi {
    use utoipa::OpenApi;
    #[derive(OpenApi)]
    #[openapi(
        paths(quick_settings, save_quick_settings),
        components(schemas(QuickConfig, QuickUpdate))
    )]
    struct Doc;
    Doc::openapi()
}
