//! Authorization Code + PKCE against accounts.spotify.com. No client secret.

use anyhow::{Context as _, Result, anyhow, bail};
use base64::{Engine as _, engine::general_purpose::URL_SAFE_NO_PAD};
use rand::{Rng as _, distr::Alphanumeric};
use serde::{Deserialize, Serialize};
use sha2::{Digest as _, Sha256};
use std::{
    fs,
    io::{Read as _, Write as _},
    net::TcpListener,
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

pub const REDIRECT_URI: &str = "http://127.0.0.1:8898/callback";
const SCOPES: &str = "user-read-private user-library-read user-library-modify user-follow-read \
user-follow-modify user-top-read user-read-recently-played user-read-playback-state \
user-modify-playback-state user-read-currently-playing playlist-read-private \
playlist-read-collaborative playlist-modify-public playlist-modify-private";

/// Debug builds may be pointed at a mock server; release builds never are, so
/// an environment variable cannot redirect real tokens.
pub fn endpoint(var: &str, default: &str) -> String {
    if cfg!(debug_assertions) {
        if let Ok(v) = std::env::var(var) {
            return v;
        }
    }
    default.to_string()
}

fn accounts() -> String {
    endpoint("SPOTIFLY_ACCOUNTS_BASE", "https://accounts.spotify.com")
}

#[derive(Clone, Serialize, Deserialize)]
pub struct Session {
    pub client_id: String,
    pub access_token: String,
    pub refresh_token: String,
    pub expires_at: u64,
}

#[derive(Deserialize)]
struct TokenResponse {
    access_token: String,
    refresh_token: Option<String>,
    expires_in: u64,
}

pub fn now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_secs()
}

/// Windows: `%APPDATA%\spotifly`. Elsewhere: `~/spotifly`.
pub fn data_dir() -> Result<PathBuf> {
    let dir = match std::env::var_os("SPOTIFLY_DATA_DIR") {
        Some(d) => PathBuf::from(d),
        None => {
            let base = if cfg!(windows) { dirs::data_dir() } else { dirs::home_dir() };
            let dir = base.context("no data directory")?.join("spotifly");
            if let Some(old) = dirs::data_dir() {
                adopt(&old.join("gpui-spot"), &dir);
            }
            dir
        }
    };
    fs::create_dir_all(&dir)?;
    Ok(dir)
}

/// Moves the folder used before the app was renamed, keeping the sign-in and
/// the paired player. Never replaces an existing folder.
fn adopt(old: &Path, new: &Path) {
    if old.is_dir() && !new.exists() {
        if let Err(e) = fs::rename(old, new) {
            eprintln!("could not move {} to {}: {e}", old.display(), new.display());
        }
    }
}

#[test]
fn adopts_the_old_folder_once() {
    let root = std::env::temp_dir().join(format!("spotifly-adopt-{}", std::process::id()));
    let (old, new) = (root.join("old"), root.join("new"));
    fs::create_dir_all(&old).unwrap();
    fs::write(old.join("session.json"), "first").unwrap();
    adopt(&old, &new);
    assert!(!old.exists());
    fs::create_dir_all(&old).unwrap();
    fs::write(old.join("session.json"), "second").unwrap();
    adopt(&old, &new);
    assert_eq!(fs::read_to_string(new.join("session.json")).unwrap(), "first");
    fs::remove_dir_all(root).unwrap();
}

impl Session {
    pub fn load() -> Option<Session> {
        let text = fs::read_to_string(data_dir().ok()?.join("session.json")).ok()?;
        serde_json::from_str(&text).ok()
    }

    /// Written via a temp file so an interrupted write can't lose the token,
    /// and created 0600 so no other account can read it.
    pub fn save(&self) -> Result<()> {
        let dir = data_dir()?;
        let tmp = dir.join("session.json.tmp");
        let _ = fs::remove_file(&tmp);
        let mut options = fs::OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt as _;
            options.mode(0o600);
        }
        let mut f = options.open(&tmp)?;
        f.write_all(&serde_json::to_vec_pretty(self)?)?;
        f.sync_all()?;
        drop(f);
        fs::rename(tmp, dir.join("session.json"))?;
        Ok(())
    }

    pub fn delete() {
        if let Ok(d) = data_dir() {
            let _ = fs::remove_file(d.join("session.json"));
        }
    }

    pub fn refresh(&mut self, agent: &ureq::Agent) -> Result<()> {
        let t = token_request(agent, &[
            ("grant_type", "refresh_token"),
            ("refresh_token", &self.refresh_token),
            ("client_id", &self.client_id),
        ])?;
        self.access_token = t.access_token;
        if let Some(r) = t.refresh_token {
            self.refresh_token = r;
        }
        self.expires_at = now() + t.expires_in;
        self.save()
    }
}

/// Returned (wrapped in anyhow) when Spotify says the grant is gone.
#[derive(Debug)]
pub struct SignedOut;
impl std::fmt::Display for SignedOut {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Your Spotify session has expired. Please sign in again.")
    }
}
impl std::error::Error for SignedOut {}

