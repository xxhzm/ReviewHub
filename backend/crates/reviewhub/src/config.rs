use anyhow::{Context, Result, ensure};
use foundation::App;
use redis::{ConnectionAddr, ConnectionInfo, RedisConnectionInfo};
use sqlx::{
    PgPool,
    postgres::{PgConnectOptions, PgPoolOptions},
};
use std::{env, time::Duration};
use url::Url;

fn required(key: &str) -> Result<String> {
    env::var(key)
        .ok()
        .filter(|v| !v.trim().is_empty())
        .with_context(|| format!("missing {key}"))
}
fn value(key: &str, default: &str) -> String {
    env::var(key).unwrap_or_else(|_| default.into())
}
fn number(key: &str, default: u32, min: u32, max: u32) -> Result<u32> {
    let n = value(key, &default.to_string())
        .parse::<u32>()
        .with_context(|| format!("invalid {key}"))?;
    ensure!((min..=max).contains(&n), "invalid {key}");
    Ok(n)
}
pub async fn database() -> Result<PgPool> {
    let opts = PgConnectOptions::new()
        .host(&value("DB_HOST", "postgres"))
        .port(number("DB_PORT", 5432, 1, 65535)? as u16)
        .username(&required("POSTGRES_USER")?)
        .database(&required("POSTGRES_DB")?)
        .password(&required("POSTGRES_PASSWORD")?);
    PgPoolOptions::new()
        .max_connections(number("DB_POOL_SIZE", 16, 4, 256)?)
        .acquire_timeout(Duration::from_secs(4))
        .connect_with(opts)
        .await
        .map_err(|_| anyhow::anyhow!("PostgreSQL unavailable"))
}
#[derive(Clone, Copy)]
pub struct Options {
    pub concurrency: usize,
    pub timeout: Duration,
    pub retries: i32,
    pub lease: i32,
}
impl Options {
    pub fn load() -> Result<Self> {
        let concurrency = number("WORKER_CONCURRENCY", 4, 1, 64)?;
        ensure!(
            number("DB_POOL_SIZE", 16, 4, 256)? >= 2 * concurrency + 2,
            "DB_POOL_SIZE must allow two connections per worker slot plus two"
        );
        Ok(Self {
            concurrency: concurrency as usize,
            timeout: Duration::from_secs(number("TASK_TIMEOUT_SECONDS", 120, 1, 3600)? as u64),
            retries: number("MAX_RETRIES", 3, 0, 3)? as i32,
            lease: 30,
        })
    }
}
fn url(key: &str, prod: bool) -> Result<()> {
    let url = Url::parse(&required(key)?).with_context(|| format!("invalid {key}"))?;
    ensure!(
        url.has_host()
            && (url.scheme() == "https" || (!prod && url.scheme() == "http"))
            && url.username().is_empty()
            && url.password().is_none()
            && url.query().is_none()
            && url.fragment().is_none(),
        "invalid {key}"
    );
    if prod {
        let host = url.host_str().unwrap_or_default().trim_end_matches('.');
        ensure!(
            !matches!(host, "gitea" | "mock-model" | "mailpit" | "web"),
            "demo endpoint forbidden in production"
        );
    }
    Ok(())
}
pub async fn app() -> Result<App> {
    let prod = match required("APP_PROFILE")?.as_str() {
        "prod" => true,
        "demo" => false,
        _ => anyhow::bail!("invalid APP_PROFILE"),
    };
    url("PUBLIC_BASE_URL", prod)?;
    if !value("HOOK_BASE_URL", "").is_empty() {
        url("HOOK_BASE_URL", prod)?;
    }
    ensure!(
        matches!(
            value("REGISTRATION_MODE", "invite").as_str(),
            "open" | "invite"
        ),
        "invalid REGISTRATION_MODE"
    );
    number("EXCEPTION_TTL_HOURS", 24, 1, 24)?;
    number("SMTP_PORT", 587, 1, 65535)?;
    let prefix = required("REDIS_KEY_PREFIX")?;
    ensure!(
        prefix.len() <= 96
            && prefix
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || b":_-".contains(&c)),
        "invalid REDIS_KEY_PREFIX"
    );
    if prod {
        for key in ["SMTP_HOST", "SMTP_USER", "SMTP_PASSWORD", "SMTP_FROM"] {
            required(key)?;
        }
        // SaaS deployments configure models separately in the admin console.
        // The legacy self-hosted fallback is optional but must be complete if set.
        let fallback = ["MODEL_BASE_URL", "MODEL_API_KEY", "MODEL_NAME"];
        if fallback.iter().any(|key| !value(key, "").trim().is_empty()) {
            for key in fallback {
                required(key)?;
            }
        }
        ensure!(
            !required("SMTP_HOST")?
                .trim_end_matches('.')
                .eq_ignore_ascii_case("mailpit")
                && !prefix.split(':').any(|s| s == "demo"),
            "demo configuration in production"
        );
    }
    if !value("MODEL_BASE_URL", "").is_empty() {
        url("MODEL_BASE_URL", prod)?;
    }
    let client = redis::Client::open(ConnectionInfo {
        addr: ConnectionAddr::Tcp(
            value("REDIS_HOST", "redis"),
            number("REDIS_PORT", 6379, 1, 65535)? as u16,
        ),
        redis: RedisConnectionInfo {
            password: Some(required("REDIS_PASSWORD")?),
            ..Default::default()
        },
    })?;
    let http = reqwest::Client::builder()
        .connect_timeout(Duration::from_secs(5))
        .timeout(Duration::from_secs(60))
        .redirect(reqwest::redirect::Policy::none())
        .user_agent("ReviewHub/0.1")
        .build()?;
    App::new(database().await?, client, http)
}
