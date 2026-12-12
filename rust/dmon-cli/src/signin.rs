//! Google sign-in: the installed-app flow (browser consent, loopback redirect,
//! PKCE) with an OAuth client the user creates. The client and the refresh
//! token live in the system keyring and nowhere else.
use crate::util;
use crate::web::{self, Failure, Request, Send};
use serde_json::{Value, json};
use std::collections::HashMap;
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

pub const CALENDAR_SCOPE: &str = "https://www.googleapis.com/auth/calendar.readonly";
const AUTH_URL: &str = "https://accounts.google.com/o/oauth2/v2/auth";
pub const TOKEN_URL: &str = "https://oauth2.googleapis.com/token";
const REVOKE_URL: &str = "https://oauth2.googleapis.com/revoke";

pub const SETUP: &str = r#"One-time setup (free, about 10 minutes), at https://console.cloud.google.com
  1. Create a project, for example "Dmon".
  2. APIs & Services > Library: enable "Google Calendar API", and for the
     add-ons you want: "Google Tasks API", "People API", "YouTube Data API v3",
     "Google Photos Picker API", "Google Drive API", "Gmail API".
  3. Google Auth Platform > Get started: name the app, choose audience "External".
  4. Google Auth Platform > Audience: "Publish app". (Left in testing,
     Google signs you out every 7 days.)
  5. Google Auth Platform > Clients > Create client > "Desktop app",
     then download its JSON file into ~/Downloads.
  6. Run:  dmon account connect
Google warns that the app is unverified because it is your own: choose
Advanced > Go to Dmon."#;

/// Where the sign-in is kept. Tests use one in memory.
pub trait Keys: Sync {
    /// The stored sign-in, or null.
    fn load(&self) -> Result<Value, Failure>;
    fn save(&self, value: &Value) -> Result<(), Failure>;
    fn clear(&self) -> Result<(), Failure>;
}

pub struct Keyring;

impl Keyring {
    fn schema() -> libsecret::Schema {
        let fields = HashMap::from([("provider", libsecret::SchemaAttributeType::String)]);
        libsecret::Schema::new("org.dmon.Account", libsecret::SchemaFlags::NONE, fields)
    }
}

fn locked(error: glib::Error) -> Failure {
    format!("The system keyring is not available ({})", error.message())
}

const WHO: [(&str, &str); 1] = [("provider", "google")];

impl Keys for Keyring {
    fn load(&self) -> Result<Value, Failure> {
        let raw = libsecret::password_lookup_sync(Some(&Self::schema()), HashMap::from(WHO), gio::Cancellable::NONE)
            .map_err(locked)?;
        Ok(raw.and_then(|text| serde_json::from_str(&text).ok()).unwrap_or_default())
    }

    fn save(&self, value: &Value) -> Result<(), Failure> {
        libsecret::password_store_sync(
            Some(&Self::schema()),
            HashMap::from(WHO),
            Some(&libsecret::COLLECTION_DEFAULT),
            "Dmon Google account",
            &value.to_string(),
            gio::Cancellable::NONE,
        )
        .map_err(|_| "The system keyring refused to store the sign-in".into())
    }

    fn clear(&self) -> Result<(), Failure> {
        libsecret::password_clear_sync(Some(&Self::schema()), HashMap::from(WHO), gio::Cancellable::NONE).map_err(locked)
    }
}

fn read_client(path: &Path) -> Result<Value, Failure> {
    let text = std::fs::read_to_string(path).unwrap_or_default();
    let data: Value = serde_json::from_str(&text).unwrap_or_default();
    let client = &data["installed"];
    match (client["client_id"].as_str(), client["client_secret"].as_str()) {
        (Some(id), Some(secret)) => Ok(json!({"client_id": id, "client_secret": secret})),
        _ => Err(format!("{} is not a 'Desktop app' client file from Google", path.display())),
    }
}

/// The newest client file in ~/Downloads.
fn find_client_file() -> Option<PathBuf> {
    let files = std::fs::read_dir(util::home().join("Downloads")).ok()?.flatten();
    files
        .filter(|e| {
            let name = e.file_name().to_string_lossy().into_owned();
            name.starts_with("client_secret") && name.ends_with(".json")
        })
        .max_by_key(|e| e.metadata().and_then(|m| m.modified()).ok())
        .map(|e| e.path())
}

fn url_safe(bytes: &[u8]) -> String {
    glib::base64_encode(bytes).trim_end_matches('=').replace('+', "-").replace('/', "_")
}

fn secret(bytes: usize) -> Result<String, Failure> {
    let mut data = vec![0; bytes];
    let mut source = std::fs::File::open("/dev/urandom").map_err(|e| e.to_string())?;
    source.read_exact(&mut data).map_err(|e| e.to_string())?;
    Ok(url_safe(&data))
}

