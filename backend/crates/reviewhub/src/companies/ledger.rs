use super::*;

#[derive(Serialize, FromRow, ToSchema)]
pub(super) struct LedgerEntry {
    id: Uuid,
    space_id: Uuid,
    kind: String,
    reference: String,
    amount_fen: i64,
    balance_fen: i64,
    detail: Value,
    created_at: DateTime<Utc>,
}

// Ledger JSON is append-only and may outlive its writer. Never forward
// freeform text, nested provider responses, prompts or unrecognized fields.
fn public_detail(detail: &mut Value) {
    let Some(values) = detail.as_object_mut() else {
        *detail = json!({});
        return;
    };
    values.retain(|key, value| match key.as_str() {
        "plan_id" | "order_id" | "model_id" | "run_id" | "out_trade_no" => {
            value.as_str().is_some_and(|s| Uuid::parse_str(s).is_ok())
        }
        "version" | "model_version" | "plan_version" | "repo_limit" | "member_limit" | "days"
        | "amount_fen" | "price_fen" | "unit_price_fen" => value.is_i64(),
        "source" => matches!(value.as_str(), Some("admin" | "alipay")),
        "status" | "previous_status" => matches!(
            value.as_str(),
            Some("draft" | "pending" | "active" | "rejected" | "suspended")
        ),
        "allow_byok" | "trial" | "sandbox" => value.is_boolean(),
        "billing_mode" => matches!(value.as_str(), Some("fixed" | "metered")),
        "expires_at" => value
            .as_str()
            .is_some_and(|s| DateTime::parse_from_rfc3339(s).is_ok()),
        _ => false,
    });
}

#[utoipa::path(get, path="/api/v1/companies/{sid}/ledger", operation_id="listCompanyLedger",
    params(("sid"=Uuid, Path), Page),
    responses((status=200, body=SaasPage<LedgerEntry>), (status=403, description="无空间账本访问权限")))]
pub(super) async fn entries(
    State(app): State<App>,
    user: User,
    Path(sid): Path<Uuid>,
    Query(page): Query<Page>,
) -> Result<Json<SaasPage<LedgerEntry>>, Error> {
    let mut tx = snapshot(&app).await?;
    sqlx::query(
        "SELECT s.id FROM spaces s JOIN users u ON u.id=$2 AND u.active
         LEFT JOIN memberships m ON m.space_id=s.id AND m.user_id=u.id AND m.active
         WHERE s.id=$1 AND ((s.kind='team' AND (u.is_admin OR m.role='admin'))
           OR (m.role='owner' AND s.owner_id=u.id AND NOT u.is_admin))",
    )
    .bind(sid)
    .bind(user.id)
    .fetch_optional(&mut *tx)
    .await?
    .ok_or_else(denied)?;
    let (limit, offset) = bounds(page.page, page.page_size);
    let total = sqlx::query_scalar("SELECT count(*) FROM saas_ledger WHERE space_id=$1")
        .bind(sid)
        .fetch_one(&mut *tx)
        .await?;
    let mut items: Vec<LedgerEntry> = sqlx::query_as(
        "SELECT id,space_id,kind,reference,amount_fen,balance_fen,detail,created_at
         FROM saas_ledger WHERE space_id=$1 ORDER BY created_at DESC,id DESC LIMIT $2 OFFSET $3",
    )
    .bind(sid)
    .bind(limit)
    .bind(offset)
    .fetch_all(&mut *tx)
    .await?;
    tx.commit().await?;
    for item in &mut items {
        // Orders use compact UUIDs, runs use hyphenated UUIDs, and manual
        // grants use the company version. Treat other freeform IDs as private.
        if Uuid::parse_str(&item.reference).is_err()
            && !item
                .reference
                .strip_prefix("admin:")
                .is_some_and(|v| v.parse::<u64>().is_ok())
        {
            item.reference = "[redacted]".into();
        }
        public_detail(&mut item.detail);
    }
    Ok(Json(SaasPage { items, total }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detail_only_contains_typed_public_fields() {
        let model = Uuid::new_v4();
        let mut detail = json!({
            "model_id":model, "trial":false, "model_version":5, "order_id":"invalid",
            "api_key":"private", "source":"private", "repo_limit":{"note":"private"},
            "prompt":"private", "more":[{"nested":"private"}]
        });
        public_detail(&mut detail);
        assert_eq!(
            detail,
            json!({"model_id":model, "trial":false, "model_version":5})
        );
        let mut list = json!(["private"]);
        public_detail(&mut list);
        assert_eq!(list, json!({}));
    }
}
