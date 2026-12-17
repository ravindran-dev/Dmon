//! Sway IPC over its unix socket: no `swaymsg` process per request.
use serde_json::Value;
use std::io::{self, Read, Write};
use std::os::unix::net::UnixStream;
use std::path::Path;
use std::time::Duration;

const RUN_COMMAND: u32 = 0;
const GET_WORKSPACES: u32 = 1;
const SUBSCRIBE: u32 = 2;
const GET_OUTPUTS: u32 = 3;
const GET_TREE: u32 = 4;
const MAGIC: &[u8; 6] = b"i3-ipc";

fn socket_path() -> io::Result<String> {
    std::env::var("SWAYSOCK").map_err(|_| io::Error::new(io::ErrorKind::NotFound, "SWAYSOCK is not set"))
}

/// True once our sway session is gone (logout): daemons should not linger.
pub fn session_gone() -> bool {
    socket_path().map_or(true, |p| !Path::new(&p).exists())
}

fn send(stream: &mut UnixStream, kind: u32, payload: &str) -> io::Result<()> {
    let mut msg = Vec::with_capacity(14 + payload.len());
    msg.extend_from_slice(MAGIC);
    msg.extend_from_slice(&(payload.len() as u32).to_ne_bytes());
    msg.extend_from_slice(&kind.to_ne_bytes());
    msg.extend_from_slice(payload.as_bytes());
    stream.write_all(&msg)
}

fn recv(stream: &mut UnixStream) -> io::Result<Value> {
    let mut head = [0u8; 14];
    stream.read_exact(&mut head)?;
    if &head[..6] != MAGIC {
        return Err(io::Error::new(io::ErrorKind::InvalidData, "bad IPC magic"));
    }
    let len = u32::from_ne_bytes(head[6..10].try_into().unwrap()) as usize;
    if len > 64 << 20 {
        return Err(io::Error::new(io::ErrorKind::InvalidData, "IPC reply too large"));
    }
    let mut body = vec![0; len];
    stream.read_exact(&mut body)?;
    Ok(serde_json::from_slice(&body).unwrap_or(Value::Null))
}

fn request(kind: u32, payload: &str) -> io::Result<Value> {
    let mut stream = UnixStream::connect(socket_path()?)?;
    stream.set_read_timeout(Some(Duration::from_secs(2)))?;
    stream.set_write_timeout(Some(Duration::from_secs(2)))?;
    send(&mut stream, kind, payload)?;
    recv(&mut stream)
}

pub fn command(cmd: &str) {
    let _ = request(RUN_COMMAND, cmd);
}

pub fn command_checked(cmd: &str) -> io::Result<()> {
    let reply = request(RUN_COMMAND, cmd)?;
    if reply.as_array().is_some_and(|responses| {
        !responses.is_empty() && responses.iter().all(|response| response["success"] == true)
    }) {
        Ok(())
    } else {
        Err(io::Error::other(format!("Sway could not run {cmd}: {reply}")))
    }
}

/// For callers that need to know why there is no answer.
#[allow(dead_code)] // used by dmon-cli, which shares this file
pub fn ask(what: &str, payload: &str) -> io::Result<Value> {
    let kind = match what {
        "workspaces" => GET_WORKSPACES,
        "outputs" => GET_OUTPUTS,
        "tree" => GET_TREE,
        _ => RUN_COMMAND,
    };
    request(kind, payload)
}

pub fn tree() -> Option<Value> {
    request(GET_TREE, "").ok()
}

pub fn workspaces() -> Vec<Value> {
    match request(GET_WORKSPACES, "") {
        Ok(Value::Array(a)) => a,
        _ => Vec::new(),
    }
}

#[allow(dead_code)] // used by dmon-popups, which shares this file
pub fn outputs() -> Vec<Value> {
    match request(GET_OUTPUTS, "") {
        Ok(Value::Array(a)) => a,
        _ => Vec::new(),
    }
}

/// An open event subscription.
pub struct Events(UnixStream);

impl Events {
    pub fn subscribe(events: &str) -> io::Result<Self> {
        let mut stream = UnixStream::connect(socket_path()?)?;
        send(&mut stream, SUBSCRIBE, events)?;
        let reply = recv(&mut stream)?;
        if reply["success"] != Value::Bool(true) {
            return Err(io::Error::other("sway refused the subscription"));
        }
        Ok(Self(stream))
    }

    pub fn next_event(&mut self) -> io::Result<Value> {
        recv(&mut self.0)
    }
}

/// Visit every node of a tree, tiled and floating, with its parent.
pub fn walk<'a>(tree: &'a Value, mut visit: impl FnMut(&'a Value, Option<&'a Value>)) {
    let mut stack = vec![(tree, None)];
    while let Some((node, parent)) = stack.pop() {
        visit(node, parent);
        for key in ["nodes", "floating_nodes"] {
            for child in node[key].as_array().into_iter().flatten() {
                stack.push((child, Some(node)));
            }
        }
    }
}
