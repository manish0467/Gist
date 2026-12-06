//! OAuth2 (authorization code + PKCE, loopback redirect) for Gmail and
//! Microsoft 365, plus credential resolution for IMAP/SMTP.
//!
//! Gist does not ship client IDs: register a "Desktop app" client with Google
//! or Microsoft and enter it in Settings (or set GIST_GOOGLE_CLIENT_ID /
//! GIST_GOOGLE_CLIENT_SECRET / GIST_MICROSOFT_CLIENT_ID).

use crate::models::{Account, AuthKind};
use crate::secrets;
use crate::storage::Storage;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use base64::Engine as _;
use rand::Rng;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::io::{BufRead, BufReader, Write};
use std::net::TcpListener;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

/// What to authenticate IMAP/SMTP with.
#[derive(Clone)]
pub enum Credential {
    Password(String),
    Bearer(String),
}

pub struct Provider {
    pub auth_url: &'static str,
    pub token_url: &'static str,
    pub scope: &'static str,
    pub client_id: String,
    pub client_secret: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct TokenSet {
    pub access_token: String,
    pub refresh_token: String,
    /// Unix seconds.
    pub expires_at: i64,
}

fn now() -> i64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(0)
}

fn setting_or_env(storage: &Storage, key: &str, env: &str) -> String {
    if let Ok(v) = std::env::var(env) {
        if !v.trim().is_empty() {
            return v.trim().to_string();
        }
    }
    storage.get_setting(key).ok().flatten().unwrap_or_default().trim().to_string()
}

pub fn provider(storage: &Storage, kind: AuthKind) -> Result<Provider, String> {
    let p = match kind {
        AuthKind::OauthGoogle => Provider {
            auth_url: "https://accounts.google.com/o/oauth2/v2/auth",
            token_url: "https://oauth2.googleapis.com/token",
            scope: "https://mail.google.com/",
            client_id: setting_or_env(storage, "oauth.google.client_id", "GIST_GOOGLE_CLIENT_ID"),
            client_secret: setting_or_env(storage, "oauth.google.client_secret", "GIST_GOOGLE_CLIENT_SECRET"),
        },
        AuthKind::OauthMicrosoft => Provider {
            auth_url: "https://login.microsoftonline.com/common/oauth2/v2.0/authorize",
            token_url: "https://login.microsoftonline.com/common/oauth2/v2.0/token",
            scope: "https://outlook.office.com/IMAP.AccessAsUser.All https://outlook.office.com/SMTP.Send offline_access",
            client_id: setting_or_env(storage, "oauth.microsoft.client_id", "GIST_MICROSOFT_CLIENT_ID"),
            client_secret: String::new(),
        },
        AuthKind::Password => return Err("Not an OAuth account".into()),
    };
    if p.client_id.is_empty() {
        return Err(format!(
            "No OAuth client ID configured for {}. Add one in Settings → Sign-in.",
            if kind == AuthKind::OauthGoogle { "Google" } else { "Microsoft" }
        ));
    }
    Ok(p)
}

pub fn pkce_pair() -> (String, String) {
    let mut bytes = [0u8; 48];
    rand::thread_rng().fill(&mut bytes[..]);
    let verifier = URL_SAFE_NO_PAD.encode(bytes);
    let challenge = URL_SAFE_NO_PAD.encode(Sha256::digest(verifier.as_bytes()));
    (verifier, challenge)
}

/// A started authorization: open `url` in the browser, then call `finish`.
pub struct PendingAuth {
    pub url: String,
    listener: TcpListener,
    verifier: String,
    state: String,
    redirect_uri: String,
}

pub fn begin(p: &Provider, login_hint: &str) -> Result<PendingAuth, String> {
    let listener = TcpListener::bind("127.0.0.1:0").map_err(|e| format!("Could not open loopback port: {}", e))?;
    let port = listener.local_addr().map_err(|e| e.to_string())?.port();
    let redirect_uri = format!("http://127.0.0.1:{}", port);
    let (verifier, challenge) = pkce_pair();
    let state = URL_SAFE_NO_PAD.encode(rand::thread_rng().gen::<[u8; 16]>());

    let mut url = url::Url::parse(p.auth_url).map_err(|e| e.to_string())?;
    {
        let mut q = url.query_pairs_mut();
        q.append_pair("client_id", &p.client_id)
            .append_pair("redirect_uri", &redirect_uri)
            .append_pair("response_type", "code")
            .append_pair("scope", p.scope)
            .append_pair("code_challenge", &challenge)
            .append_pair("code_challenge_method", "S256")
            .append_pair("state", &state)
            .append_pair("access_type", "offline")
            .append_pair("prompt", "consent");
        if !login_hint.is_empty() {
            q.append_pair("login_hint", login_hint);
        }
    }
    Ok(PendingAuth { url: url.to_string(), listener, verifier, state, redirect_uri })
}

