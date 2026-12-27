mod alipay;
mod api;
mod companies;
mod config;
mod queue;

use anyhow::{Result, ensure};
use sqlx::{PgPool, migrate::Migrator};
use std::{env, time::Duration};
use tokio::{
    io::{AsyncBufReadExt, BufReader},
    signal::unix::{SignalKind, signal},
};
use tokio_util::sync::CancellationToken;

static MIGRATIONS: Migrator = sqlx::migrate!("../../migrations");

async fn migrate(db: &PgPool) -> Result<()> {
    MIGRATIONS.run(db).await?;
    let mut tx = db.begin().await?;
    sqlx::raw_sql(include_str!("runtime.sql"))
        .execute(&mut *tx)
        .await?;
    tx.commit().await?;
    Ok(())
}

async fn schema_ready(db: &PgPool) -> Result<bool> {
    let applied: Vec<(i64, Vec<u8>)> = sqlx::query_as(
        "SELECT version,checksum FROM _sqlx_migrations WHERE success ORDER BY version",
    )
    .fetch_all(db)
    .await?;
    Ok(applied
        .iter()
        .map(|(v, c)| (*v, c.as_slice()))
        .eq(MIGRATIONS
            .iter()
            .filter(|m| !m.migration_type.is_down_migration())
            .map(|m| (m.version, m.checksum.as_ref())))
        && sqlx::query_scalar::<_, bool>("SELECT count(*)=1 FROM rh_runtime")
            .fetch_one(db)
            .await?)
}
async fn paused(db: &PgPool) -> Result<bool> {
    Ok(
        sqlx::query_scalar("SELECT paused FROM rh_runtime WHERE singleton")
            .fetch_one(db)
            .await?,
    )
}

const HELP: &str = "reviewhub 0.1
  api                       serve HTTP and run the transactional outbox dispatcher
  worker                    consume Redis Streams
  migrate                   apply embedded PostgreSQL migrations
  init-admin EMAIL          create first administrator (read password from stdin)
  health                    check local HTTP readiness
  pause                     freeze business traffic and dispatch after restore
  resume --reconciled       enable after operator verification against Git
  openapi                   print OpenAPI JSON";
#[tokio::main]
async fn main() -> std::process::ExitCode {
    tracing_subscriber::fmt()
        .json()
        .with_writer(std::io::stderr)
        .with_env_filter("warn,reviewhub=info,sqlx=error,reqwest=error,redis=error")
        .init();
    match run().await {
        Ok(()) => std::process::ExitCode::SUCCESS,
        Err(e) => {
            if let Some(db) = e.downcast_ref::<sqlx::Error>() {
                tracing::error!(sqlstate=?db.as_database_error().and_then(|e|e.code()),"database unavailable or schema incompatible");
            } else if e.is::<sqlx::migrate::MigrateError>() {
                tracing::error!("migration failed, verify schema and embedded checksums");
            } else {
                tracing::error!(reason=%e,"startup or command failed");
            }
            std::process::ExitCode::FAILURE
        }
    }
}
async fn run() -> Result<()> {
    let mut args = env::args().skip(1);
    let cmd = args.next().unwrap_or_default();
    match cmd.as_str() {
        "" | "--help" | "-h" => {
            println!("{HELP}");
            return Ok(());
        }
        "--version" => {
            println!("{}", env!("CARGO_PKG_VERSION"));
            return Ok(());
        }
        "openapi" => {
            println!("{}", serde_json::to_string_pretty(&api::schema())?);
            return Ok(());
        }
        "health" => {
            reqwest::Client::builder()
                .no_proxy()
                .timeout(Duration::from_secs(5))
                .build()?
                .get("http://127.0.0.1:8080/health/ready")
                .send()
                .await?
                .error_for_status()?;
            return Ok(());
        }
        "migrate" => {
            migrate(&config::database().await?).await?;
            tracing::info!("schema up to date");
            return Ok(());
        }
        "pause" | "resume" => {
            ensure!(
                cmd == "pause" || args.next().as_deref() == Some("--reconciled"),
                "reconcile Git and supply --reconciled"
            );
            let changed =
                sqlx::query("UPDATE rh_runtime SET paused=$1,changed_at=now() WHERE singleton")
                    .bind(cmd == "pause")
                    .execute(&config::database().await?)
                    .await?;
            ensure!(changed.rows_affected() == 1, "runtime metadata missing");
            tracing::info!(paused = cmd == "pause", "deployment state changed");
            return Ok(());
        }
        "api" | "worker" | "init-admin" => {}
        _ => anyhow::bail!("unknown command, see reviewhub --help"),
    }
    let opts = config::Options::load()?;
    let app = config::app().await?;
    ensure!(schema_ready(&app.db).await?, "run reviewhub migrate first");
    if cmd == "init-admin" {
        let email = args
            .next()
            .ok_or_else(|| anyhow::anyhow!("supply email and pipe password via stdin"))?;
        ensure!(args.next().is_none(), "password must be read from stdin");
        let mut password = String::new();
        BufReader::new(tokio::io::stdin())
            .read_line(&mut password)
            .await?;
        foundation::init_admin(&app, &email, password.trim_end_matches(['\n', '\r']))
            .await
            .map_err(|_| anyhow::anyhow!("administrator initialization rejected"))?;
        return Ok(());
    }
    let stop = CancellationToken::new();
    let mut term = signal(SignalKind::terminate())?;
    let mut interrupt = signal(SignalKind::interrupt())?;
    let cancel = stop.clone();
    tokio::spawn(async move {
        tokio::select! {_=term.recv()=>(),_=interrupt.recv()=>()};
        tracing::info!("draining");
        cancel.cancel();
    });
    tracing::info!(mode = cmd, profile = app.profile, "starting");
    if cmd == "api" {
        let listener = tokio::net::TcpListener::bind(
            env::var("BIND_ADDR").unwrap_or_else(|_| "0.0.0.0:8080".into()),
        )
        .await?;
        let dispatcher = tokio::spawn(queue::scheduler(app.clone(), opts, stop.clone()));
        let result = axum::serve(
            listener,
            api::router(app.clone()).into_make_service_with_connect_info::<std::net::SocketAddr>(),
        )
        .with_graceful_shutdown(stop.clone().cancelled_owned())
        .await;
        stop.cancel();
        dispatcher.await?;
        result?;
    } else {
        queue::workers(app.clone(), opts, stop).await?;
    }
    app.db.close().await;
    Ok(())
}
