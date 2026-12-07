//! Minimal Matrix client: OAuth 2.0 login through the homeserver's auth service (MAS / MSC3861),
//! token refresh, and the few client-server API calls the overlay needs.
//!
//! Phase 1 needs no end-to-end encryption (only room state, profiles and OpenID tokens), so this
//! deliberately avoids matrix-rust-sdk. Chat (a later phase) will bring the SDK in.

use anyhow::{anyhow, bail, Context, Result};
use base64::Engine;
use rand::Rng;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::sync::Mutex;

const KEYRING_SERVICE: &str = "matrix-overlay";
const KEYRING_USER: &str = "session";
pub const CLIENT_NAME: &str = "Matrix Overlay";

fn now() -> i64 {
    SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_secs() as i64
}

fn b64url(b: &[u8]) -> String {
    base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(b)
}

fn random_string(len: usize) -> String {
    rand::rng()
        .sample_iter(&rand::distr::Alphanumeric)
        .take(len)
        .map(char::from)
        .collect()
}

/// Encode a path segment (user ids / room ids contain '@', ':', '!').
pub fn enc(s: &str) -> String {
    url::form_urlencoded::byte_serialize(s.as_bytes()).collect::<String>().replace('+', "%20")
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Session {
    /// Client-server API base, e.g. https://matrix.example.org (no trailing slash)
    pub base_url: String,
    pub user_id: String,
    pub device_id: String,
    pub issuer: String,
    pub token_endpoint: String,
    pub revocation_endpoint: Option<String>,
    pub client_id: String,
    pub access_token: String,
    pub refresh_token: Option<String>,
    /// unix seconds
    pub expires_at: Option<i64>,
}

impl Session {
    pub fn server_name(&self) -> &str {
        self.user_id.splitn(2, ':').nth(1).unwrap_or("")
    }
}

// ---------- secure storage (Windows Credential Manager via keyring) ----------

pub fn load_session() -> Option<Session> {
    let entry = keyring::Entry::new(KEYRING_SERVICE, KEYRING_USER).ok()?;
    let s = entry.get_password().ok()?;
    serde_json::from_str(&s).ok()
}

fn store_session(s: &Session) {
    match keyring::Entry::new(KEYRING_SERVICE, KEYRING_USER) {
        Ok(e) => {
            if let Err(err) = e.set_password(&serde_json::to_string(s).unwrap()) {
                eprintln!("could not store session in credential manager: {err}");
            }
        }
        Err(err) => eprintln!("credential manager unavailable: {err}"),
    }
}

fn delete_session() {
    if let Ok(e) = keyring::Entry::new(KEYRING_SERVICE, KEYRING_USER) {
        let _ = e.delete_credential();
    }
}

// ---------- discovery ----------

#[derive(Debug, Clone)]
pub struct AuthMetadata {
    pub issuer: String,
    pub authorization_endpoint: String,
    pub token_endpoint: String,
    pub registration_endpoint: Option<String>,
    pub revocation_endpoint: Option<String>,
}

/// Turn what the user typed ("example.org", "https://matrix.example.org/") into a client API base URL.
pub async fn discover_base_url(http: &reqwest::Client, input: &str) -> Result<String> {
    let input = input.trim().trim_end_matches('/');
    if input.is_empty() {
        bail!("enter your homeserver (for example example.org)");
    }
    let host = input
        .trim_start_matches("https://")
        .trim_start_matches("http://")
        .split('/')
        .next()
        .unwrap_or("")
        .to_string();
    let wk = format!("https://{host}/.well-known/matrix/client");
    if let Ok(r) = http.get(&wk).timeout(Duration::from_secs(10)).send().await {
        if r.status().is_success() {
            if let Ok(v) = r.json::<Value>().await {
                if let Some(b) = v["m.homeserver"]["base_url"].as_str() {
                    return Ok(b.trim_end_matches('/').to_string());
                }
            }
        }
    }
    if input.starts_with("http://") || input.starts_with("https://") {
        Ok(input.to_string())
    } else {
        Ok(format!("https://{host}"))
    }
}

pub async fn auth_metadata(http: &reqwest::Client, base: &str) -> Result<AuthMetadata> {
    let mut last_err = anyhow!("no auth metadata");
    for path in [
        "/_matrix/client/v1/auth_metadata",
        "/_matrix/client/unstable/org.matrix.msc2965/auth_metadata",
    ] {
        match http.get(format!("{base}{path}")).timeout(Duration::from_secs(10)).send().await {
            Ok(r) if r.status().is_success() => {
                let v: Value = r.json().await?;
                let s = |k: &str| v[k].as_str().map(str::to_string);
                return Ok(AuthMetadata {
                    issuer: s("issuer").context("auth metadata has no issuer")?,
                    authorization_endpoint: s("authorization_endpoint").context("no authorization_endpoint")?,
                    token_endpoint: s("token_endpoint").context("no token_endpoint")?,
                    registration_endpoint: s("registration_endpoint"),
                    revocation_endpoint: s("revocation_endpoint"),
                });
            }
            Ok(r) => last_err = anyhow!("{path}: HTTP {}", r.status()),
            Err(e) => last_err = e.into(),
        }
    }
    Err(last_err.context(
        "this homeserver does not offer OAuth login (it needs the Matrix Authentication Service / next-gen auth)",
    ))
}

async fn register_client(http: &reqwest::Client, md: &AuthMetadata, base: &str) -> Result<String> {
    let ep = md
        .registration_endpoint
        .as_ref()
        .context("auth server does not allow dynamic client registration")?;
    let body = json!({
        "client_name": CLIENT_NAME,
        "client_uri": format!("{base}/"),
        "application_type": "native",
        "redirect_uris": ["http://127.0.0.1/callback"],
        "grant_types": ["authorization_code", "refresh_token"],
        "response_types": ["code"],
        "token_endpoint_auth_method": "none",
    });
    let r = http.post(ep).json(&body).send().await?;
    let status = r.status();
    let v: Value = r.json().await.unwrap_or(Value::Null);
    if !status.is_success() {
        bail!("client registration failed ({status}): {v}");
    }
    v["client_id"].as_str().map(str::to_string).context("registration returned no client_id")
}

#[derive(Deserialize)]
struct TokenResponse {
    access_token: String,
    refresh_token: Option<String>,
    expires_in: Option<i64>,
}

// ---------- login (authorization code + PKCE, loopback redirect, RFC 8252) ----------

pub struct LoginResult {
    pub session: Session,
    pub new_client: Option<(String, String)>, // (issuer, client_id) to remember
}

pub async fn login(
    http: &reqwest::Client,
    homeserver_input: &str,
    known_client: impl Fn(&str) -> Option<String>,
) -> Result<LoginResult> {
    let base = discover_base_url(http, homeserver_input).await?;
    let md = auth_metadata(http, &base).await?;

    let (client_id, new_client) = match known_client(&md.issuer) {
        Some(id) => (id, None),
        None => {
            let id = register_client(http, &md, &base).await?;
            (id.clone(), Some((md.issuer.clone(), id)))
        }
    };

    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
    let port = listener.local_addr()?.port();
    let redirect_uri = format!("http://127.0.0.1:{port}/callback");

    let verifier = random_string(64);
    let challenge = b64url(&Sha256::digest(verifier.as_bytes()));
    let state = random_string(24);
    let device_id = random_string(10).to_uppercase();
    let scope = format!("openid urn:matrix:client:api:* urn:matrix:client:device:{device_id}");

    let mut auth_url = url::Url::parse(&md.authorization_endpoint)?;
    auth_url
        .query_pairs_mut()
        .append_pair("response_type", "code")
        .append_pair("client_id", &client_id)
        .append_pair("redirect_uri", &redirect_uri)
        .append_pair("scope", &scope)
        .append_pair("state", &state)
        .append_pair("code_challenge", &challenge)
        .append_pair("code_challenge_method", "S256");
    open::that_detached(auth_url.as_str()).context("could not open the web browser")?;

    let code = tokio::time::timeout(Duration::from_secs(600), wait_for_code(&listener, &state))
        .await
        .map_err(|_| anyhow!("sign-in timed out (10 minutes)"))??;

    let r = http
        .post(&md.token_endpoint)
        .form(&[
            ("grant_type", "authorization_code"),
            ("code", code.as_str()),
            ("redirect_uri", redirect_uri.as_str()),
            ("client_id", client_id.as_str()),
            ("code_verifier", verifier.as_str()),
        ])
        .send()
        .await?;
    if !r.status().is_success() {
        bail!("token exchange failed: HTTP {} {}", r.status(), r.text().await.unwrap_or_default());
    }
    let t: TokenResponse = r.json().await?;

    let who: Value = http
        .get(format!("{base}/_matrix/client/v3/account/whoami"))
        .bearer_auth(&t.access_token)
        .send()
        .await?
        .error_for_status()?
        .json()
        .await?;

    let session = Session {
        base_url: base,
        user_id: who["user_id"].as_str().context("whoami: no user_id")?.to_string(),
        device_id: who["device_id"].as_str().unwrap_or(&device_id).to_string(),
        issuer: md.issuer,
        token_endpoint: md.token_endpoint,
        revocation_endpoint: md.revocation_endpoint,
        client_id,
        access_token: t.access_token,
        refresh_token: t.refresh_token,
        expires_at: t.expires_in.map(|e| now() + e),
    };
    store_session(&session);
    Ok(LoginResult { session, new_client })
}

async fn wait_for_code(listener: &tokio::net::TcpListener, want_state: &str) -> Result<String> {
    loop {
        let (mut sock, _) = listener.accept().await?;
        let mut buf = vec![0u8; 8192];
        let mut n = 0;
        while n < buf.len() {
            let r = sock.read(&mut buf[n..]).await?;
            if r == 0 {
                break;
            }
            n += r;
            if buf[..n].windows(4).any(|w| w == b"\r\n\r\n") {
                break;
            }
        }
        let req = String::from_utf8_lossy(&buf[..n]);
        let target = req.split_whitespace().nth(1).unwrap_or("/").to_string();
        if !target.starts_with("/callback") {
            let _ = sock.write_all(b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n").await;
            continue;
        }
        let u = url::Url::parse(&format!("http://127.0.0.1{target}"))?;
        let q: std::collections::HashMap<String, String> = u.query_pairs().into_owned().collect();
        let (ok, msg) = if q.get("state").map(String::as_str) != Some(want_state) {
            (false, crate::i18n::tr("signin_page.state_mismatch"))
        } else if let Some(e) = q.get("error") {
            (false, crate::i18n::tr_with("signin_page.failed", &[("error", format!("{e} {}", q.get("error_description").cloned().unwrap_or_default()).trim())]))
        } else if q.contains_key("code") {
            (true, crate::i18n::tr("signin_page.success"))
        } else {
            (false, crate::i18n::tr("signin_page.no_code"))
        };
        let html = format!(
            "<!doctype html><meta charset=utf-8><title>{CLIENT_NAME}</title>\
             <body style=\"font-family:system-ui;background:#1e2430;color:#e6e8ee;display:grid;place-items:center;height:90vh\">\
             <p style=\"font-size:1.2em\">{}</p></body>",
            html_escape(&msg)
        );
        let resp = format!(
            "HTTP/1.1 200 OK\r\nContent-Type: text/html; charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{html}",
            html.len()
        );
        let _ = sock.write_all(resp.as_bytes()).await;
        let _ = sock.shutdown().await;
        if ok {
            return Ok(q["code"].clone());
        }
        bail!("{msg}");
    }
}

fn html_escape(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;")
}

// ---------- authenticated client ----------

pub struct Client {
    pub http: reqwest::Client,
    session: Mutex<Option<Session>>,
}

#[derive(Debug)]
pub struct NotLoggedIn;
impl std::fmt::Display for NotLoggedIn {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "not signed in")
    }
}
impl std::error::Error for NotLoggedIn {}

