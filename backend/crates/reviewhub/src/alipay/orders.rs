use super::*;

#[derive(Serialize, ToSchema, sqlx::FromRow)]
pub(super) struct AlipayOrder {
    pub id: Uuid,
    pub space_id: Uuid,
    pub out_trade_no: String,
    pub kind: String,
    pub subject: String,
    pub amount_fen: i64,
    pub status: String,
    pub created_at: DateTime<Utc>,
    pub paid_at: Option<DateTime<Utc>>,
    pub trade_no: Option<String>,
}

fn legacy_audience() -> String {
    "enterprise".into()
}

#[derive(Deserialize, Serialize)]
pub(super) struct Plan {
    // Pre-migration order snapshots only ever contained enterprise plans.
    #[serde(default = "legacy_audience")]
    pub audience: String,
    pub id: Uuid,
    pub name: String,
    pub description: String,
    pub price_fen: i64,
    pub days: i32,
    pub repo_limit: i32,
    pub member_limit: i32,
    pub allow_byok: bool,
    pub billing_mode: String,
    pub enabled: bool,
    pub version: i64,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

#[derive(sqlx::FromRow)]
pub(super) struct Stored {
    #[sqlx(flatten)]
    pub order: AlipayOrder,
    pub sandbox: bool,
    pub app_id: String,
    pub seller_id: String,
    pub private_cipher: Option<String>,
    pub public_cipher: String,
    pub plan_snapshot: Option<sqlx::types::Json<Plan>>,
    config_version: i64,
}

#[derive(sqlx::FromRow)]
pub(super) struct Company {
    pub status: String,
    pub balance_fen: i64,
    plan_id: Option<Uuid>,
    expires_at: Option<DateTime<Utc>>,
    repo_limit: i32,
    member_limit: i32,
    allow_byok: bool,
    billing_mode: String,
}

impl Company {
    pub async fn lock(db: &mut PgConnection, sid: Uuid) -> Result<Self> {
        sqlx::query_as("SELECT * FROM saas_companies WHERE space_id=$1 FOR UPDATE")
            .bind(sid)
            .fetch_optional(db)
            .await?
            .ok_or_else(|| Error::not_found("空间不存在"))
    }

    pub fn accepts(&self, plan: &Plan) -> bool {
        matches!(
            (self.status.as_str(), plan.audience.as_str()),
            ("personal", "personal") | ("active", "enterprise")
        )
    }

    pub fn compatible(&self, p: &Plan, now: DateTime<Utc>) -> bool {
        self.expires_at.is_none_or(|e| e <= now)
            || (self.plan_id == Some(p.id)
                && self.repo_limit == p.repo_limit
                && self.member_limit == p.member_limit
                && self.allow_byok == p.allow_byok
                && self.billing_mode == p.billing_mode)
    }
}

#[derive(Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub(super) struct AlipayPurchase {
    kind: String,
    request_id: Uuid,
    plan_id: Option<Uuid>,
    plan_version: Option<i64>,
    amount_fen: Option<i64>,
}

#[derive(Serialize, ToSchema)]
pub(super) struct AlipayCheckout {
    order: AlipayOrder,
    pay_url: Option<String>,
}

impl AlipayPurchase {
    fn validate(&self) -> Result<()> {
        match (
            &*self.kind,
            self.amount_fen,
            self.plan_id,
            self.plan_version,
        ) {
            ("topup", Some(1..=100000000), None, None) | ("package", None, Some(_), Some(1..)) => {
                Ok(())
            }
            _ => Err(Error::bad("请指定套餐及版本或有效的充值金额（整数分）")),
        }
    }

    fn matches(&self, existing: &Stored) -> bool {
        let plan = existing.plan_snapshot.as_deref();
        self.kind == existing.order.kind
            && plan.map(|p| p.id) == self.plan_id
            && plan.map(|p| p.version) == self.plan_version
            && self
                .amount_fen
                .is_none_or(|a| a == existing.order.amount_fen)
    }

