//! HTTPS requests with a login another tool already keeps on this computer.
//!
//! The token goes to curl through a pipe: it is never in a command line, a
//! file or an error message.
use serde_json::Value;
use std::io::Write;
use std::process::{Command, Stdio};

pub struct Failure {
    /// Safe to show.
    pub message: String,
    pub status: Option<u16>,
    pub retry_after: Option<f64>,
}

impl Failure {
    pub fn new(message: &str) -> Failure {
        Failure { message: message.into(), status: None, retry_after: None }
    }
}

/// One `name = "value"` line of a curl config file.
fn option(name: &str, value: &str) -> String {
    format!("{name} = \"{}\"\n", value.replace('\\', "\\\\").replace('"', "\\\""))
}

/// GET, or POST when there is a body. Redirects are not followed.
pub fn request(url: &str, token: &str, headers: &[&str], body: Option<&Value>) -> Result<Value, Failure> {
    if token.chars().any(char::is_control) {
        return Err(Failure::new("the saved login is damaged"));
    }
    let mut config = option("url", url) + &option("header", &format!("Authorization: Bearer {token}"));
    for header in headers {
        config += &option("header", header);
    }
    if let Some(body) = body {
        config += &option("header", "Content-Type: application/json");
        config += &option("data-raw", &body.to_string());
    }
    let unreachable = |why: &str| Failure::new(&format!("network: {why}"));
    let mut curl = Command::new("curl")
        .args(["-q", "-s", "--proto", "=https", "--max-time", "10", "-K", "-"])
        .args(["-w", "\n%{http_code} %header{retry-after}"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|_| unreachable("curl is not installed"))?;
    // dropping stdin ends the config
    let sent = curl.stdin.take().is_some_and(|mut pipe| pipe.write_all(config.as_bytes()).is_ok());
    let out = curl.wait_with_output().map_err(|_| unreachable("no answer"))?;
    if !sent || !out.status.success() {
        return Err(unreachable(match out.status.code() {
            Some(6) => "server not found",
            Some(7) => "could not connect",
            Some(28) => "timed out",
            _ => "no answer",
        }));
    }
    answer(&out.stdout)
}

/// Split curl's output into the body and the status line added by `-w`.
fn answer(output: &[u8]) -> Result<Value, Failure> {
    let cut = output.iter().rposition(|&b| b == b'\n').ok_or_else(|| Failure::new("network: no answer"))?;
    let trailer = String::from_utf8_lossy(&output[cut..]);
    let mut words = trailer.split_whitespace();
    let status: u16 = words.next().and_then(|w| w.parse().ok()).unwrap_or(0);
    if !(200..300).contains(&status) {
        let retry_after = words.next().and_then(|w| w.parse().ok());
        return Err(Failure { message: format!("HTTP {status}"), status: Some(status), retry_after });
    }
    serde_json::from_slice(&output[..cut]).map_err(|_| Failure::new("network: unexpected answer"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn answers_and_failures() {
        assert_eq!(answer(b"{\"a\":\n1}\n200 ").ok().unwrap()["a"], 1);
        let e = answer(b"slow down\n429 120").err().unwrap();
        assert_eq!((e.message.as_str(), e.status, e.retry_after), ("HTTP 429", Some(429), Some(120.0)));
        assert_eq!(answer(b"<html>\n200 ").err().unwrap().message, "network: unexpected answer");
        assert_eq!(option("header", "a \"b\" \\c"), "header = \"a \\\"b\\\" \\\\c\"\n");
    }
}
