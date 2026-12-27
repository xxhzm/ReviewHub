//! PostgreSQL owns the work. A stream entry is a disposable delivery hint.
use crate::{config::Options, paused};
use anyhow::{Result, ensure};
use foundation::{App, Job};
use redis::{
    aio::MultiplexedConnection as Connection,
    cmd,
    streams::{StreamAutoClaimReply, StreamId, StreamReadReply},
};
use std::time::{Duration, Instant};
use tokio::{
    task::JoinSet,
    time::{sleep, timeout},
};
use tokio_util::sync::CancellationToken;
use uuid::Uuid;

const GROUP: &str = "reviewhub-v1";
const KINDS: [&str; 3] = ["events", "reviews", "writebacks"];

fn stream(app: &App, kind: &str) -> String {
    format!("{}:stream:{kind}", app.prefix)
}
async fn connect(app: &App) -> Result<Connection> {
    let cfg = redis::AsyncConnectionConfig::new()
        .set_connection_timeout(Duration::from_secs(2))
        .set_response_timeout(Duration::from_secs(3));
    Ok(app
        .redis
        .get_multiplexed_async_connection_with_config(&cfg)
        .await?)
}

async fn groups(app: &App, c: &mut Connection) -> Result<()> {
    for kind in KINDS {
        let r = cmd("XGROUP")
            .arg("CREATE")
            .arg(stream(app, kind))
            .arg(GROUP)
            .arg("0")
            .arg("MKSTREAM")
            .query_async::<()>(c)
            .await;
        if let Err(e) = r
            && e.code() != Some("BUSYGROUP")
        {
            return Err(e.into());
        }
    }
    Ok(())
}

async fn publish(app: &App, c: &mut Connection, j: &Job, dead: bool) -> Result<()> {
    let mut add = cmd("XADD");
    add.arg(stream(app, if dead { "dead" } else { &j.kind }));
    add.arg("*")
        .arg("id")
        .arg(j.id.to_string())
        .arg("kind")
        .arg(&j.kind)
        .arg("version")
        .arg(j.attempt + 1)
        .arg("trace_id")
        .arg(j.trace_id.to_string())
        .query_async::<String>(c)
        .await?;
    Ok(())
}

/// No database lock is held during Redis I/O. A crash in the XADD/UPDATE gap is safe:
/// the consumer accepts both sending and sent, and only the corresponding attempt.
async fn dispatch(app: &App, opts: Options, c: &mut Connection) -> Result<usize> {
    sqlx::query("UPDATE outbox_events SET status='dead',lease_until=NULL,last_error='lease_expired',updated_at=now()
 WHERE status='running' AND lease_until<=clock_timestamp() AND attempt-retry_base>$1").bind(opts.retries).execute(&app.db).await?;
    let jobs:Vec<Job>=sqlx::query_as("WITH batch AS (
 SELECT id FROM outbox_events WHERE available_at<=now() AND
 (status='pending' OR (status IN ('running','sending') AND lease_until<=now())
 OR (status='sent' AND sent_at<=now()-interval '60 seconds'))
 ORDER BY available_at,created_at LIMIT 64 FOR UPDATE SKIP LOCKED)
 UPDATE outbox_events o SET status='sending',lease_until=now()+interval '15 seconds',updated_at=now()
 FROM batch b WHERE o.id=b.id RETURNING o.id,o.kind,o.trace_id,o.attempt,o.space_id,o.repo_id,'{}'::jsonb AS payload")
 .fetch_all(&app.db).await?;
    for j in &jobs {
        publish(app, c, j, false).await?;
        sqlx::query(
            "UPDATE outbox_events SET status='sent',sent_at=now(),updated_at=now(),lease_until=NULL
 WHERE id=$1 AND status='sending' AND attempt=$2",
        )
        .bind(j.id)
        .bind(j.attempt)
        .execute(&app.db)
        .await?;
    }
    let dead: Vec<Job> = sqlx::query_as(
        "WITH batch AS (SELECT id FROM outbox_events WHERE status='dead' AND NOT dead_notified
 AND (lease_until IS NULL OR lease_until<=now()) LIMIT 32 FOR UPDATE SKIP LOCKED)
 UPDATE outbox_events o SET lease_until=now()+interval '15 seconds' FROM batch b WHERE b.id=o.id
 RETURNING o.id,o.kind,o.trace_id,o.attempt,o.space_id,o.repo_id,'{}'::jsonb AS payload",
    )
    .fetch_all(&app.db)
    .await?;
    for j in dead {
        publish(app, c, &j, true).await?;
        sqlx::query("UPDATE outbox_events SET dead_notified=true,lease_until=NULL WHERE id=$1 AND status='dead' AND attempt=$2").bind(j.id).bind(j.attempt).execute(&app.db).await?;
    }
    Ok(jobs.len())
}

