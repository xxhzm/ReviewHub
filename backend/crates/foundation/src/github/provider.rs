use super::*;
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use sha2::{Digest, Sha256};

pub(super) struct Provider {
    web: String,
    api: String,
}

fn invalid() -> ApiError {
    ApiError::unavailable("GitHub 授权暂不可用")
}

impl Provider {
    pub(super) fn load(app: &App) -> Result<Self, ApiError> {
        let test = env::var_os("RH_TEST_GITHUB_URL");
        Self::new(
            &app.profile,
            test.as_deref().map(|s| s.to_str().unwrap_or_default()),
        )
    }

    fn new(profile: &str, test: Option<&str>) -> Result<Self, ApiError> {
        if let Some(base) = test {
            let port = base
                .strip_prefix("http://127.0.0.1:")
                .and_then(|s| s.parse::<u16>().ok())
                .ok_or_else(invalid)?;
            if profile != "demo" || port == 0 || base != format!("http://127.0.0.1:{port}") {
                return Err(invalid());
            }
            return Ok(Self {
                web: base.into(),
                api: base.into(),
            });
        }
        Ok(Self {
            web: "https://github.com".into(),
            api: "https://api.github.com".into(),
        })
    }

    pub(super) fn authorize(
        &self,
        client_id: &str,
        redirect: &str,
        state: &str,
        verifier: &str,
        registration: bool,
    ) -> Result<url::Url, ApiError> {
        let mut url = url::Url::parse(&format!("{}/login/oauth/authorize", self.web))
            .map_err(|_| invalid())?;
        let challenge = URL_SAFE_NO_PAD.encode(Sha256::digest(verifier.as_bytes()));
        url.query_pairs_mut()
            .append_pair("client_id", client_id)
            .append_pair("redirect_uri", redirect)
            .append_pair("scope", if registration { "user:email" } else { "" })
            .append_pair("state", state)
            .append_pair("code_challenge_method", "S256")
            .append_pair("code_challenge", &challenge);
        Ok(url)
    }

    pub(super) async fn identify(
        &self,
        app: &App,
        config: &Config,
        code: &str,
        verifier: &str,
    ) -> Result<(Profile, Token), ApiError> {
        let token: Token = read(
            app.oauth_http
                .post(format!("{}/login/oauth/access_token", self.web))
                .header(header::ACCEPT, "application/json")
                .form(&[
                    ("client_id", config.github_client_id.as_str()),
                    (
                        "client_secret",
                        &app.open(&config.github_client_secret_cipher)?,
                    ),
                    ("redirect_uri", &callback_url(app)),
                    ("code", code),
                    ("code_verifier", verifier),
                ]),
        )
        .await?;
        if token.error.is_some()
            || token.access_token.is_empty()
            || !token.access_token.bytes().all(|b| b.is_ascii_graphic())
            || token
                .token_type
                .as_ref()
                .is_some_and(|t| !t.eq_ignore_ascii_case("bearer"))
        {
            return Err(invalid());
        }
        let user: Profile = read(self.get(app, &token, "/user")).await?;
        if user.id == 0
            || !(1..=100).contains(&user.login.len())
            || !user
                .login
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
        {
            return Err(invalid());
        }
        Ok((user, token))
    }

    fn get(&self, app: &App, token: &Token, path: &str) -> reqwest::RequestBuilder {
        app.oauth_http
            .get(format!("{}{path}", self.api))
            .header(header::ACCEPT, "application/vnd.github+json")
            .bearer_auth(&token.access_token)
    }

    pub(super) async fn email(&self, app: &App, token: &Token) -> Result<String, FailureKind> {
        let emails: Vec<Email> = read(self.get(app, token, "/user/emails")).await?;
        primary_email(emails).ok_or(FailureKind::Link)
    }
}

#[derive(Deserialize)]
pub(super) struct Profile {
    pub(super) id: u64,
    pub(super) login: String,
}

#[derive(Deserialize)]
pub(super) struct Token {
    access_token: String,
    token_type: Option<String>,
    error: Option<String>,
}

#[derive(Deserialize)]
struct Email {
    email: String,
    verified: bool,
    primary: bool,
}

fn primary_email(emails: Vec<Email>) -> Option<String> {
    let mut primary = emails.into_iter().filter(|e| e.primary);
    let email = primary.next()?;
    if !email.verified || primary.next().is_some() {
        return None;
    }
    auth::normalize(&email.email).ok()
}

async fn read<T: serde::de::DeserializeOwned>(
    request: reqwest::RequestBuilder,
) -> Result<T, ApiError> {
    let mut response = request
        .header(header::USER_AGENT, "ReviewHub")
        .send()
        .await
        .map_err(|_| invalid())?;
    if response.status() != StatusCode::OK {
        return Err(invalid());
    }
    let mut data = Vec::new();
    while let Some(chunk) = response.chunk().await.map_err(|_| invalid())? {
        if data.len() + chunk.len() > 65536 {
            return Err(invalid());
        }
        data.extend_from_slice(&chunk);
    }
    serde_json::from_slice(&data).map_err(|_| invalid())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn origins_and_pkce() {
        let github = Provider::new("prod", None).unwrap();
        assert_eq!(github.api, "https://api.github.com");
        let url = github
            .authorize(
                "client",
                "https://review.example.test/callback",
                "state",
                "dBjftJeZ4CVP-mB92K27uhbUJU1p1r_wW1gFWFOEjXk",
                true,
            )
            .unwrap();
        assert_eq!(
            url.as_str().split('?').next(),
            Some("https://github.com/login/oauth/authorize")
        );
        let query: std::collections::HashMap<_, _> = url.query_pairs().collect();
        assert_eq!(query["scope"], "user:email");
        assert_eq!(query["code_challenge_method"], "S256");
        assert_eq!(
            query["code_challenge"],
            "E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM"
        );
        assert!(!query.contains_key("code_verifier"));
        let local = "http://127.0.0.1:23233";
        assert!(Provider::new("prod", Some(local)).is_err());
        assert_eq!(Provider::new("demo", Some(local)).unwrap().api, local);
        for bad in [
            "",
            "http://localhost:80",
            "http://127.0.0.1:0",
            "http://127.0.0.1:80@elsewhere",
            "http://127.0.0.1:80/",
            "https://127.0.0.1:80",
            "http://127.0.0.1:80?url=test",
            "http://127.0.0.1:080",
        ] {
            assert!(Provider::new("demo", Some(bad)).is_err());
        }
    }

    #[test]
    fn requires_one_verified_primary() {
        let email = |primary, verified| Email {
            email: "Me@example.Test".into(),
            primary,
            verified,
        };
        assert_eq!(
            primary_email(vec![email(false, true), email(true, true)]).as_deref(),
            Some("me@example.test")
        );
        assert!(primary_email(vec![email(true, false), email(false, true)]).is_none());
        assert!(primary_email(vec![email(true, true), email(true, true)]).is_none());
        assert!(primary_email(vec![email(false, true)]).is_none());
    }
}