    async fn price(
        &self,
        db: &mut PgConnection,
        company: &Company,
    ) -> Result<(String, i64, Option<sqlx::types::Json<Plan>>)> {
        if let Some(amount) = self.amount_fen {
            let subject = if company.status == "personal" {
                "ReviewHub 个人余额充值"
            } else {
                "ReviewHub 企业余额充值"
            };
            return Ok((subject.into(), amount, None));
        }
        let plan: sqlx::types::Json<Plan> = sqlx::query_scalar(
            "SELECT to_jsonb(p) FROM saas_plans p WHERE id=$1 AND version=$2 AND enabled FOR SHARE",
        )
        .bind(self.plan_id)
        .bind(self.plan_version)
        .fetch_optional(&mut *db)
        .await?
        .ok_or_else(|| Error::conflict("套餐已下架或版本已变更，请刷新"))?;
        if !company.accepts(&plan) {
            return Err(Error::forbidden("套餐类型与当前空间不匹配"));
        }
        let now = sqlx::query_scalar("SELECT clock_timestamp()")
            .fetch_one(db)
            .await?;
        if !company.compatible(&plan, now) {
            return Err(Error::conflict(
                "有效期内只能续购权益不变的同一套餐，请联系管理员",
            ));
        }
        Ok((
            format!(
                "ReviewHub {}套餐（{}天）",
                if plan.audience == "personal" {
                    "个人"
                } else {
                    "企业"
                },
                plan.days
            ),
            plan.price_fen,
            Some(plan),
        ))
    }
}

#[utoipa::path(post,path="/api/v1/companies/{sid}/orders",operation_id="createAlipayOrder",params(("sid"=Uuid,Path)),
    request_body=AlipayPurchase,security(("reviewhubSession"=[])),
    responses((status=200,body=AlipayCheckout),(status=409,description="套餐或请求冲突")))]
pub(super) async fn create(
    State(app): State<App>,
    user: User,
    Path(sid): Path<Uuid>,
    Json(input): Json<AlipayPurchase>,
) -> Result<Json<AlipayCheckout>> {
    input.validate()?;
    let mut tx = app.db.begin().await?;
    authorize(&mut tx, &user, Access::Buy(sid)).await?;
    let live: bool =
        sqlx::query_scalar("SELECT enabled FROM saas_settings WHERE singleton FOR SHARE")
            .fetch_one(&mut *tx)
            .await?;
    let config = settings::current(&mut tx, &app).await?;
    // Serialize with retries, other payments, quota changes and manual grants.
    let company = Company::lock(&mut tx, sid).await?;
    let enabled =
        live && config.enabled && matches!(company.status.as_str(), "active" | "personal");
    let existing: Option<Stored> = sqlx::query_as(
        "SELECT * FROM saas_orders WHERE sandbox=$1 AND space_id=$2 AND request_id=$3",
    )
    .bind(sandbox(&app))
    .bind(sid)
    .bind(input.request_id)
    .fetch_optional(&mut *tx)
    .await?;
    let stored = if let Some(order) = existing {
        if !input.matches(&order) {
            return Err(Error::conflict("请求编号已用于其他订单"));
        }
        order
    } else {
        if !enabled {
            return Err(Error::forbidden("当前空间暂不可支付"));
        }
        let (subject, amount, plan) = input.price(&mut tx, &company).await?;
        let order: Stored = sqlx::query_as(
            "INSERT INTO saas_orders
            (space_id,created_by,request_id,out_trade_no,sandbox,config_version,app_id,seller_id,
             private_cipher,public_cipher,kind,plan_snapshot,subject,amount_fen)
            VALUES($1,$2,$3,$4,$5,$6,$7,$8,$9,$10,$11,$12,$13,$14) RETURNING *",
        )
        .bind(sid)
        .bind(user.id)
        .bind(input.request_id)
        .bind(Uuid::new_v4().simple().to_string())
        .bind(sandbox(&app))
        .bind(config.version)
        .bind(config.app_id)
        .bind(config.seller_id)
        .bind(config.private_cipher)
        .bind(config.public_cipher)
        .bind(input.kind)
        .bind(plan)
        .bind(subject)
        .bind(amount)
        .fetch_one(&mut *tx)
        .await?;
        audit(
            &mut tx,
            sid,
            None,
            Some(user.id),
            "alipay.created",
            json!({"order_id":order.order.id,"amount_fen":amount,"sandbox":sandbox(&app)}),
        )
        .await?;
        order
    };
    let payable =
        enabled && stored.order.status == "pending" && config.version == stored.config_version;
    tx.commit().await?;
    let pay_url = if payable {
        Some(protocol::checkout(&app, &stored).await?)
    } else {
        None
    };
    Ok(Json(AlipayCheckout {
        order: stored.order,
        pay_url,
    }))
}