async fn reconcile(app: &App) -> Result<()> {
    let due=sqlx::query("UPDATE rh_runtime SET next_reconcile=now()+interval '1 minute' WHERE NOT paused AND next_reconcile<=now()").execute(&app.db).await?;
    if due.rows_affected() > 0 {
        match timeout(
            Duration::from_secs(4),
            foundation::purge_expired_identity_data(app),
        )
        .await
        {
            Ok(Ok(0)) => {}
            Ok(Ok(removed)) => tracing::info!(removed, "expired identity records removed"),
            _ => tracing::warn!("identity cleanup deferred until next reconciliation"),
        }
        sqlx::query("DELETE FROM rh_requests WHERE created_at<now()-interval '24 hours'")
            .execute(&app.db)
            .await?;
        timeout(Duration::from_secs(55), reviews::reconcile(app)).await??;
    }
    Ok(())
}

pub async fn scheduler(app: App, opts: Options, stop: CancellationToken) {
    let maintenance = async {
        loop {
            if reconcile(&app).await.is_err() {
                tracing::warn!("reconciliation delayed")
            }
            sleep(Duration::from_secs(5)).await;
        }
    };
    let dispatch_loop = async {
        loop {
            let run = async {
                let mut c = connect(&app).await?;
                groups(&app, &mut c).await?;
                while !stop.is_cancelled() {
                    let n = if paused(&app.db).await? {
                        0
                    } else {
                        dispatch(&app, opts, &mut c).await?
                    };
                    if n < 64 {
                        sleep(Duration::from_millis(250)).await
                    }
                }
                Ok::<(), anyhow::Error>(())
            };
            if run.await.is_err() {
                tracing::warn!("outbox unavailable, retrying")
            }
            sleep(Duration::from_secs(2)).await;
        }
    };
    tokio::select! {_=stop.cancelled()=>(),_=maintenance=>(),_=dispatch_loop=>()}
}