fn sha256(text: &str) -> Vec<u8> {
    let mut sum = glib::Checksum::new(glib::ChecksumType::Sha256).expect("SHA-256 is always there");
    sum.update(text.as_bytes());
    let hex = sum.string().unwrap_or_default();
    (0..hex.len() / 2).filter_map(|i| u8::from_str_radix(&hex[2 * i..2 * i + 2], 16).ok()).collect()
}

/// Read one browser request and answer it. Returns the query when it is Google's
/// redirect for this very sign-in.
fn redirect(mut stream: TcpStream, state: &str) -> Option<HashMap<String, String>> {
    stream.set_nonblocking(false).ok()?;
    stream.set_read_timeout(Some(Duration::from_secs(5))).ok()?;
    let mut data = Vec::new();
    let mut chunk = [0; 2048];
    while !data.windows(4).any(|w| w == b"\r\n\r\n") && data.len() < 32 * 1024 {
        match stream.read(&mut chunk) {
            Ok(n) if n > 0 => data.extend_from_slice(&chunk[..n]),
            _ => break,
        }
    }
    let text = String::from_utf8_lossy(&data);
    let target = text.lines().next()?.strip_prefix("GET ")?.split(' ').next()?;
    let query = target.split_once('?').map_or("", |(_, q)| q);
    let pairs = query.split('&').filter_map(|p| p.split_once('='));
    let values: HashMap<String, String> = pairs.map(|(k, v)| (web::unquote(k), web::unquote(v))).collect();
    let mine = values.get("state").is_some_and(|s| s == state);
    let (status, page) = if mine {
        ("200 OK", "<p style='font:16px sans-serif'>Done. You can close this tab and return to Dmon.</p>")
    } else {
        ("404 Not Found", "")
    };
    let length = page.len();
    let _ = write!(
        stream,
        "HTTP/1.1 {status}\r\nContent-Type: text/html; charset=utf-8\r\nContent-Length: {length}\r\nConnection: close\r\n\r\n{page}"
    );
    mine.then_some(values)
}

/// Run the browser consent and return Google's token response.
fn authorize(client: &Value, show: &dyn Fn(&str), send: Send, timeout: Duration) -> Result<Value, Failure> {
    let (verifier, state) = (secret(64)?, secret(24)?);
    let challenge = url_safe(&sha256(&verifier));
    let offline = |e: std::io::Error| format!("The sign-in page could not be prepared ({e})");
    let server = TcpListener::bind("127.0.0.1:0").map_err(offline)?;
    server.set_nonblocking(true).map_err(offline)?;
    let back = format!("http://127.0.0.1:{}", server.local_addr().map_err(offline)?.port());
    let scopes = scopes().join(" ");
    let [id, key] = ["client_id", "client_secret"].map(|k| client[k].as_str().unwrap_or(""));
    show(&format!(
        "{AUTH_URL}?{}",
        web::query(&[
            ("client_id", id),
            ("redirect_uri", &back),
            ("response_type", "code"),
            ("scope", &scopes),
            ("state", &state),
            ("code_challenge", &challenge),
            ("code_challenge_method", "S256"),
            ("access_type", "offline"),
            ("prompt", "consent"),
        ])
    ));
    let deadline = Instant::now() + timeout;
    let answer = loop {
        if let Ok((stream, _)) = server.accept() {
            if let Some(answer) = redirect(stream, &state) {
                break answer;
            }
            continue;
        }
        if Instant::now() > deadline {
            return Err("Sign-in timed out".into());
        }
        std::thread::sleep(Duration::from_millis(50));
    };
    let code = answer.get("code").ok_or("Sign-in was cancelled")?;
    let form = [
        ("client_id", id),
        ("client_secret", key),
        ("code", code),
        ("code_verifier", &verifier),
        ("grant_type", "authorization_code"),
        ("redirect_uri", &back),
    ];
    send(&Request { url: TOKEN_URL, form: Some(&form), ..Request::default() })
}

/// Everything Dmon may ask for. Google's screen lets the user untick any of them.
pub fn scopes() -> Vec<String> {
    let base = ["openid", "email", "profile", CALENDAR_SCOPE].map(String::from);
    let addons = crate::account::ADDONS.iter().map(|(_, scope, _)| format!("https://www.googleapis.com/auth/{scope}"));
    base.into_iter().chain(addons).collect()
}

/// Sign in and keep the result in the keyring.
pub fn connect(client_file: Option<&Path>, show: &dyn Fn(&str), keys: &dyn Keys, send: Send) -> Result<(), Failure> {
    let client = match client_file {
        Some(path) => read_client(path)?,
        None => {
            let stored = keys.load()?;
            if stored["client_id"].is_string() {
                json!({"client_id": stored["client_id"], "client_secret": stored["client_secret"]})
            } else {
                read_client(&find_client_file().ok_or(SETUP)?)?
            }
        }
    };
    let tokens = authorize(&client, show, send, Duration::from_secs(300))?;
    let Some(lasting) = tokens["refresh_token"].as_str().filter(|t| !t.is_empty()) else {
        return Err("Google did not return a lasting sign-in. Try again".into());
    };
    if !tokens["scope"].as_str().unwrap_or("").split(' ').any(|s| s == CALENDAR_SCOPE) {
        return Err("Calendar access was not ticked on Google's screen. Run connect again".into());
    }
    crate::google::forget_cache();
    let mut saved = client;
    saved["refresh_token"] = json!(lasting);
    keys.save(&saved)
}

