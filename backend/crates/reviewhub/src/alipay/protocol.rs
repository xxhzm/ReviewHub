//! Alipay OpenAPI v2, RSA2 public-key mode. No caller-supplied gateway.
use super::{orders::Stored, *};
use base64::{Engine, engine::general_purpose::STANDARD};
use rsa::{
    RsaPrivateKey, RsaPublicKey,
    pkcs1::{DecodeRsaPrivateKey, DecodeRsaPublicKey},
    pkcs1v15::{Signature, SigningKey, VerifyingKey},
    pkcs8::{DecodePrivateKey, DecodePublicKey},
    signature::{RandomizedSigner, SignatureEncoding, Verifier},
    traits::PublicKeyParts,
};
use sha2::Sha256;
use std::{collections::BTreeMap, time::Duration};

const PROD: &str = "https://openapi.alipay.com/gateway.do";
const SANDBOX: &str = "https://openapi-sandbox.dl.alipaydev.com/gateway.do";
type Params = BTreeMap<String, String>;

fn gateway(app: &App) -> &'static str {
    if sandbox(app) { SANDBOX } else { PROD }
}

fn invalid_key() -> Error {
    Error::bad("请检查 RSA2 应用私钥和支付宝公钥（2048 位）")
}

fn der(value: &str) -> Result<Vec<u8>> {
    let encoded: String = value
        .lines()
        .map(str::trim)
        .filter(|line| !line.starts_with("-----"))
        .collect();
    STANDARD.decode(encoded).map_err(|_| invalid_key())
}

fn private(value: &str) -> Result<RsaPrivateKey> {
    let bytes = der(value)?;
    let key = RsaPrivateKey::from_pkcs8_der(&bytes)
        .or_else(|_| RsaPrivateKey::from_pkcs1_der(&bytes))
        .map_err(|_| invalid_key())?;
    if key.n().bits() != 2048 {
        return Err(invalid_key());
    }
    Ok(key)
}

fn public(value: &str) -> Result<RsaPublicKey> {
    let bytes = der(value)?;
    let key = RsaPublicKey::from_public_key_der(&bytes)
        .or_else(|_| RsaPublicKey::from_pkcs1_der(&bytes))
        .map_err(|_| invalid_key())?;
    if key.n().bits() != 2048 {
        return Err(invalid_key());
    }
    Ok(key)
}

pub(super) async fn validate_keys(secret: String, platform: String) -> Result<()> {
    tokio::task::spawn_blocking(move || {
        let signing = private(&secret)?;
        signing.validate().map_err(|_| invalid_key())?;
        if signing.n() == public(&platform)?.n() {
            return Err(invalid_key());
        }
        Ok(())
    })
    .await
    .map_err(|_| Error::internal("RSA"))?
}

fn canonical(params: &Params) -> String {
    params
        .iter()
        .map(|(k, v)| format!("{k}={v}"))
        .collect::<Vec<_>>()
        .join("&")
}

fn verify(key: &str, raw: &str, signature: &str) -> Result<()> {
    let invalid = || Error::bad("支付宝验签失败");
    let bytes = STANDARD.decode(signature).map_err(|_| invalid())?;
    let sig = Signature::try_from(bytes.as_slice()).map_err(|_| invalid())?;
    VerifyingKey::<Sha256>::new(public(key)?)
        .verify(raw.as_bytes(), &sig)
        .map_err(|_| invalid())
}

async fn request(app: &App, stored: &Stored, method: &str, biz: Value) -> Result<Params> {
    let timestamp = (Utc::now() + chrono::Duration::hours(8))
        .format("%Y-%m-%d %H:%M:%S")
        .to_string();
    let mut params = Params::from([
        ("app_id".into(), stored.app_id.clone()),
        ("method".into(), method.into()),
        ("charset".into(), "utf-8".into()),
        ("format".into(), "JSON".into()),
        ("sign_type".into(), "RSA2".into()),
        ("timestamp".into(), timestamp),
        ("version".into(), "1.0".into()),
        ("biz_content".into(), biz.to_string()),
    ]);
    if method == "alipay.trade.page.pay" {
        params.insert("notify_url".into(), format!("{}{NOTIFY}", app.public_url));
        params.insert("return_url".into(), format!("{}/company", app.public_url));
    }
    let secret = app.open(
        stored
            .private_cipher
            .as_deref()
            .ok_or_else(|| Error::conflict("订单已结束"))?,
    )?;
    let raw = canonical(&params);
    let signature = tokio::task::spawn_blocking(move || {
        SigningKey::<Sha256>::new(private(&secret)?)
            .try_sign_with_rng(&mut rand::rngs::OsRng, raw.as_bytes())
            .map_err(|_| Error::internal("RSA"))
    })
    .await
    .map_err(|_| Error::internal("RSA"))??;
    params.insert("sign".into(), STANDARD.encode(signature.to_bytes()));
    Ok(params)
}

// Direct merchants receive funds through the signing app. Bind the signed
// checkout to the merchant and order in a URL-safe passback value too.
pub(super) fn passback(stored: &Stored) -> String {
    format!(
        "{}_{}_{}",
        stored.app_id,
        stored.seller_id,
        stored.order.id.simple()
    )
}

