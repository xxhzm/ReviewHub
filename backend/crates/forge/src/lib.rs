//! Repository integration and verified, normalized Git events.
use anyhow::Result;
use foundation::App;
use serde::{Deserialize, Serialize};
use uuid::Uuid;

#[derive(Clone, Debug, Serialize, Deserialize, Default)]
pub struct Event {
    pub kind: String,
    pub number: Option<i64>,
    pub branch: String,
    pub before: String,
    pub after: String,
    pub actor_id: String,
    pub comment_id: Option<String>,
    pub body: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Pull {
    pub number: i64,
    pub head: String,
    pub base: String,
    pub source: String,
    pub target: String,
    pub author_id: String,
    pub state: String,
    pub commits: Vec<String>,
    pub url: String,
}

pub async fn event(app: &App, rid: Uuid, delivery_id: Uuid) -> Result<Event> {
    let encrypted: String = sqlx::query_scalar(
        "SELECT event_cipher FROM deliveries WHERE repo_id=$1 AND id=$2 AND accepted",
    )
    .bind(rid)
    .bind(delivery_id)
    .fetch_one(&app.db)
    .await?;
    Ok(serde_json::from_str(
        &app.open(&encrypted)
            .map_err(|_| anyhow::anyhow!("事件密钥不可用"))?,
    )?)
}

mod gogs;
mod provider;

/// Determine the reporting boundary from the stored platform, never the event payload.
pub fn local_only(name: &str) -> Result<bool> {
    provider::Provider::parse(name)
        .map(provider::Provider::local_only)
        .ok_or_else(|| anyhow::anyhow!("未知 Git 平台"))
}
mod publish;
mod remote;
mod snapshot;
pub use publish::{comment, status};
pub use snapshot::{commits, diff, native_merge, open_pulls, pull};

mod api;
mod events;
mod install;
pub use api::{openapi, routes};
pub use events::hooks;

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn routes_and_docs_include_callback_and_management() {
        let _app = axum::Router::<App>::new()
            .nest("/api/v1", routes())
            .merge(hooks());
        let doc = serde_json::to_value(openapi()).unwrap();
        for path in [
            "/api/v1/repos",
            "/api/v1/git-providers",
            "/api/v1/repos/{rid}/hook/test",
            "/api/v1/repos/{rid}/deliveries/{did}/replay",
            "/hooks/{provider}/{endpointId}",
        ] {
            assert!(doc["paths"][path].is_object(), "{path}");
        }
    }
}