impl Client {
    pub fn with_session(session: Option<Session>) -> Self {
        let http = reqwest::Client::builder()
            .user_agent(concat!("matrix-overlay/", env!("CARGO_PKG_VERSION")))
            .connect_timeout(Duration::from_secs(10))
            .timeout(Duration::from_secs(30))
            .build()
            .unwrap();
        Self { http, session: Mutex::new(session) }
    }

    pub async fn session(&self) -> Option<Session> {
        self.session.lock().await.clone()
    }

    pub async fn set_session(&self, s: Option<Session>) {
        *self.session.lock().await = s;
    }

    /// Revoke tokens at the auth server and forget the session.
    pub async fn logout(&self) {
        let s = self.session.lock().await.take();
        delete_session();
        if let Some(s) = s {
            if let Some(ep) = &s.revocation_endpoint {
                for tok in [s.refresh_token.as_deref(), Some(s.access_token.as_str())].into_iter().flatten() {
                    let _ = self
                        .http
                        .post(ep)
                        .form(&[("token", tok), ("client_id", s.client_id.as_str())])
                        .send()
                        .await;
                }
            }
        }
    }

    async fn refresh_locked(&self, s: &mut Session) -> Result<()> {
        let rt = s.refresh_token.clone().context("session has no refresh token; sign in again")?;
        let r = self
            .http
            .post(&s.token_endpoint)
            .form(&[("grant_type", "refresh_token"), ("refresh_token", rt.as_str()), ("client_id", s.client_id.as_str())])
            .send()
            .await?;
        if !r.status().is_success() {
            let status = r.status();
            let body = r.text().await.unwrap_or_default();
            if status.as_u16() == 400 || status.as_u16() == 401 {
                // refresh token revoked/expired: the session is dead
                return Err(anyhow!(NotLoggedIn).context(format!("token refresh rejected: {body}")));
            }
            bail!("token refresh failed: HTTP {status} {body}");
        }
        let t: TokenResponse = r.json().await?;
        s.access_token = t.access_token;
        if t.refresh_token.is_some() {
            s.refresh_token = t.refresh_token;
        }
        s.expires_at = t.expires_in.map(|e| now() + e);
        store_session(s);
        Ok(())
    }

