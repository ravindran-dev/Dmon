//! Dmon Core IPC, API 1: one JSON object per line over the Unix socket
//! `$XDG_RUNTIME_DIR/dmon/core.sock`. The full contract is docs/sdk/ipc.md.

use serde_json::{Value, json};
use std::fmt;
use std::io::{BufRead, BufReader, Write};
use std::os::unix::fs::MetadataExt;
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::time::Duration;

pub const API_VERSION: &str = "1.0";

pub const INTERNAL_ERROR: i64 = -32603;
pub const PERMISSION_DENIED: i64 = -32001;
/// Core, or what it needs (such as Sway), is not running.
pub const UNAVAILABLE: i64 = -32002;

#[derive(Debug)]
pub struct Error {
    pub code: i64,
    pub message: String,
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{} ({})", self.message, self.code)
    }
}

impl std::error::Error for Error {}

fn unavailable(message: impl Into<String>) -> Error {
    Error { code: UNAVAILABLE, message: message.into() }
}

pub fn socket_path() -> PathBuf {
    let set = |name| std::env::var_os(name).filter(|v| !v.is_empty()).map(PathBuf::from);
    set("DMON_CORE_SOCKET").unwrap_or_else(|| {
        let runtime = set("XDG_RUNTIME_DIR").unwrap_or_else(|| {
            let user = std::fs::metadata("/proc/self").map_or(0, |m| m.uid());
            PathBuf::from(format!("/run/user/{user}"))
        });
        runtime.join("dmon/core.sock")
    })
}

/// A blocking client: one request at a time, events only after [`Client::subscribe`].
pub struct Client {
    reader: BufReader<UnixStream>,
    token: Option<String>,
    next: u64,
}

impl Client {
    pub fn connect() -> Result<Client, Error> {
        Client::connect_to(&socket_path(), Some(Duration::from_secs(5)))
    }

    /// Extensions started by Core carry `DMON_CORE_TOKEN`, which limits them to
    /// the permissions in their manifest.
    pub fn connect_to(path: &Path, timeout: Option<Duration>) -> Result<Client, Error> {
        let stream = UnixStream::connect(path)
            .and_then(|s| s.set_read_timeout(timeout).map(|()| s))
            .map_err(|e| unavailable(format!("dmon-core is not running at {} ({e})", path.display())))?;
        let token = std::env::var("DMON_CORE_TOKEN").ok();
        Ok(Client { reader: BufReader::new(stream), token, next: 1 })
    }

    fn receive(&mut self) -> Result<Value, Error> {
        let mut line = String::new();
        match self.reader.read_line(&mut line) {
            Ok(0) => Err(unavailable("dmon-core closed the connection")),
            Ok(_) => serde_json::from_str(&line)
                .map_err(|e| unavailable(format!("dmon-core sent something unexpected ({e})"))),
            Err(e) => Err(unavailable(format!("dmon-core did not answer ({e})"))),
        }
    }

    pub fn call(&mut self, method: &str, params: Value) -> Result<Value, Error> {
        let id = self.next;
        self.next += 1;
        let mut request = json!({"id": id, "method": method, "params": params});
        if let Some(token) = &self.token {
            request["token"] = token.clone().into();
        }
        writeln!(self.reader.get_mut(), "{request}")
            .map_err(|e| unavailable(format!("dmon-core did not answer ({e})")))?;
        loop {
            let mut reply = self.receive()?;
            // events may arrive ahead of the reply
            if reply.get("event").is_some() || reply["id"] != id {
                continue;
            }
            if let Some(error) = reply.get("error") {
                return Err(Error {
                    code: error["code"].as_i64().unwrap_or(INTERNAL_ERROR),
                    message: error["message"].as_str().unwrap_or("error").to_string(),
                });
            }
            return Ok(reply["result"].take());
        }
    }

    /// Events for `topics`, until Core goes away (the last item is then the error).
    pub fn subscribe(mut self, topics: &[&str]) -> Result<impl Iterator<Item = Result<Value, Error>>, Error> {
        self.call("events.subscribe", json!({"topics": topics}))?;
        // events can be hours apart
        self.reader.get_ref().set_read_timeout(None).map_err(|e| unavailable(e.to_string()))?;
        let mut open = true;
        Ok(std::iter::from_fn(move || {
            while open {
                match self.receive() {
                    Ok(message) if message.get("event").is_some() => return Some(Ok(message)),
                    Ok(_) => {}
                    Err(error) => {
                        open = false;
                        return Some(Err(error));
                    }
                }
            }
            None
        }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::net::UnixListener;

    #[test]
    fn calls_and_events_over_a_socket() {
        let folder = std::env::temp_dir().join(format!("dmon-sdk-test-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        let path = folder.join("core.sock");
        let listener = UnixListener::bind(&path).unwrap();
        let server = std::thread::spawn(move || {
            let (stream, _) = listener.accept().unwrap();
            let mut reader = BufReader::new(stream.try_clone().unwrap());
            let mut out = stream;
            let mut line = String::new();
            for replies in [
                vec![r#"{"event":"early","data":{}}"#, r#"{"id":1,"result":{"api":"1.0"}}"#],
                vec![r#"{"id":2,"error":{"code":-32001,"message":"no"}}"#],
                vec![r#"{"id":3,"result":{}}"#, r#"{"event":"theme.changed","data":{"name":"Frost"}}"#],
            ] {
                line.clear();
                reader.read_line(&mut line).unwrap();
                for reply in replies {
                    writeln!(out, "{reply}").unwrap();
                }
            }
        });
        let mut client = Client::connect_to(&path, Some(Duration::from_secs(5))).unwrap();
        assert_eq!(client.call("core.version", json!({})).unwrap()["api"], "1.0");
        assert_eq!(client.call("theme.set", json!({})).unwrap_err().code, PERMISSION_DENIED);
        let mut events = client.subscribe(&["theme"]).unwrap();
        assert_eq!(events.next().unwrap().unwrap()["data"]["name"], "Frost");
        server.join().unwrap();
        assert_eq!(events.next().unwrap().unwrap_err().code, UNAVAILABLE);
        assert!(events.next().is_none());
        std::fs::remove_dir_all(folder).unwrap();
    }
}
