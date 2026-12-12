//! A small client for Dmon Core's socket (docs/sdk/ipc.md): one JSON object per line.
use crate::out::{self, fail, line};
use crate::util;
use serde_json::{Value, json};
use std::io::{BufRead, BufReader, Write};
use std::os::unix::net::UnixStream;
use std::path::PathBuf;
use std::time::Duration;

pub const TOPICS: [&str; 6] = ["theme", "config", "sway.workspace", "sway.window", "sway.output", "task"];

pub fn socket_path() -> PathBuf {
    util::env_path("DMON_CORE_SOCKET").unwrap_or_else(|| util::runtime_dir().join("dmon/core.sock"))
}

struct Client {
    reader: BufReader<UnixStream>,
    next: u64,
}

impl Client {
    fn connect() -> Result<Client, String> {
        let path = socket_path();
        let stream = UnixStream::connect(&path)
            .and_then(|s| s.set_read_timeout(Some(Duration::from_secs(5))).map(|()| s))
            .map_err(|e| format!("dmon-core is not running at {} ({e})", path.display()))?;
        Ok(Client { reader: BufReader::new(stream), next: 1 })
    }

    fn receive(&mut self) -> Result<Value, String> {
        let mut text = String::new();
        match self.reader.read_line(&mut text) {
            Ok(0) => Err("dmon-core closed the connection".into()),
            Ok(_) => serde_json::from_str(&text).map_err(|e| format!("dmon-core sent something unexpected ({e})")),
            Err(e) => Err(format!("dmon-core did not answer ({e})")),
        }
    }

    fn call(&mut self, method: &str, params: Value) -> Result<Value, String> {
        let id = self.next;
        self.next += 1;
        let mut request = json!({"id": id, "method": method, "params": params});
        if let Ok(token) = std::env::var("DMON_CORE_TOKEN") {
            request["token"] = token.into();
        }
        writeln!(self.reader.get_mut(), "{request}").map_err(|e| format!("dmon-core did not answer ({e})"))?;
        loop {
            let mut message = self.receive()?;
            // an event can race ahead of the reply
            if message.get("event").is_some() || message["id"] != id {
                continue;
            }
            if let Some(error) = message.get("error") {
                return Err(error["message"].as_str().unwrap_or("error").into());
            }
            return Ok(message["result"].take());
        }
    }
}

pub fn command(action: &str, method: &str, params: &[String]) -> i32 {
    let mut client = Client::connect().unwrap_or_else(|why| fail(why, 1));
    if action == "call" {
        let given = params.first().map_or("{}", String::as_str);
        let params = serde_json::from_str(given).unwrap_or_else(|e| fail(format!("params must be JSON: {e}"), 2));
        out::json(&client.call(method, params).unwrap_or_else(|why| fail(why, 1)));
        return 0;
    }
    let named = Some(method).filter(|m| *m != "core.version").into_iter().chain(params.iter().map(String::as_str));
    let mut topics: Vec<&str> = named.collect();
    if topics.is_empty() {
        topics = TOPICS.into();
    }
    client.call("events.subscribe", json!({"topics": topics})).unwrap_or_else(|why| fail(why, 1));
    let _ = client.reader.get_ref().set_read_timeout(None);
    loop {
        let message = client.receive().unwrap_or_else(|why| fail(why, 1));
        if message.get("event").is_some() {
            line(message);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn calls_skip_events_and_report_errors() {
        let (ours, theirs) = UnixStream::pair().unwrap();
        let server = std::thread::spawn(move || {
            let mut reader = BufReader::new(theirs);
            let mut replies = [
                "{\"event\":\"x\"}\n{\"id\":1,\"result\":{\"a\":1}}\n",
                "{\"id\":2,\"error\":{\"code\":1,\"message\":\"unknown method\"}}\n",
            ]
            .into_iter();
            let mut asked = Vec::new();
            for reply in replies.by_ref() {
                let mut text = String::new();
                reader.read_line(&mut text).unwrap();
                asked.push(serde_json::from_str::<Value>(&text).unwrap()["method"].clone());
                reader.get_mut().write_all(reply.as_bytes()).unwrap();
            }
            asked
        });
        let mut client = Client { reader: BufReader::new(ours), next: 1 };
        assert_eq!(client.call("theme.get", json!({})).unwrap(), json!({"a": 1}));
        assert_eq!(client.call("nope", json!({})).unwrap_err(), "unknown method");
        assert_eq!(server.join().unwrap(), ["theme.get", "nope"]);
    }
}