impl PendingAuth {
    /// Waits for the browser redirect and exchanges the code for tokens.
    pub fn finish(self, p: &Provider, timeout: Duration) -> Result<TokenSet, String> {
        let code = wait_for_code(&self.listener, &self.state, timeout)?;
        let mut form = vec![
            ("grant_type", "authorization_code".to_string()),
            ("code", code),
            ("redirect_uri", self.redirect_uri.clone()),
            ("client_id", p.client_id.clone()),
            ("code_verifier", self.verifier.clone()),
        ];
        if !p.client_secret.is_empty() {
            form.push(("client_secret", p.client_secret.clone()));
        }
        let tokens = token_request(p, &form, "")?;
        if tokens.refresh_token.is_empty() {
            return Err("The provider did not return a refresh token.".into());
        }
        Ok(tokens)
    }
}

fn wait_for_code(listener: &TcpListener, state: &str, timeout: Duration) -> Result<String, String> {
    listener.set_nonblocking(true).map_err(|e| e.to_string())?;
    let deadline = Instant::now() + timeout;
    loop {
        match listener.accept() {
            Ok((stream, _)) => {
                stream.set_nonblocking(false).ok();
                stream.set_read_timeout(Some(Duration::from_secs(10))).ok();
                let mut reader = BufReader::new(&stream);
                let mut request_line = String::new();
                if reader.read_line(&mut request_line).is_err() {
                    continue;
                }
                let result = parse_redirect(&request_line, state);
                let (status, text) = match &result {
                    Ok(Some(_)) => ("200 OK", "Signed in to Gist. You can close this tab."),
                    Ok(None) => ("404 Not Found", "Not found."),
                    Err(_) => ("400 Bad Request", "Sign-in failed. Return to Gist for details."),
                };
                let body = format!(
                    "<!doctype html><meta charset=utf-8><title>Gist</title>\
                     <body style=\"font-family:sans-serif;background:#121316;color:#eee;display:grid;place-items:center;height:90vh\">\
                     <p>{}</p></body>",
                    text
                );
                let mut s = &stream;
                let _ = write!(
                    s,
                    "HTTP/1.1 {}\r\nContent-Type: text/html; charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                    status,
                    body.len(),
                    body
                );
                match result {
                    Ok(Some(code)) => return Ok(code),
                    Ok(None) => continue, // favicon etc.
                    Err(e) => return Err(e),
                }
            }
            Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                if Instant::now() > deadline {
                    return Err("Timed out waiting for the browser sign-in.".into());
                }
                std::thread::sleep(Duration::from_millis(150));
            }
            Err(e) => return Err(format!("Loopback listener error: {}", e)),
        }
    }
}

/// Parses `GET /?code=..&state=.. HTTP/1.1`. Ok(None) for unrelated requests.
pub fn parse_redirect(request_line: &str, expected_state: &str) -> Result<Option<String>, String> {
    let target = request_line.split_whitespace().nth(1).unwrap_or("");
    let url = url::Url::parse(&format!("http://localhost{}", target)).map_err(|e| e.to_string())?;
    let mut code = None;
    let mut state = None;
    let mut error = None;
    for (k, v) in url.query_pairs() {
        match k.as_ref() {
            "code" => code = Some(v.into_owned()),
            "state" => state = Some(v.into_owned()),
            "error" => error = Some(v.into_owned()),
            "error_description" => error = Some(v.into_owned()),
            _ => {}
        }
    }
    if let Some(e) = error {
        return Err(format!("Sign-in was not completed: {}", e));
    }
    match (code, state) {
        (Some(c), Some(s)) if s == expected_state => Ok(Some(c)),
        (Some(_), _) => Err("Sign-in response had a mismatched state; please try again.".into()),
        _ => Ok(None),
    }
}

fn token_request(p: &Provider, form: &[(&str, String)], old_refresh: &str) -> Result<TokenSet, String> {
    let pairs: Vec<(&str, &str)> = form.iter().map(|(k, v)| (*k, v.as_str())).collect();
    let resp = crate::http::agent(Duration::from_secs(10), Duration::from_secs(30))?
        .post(p.token_url)
        .timeout(Duration::from_secs(30))
        .send_form(&pairs);
    let json: serde_json::Value = match resp {
        Ok(r) => r.into_json().map_err(|e| format!("Bad token response: {}", e))?,
        Err(ureq::Error::Status(code, r)) => {
            let body: serde_json::Value = r.into_json().unwrap_or_default();
            let desc = body["error_description"].as_str().or(body["error"].as_str()).unwrap_or("unknown error");
            return Err(format!("Token request failed ({}): {}", code, desc));
        }
        Err(e) => return Err(format!("Token request failed: {}", e)),
    };
    let access = json["access_token"].as_str().unwrap_or_default().to_string();
    if access.is_empty() {
        return Err("Token response had no access token.".into());
    }
    Ok(TokenSet {
        access_token: access,
        refresh_token: json["refresh_token"].as_str().unwrap_or(old_refresh).to_string(),
        expires_at: now() + json["expires_in"].as_i64().unwrap_or(3600),
    })
}

