use super::{
    orders::{AlipayOrder, Company, Stored},
    protocol::{Notice, Trade, fen},
    *,
};
use axum::Form;

#[utoipa::path(post,path="/api/v1/payments/alipay/notify",operation_id="notifyAlipay",
    request_body(content=Object,content_type="application/x-www-form-urlencoded"),
    responses((status=200,description="提交后返回 success，未接受返回 failure",body=String,content_type="text/plain")))]
pub(super) async fn notify(
    State(app): State<App>,
    Form(fields): Form<Vec<(String, String)>>,
) -> &'static str {
    match ingest(&app, fields).await {
        Ok(()) => "success",
        Err(_) => "failure",
    }
}

async fn ingest(app: &App, fields: Vec<(String, String)>) -> Result<()> {
    let invalid = || Error::bad("无效支付通知");
    let notice = Notice::parse(fields).ok_or_else(invalid)?;
    let (id, sid, key): (Uuid, Uuid, String) = sqlx::query_as(
        "SELECT id,space_id,public_cipher FROM saas_orders WHERE sandbox=$1 AND out_trade_no=$2",
    )
    .bind(sandbox(app))
    .bind(notice.number().ok_or_else(invalid)?)
    .fetch_optional(&app.db)
    .await?
    .ok_or_else(invalid)?;
    let trade = notice.authenticate(&app.open(&key)?)?;
    settle(app, None, sid, id, trade).await?;
    Ok(())
}

#[utoipa::path(post,path="/api/v1/companies/{sid}/orders/{id}/sync",operation_id="syncAlipayOrder",
    security(("reviewhubSession"=[])),params(("sid"=Uuid,Path),("id"=Uuid,Path)),
    responses((status=200,body=AlipayOrder),(status=503,description="网关未返回可信查询结果")))]
pub(super) async fn sync(
    State(app): State<App>,
    user: User,
    Path((sid, id)): Path<(Uuid, Uuid)>,
) -> Result<Json<AlipayOrder>> {
    let mut tx = app.db.begin().await?;
    authorize(&mut tx, &user, Access::Sync(sid)).await?;
    let stored: Stored =
        sqlx::query_as("SELECT * FROM saas_orders WHERE sandbox=$1 AND space_id=$2 AND id=$3")
            .bind(sandbox(&app))
            .bind(sid)
            .bind(id)
            .fetch_optional(&mut *tx)
            .await?
            .ok_or_else(|| Error::not_found("订单不存在"))?;
    tx.commit().await?;
    if stored.order.status != "pending" {
        return Ok(Json(stored.order));
    }
    // Do not hold database connections or locks during a network request.
    let trade = protocol::query(&app, &stored).await?;
    Ok(Json(settle(&app, Some(&user), sid, id, trade).await?))
}

enum Decision {
    Ignore,
    Wait,
    Close,
    Pay,
    Review(&'static str),
    // Verified ownership and an unclaimed trade, but automatic posting
    // would be unsafe. Keep the trade linked for manual reconciliation.
    ReviewTrade(&'static str),
}

async fn decide(
    db: &mut PgConnection,
    stored: &Stored,
    company: &Company,
    trade: &Trade,
    now: DateTime<Utc>,
) -> Result<Decision> {
    use Decision::*;
    let o = &stored.order;
    if o.status == "review" {
        return Ok(Ignore);
    }
    if trade.out_trade_no != o.out_trade_no
        || trade.app_id.as_ref().is_some_and(|s| s != &stored.app_id)
        || trade
            .passback_params
            .as_ref()
            .is_some_and(|s| s != &protocol::passback(stored))
        || trade
            .seller_id
            .as_ref()
            .is_some_and(|s| s != &stored.seller_id)
    {
        return Ok(Review("merchant_or_order"));
    }
    if !(1..=64).contains(&trade.trade_no.len())
        || !trade
            .trade_no
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"-_".contains(&b))
        || o.trade_no.as_ref().is_some_and(|t| t != &trade.trade_no)
    {
        return Ok(Review("trade_number"));
    }
    // Serialize a transaction number across companies. The unique index is
    // the backstop, the separate read after locking can see the winner.
    sqlx::query("SELECT pg_advisory_xact_lock(hashtextextended($1, 11))")
        .bind(&trade.trade_no)
        .execute(&mut *db)
        .await?;
    let claimed: bool = sqlx::query_scalar(
        "SELECT EXISTS(SELECT FROM saas_orders
        WHERE sandbox=$3 AND id<>$1 AND trade_no=$2)",
    )
    .bind(o.id)
    .bind(&trade.trade_no)
    .bind(stored.sandbox)
    .fetch_one(&mut *db)
    .await?;
    if claimed {
        return Ok(Review("duplicate_trade"));
    }
    if fen(&trade.total_amount) != Some(o.amount_fen) {
        return Ok(ReviewTrade("amount"));
    }
    match (trade.trade_status.as_str(), o.status.as_str()) {
        ("WAIT_BUYER_PAY", "pending") if o.trade_no.is_none() => return Ok(Wait),
        ("WAIT_BUYER_PAY", _)
        | ("TRADE_CLOSED", "closed")
        | ("TRADE_SUCCESS" | "TRADE_FINISHED", "paid") => return Ok(Ignore),
        ("TRADE_CLOSED", "pending") => return Ok(Close),
        ("TRADE_SUCCESS" | "TRADE_FINISHED", "pending") => {}
        _ => return Ok(ReviewTrade("status")),
    }
    if !matches!(company.status.as_str(), "active" | "personal") {
        return Ok(ReviewTrade("inactive"));
    }
    if let Some(plan) = stored.plan_snapshot.as_deref() {
        if !company.accepts(plan)
            || plan.price_fen != o.amount_fen
            || !company.compatible(plan, now)
        {
            return Ok(ReviewTrade("entitlements"));
        }
    } else if company.balance_fen + o.amount_fen > 9_000_000_000_000 {
        return Ok(ReviewTrade("balance_limit"));
    }
    let posted: bool = sqlx::query_scalar(
        "SELECT EXISTS(SELECT FROM saas_ledger WHERE
        space_id=$1 AND kind=$2 AND reference=$3)",
    )
    .bind(o.space_id)
    .bind(&o.kind)
    .bind(&o.out_trade_no)
    .fetch_one(db)
    .await?;
    if posted {
        return Ok(ReviewTrade("existing_post"));
    }
    Ok(Pay)
}

