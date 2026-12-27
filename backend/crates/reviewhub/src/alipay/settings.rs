use super::*;

#[derive(Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub(super) struct AlipayUpdate {
    version: i64,
    enabled: Option<bool>,
    sandbox: Option<bool>,
    app_id: Option<String>,
    seller_id: Option<String>,
    #[schema(write_only)]
    app_private_key: Option<String>,
    #[schema(write_only)]
    alipay_public_key: Option<String>,
    clear: Option<bool>,
}

#[derive(Serialize, ToSchema)]
pub(super) struct AlipaySettings {
    enabled: bool,
    configured: bool,
    sandbox: bool,
    version: i64,
    app_id: String,
    seller_id: String,
    notify_url: String,
    return_url: String,
}

#[derive(sqlx::FromRow)]
pub(super) struct Config {
    pub enabled: bool,
    pub version: i64,
    pub app_id: String,
    pub seller_id: String,
    pub private_cipher: Option<String>,
    pub public_cipher: Option<String>,
}

impl Config {
    fn view(self, app: &App) -> AlipaySettings {
        let configured = self
            .private_cipher
            .as_deref()
            .is_some_and(|s| app.open(s).is_ok())
            && self
                .public_cipher
                .as_deref()
                .is_some_and(|s| app.open(s).is_ok())
            && !self.app_id.is_empty()
            && !self.seller_id.is_empty();
        AlipaySettings {
            enabled: self.enabled,
            configured,
            sandbox: sandbox(app),
            version: self.version,
            app_id: self.app_id,
            seller_id: self.seller_id,
            notify_url: format!("{}{NOTIFY}", app.public_url),
            return_url: format!("{}/company", app.public_url),
        }
    }
}

pub(super) async fn current(db: &mut PgConnection, app: &App) -> Result<Config> {
    Ok(
        sqlx::query_as("SELECT * FROM saas_alipay WHERE sandbox=$1 FOR SHARE")
            .bind(sandbox(app))
            .fetch_one(db)
            .await?,
    )
}

#[utoipa::path(get,path="/api/v1/system/alipay",operation_id="getAlipay",security(("reviewhubSession"=[])),
    responses((status=200,body=AlipaySettings),(status=403,description="需要系统管理员权限")))]
pub(super) async fn read(State(app): State<App>, user: User) -> Result<Json<AlipaySettings>> {
    let mut tx = app.db.begin().await?;
    authorize(&mut tx, &user, Access::System).await?;
    let view = current(&mut tx, &app).await?.view(&app);
    tx.commit().await?;
    Ok(Json(view))
}

fn rotate(app: &App, cipher: &mut Option<String>, input: Option<String>) -> Result<bool> {
    let Some(key) = input.filter(|k| !k.trim().is_empty()) else {
        return Ok(false);
    };
    if key.len() > 8192 {
        return Err(Error::bad("密钥过长"));
    }
    *cipher = Some(app.seal(key.trim())?);
    Ok(true)
}

#[utoipa::path(put,path="/api/v1/system/alipay",operation_id="updateAlipay",security(("reviewhubSession"=[])),
    request_body=AlipayUpdate, responses((status=200,body=AlipaySettings),(status=409,description="版本冲突")))]
pub(super) async fn update(
    State(app): State<App>,
    user: User,
    Json(input): Json<AlipayUpdate>,
) -> Result<Json<AlipaySettings>> {
    let mut tx = app.db.begin().await?;
    authorize(&mut tx, &user, Access::System).await?;
    let mut config: Config =
        sqlx::query_as("SELECT * FROM saas_alipay WHERE sandbox=$1 FOR UPDATE")
            .bind(sandbox(&app))
            .fetch_one(&mut *tx)
            .await?;
    if config.version != input.version {
        return Err(Error::conflict("配置已变更，请刷新"));
    }
    if input.sandbox.is_some_and(|s| s != sandbox(&app)) {
        return Err(Error::bad("演示环境仅允许沙箱，生产环境仅允许正式收款"));
    }
    let clear = input.clear.unwrap_or(false);
    let mut changed = false;
    if clear {
        config.enabled = false;
        config.app_id.clear();
        config.seller_id.clear();
        config.private_cipher = None;
        config.public_cipher = None;
    } else {
        config.enabled = input.enabled.unwrap_or(config.enabled);
        config.app_id = input.app_id.unwrap_or(config.app_id).trim().to_owned();
        config.seller_id = input
            .seller_id
            .unwrap_or(config.seller_id)
            .trim()
            .to_owned();
        let valid_id =
            |s: &str| (1..=32).contains(&s.len()) && s.bytes().all(|b| b.is_ascii_digit());
        if (!config.app_id.is_empty() && !valid_id(&config.app_id))
            || (!config.seller_id.is_empty() && !valid_id(&config.seller_id))
        {
            return Err(Error::bad("应用和商户标识应为数字"));
        }
        changed |= rotate(&app, &mut config.private_cipher, input.app_private_key)?;
        changed |= rotate(&app, &mut config.public_cipher, input.alipay_public_key)?;
        if config.enabled && (config.app_id.is_empty() || config.seller_id.is_empty()) {
            return Err(Error::bad("请填写应用和商户标识"));
        }
        if changed || config.enabled {
            let (Some(private), Some(public)) = (&config.private_cipher, &config.public_cipher)
            else {
                return Err(Error::bad("请同时配置应用私钥和支付宝公钥"));
            };
            protocol::validate_keys(app.open(private)?, app.open(public)?).await?;
        }
    }
    config.version = sqlx::query_scalar(
        "UPDATE saas_alipay SET enabled=$2,app_id=$3,seller_id=$4,
        private_cipher=$5,public_cipher=$6,version=version+1 WHERE sandbox=$1 RETURNING version",
    )
    .bind(sandbox(&app))
    .bind(config.enabled)
    .bind(&config.app_id)
    .bind(&config.seller_id)
    .bind(&config.private_cipher)
    .bind(&config.public_cipher)
    .fetch_one(&mut *tx)
    .await?;
    let personal =
        sqlx::query_scalar("SELECT id FROM spaces WHERE kind='personal' AND owner_id=$1")
            .bind(user.id)
            .fetch_one(&mut *tx)
            .await?;
    audit(
        &mut tx,
        personal,
        None,
        Some(user.id),
        "system.alipay.changed",
        json!({
            "enabled":config.enabled, "sandbox":sandbox(&app), "version":config.version,
            "rotated":changed, "cleared":clear,
        }),
    )
    .await?;
    tx.commit().await?;
    Ok(Json(config.view(&app)))
}
