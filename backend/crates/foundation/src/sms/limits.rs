use super::*;
use std::time::Duration;

// Atomic sliding windows. An over-limit request shouldn't spend another
// recipient's quota. A provider failure *does* spend the reservation.
const RESERVE: &str = r#"
local clock = redis.call('TIME')
local now = clock[1] * 1000000 + clock[2]
local backoff = 0
for i, key in ipairs(KEYS) do
    local span = ARGV[2*i] * 1000000
    redis.call('ZREMRANGEBYSCORE', key, '-inf', now - span)
    if redis.call('ZCARD', key) >= tonumber(ARGV[2*i+1]) then
        local oldest = redis.call('ZRANGE', key, 0, 0, 'WITHSCORES')
        backoff = math.max(backoff, math.ceil((oldest[2] + span - now) / 1000000))
    end
end
if backoff > 0 then return backoff end
for i, key in ipairs(KEYS) do
    redis.call('ZADD', key, now, ARGV[1])
    redis.call('EXPIRE', key, ARGV[2*i])
end
return 0
"#;

pub(super) fn throttled(seconds: i32) -> ApiError {
    ApiError(
        StatusCode::TOO_MANY_REQUESTS,
        format!("请求过于频繁，请在 {seconds} 秒后重试"),
    )
}

pub(super) async fn reserve(
    app: &App,
    phone_digest: &str,
    peer: Peer,
    binding: Option<&Binding>,
    send: bool,
) -> Result<(), ApiError> {
    // Never trust client-controlled forwarding headers.
    let ip = peer
        .map(|Extension(ConnectInfo(addr))| addr.ip().to_canonical().to_string())
        .unwrap_or_default();
    let script = redis::Script::new(RESERVE);
    let mut call = script.prepare_invoke();
    call.arg(Uuid::new_v4().to_string());
    let mut window = |name: &str, value: &str, seconds: u32, max: u32| {
        let digest = app.digest(name, value);
        call.key(format!("{}:sms:{name}:{digest}", app.prefix))
            .arg(seconds)
            .arg(max);
    };
    if send {
        window("cooldown", phone_digest, 60, 1);
        window("phone-hour", phone_digest, 3600, 5);
        window("phone-day", phone_digest, 86400, 10);
        window("ip-send", &ip, 600, 30);
        if let Some(b) = binding {
            window("bind-send", &b.session, 600, 5);
        }
        window("all-minute", "", 60, 100);
        window("all-day", "", 86400, 1000);
    } else {
        window("phone-check", phone_digest, 600, 15);
        window("ip-check", &ip, 600, 150);
        if let Some(b) = binding {
            window("bind-check", &b.session, 600, 20);
        }
        window("all-check", "", 60, 600);
    }
    let result = tokio::time::timeout(Duration::from_secs(1), async {
        let mut conn = app.redis.get_multiplexed_async_connection().await?;
        call.invoke_async::<i32>(&mut conn).await
    })
    .await;
    match result {
        Ok(Ok(0)) => Ok(()),
        Ok(Ok(seconds)) if seconds > 0 => Err(throttled(seconds)),
        _ => Err(ApiError::unavailable("限流服务暂不可用")),
    }
}