async fn grant(db: &mut PgConnection, stored: &Stored, now: DateTime<Utc>) -> Result<()> {
    let o = &stored.order;
    let mut detail = json!({"order_id":o.id,"amount_fen":o.amount_fen,"source":"alipay","sandbox":stored.sandbox});
    let delta = if let Some(p) = stored.plan_snapshot.as_deref() {
        let until: DateTime<Utc> = sqlx::query_scalar(
            "UPDATE saas_companies SET
            plan_id=$2,plan_name=$3,repo_limit=$4,member_limit=$5,allow_byok=$6,billing_mode=$7,
            expires_at=greatest(expires_at,$8::timestamptz)+$9::int*interval '24 hours',
            version=version+1,updated_at=$8 WHERE space_id=$1 RETURNING expires_at",
        )
        .bind(o.space_id)
        .bind(p.id)
        .bind(&p.name)
        .bind(p.repo_limit)
        .bind(p.member_limit)
        .bind(p.allow_byok)
        .bind(&p.billing_mode)
        .bind(now)
        .bind(p.days)
        .fetch_one(&mut *db)
        .await?;
        detail["plan_id"] = json!(p.id);
        detail["plan_version"] = json!(p.version);
        detail["expires_at"] = json!(until);
        0
    } else {
        o.amount_fen
    };
    let posted: bool = sqlx::query_scalar("SELECT saas_post($1,$2,$3,$4,$5)")
        .bind(o.space_id)
        .bind(&o.kind)
        .bind(&o.out_trade_no)
        .bind(delta)
        .bind(detail)
        .fetch_one(db)
        .await?;
    if !posted {
        return Err(Error::conflict("订单流水冲突"));
    }
    Ok(())
}

async fn settle(
    app: &App,
    user: Option<&User>,
    sid: Uuid,
    id: Uuid,
    trade: Trade,
) -> Result<AlipayOrder> {
    let mut tx = app.db.begin().await?;
    if let Some(u) = user {
        authorize(&mut tx, u, Access::Sync(sid)).await?
    }
    let company = Company::lock(&mut tx, sid).await?;
    let stored: Stored = sqlx::query_as(
        "SELECT * FROM saas_orders WHERE sandbox=$1 AND space_id=$2 AND id=$3 FOR UPDATE",
    )
    .bind(sandbox(app))
    .bind(sid)
    .bind(id)
    .fetch_one(&mut *tx)
    .await?;
    let now = sqlx::query_scalar("SELECT clock_timestamp()")
        .fetch_one(&mut *tx)
        .await?;
    let decision = decide(&mut tx, &stored, &company, &trade, now).await?;
    let (status, reason, number) = match decision {
        Decision::Ignore => {
            tx.commit().await?;
            return Ok(stored.order);
        }
        Decision::Review(reason) => ("review", Some(reason), None),
        Decision::ReviewTrade(reason) => ("review", Some(reason), Some(&trade.trade_no)),
        Decision::Wait => ("pending", None, Some(&trade.trade_no)),
        Decision::Close => ("closed", None, Some(&trade.trade_no)),
        Decision::Pay => {
            grant(&mut tx, &stored, now).await?;
            ("paid", None, Some(&trade.trade_no))
        }
    };
    let order: AlipayOrder = sqlx::query_as(
        "UPDATE saas_orders SET status=$2,
        trade_no=coalesce(trade_no,$3),paid_at=CASE WHEN $2='paid' THEN $4 ELSE paid_at END,
        private_cipher=CASE WHEN $2='pending' THEN private_cipher END WHERE id=$1 RETURNING *",
    )
    .bind(id)
    .bind(status)
    .bind(number)
    .bind(now)
    .fetch_one(&mut *tx)
    .await?;
    let source = if user.is_some() { "query" } else { "notify" };
    audit(
        &mut tx,
        sid,
        None,
        user.map(|u| u.id),
        &format!("alipay.{status}"),
        json!({"order_id":id,"amount_fen":order.amount_fen,"source":source,
               "sandbox":sandbox(app),"reason":reason}),
    )
    .await?;
    tx.commit().await?;
    Ok(order)
}
