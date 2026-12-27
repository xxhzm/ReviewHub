use super::*;
use chrono::Utc;
use sha2::{Digest, Sha256};
use std::time::Duration;

const PROD: &str = "https://dysmsapi.aliyuncs.com";
const ALGORITHM: &str = "ACS3-HMAC-SHA256";
const EMPTY_HASH: &str = "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855";

fn failed() -> ApiError {
    ApiError::unavailable("短信发送失败，请稍后重试")
}

fn endpoint(profile: &str, test: Option<&str>) -> Result<url::Url, ApiError> {
    let target = match test {
        None => PROD,
        Some(value) if profile == "demo" => {
            value
                .strip_prefix("http://127.0.0.1:")
                .and_then(|p| p.parse::<u16>().ok())
                .filter(|p| *p != 0 && value == format!("http://127.0.0.1:{p}"))
                .ok_or_else(failed)?;
            value
        }
        _ => return Err(failed()),
    };
    url::Url::parse(target).map_err(|_| failed())
}

// ACS3 uses RFC 3986 (in particular space is %20). Sign exactly the bytes sent.
fn encode(value: &str) -> String {
    url::form_urlencoded::byte_serialize(value.as_bytes())
        .collect::<String>()
        .replace('+', "%20")
        .replace('*', "%2A")
        .replace("%7E", "~")
}

fn query(settings: &Settings, phone: &str, code: &str) -> String {
    let param = json!({(&settings.sms_code_param): code}).to_string();
    format!(
        "PhoneNumbers={phone}&SignName={}&TemplateCode={}&TemplateParam={}",
        encode(&settings.sms_sign_name),
        encode(&settings.sms_template_code),
        encode(&param)
    )
}

fn signed_headers(
    host: &str,
    query: &str,
    id: &str,
    secret: &str,
    date: &str,
    nonce: &str,
) -> Result<HeaderMap, ApiError> {
    let fields = [
        ("host", host),
        ("x-acs-action", "SendSms"),
        ("x-acs-content-sha256", EMPTY_HASH),
        ("x-acs-date", date),
        ("x-acs-signature-nonce", nonce),
        ("x-acs-version", "2017-05-25"),
    ];
    let mut headers = HeaderMap::new();
    let mut canonical = format!("POST\n/\n{query}\n");
    for (name, value) in fields {
        headers.insert(name, value.parse().map_err(|_| failed())?);
        canonical.push_str(&format!("{name}:{value}\n"));
    }
    let signed = fields.map(|(k, _)| k).join(";");
    canonical.push_str(&format!("\n{signed}\n{EMPTY_HASH}"));
    let to_sign = format!("{ALGORITHM}\n{}", hex::encode(Sha256::digest(canonical)));
    let mut mac = <Hmac<Sha256> as Mac>::new_from_slice(secret.as_bytes()).map_err(|_| failed())?;
    mac.update(to_sign.as_bytes());
    let signature = hex::encode(mac.finalize().into_bytes());
    let mut auth = header::HeaderValue::from_str(&format!(
        "{ALGORITHM} Credential={id},SignedHeaders={signed},Signature={signature}"
    ))
    .map_err(|_| failed())?;
    auth.set_sensitive(true);
    headers.insert(header::AUTHORIZATION, auth);
    Ok(headers)
}

#[derive(Deserialize)]
struct Receipt {
    #[serde(rename = "Code")]
    code: String,
}

pub(super) async fn deliver(
    app: &App,
    settings: &Settings,
    phone: &str,
    code: &str,
) -> Result<(), ApiError> {
    let test = env::var_os("RH_TEST_SMS_URL");
    let mut url = endpoint(
        &app.profile,
        test.as_ref()
            .map(|s| s.to_str().ok_or_else(failed))
            .transpose()?,
    )?;
    let query = query(settings, phone, code);
    url.set_query(Some(&query));
    let headers = signed_headers(
        &url[url::Position::BeforeHost..url::Position::AfterPort],
        &query,
        &app.open(&settings.sms_access_key_id_cipher)?,
        &app.open(&settings.sms_access_key_secret_cipher)?,
        &Utc::now().format("%Y-%m-%dT%H:%M:%SZ").to_string(),
        &Uuid::new_v4().simple().to_string(),
    )?;
    // No implicit replays for a billable RPC. Never log the URL, headers, upstream
    // error or response body, any of which may contain private data.
    let client = reqwest::Client::builder()
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        .retry(reqwest::retry::never())
        .http1_only()
        .connect_timeout(Duration::from_secs(2))
        .timeout(Duration::from_secs(5))
        .build()
        .map_err(|_| failed())?;
    let mut response = client
        .post(url)
        .headers(headers)
        .send()
        .await
        .map_err(|_| failed())?;
    if response.status() != StatusCode::OK {
        return Err(failed());
    }
    let mut bytes = Vec::new();
    while let Some(chunk) = response.chunk().await.map_err(|_| failed())? {
        if bytes.len() + chunk.len() > 16384 {
            return Err(failed());
        }
        bytes.extend_from_slice(&chunk);
    }
    match serde_json::from_slice::<Receipt>(&bytes) {
        Ok(r) if r.code == "OK" => Ok(()),
        _ => Err(failed()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_explicit_demo_loopback() {
        assert_eq!(endpoint("prod", None).unwrap().as_str(), format!("{PROD}/"));
        let local = "http://127.0.0.1:12345";
        assert!(endpoint("demo", Some(local)).is_ok());
        assert!(endpoint("prod", Some(local)).is_err());
        for bad in [
            "",
            "http://127.1:8",
            "http://localhost:8",
            "http://127.0.0.1:0",
            "http://127.0.0.1:65536",
            "http://127.0.0.1:80@remote",
            "http://127.0.0.1:80/",
            "http://127.0.0.1:80?next",
            "http://127.0.0.1:80#ok",
            "http://127.0.0.1:+8",
        ] {
            assert!(endpoint("demo", Some(bad)).is_err());
        }
    }

    #[test]
    fn query_bytes_follow_rfc3986() {
        assert_eq!(
            encode("签 名*+~%&-._/"),
            "%E7%AD%BE%20%E5%90%8D%2A%2B~%25%26-._%2F"
        );
        assert_eq!(
            encode(r#"{"pin":"001234"}"#),
            "%7B%22pin%22%3A%22001234%22%7D"
        );
    }
}