pub fn refresh(p: &Provider, refresh_token: &str) -> Result<TokenSet, String> {
    let mut form = vec![
        ("grant_type", "refresh_token".to_string()),
        ("refresh_token", refresh_token.to_string()),
        ("client_id", p.client_id.clone()),
    ];
    if !p.client_secret.is_empty() {
        form.push(("client_secret", p.client_secret.clone()));
    }
    token_request(p, &form, refresh_token)
}

pub fn store_tokens(account_id: &str, tokens: &TokenSet) -> Result<(), String> {
    let json = serde_json::to_string(tokens).map_err(|e| e.to_string())?;
    secrets::set(&secrets::oauth_key(account_id), &json)
}

/// Looks up the secret to log in with, refreshing OAuth access tokens as needed.
pub fn credential(storage: &Storage, account: &Account) -> Result<Credential, String> {
    match account.auth {
        AuthKind::Password => secrets::get(&secrets::password_key(&account.id))?
            .map(Credential::Password)
            .ok_or_else(|| format!("No password stored for {}. Re-enter it in account settings.", account.email)),
        kind => {
            let raw = secrets::get(&secrets::oauth_key(&account.id))?
                .ok_or_else(|| format!("{} is not signed in. Sign in again from account settings.", account.email))?;
            let mut tokens: TokenSet = serde_json::from_str(&raw).map_err(|e| e.to_string())?;
            if tokens.expires_at - 120 <= now() {
                let p = provider(storage, kind)?;
                tokens = refresh(&p, &tokens.refresh_token)?;
                store_tokens(&account.id, &tokens)?;
            }
            Ok(Credential::Bearer(tokens.access_token))
        }
    }
}

/// SASL XOAUTH2 for the imap crate.
pub struct XOAuth2 {
    pub user: String,
    pub token: String,
}

impl imap::Authenticator for XOAuth2 {
    type Response = String;
    fn process(&self, _challenge: &[u8]) -> Self::Response {
        format!("user={}\x01auth=Bearer {}\x01\x01", self.user, self.token)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pkce_challenge_matches_rfc7636() {
        // Appendix B of RFC 7636.
        let verifier = "dBjftJeZ4CVP-mB92K27uhbUJU1p1r_wW1gFWFOEjXk";
        let challenge = URL_SAFE_NO_PAD.encode(Sha256::digest(verifier.as_bytes()));
        assert_eq!(challenge, "E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM");
        let (v, c) = pkce_pair();
        assert!(v.len() >= 43);
        assert_eq!(c, URL_SAFE_NO_PAD.encode(Sha256::digest(v.as_bytes())));
    }

    #[test]
    fn parses_redirects() {
        assert_eq!(
            parse_redirect("GET /?state=abc&code=4%2F0Ab HTTP/1.1\r\n", "abc").unwrap(),
            Some("4/0Ab".to_string())
        );
        assert_eq!(parse_redirect("GET /favicon.ico HTTP/1.1", "abc").unwrap(), None);
        assert!(parse_redirect("GET /?state=zzz&code=x HTTP/1.1", "abc").is_err());
        assert!(parse_redirect("GET /?error=access_denied&state=abc HTTP/1.1", "abc").is_err());
    }

    #[test]
    fn loopback_round_trip() {
        let storage = Storage::new(":memory:").unwrap();
        storage.set_setting("oauth.microsoft.client_id", "test-client").unwrap();
        let p = provider(&storage, AuthKind::OauthMicrosoft).unwrap();
        let pending = begin(&p, "me@example.com").unwrap();
        assert!(pending.url.contains("code_challenge_method=S256"));
        assert!(pending.url.contains("login_hint=me%40example.com"));

        let redirect = pending.redirect_uri.clone();
        let state = pending.state.clone();
        let t = std::thread::spawn(move || {
            let addr = redirect.trim_start_matches("http://");
            let mut s = std::net::TcpStream::connect(addr).unwrap();
            write!(s, "GET /?code=thecode&state={} HTTP/1.1\r\nHost: x\r\n\r\n", state).unwrap();
            let mut out = String::new();
            std::io::Read::read_to_string(&mut s, &mut out).unwrap();
            out
        });
        let code = wait_for_code(&pending.listener, &pending.state, Duration::from_secs(5)).unwrap();
        assert_eq!(code, "thecode");
        assert!(t.join().unwrap().contains("200 OK"));
    }

    #[test]
    fn missing_client_id_is_explained() {
        std::env::remove_var("GIST_GOOGLE_CLIENT_ID");
        let storage = Storage::new(":memory:").unwrap();
        let err = provider(&storage, AuthKind::OauthGoogle).err().unwrap();
        assert!(err.contains("client ID"));
    }

    #[test]
    fn xoauth2_string() {
        use imap::Authenticator;
        let a = XOAuth2 { user: "u@x.com".into(), token: "tok".into() };
        assert_eq!(a.process(b""), "user=u@x.com\x01auth=Bearer tok\x01\x01");
    }
}
