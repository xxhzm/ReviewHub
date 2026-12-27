use super::*;

#[test]
fn currency_has_no_float_or_rounding() {
    for (s, expected) in [
        ("0.01", 1),
        ("1.1", 110),
        ("2", 200),
        ("1000000.00", 100000000),
    ] {
        assert_eq!(protocol::fen(s), Some(expected));
    }
    for s in [
        "",
        "-1",
        "+1",
        "0.001",
        "1.",
        " 2",
        "1e1",
        ".01",
        "1..1",
        "999999999999999999",
    ] {
        assert_eq!(protocol::fen(s), None);
    }
}

#[test]
fn openapi_is_complete_and_secrets_write_only() {
    let doc = json!(openapi());
    let schemas = &doc["components"]["schemas"];
    for field in ["app_private_key", "alipay_public_key"] {
        assert_eq!(
            schemas["AlipayUpdate"]["properties"][field]["writeOnly"],
            true
        );
        assert!(schemas["AlipaySettings"]["properties"].get(field).is_none());
    }
    assert_eq!(doc["paths"].as_object().unwrap().len(), 5);
    assert!(doc["paths"][NOTIFY]["post"]["security"].is_null());
    assert!(schemas["AlipayOrder"]["properties"]["amount_fen"].is_object());
}

pub fn port() -> Result<u16> {
    std::env::var("LOCAL_TEST_GATEWAY_PORT")
        .ok()
        .and_then(|p| p.parse().ok())
        .filter(|p| *p > 0)
        .ok_or_else(|| Error::internal("missing loopback fixture"))
}

/// Only the test executable can connect to the loopback query simulator.
/// The Python runner owns the containers, keys, test process and shutdown.
#[tokio::test]
#[ignore = "run python3 scripts/verify-alipay.py from the repository root"]
async fn loopback_api() {
    let env = |k| std::env::var(k).unwrap();
    port().unwrap();
    assert_eq!(env("APP_PROFILE"), "demo");
    assert_eq!(env("DB_HOST"), "127.0.0.1");
    assert_eq!(env("REDIS_HOST"), "127.0.0.1");
    assert!(env("REDIS_KEY_PREFIX").starts_with("rhbridge-"));
    let addr: std::net::SocketAddr = env("BIND_ADDR").parse().unwrap();
    assert!(addr.ip().is_loopback());
    let app = crate::config::app().await.unwrap();
    let mut shutdown =
        tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate()).unwrap();
    let listener = tokio::net::TcpListener::bind(addr).await.unwrap();
    axum::serve(
        listener,
        crate::api::router(app).into_make_service_with_connect_info::<std::net::SocketAddr>(),
    )
    .with_graceful_shutdown(async move {
        shutdown.recv().await;
    })
    .await
    .unwrap();
}