pub(super) async fn checkout(app: &App, stored: &Stored) -> Result<String> {
    let o = &stored.order;
    let amount = format!("{}.{:02}", o.amount_fen / 100, o.amount_fen % 100);
    let params = request(
        app,
        stored,
        "alipay.trade.page.pay",
        json!({
            "out_trade_no":o.out_trade_no, "total_amount":amount,"subject":o.subject,
            "product_code":"FAST_INSTANT_TRADE_PAY","passback_params":passback(stored),
        }),
    )
    .await?;
    let url =
        url::Url::parse_with_params(gateway(app), params).map_err(|_| Error::internal("URL"))?;
    Ok(url.into())
}

/// Only the signed fields are used. Standard direct-merchant trade.query
/// responses omit app_id and seller_id; check both whenever present.
#[derive(Deserialize)]
pub(super) struct Trade {
    pub app_id: Option<String>,
    pub seller_id: Option<String>,
    pub passback_params: Option<String>,
    pub out_trade_no: String,
    pub trade_no: String,
    pub trade_status: String,
    pub total_amount: String,
}

pub(super) struct Notice {
    params: Params,
    signature: String,
}

impl Notice {
    pub fn parse(fields: Vec<(String, String)>) -> Option<Self> {
        let mut params = Params::new();
        for (key, value) in fields {
            if key.is_empty()
                || !key.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
                || params.insert(key, value).is_some()
            {
                return None;
            }
        }
        if params.remove("sign_type")? != "RSA2" {
            return None;
        }
        let signature = params.remove("sign")?;
        Some(Self { params, signature })
    }

    pub fn number(&self) -> Option<&str> {
        self.params.get("out_trade_no").map(String::as_str)
    }

    pub fn authenticate(self, key: &str) -> Result<Trade> {
        verify(key, &canonical(&self.params), &self.signature)?;
        let trade: Trade =
            serde_json::from_value(json!(self.params)).map_err(|_| Error::bad("通知字段不完整"))?;
        if trade.app_id.is_none() || trade.seller_id.is_none() {
            return Err(Error::bad("通知商户缺失"));
        }
        Ok(trade)
    }
}

#[derive(Deserialize)]
struct Response<'a> {
    #[serde(borrow)]
    alipay_trade_query_response: &'a serde_json::value::RawValue,
    sign: String,
}

fn unavailable() -> Error {
    Error::unavailable("支付宝查单未成功，请稍后重试")
}

fn parse_response(key: &str, bytes: &[u8]) -> Result<Trade> {
    let envelope: Response = serde_json::from_slice(bytes).map_err(|_| unavailable())?;
    // The exact UTF-8 JSON object is signed, including its spacing and escapes.
    let raw = envelope.alipay_trade_query_response.get();
    verify(key, raw, &envelope.sign).map_err(|_| unavailable())?;
    #[derive(Deserialize)]
    struct Code {
        code: String,
    }
    if serde_json::from_str::<Code>(raw)
        .map_err(|_| unavailable())?
        .code
        != "10000"
    {
        return Err(unavailable());
    }
    let trade: Trade = serde_json::from_str(raw).map_err(|_| unavailable())?;
    // No ownership evidence: leave pending for notification or a later query.
    if trade.passback_params.is_none() && (trade.app_id.is_none() || trade.seller_id.is_none()) {
        return Err(unavailable());
    }
    Ok(trade)
}

pub(super) async fn query(app: &App, stored: &Stored) -> Result<Trade> {
    let mut params = request(
        app,
        stored,
        "alipay.trade.query",
        json!({"out_trade_no":stored.order.out_trade_no}),
    )
    .await?;
    let biz = params.remove("biz_content").ok_or_else(unavailable)?;
    #[cfg(not(test))]
    let endpoint = gateway(app);
    #[cfg(test)]
    let endpoint = format!("http://127.0.0.1:{}/gateway.do", super::tests::port()?);
    // The application client has redirects disabled. Never include URLs,
    // raw responses or transport errors in diagnostics.
    let mut response = app
        .http
        .post(endpoint)
        .timeout(Duration::from_secs(10))
        .query(&params)
        .form(&[("biz_content", biz)])
        .send()
        .await
        .map_err(|_| unavailable())?;
    if !response.status().is_success() {
        return Err(unavailable());
    }
    let mut bytes = Vec::new();
    while let Some(chunk) = response.chunk().await.map_err(|_| unavailable())? {
        if bytes.len() + chunk.len() > 128 * 1024 {
            return Err(unavailable());
        }
        bytes.extend_from_slice(&chunk);
    }
    parse_response(&app.open(&stored.public_cipher)?, &bytes)
}

pub(super) fn fen(amount: &str) -> Option<i64> {
    let (yuan, fraction) = amount.split_once('.').unwrap_or((amount, "00"));
    let digits = |s: &str| s.bytes().all(|b| b.is_ascii_digit());
    if !(1..=7).contains(&yuan.len())
        || !digits(yuan)
        || !(1..=2).contains(&fraction.len())
        || !digits(fraction)
    {
        return None;
    }
    let cents = fraction.parse::<i64>().ok()? * if fraction.len() == 1 { 10 } else { 1 };
    Some(yuan.parse::<i64>().ok()? * 100 + cents)
}
