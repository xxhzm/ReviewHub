use super::{ApiError, App};
use chrono::{DateTime, Utc};

/// One bounded pass. Explicit revocation and one-time consumption are independent
/// of this housekeeping task. The scheduler owns the once-per-minute lease.
pub async fn purge_expired_identity_data(app: &App) -> Result<u64, ApiError> {
    let mut tx = app.db.begin().await?;
    sqlx::query("SET LOCAL statement_timeout = '1s'")
        .execute(&mut *tx)
        .await?;
    // Keep the policy stable across all batches. Use elapsed hours, even
    // when the database session's time zone observes daylight saving changes.
    let cutoff: DateTime<Utc> = sqlx::query_scalar(
        "SELECT now() - identity_retention_days * interval '24 hours'
         FROM system_settings WHERE singleton FOR SHARE",
    )
    .fetch_one(&mut *tx)
    .await?;
    let mut removed = 0;
    for (table, key) in [
        ("verification_tokens", "id"),
        ("sessions", "id"),
        ("oauth_states", "digest"),
        ("email_bind_challenges", "user_id"),
        ("sms_challenges", "id"),
        ("github_states", "digest"),
    ] {
        // Only static identifiers are interpolated. Skip rows in use, including
        // a verification token being replaced by a new challenge.
        let sql = format!(
            "WITH expired AS (
                SELECT {key} FROM {table}
                WHERE expires_at < $1 ORDER BY expires_at
                LIMIT 500 FOR UPDATE SKIP LOCKED
             )
             DELETE FROM {table} t USING expired e
             WHERE t.{key} = e.{key} AND t.expires_at < $1"
        );
        removed += sqlx::query(&sql)
            .bind(cutoff)
            .execute(&mut *tx)
            .await?
            .rows_affected();
    }
    tx.commit().await?;
    Ok(removed)
}