#[derive(Deserialize)]
pub(super) struct Filters {
    page: Option<i64>,
    page_size: Option<i64>,
    status: Option<String>,
    space_id: Option<Uuid>,
}

#[derive(Serialize, ToSchema)]
pub(super) struct AlipayOrders {
    items: Vec<AlipayOrder>,
    total: i64,
    #[serde(skip_serializing_if = "Option::is_none")]
    payment_enabled: Option<bool>,
    sandbox: bool,
}

async fn page(app: App, user: User, sid: Option<Uuid>, p: Filters) -> Result<Json<AlipayOrders>> {
    let mut tx = app.db.begin().await?;
    sqlx::query("SET TRANSACTION ISOLATION LEVEL REPEATABLE READ")
        .execute(&mut *tx)
        .await?;
    authorize(&mut tx, &user, sid.map_or(Access::System, Access::Read)).await?;
    let payment_enabled = if let Some(id) = sid {
        Some(
            sqlx::query_scalar(
                "SELECT c.status IN ('active','personal') AND s.enabled AND a.enabled
            FROM saas_companies c CROSS JOIN saas_settings s CROSS JOIN saas_alipay a
            WHERE c.space_id=$1 AND a.sandbox=$2",
            )
            .bind(id)
            .bind(sandbox(&app))
            .fetch_optional(&mut *tx)
            .await?
            .ok_or_else(|| Error::not_found("空间不存在"))?,
        )
    } else {
        None
    };
    let size = p.page_size.unwrap_or(20).clamp(1, 100);
    let offset = (p.page.unwrap_or(1).clamp(1, 1_000_000) - 1) * size;
    let status = p.status.filter(|s| !s.is_empty());
    if let Some(s) = status.as_deref()
        && !matches!(s, "pending" | "closed" | "review" | "paid")
    {
        return Err(Error::bad("无效订单状态"));
    }
    let scope = sid.or(p.space_id);
    let total = sqlx::query_scalar(
        "SELECT count(*) FROM saas_orders WHERE sandbox=$1
        AND ($2::uuid IS NULL OR space_id=$2) AND ($3::text IS NULL OR status=$3)",
    )
    .bind(sandbox(&app))
    .bind(scope)
    .bind(&status)
    .fetch_one(&mut *tx)
    .await?;
    let items = sqlx::query_as(
        "SELECT id,space_id,out_trade_no,kind,subject,amount_fen,status,created_at,paid_at,trade_no
        FROM saas_orders WHERE sandbox=$1 AND ($2::uuid IS NULL OR space_id=$2)
        AND ($3::text IS NULL OR status=$3) ORDER BY created_at DESC,id DESC LIMIT $4 OFFSET $5",
    )
    .bind(sandbox(&app))
    .bind(scope)
    .bind(status)
    .bind(size)
    .bind(offset)
    .fetch_all(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(Json(AlipayOrders {
        items,
        total,
        payment_enabled,
        sandbox: sandbox(&app),
    }))
}

#[utoipa::path(get,path="/api/v1/companies/{sid}/orders",operation_id="listAlipayOrders",security(("reviewhubSession"=[])),
    params(("sid"=Uuid,Path),("page"=Option<i64>,Query),("page_size"=Option<i64>,Query)),
    responses((status=200,body=AlipayOrders)))]
pub(super) async fn list(
    State(app): State<App>,
    user: User,
    Path(sid): Path<Uuid>,
    Query(p): Query<Filters>,
) -> Result<Json<AlipayOrders>> {
    page(app, user, Some(sid), p).await
}

#[utoipa::path(get,path="/api/v1/system/orders",operation_id="systemAlipayOrders",security(("reviewhubSession"=[])),
    params(("space_id"=Option<Uuid>,Query),("status"=Option<String>,Query),("page"=Option<i64>,Query),("page_size"=Option<i64>,Query)),
    responses((status=200,body=AlipayOrders)))]
pub(super) async fn system(
    State(app): State<App>,
    user: User,
    Query(p): Query<Filters>,
) -> Result<Json<AlipayOrders>> {
    page(app, user, None, p).await
}