    /// Current access token, refreshed first if it is about to expire.
    pub async fn token(&self, force_refresh: bool) -> Result<(String, String)> {
        let mut g = self.session.lock().await;
        let s = g.as_mut().ok_or(NotLoggedIn)?;
        let stale = s.expires_at.map(|e| e - now() < 60).unwrap_or(false);
        if force_refresh || stale {
            if let Err(e) = self.refresh_locked(s).await {
                if e.downcast_ref::<NotLoggedIn>().is_some() {
                    *g = None;
                    delete_session();
                }
                return Err(e);
            }
        }
        Ok((s.base_url.clone(), s.access_token.clone()))
    }

    async fn send(&self, mk: impl Fn(&str, &str) -> reqwest::RequestBuilder) -> Result<reqwest::Response> {
        let (base, tok) = self.token(false).await?;
        let r = mk(&base, &tok).send().await?;
        if r.status().as_u16() == 401 {
            let (base, tok) = self.token(true).await?;
            return Ok(mk(&base, &tok).send().await?);
        }
        Ok(r)
    }

    pub async fn get_json(&self, path: &str) -> Result<Option<Value>> {
        let r = self.send(|b, t| self.http.get(format!("{b}{path}")).bearer_auth(t)).await?;
        if r.status().as_u16() == 404 {
            return Ok(None);
        }
        Ok(Some(r.error_for_status()?.json().await?))
    }