fn token_request(agent: &ureq::Agent, form: &[(&str, &str)]) -> Result<TokenResponse> {
    match agent.post(&format!("{}/api/token", accounts())).send_form(form) {
        Ok(r) => Ok(r.into_json()?),
        Err(ureq::Error::Status(code, r)) => {
            let body = r.into_string().unwrap_or_default();
            if body.contains("invalid_grant") {
                return Err(anyhow!(SignedOut));
            }
            bail!("Spotify rejected the sign-in ({code}): {body}")
        }
        Err(e) => Err(e.into()),
    }
}

fn random(n: usize) -> String {
    rand::rng().sample_iter(Alphanumeric).take(n).map(char::from).collect()
}

/// Runs the whole browser flow. `open_url` is called once the listener is up.
pub fn sign_in(client_id: &str, cancel: Arc<AtomicBool>, open_url: impl FnOnce(&str)) -> Result<Session> {
    let listener = TcpListener::bind("127.0.0.1:8898")
        .context("Port 8898 is in use; close whatever is using it and try again")?;
    listener.set_nonblocking(true)?;

    let verifier = random(96);
    let state = random(24);
    let challenge = URL_SAFE_NO_PAD.encode(Sha256::digest(verifier.as_bytes()));
    let url = url::Url::parse_with_params(&format!("{}/authorize", accounts()), &[
        ("client_id", client_id),
        ("response_type", "code"),
        ("redirect_uri", REDIRECT_URI),
        ("scope", SCOPES),
        ("state", &state),
        ("code_challenge_method", "S256"),
        ("code_challenge", &challenge),
    ])?;
    open_url(url.as_str());

    let code = wait_for_code(&listener, &state, &cancel)?;
    let agent = crate::api::agent();
    let t = token_request(&agent, &[
        ("grant_type", "authorization_code"),
        ("code", &code),
        ("redirect_uri", REDIRECT_URI),
        ("client_id", client_id),
        ("code_verifier", &verifier),
    ])?;
    let session = Session {
        client_id: client_id.to_string(),
        access_token: t.access_token,
        refresh_token: t.refresh_token.context("Spotify returned no refresh token")?,
        expires_at: now() + t.expires_in,
    };
    session.save()?;
    Ok(session)
}

fn wait_for_code(listener: &TcpListener, state: &str, cancel: &AtomicBool) -> Result<String> {
    let deadline = Instant::now() + Duration::from_secs(300);
    loop {
        if cancel.load(Ordering::Relaxed) {
            bail!("Sign-in cancelled");
        }
        if Instant::now() > deadline {
            bail!("Timed out waiting for the browser");
        }
        let Ok((mut stream, _)) = listener.accept() else {
            std::thread::sleep(Duration::from_millis(100));
            continue;
        };
        stream.set_nonblocking(false)?;
        stream.set_read_timeout(Some(Duration::from_secs(2)))?;
        // Only the request line matters; keep reading until it is complete.
        let mut buf = Vec::new();
        let mut chunk = [0u8; 2048];
        while !buf.contains(&b'\n') && buf.len() < 16 * 1024 {
            match stream.read(&mut chunk) {
                Ok(n) if n > 0 => buf.extend_from_slice(&chunk[..n]),
                _ => break,
            }
        }
        let head = String::from_utf8_lossy(&buf);
        let outcome = parse_callback(head.lines().next().unwrap_or_default(), state);
        let (status, message) = match &outcome {
            Some(Ok(_)) => ("200 OK", "You're signed in. You can close this tab."),
            Some(Err(_)) => ("400 Bad Request", "Sign-in failed. Return to the app and try again."),
            None => ("404 Not Found", "Not found"),
        };
        let body = format!(
            "<!doctype html><meta charset=utf-8><title>spotifly</title><body style='font:20px -apple-system;\
display:grid;place-items:center;height:90vh;background:#161618;color:#fff'>{message}"
        );
        let _ = write!(
            stream,
            "HTTP/1.1 {status}\r\nContent-Type: text/html\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
            body.len()
        );
        if let Some(result) = outcome {
            return result;
        }
    }
}

/// `None` means "not our callback, keep waiting": browsers also ask for
/// /favicon.ico, and a wrong `state` isn't a reply to our request.
fn parse_callback(line: &str, state: &str) -> Option<Result<String>> {
    let target = line.strip_prefix("GET ")?.split(' ').next()?;
    let url = url::Url::parse("http://127.0.0.1").ok()?.join(target).ok()?;
    if url.path() != "/callback" {
        return None;
    }
    let get = |k: &str| url.query_pairs().find(|(key, _)| key == k).map(|(_, v)| v.into_owned());
    if get("state").as_deref() != Some(state) {
        return None;
    }
    Some(match (get("code"), get("error")) {
        (Some(code), _) => Ok(code),
        (_, Some(e)) if e == "access_denied" => Err(anyhow!("You declined access in the browser")),
        (_, e) => Err(anyhow!("Spotify returned an error: {}", e.unwrap_or_default())),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn callback() {
        assert_eq!(parse_callback("GET /callback?code=abc&state=s HTTP/1.1", "s").unwrap().unwrap(), "abc");
        assert!(parse_callback("GET /favicon.ico HTTP/1.1", "s").is_none());
        assert!(parse_callback("GET /callback?code=abc&state=evil HTTP/1.1", "s").is_none());
        assert!(parse_callback("GET /callback?error=access_denied&state=s HTTP/1.1", "s").unwrap().is_err());
    }
}