async fn acquire(
    app: &App,
    id: Uuid,
    kind: &str,
    version: i32,
    opts: Options,
) -> Result<Option<Job>> {
    Ok(sqlx::query_as("UPDATE outbox_events SET status='running',attempt=attempt+1,lease_until=clock_timestamp()+make_interval(secs=>$4),updated_at=now()
 WHERE id=$1 AND kind=$2 AND attempt+1=$3 AND status IN ('sent','sending') AND available_at<=now()
 AND (SELECT NOT paused FROM rh_runtime) RETURNING *")
 .bind(id).bind(kind).bind(version).bind(f64::from(opts.lease)).fetch_optional(&app.db).await?)
}

async fn renew(app: &App, j: &Job, opts: Options) -> Result<()> {
    loop {
        sleep(Duration::from_secs((opts.lease / 3) as u64)).await;
        let update=sqlx::query("UPDATE outbox_events SET lease_until=clock_timestamp()+make_interval(secs=>$3),updated_at=now()
 WHERE id=$1 AND status='running' AND attempt=$2 AND lease_until>clock_timestamp() AND (SELECT NOT paused FROM rh_runtime)")
 .bind(j.id).bind(j.attempt).bind(f64::from(opts.lease)).execute(&app.db).await?;
        ensure!(update.rows_affected() == 1, "lease lost");
    }
}

#[derive(Debug, PartialEq)]
struct Failure {
    code: &'static str,
    permanent: bool,
    delay: u64,
}
fn classify(e: &anyhow::Error) -> Failure {
    for cause in e.chain() {
        let msg = cause.to_string();
        if let Some((_, after)) = msg.split_once("Retry-After ")
            && let Ok(n) = after.trim().parse::<u32>()
        {
            return Failure {
                code: "rate_limited",
                permanent: false,
                delay: u64::from(n),
            };
        }
        if [
            "Git HTTP 400",
            "Git HTTP 401",
            "Git HTTP 403",
            "Git HTTP 404",
            "Git HTTP 422",
            "unknown review job",
            "400 Bad Request",
            "403 Forbidden",
            "404 Not Found",
        ]
        .iter()
        .any(|s| msg.starts_with(s))
            || cause.is::<serde_json::Error>()
        {
            return Failure {
                code: "invalid_or_forbidden",
                permanent: true,
                delay: 0,
            };
        }
    }
    Failure {
        code: "processing_failed",
        permanent: false,
        delay: 0,
    }
}

async fn finish(app: &App, j: &Job, failure: Option<Failure>, opts: Options) -> Result<String> {
    let retry: f64 = failure.as_ref().map_or(0., |f| f.delay as f64);
    let status=sqlx::query_scalar("UPDATE outbox_events SET
 status=CASE WHEN $3::text IS NULL THEN 'done' WHEN $4 OR attempt-retry_base>$5 THEN 'dead' ELSE 'pending' END,
 available_at=now()+make_interval(secs=>greatest($6,power(2.0::float8,least(10,attempt-retry_base-1))+random())),
 lease_until=NULL,last_error=$3,updated_at=now()
 WHERE id=$1 AND attempt=$2 AND status='running' AND lease_until>clock_timestamp() RETURNING status")
 .bind(j.id).bind(j.attempt).bind(failure.as_ref().map(|f|f.code)).bind(failure.is_some_and(|f|f.permanent)).bind(opts.retries).bind(retry)
 .fetch_one(&app.db).await?;
    Ok(status)
}

async fn process(app: &App, j: &Job) -> Result<()> {
    if j.kind == "reviews" {
        let limit = crate::api::limited(app, format!("reviews:{}", j.repo_id), 300);
        if !matches!(timeout(Duration::from_secs(2), limit).await, Ok(Ok(false))) {
            anyhow::bail!("review admission limited Retry-After 60")
        }
    }
    reviews::process(app, j).await
}

async fn consume<F>(
    app: &App,
    ack: &mut Connection,
    opts: Options,
    key: &str,
    msg: StreamId,
    handler: &F,
) -> Result<()>
where
    F: AsyncFn(&App, &Job) -> Result<()>,
{
    let kind = msg.get::<String>("kind").unwrap_or_default();
    let id = msg
        .get::<String>("id")
        .and_then(|s| Uuid::parse_str(&s).ok());
    if let (Some(id), Some(version)) = (id, msg.get::<i32>("version"))
        && KINDS.contains(&kind.as_str())
        && key == stream(app, &kind)
    {
        if let Some(job) = acquire(app, id, &kind, version, opts).await? {
            let start = Instant::now();
            let failure = tokio::select! {
                r = timeout(opts.timeout, handler(app, &job)) => match r {
                    Ok(Ok(())) => None,
                    Ok(Err(e)) => Some(classify(&e)),
                    Err(_) => Some(Failure { code: "timeout", permanent: false, delay: 0 }),
                },
                r = renew(app, &job, opts) => return r,
            };
            let code = failure.as_ref().map(|f| f.code);
            let status = finish(app, &job, failure, opts).await?;
            tracing::info!(task_id=%id,trace_id=%job.trace_id,repo_id=%job.repo_id,stage=kind,attempt=job.attempt,elapsed_ms=start.elapsed().as_millis(),status,code,"task finished");
        } else {
            // Leave an in-flight duplicate in the pending list until the owner has committed.
            let busy:bool=sqlx::query_scalar("SELECT EXISTS(SELECT FROM outbox_events WHERE id=$1 AND status IN ('running','sending','sent'))").bind(id).fetch_one(&app.db).await?;
            if busy {
                return Ok(());
            }
        }
    }
    // This queue has one group. Delete only the exact acknowledged entry, never trim backlog.
    redis::Script::new("if redis.call('XACK', KEYS[1], ARGV[1], ARGV[2]) == 1 then return redis.call('XDEL', KEYS[1], ARGV[2]) end return 0")
 .key(key).arg(GROUP).arg(msg.id).invoke_async::<i64>(ack).await?;
    Ok(())
}

async fn session<F>(
    app: &App,
    opts: Options,
    stop: &CancellationToken,
    consumer: &str,
    handler: &F,
) -> Result<()>
where
    F: AsyncFn(&App, &Job) -> Result<()>,
{
    let mut read = connect(app).await?;
    let mut ack = connect(app).await?;
    groups(app, &mut ack).await?;
    let keys = KINDS.map(|kind| stream(app, kind));
    let mut cursors = ["0-0".to_string(), "0-0".to_string(), "0-0".to_string()];
    let mut next_sweep = Instant::now();
    loop {
        if stop.is_cancelled() {
            return Ok(());
        }
        if paused(&app.db).await? {
            sleep(Duration::from_millis(500)).await;
            continue;
        }
        // Run maintenance between reads. Dropping a blocked XREADGROUP for
        // a periodic tick could otherwise strand a newly delivered message.
        if Instant::now() >= next_sweep {
            for (i, key) in keys.iter().enumerate() {
                let result: StreamAutoClaimReply = cmd("XAUTOCLAIM")
                    .arg(key)
                    .arg(GROUP)
                    .arg(consumer)
                    .arg(opts.lease * 1000)
                    .arg(&cursors[i])
                    .arg("COUNT")
                    .arg(1)
                    .query_async(&mut ack)
                    .await?;
                cursors[i] = result.next_stream_id;
                for msg in result.claimed {
                    if stop.is_cancelled() {
                        return Ok(());
                    }
                    consume(app, &mut ack, opts, key, msg, handler).await?;
                }
            }
            next_sweep = Instant::now() + Duration::from_secs(3);
        }
        let mut command = cmd("XREADGROUP");
        command
            .arg("GROUP")
            .arg(GROUP)
            .arg(consumer)
            .arg("COUNT")
            .arg(1)
            .arg("BLOCK")
            .arg(750)
            .arg("STREAMS")
            .arg(&keys)
            .arg(&[">", ">", ">"]);
        let result = tokio::select! {
            _ = stop.cancelled() => return Ok(()),
            result = command.query_async::<StreamReadReply>(&mut read) => result?,
        };
        for batch in result.keys {
            for msg in batch.ids {
                if stop.is_cancelled() {
                    return Ok(());
                }
                consume(app, &mut ack, opts, &batch.key, msg, handler).await?;
            }
        }
    }
}
async fn slot<F>(app: App, opts: Options, stop: CancellationToken, handler: F)
where
    F: AsyncFn(&App, &Job) -> Result<()>,
{
    let consumer = Uuid::new_v4().to_string();
    while !stop.is_cancelled() {
        if session(&app, opts, &stop, &consumer, &handler)
            .await
            .is_err()
        {
            tracing::warn!(consumer, "consumer disconnected or lease lost, retrying");
            tokio::select! {_=sleep(Duration::from_secs(1))=>(),_=stop.cancelled()=>return}
        }
    }
}
pub async fn workers(app: App, opts: Options, stop: CancellationToken) -> Result<()> {
    let mut set = JoinSet::new();
    for _ in 0..opts.concurrency {
        set.spawn(slot(app.clone(), opts, stop.clone(), process));
    }
    tokio::select! {
        _ = stop.cancelled() => {},
        Some(result) = set.join_next() => {
            result?;
            ensure!(stop.is_cancelled(),"consumer exited");
        }
    }
    match timeout(Duration::from_secs(20), async {
        while let Some(result) = set.join_next().await {
            result?
        }
        Ok::<_, anyhow::Error>(())
    })
    .await
    {
        Ok(result) => result?,
        Err(_) => {
            set.shutdown().await;
            tracing::warn!("drain timeout, abandoned leases will expire");
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests;