    pub async fn post_json(&self, path: &str, body: &Value) -> Result<Value> {
        let r = self.send(|b, t| self.http.post(format!("{b}{path}")).bearer_auth(t).json(body)).await?;
        Ok(r.error_for_status()?.json().await?)
    }

    pub async fn get_bytes(&self, path: &str) -> Result<(String, Vec<u8>)> {
        let r = self.send(|b, t| self.http.get(format!("{b}{path}")).bearer_auth(t)).await?;
        let r = r.error_for_status()?;
        let ct = r
            .headers()
            .get(reqwest::header::CONTENT_TYPE)
            .and_then(|v| v.to_str().ok())
            .unwrap_or("image/png")
            .to_string();
        Ok((ct, r.bytes().await?.to_vec()))
    }

    /// Short-lived OpenID token that proves our identity to the overlay service.
    pub async fn openid_token(&self) -> Result<(String, String)> {
        let uid = self.session().await.ok_or(NotLoggedIn)?.user_id;
        let v = self
            .post_json(&format!("/_matrix/client/v3/user/{}/openid/request_token", enc(&uid)), &json!({}))
            .await?;
        Ok((
            v["access_token"].as_str().context("no openid access_token")?.to_string(),
            v["matrix_server_name"].as_str().context("no matrix_server_name")?.to_string(),
        ))
    }
}

/// LiveKit room name lk-jwt-service uses for a Matrix room:
/// base64 (standard, unpadded) of sha256 of the compact JSON `[room_id, slot]`.
pub fn livekit_alias(room_id: &str, slot: &str) -> String {
    let data = serde_json::to_string(&json!([room_id, slot])).unwrap();
    base64::engine::general_purpose::STANDARD_NO_PAD.encode(Sha256::digest(data.as_bytes()))
}


#[cfg(test)]
mod tests {
    #[test]
    fn alias_matches_python_probe() {
        // reference value from the Python probe (same algorithm lk-jwt-service uses)
        assert_eq!(
            super::livekit_alias("!abc:harmony.heiseheise.com", "m.call#room"),
            "De7bnq6w77Pr+IMplcbchiyMKvKsVbFpgUDIJhvuX1Q"
        );
    }
}
