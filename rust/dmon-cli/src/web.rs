//! HTTPS to Google through curl.
//!
//! The whole request goes to curl through a pipe: tokens and secrets are never
//! in a command line, a file or an error message.
use serde_json::Value;
use std::io::{Read, Write};
use std::process::{Command, Stdio};

/// Something to tell the user.
pub type Failure = String;

#[derive(Clone, Copy, Default)]
pub struct Request<'a> {
    pub url: &'a str,
    pub token: &'a str,
    /// Posted as a web form.
    pub form: Option<&'a [(&'a str, &'a str)]>,
    /// Sent as JSON (POST unless `method` says otherwise).
    pub body: Option<&'a Value>,
    pub method: &'a str,
}

impl<'a> Request<'a> {
    pub fn get(url: &'a str, token: &'a str) -> Request<'a> {
        Request { url, token, ..Request::default() }
    }
}

/// Answers a request. Tests pass their own.
pub type Send<'a> = &'a (dyn Fn(&Request) -> Result<Value, Failure> + Sync);

/// Percent-encode everything but letters, digits, `_.-~` and the bytes in `safe`.
pub fn quote(text: &str, safe: &str) -> String {
    let mut out = String::new();
    for &b in text.as_bytes() {
        if b.is_ascii_alphanumeric() || b"_.-~".contains(&b) || safe.as_bytes().contains(&b) {
            out.push(b as char);
        } else {
            out += &format!("%{b:02X}");
        }
    }
    out
}

pub fn unquote(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut out = Vec::new();
    let mut i = 0;
    while i < bytes.len() {
        let code = (bytes[i] == b'%').then(|| text.get(i + 1..i + 3)).flatten();
        match code.and_then(|hex| u8::from_str_radix(hex, 16).ok()) {
            Some(b) => {
                out.push(b);
                i += 2;
            }
            None => out.push(if bytes[i] == b'+' { b' ' } else { bytes[i] }),
        }
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// `a=1&b=two+words`
pub fn query(pairs: &[(&str, &str)]) -> String {
    let part = |text: &str| quote(text, " ").replace(' ', "+");
    pairs.iter().map(|(k, v)| format!("{}={}", part(k), part(v))).collect::<Vec<_>>().join("&")
}

/// One `name = "value"` line of a curl config file.
fn option(name: &str, value: &str) -> String {
    let value = value.replace('\\', "\\\\").replace('"', "\\\"").replace('\n', "\\n").replace('\r', "\\r");
    format!("{name} = \"{value}\"\n")
}

/// Run curl with its options on a pipe. Returns the HTTP status and at most `limit` bytes.
fn curl(config: &str, seconds: u32, limit: usize) -> Result<(u16, Vec<u8>), Failure> {
    let offline = |why: &str| format!("No connection to Google ({why})");
    // the status goes to stderr, so the body stays exactly what the server sent
    let mut child = Command::new("curl")
        .args(["-q", "-s", "--proto", "=https", "--proto-redir", "=https", "--max-time", &seconds.to_string()])
        .args(["-w", "%{stderr}%{http_code}", "-K", "-"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|_| offline("curl is not installed"))?;
    // dropping stdin ends the config
    let sent = child.stdin.take().is_some_and(|mut pipe| pipe.write_all(config.as_bytes()).is_ok());
    let mut body = Vec::new();
    let read = child.stdout.take().map(|pipe| pipe.take(limit as u64 + 1).read_to_end(&mut body));
    if body.len() > limit {
        let _ = child.kill();
        let _ = child.wait();
        return Err("Google: the answer is too large".into());
    }
    let mut status = String::new();
    if let Some(mut pipe) = child.stderr.take() {
        let _ = pipe.read_to_string(&mut status);
    }
    let done = child.wait().map_err(|_| offline("no answer"))?;
    if !sent || !done.success() || !matches!(read, Some(Ok(_))) {
        return Err(offline(match done.code() {
            Some(6) => "server not found",
            Some(7) => "could not connect",
            Some(28) => "timed out",
            Some(35 | 51 | 58 | 60) => "the secure connection failed",
            _ => "no answer",
        }));
    }
    Ok((status.trim().parse().unwrap_or(0), body))
}

fn bearer(token: &str) -> Result<String, Failure> {
    match token {
        "" => Ok(String::new()),
        t if t.chars().any(char::is_control) => Err("the saved sign-in is damaged. Run: dmon account connect".into()),
        t => Ok(option("header", &format!("Authorization: Bearer {t}"))),
    }
}

pub fn send(r: &Request) -> Result<Value, Failure> {
    let mut config = option("url", r.url) + &bearer(r.token)?;
    let mut method = r.method;
    if let Some(body) = r.body {
        config += &option("header", "Content-Type: application/json");
        config += &option("data-raw", &body.to_string());
    } else if let Some(form) = r.form {
        config += &option("data-raw", &query(form));
    } else if matches!(method, "POST" | "PATCH" | "PUT") {
        config += &option("data-raw", "");
    }
    if method == "POST" {
        method = ""; // sending data already makes it a POST
    }
    if !method.is_empty() {
        config += &option("request", method);
    }
    let (status, body) = curl(&config, 20, 4 * 1024 * 1024)?;
    answer(status, &body)
}

fn answer(status: u16, body: &[u8]) -> Result<Value, Failure> {
    let parsed = serde_json::from_slice::<Value>(body);
    if (200..300).contains(&status) {
        if body.trim_ascii().is_empty() {
            return Ok(Value::Object(Default::default()));
        }
        return parsed.map_err(|_| "Google: unexpected answer".into());
    }
    let detail = parsed.unwrap_or_default();
    let error = &detail["error"];
    if *error == "invalid_grant" {
        return Err("Google ended this sign-in. Run: dmon account connect".into());
    }
    let message = error["message"].as_str().or(detail["error_description"].as_str()).or(error.as_str());
    match message.filter(|m| !m.is_empty()) {
        Some(message) => Err(format!("Google: {message}")),
        None => Err(format!("Google: HTTP {status}")),
    }
}

/// Download a file, following redirects. curl drops the token when one leaves the host.
pub fn download(url: &str, token: &str, seconds: u32, limit: usize) -> Result<Vec<u8>, Failure> {
    let config = option("url", url) + &bearer(token)? + "location\n";
    match curl(&config, seconds, limit)? {
        (200..300, body) => Ok(body),
        (status, _) => Err(format!("HTTP {status}")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn encoding() {
        assert_eq!(query(&[("text", "Lunch & tea é"), ("n", "2")]), "text=Lunch+%26+tea+%C3%A9&n=2");
        assert_eq!(quote("a b/@", "@"), "a%20b%2F@");
        assert_eq!(unquote("a+b%26%C3%A9%zz"), "a b&é%zz");
        assert_eq!(option("header", "a \"b\" \\c"), "header = \"a \\\"b\\\" \\\\c\"\n");
    }

    #[test]
    fn answers_and_errors() {
        assert_eq!(answer(200, b"{\"a\":1}").unwrap()["a"], 1);
        assert_eq!(answer(204, b" ").unwrap(), serde_json::json!({}));
        assert_eq!(answer(403, b"{\"error\":{\"message\":\"no\"}}").unwrap_err(), "Google: no");
        assert_eq!(answer(400, b"{\"error\":\"x\",\"error_description\":\"bad\"}").unwrap_err(), "Google: bad");
        assert!(answer(400, b"{\"error\":\"invalid_grant\"}").unwrap_err().contains("connect"));
        assert_eq!(answer(502, b"<html>").unwrap_err(), "Google: HTTP 502");
        assert!(bearer("a\nurl = x").is_err());
    }
}