/// Forget the account here and revoke it at Google. True if revoked.
pub fn disconnect(keys: &dyn Keys, send: Send) -> Result<bool, Failure> {
    let stored = keys.load()?;
    let revoked = stored["refresh_token"].as_str().is_some_and(|token| {
        send(&Request { url: REVOKE_URL, form: Some(&[("token", token)]), ..Request::default() }).is_ok()
    });
    keys.clear()?;
    crate::google::forget_cache();
    Ok(revoked)
}

/// A fresh access token: {"access_token", "expires_in", "scope"}.
pub fn refresh(keys: &dyn Keys, send: Send) -> Result<Value, Failure> {
    let stored = keys.load()?;
    let [id, key, token] = ["client_id", "client_secret", "refresh_token"].map(|k| stored[k].as_str().unwrap_or(""));
    if token.is_empty() {
        crate::google::forget_cache();
        return Err("No Google account connected. Run: dmon account connect".into());
    }
    let form = [("client_id", id), ("client_secret", key), ("refresh_token", token), ("grant_type", "refresh_token")];
    let answer = send(&Request { url: TOKEN_URL, form: Some(&form), ..Request::default() })?;
    if !answer["access_token"].is_string() {
        return Err("Google: unexpected answer".into());
    }
    Ok(answer)
}

pub fn access_token(keys: &dyn Keys, send: Send) -> Result<String, Failure> {
    Ok(refresh(keys, send)?["access_token"].as_str().unwrap_or("").to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;

    #[test]
    fn browser_flow_checks_the_state_and_uses_pkce() {
        let opened = Mutex::new(HashMap::new());
        let show = |url: &str| {
            let pairs = url.split_once('?').unwrap().1.split('&').filter_map(|p| p.split_once('='));
            let query: HashMap<String, String> = pairs.map(|(k, v)| (k.into(), web::unquote(v))).collect();
            let port: u16 = query["redirect_uri"].rsplit(':').next().unwrap().parse().unwrap();
            let state = query["state"].clone();
            *opened.lock().unwrap() = query;
            std::thread::spawn(move || {
                for target in ["/?state=forged&code=evil".to_string(), format!("/?state={state}&code=good")] {
                    let mut s = TcpStream::connect(("127.0.0.1", port)).unwrap();
                    write!(s, "GET {target} HTTP/1.1\r\nHost: x\r\n\r\n").unwrap();
                    let _ = s.read_to_string(&mut String::new());
                }
            });
        };
        let sent = Mutex::new(HashMap::new());
        let send = |r: &Request| {
            let form = r.form.unwrap().iter().map(|(k, v)| (k.to_string(), v.to_string()));
            *sent.lock().unwrap() = form.collect();
            Ok(json!({"refresh_token": "r"}))
        };
        let client = json!({"client_id": "i", "client_secret": "s"});
        authorize(&client, &show, &send, Duration::from_secs(10)).unwrap();
        let (opened, sent) = (opened.into_inner().unwrap(), sent.into_inner().unwrap());
        assert_eq!(sent["code"], "good");
        assert_eq!(opened["code_challenge_method"], "S256");
        assert_eq!(opened["code_challenge"], url_safe(&sha256(&sent["code_verifier"])));
        // Mail is metadata only (sender, subject, unread count): never message text.
        let scopes: Vec<&str> = opened["scope"].split(' ').collect();
        assert!(scopes.contains(&"https://www.googleapis.com/auth/gmail.metadata"));
        for full in ["https://mail.google.com/", "https://www.googleapis.com/auth/gmail.readonly",
                     "https://www.googleapis.com/auth/gmail.modify", "https://www.googleapis.com/auth/drive"] {
            assert!(!scopes.contains(&full));
        }
    }

    #[test]
    fn client_file_must_be_the_desktop_type() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("c.json");
        std::fs::write(&path, r#"{"web":{"client_id":"i"}}"#).unwrap();
        assert!(read_client(&path).is_err());
        std::fs::write(&path, r#"{"installed":{"client_id":"i","client_secret":"s","x":1}}"#).unwrap();
        assert_eq!(read_client(&path).unwrap(), json!({"client_id": "i", "client_secret": "s"}));
    }

    #[test]
    fn known_hash() {
        assert_eq!(url_safe(&sha256("abc")), "ungWv48Bz-pBQUDeXa4iI7ADYaOWF3qctBD_YfIAFa0");
    }
}
