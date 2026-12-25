//! Dmon Core: serves desktop state to the CLI, the panel, SDK tools and
//! extensions over $XDG_RUNTIME_DIR/dmon/core.sock.
//!
//! The protocol is docs/sdk/ipc.md: one JSON object per line. The service runs
//! as the desktop user and refuses everyone else. Every connection has a thread
//! that answers requests and one that writes, so a client that stops reading
//! only ever loses its own connection.
use crate::out::{quoted, which};
use crate::{conf, ipc, sway, util};
use clap::Parser;
use serde_json::{Map, Value, json};
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::io::{BufRead, BufReader, Read, Write};
use std::net::Shutdown;
use std::os::fd::AsRawFd;
use std::os::unix::fs::{DirBuilderExt, PermissionsExt};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError, mpsc};
use std::time::{Duration, Instant};
use std::{fs, thread};

const VERSION: &str = "0.3.0";
const API: &str = "1.0";

const PARSE_ERROR: i32 = -32700;
const INVALID_REQUEST: i32 = -32600;
const METHOD_NOT_FOUND: i32 = -32601;
const INVALID_PARAMS: i32 = -32602;
const INTERNAL_ERROR: i32 = -32603;
const PERMISSION_DENIED: i32 = -32001;
const UNAVAILABLE: i32 = -32002;

const LONGEST_LINE: usize = 1 << 20;
const LARGEST_BACKLOG: usize = 1 << 20;
const WRITE_TIMEOUT: Duration = Duration::from_secs(5);

/// Every method and the permission an extension needs for it.
const METHODS: [(&str, Option<&str>); 20] = [
    ("config.get", Some("config.read")),
    ("core.methods", None),
    ("core.version", None),
    ("events.subscribe", Some("events")),
    ("extensions.list", None),
    ("extensions.start", None),
    ("extensions.stop", None),
    ("notify.send", Some("notify")),
    ("sway.command", Some("sway.command")),
    ("sway.outputs", Some("sway.read")),
    ("sway.tree", Some("sway.read")),
    ("sway.workspaces", Some("sway.read")),
    ("system.status", Some("system.read")),
    ("task.begin", Some("task")),
    ("task.end", Some("task")),
    ("task.list", Some("task")),
    ("task.update", Some("task")),
    ("theme.apply", Some("theme.write")),
    ("theme.get", Some("theme.read")),
    ("theme.list", Some("theme.read")),
];

type Failure = (i32, String);
type Answer = Result<Value, Failure>;

fn bad(message: impl Into<String>) -> Failure {
    (INVALID_PARAMS, message.into())
}

fn unavailable(message: impl Into<String>) -> Failure {
    (UNAVAILABLE, message.into())
}

/// A thread that panicked must not take the service with it.
fn locked<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

fn shown(value: &Value) -> String {
    match value {
        Value::Null => "None".into(),
        Value::String(text) => quoted(text),
        other => other.to_string(),
    }
}

fn text(value: &Value) -> String {
    value.as_str().map_or_else(|| value.to_string(), str::to_string)
}

/// Text from the kernel's random generator.
fn random_hex(bytes: usize) -> std::io::Result<String> {
    let mut data = vec![0; bytes];
    fs::File::open("/dev/urandom")?.read_exact(&mut data)?;
    Ok(data.iter().map(|b| format!("{b:02x}")).collect())
}

/// Run a command with a deadline: exit code, output, errors.
fn run(args: &[&str], seconds: u32) -> (i32, String, String) {
    let done = Command::new("timeout").arg(seconds.to_string()).args(args).stdin(Stdio::null()).output();
    match done {
        Ok(o) if o.status.code() == Some(124) => (124, String::new(), format!("{} timed out", args[0])),
        Ok(o) => {
            let text = |b: &[u8]| String::from_utf8_lossy(b).trim().to_string();
            (o.status.code().unwrap_or(1), text(&o.stdout), text(&o.stderr))
        }
        Err(e) => (127, String::new(), format!("{}: {e}", args[0])),
    }
}

/// What is sent to one client.
#[derive(Clone)]
struct Outbox {
    lines: mpsc::Sender<Vec<u8>>,
    waiting: Arc<AtomicUsize>,
    stream: Arc<UnixStream>,
}

impl Outbox {
    fn new(stream: UnixStream) -> std::io::Result<Outbox> {
        let mut out = stream.try_clone()?;
        out.set_write_timeout(Some(WRITE_TIMEOUT))?;
        let (lines, queue) = mpsc::channel::<Vec<u8>>();
        let outbox = Outbox { lines, waiting: Arc::default(), stream: Arc::new(stream) };
        let waiting = outbox.waiting.clone();
        thread::spawn(move || {
            for line in queue {
                if out.write_all(&line).is_err() {
                    let _ = out.shutdown(Shutdown::Both);
                    return;
                }
                waiting.fetch_sub(line.len(), Ordering::Relaxed);
            }
            let _ = out.shutdown(Shutdown::Both);
        });
        Ok(outbox)
    }

    /// False when the client reads too slowly or is gone; it is cut off then.
    fn send(&self, value: &Value) -> bool {
        let mut line = value.to_string().into_bytes();
        line.push(b'\n');
        let size = line.len();
        // one large reply is fine, piling up behind a client that does not read is not
        let before = self.waiting.fetch_add(size, Ordering::Relaxed);
        let fits = before == 0 || before + size <= LARGEST_BACKLOG;
        let sent = fits && self.lines.send(line).is_ok();
        if !sent {
            let _ = self.stream.shutdown(Shutdown::Both);
        }
        sent
    }
}

struct Subscriber {
    outbox: Outbox,
    topics: BTreeSet<&'static str>,
}

/// An extension that was started here.
#[derive(Clone)]
struct Running {
    pid: u32,
    ended: Arc<(Mutex<bool>, Condvar)>,
}

impl Running {
    fn watch(mut child: Child) -> Running {
        let running = Running { pid: child.id(), ended: Arc::default() };
        let ended = running.ended.clone();
        thread::spawn(move || {
            // wait without freeing the process id: `signal` may be about to use it
            // SAFETY: plain waitid on our own child with a zeroed result.
            unsafe {
                let mut info: libc::siginfo_t = std::mem::zeroed();
                while libc::waitid(libc::P_PID, child.id(), &mut info, libc::WEXITED | libc::WNOWAIT) != 0
                    && std::io::Error::last_os_error().kind() == std::io::ErrorKind::Interrupted
                {}
            }
            let mut done = locked(&ended.0);
            let _ = child.wait();
            *done = true;
            ended.1.notify_all();
        });
        running
    }

    fn alive(&self) -> bool {
        !*locked(&self.ended.0)
    }

    fn signal(&self, signal: i32) {
        let done = locked(&self.ended.0);
        if !*done {
            // SAFETY: the process has not been reaped, so the id is still its own.
            unsafe { libc::kill(self.pid as i32, signal) };
        }
    }

    fn stop(&self) {
        self.signal(libc::SIGTERM);
        let done = locked(&self.ended.0);
        let (done, _) = self.ended.1.wait_timeout_while(done, Duration::from_secs(5), |d| !*d).unwrap_or_else(PoisonError::into_inner);
        drop(done);
        self.signal(libc::SIGKILL);
    }
}

struct Grant {
    extension: String,
    scopes: BTreeSet<String>,
}

struct Core {
    socket: PathBuf,
    started: Instant,
    subscribers: Mutex<HashMap<u64, Subscriber>>,
    tokens: Mutex<HashMap<String, Grant>>,
    children: Mutex<HashMap<String, Running>>,
    tasks: Mutex<Map<String, Value>>,
}

/// One connection, as its requests see it.
struct Client {
    id: u64,
    outbox: Outbox,
}

fn theme_dirs() -> Vec<PathBuf> {
    let user = conf::conf_dir().join("themes"); // user and SDK-installed themes
    let installed = [util::env_path("DMON_DATA"), Some(util::data_home().join("dmon")), Some("/usr/share/dmon".into())];
    let installed = installed.into_iter().flatten().map(|d| d.join("branding/themes"));
    std::iter::once(user).chain(installed).filter(|d| d.is_dir()).collect()
}

fn sorted(dir: &Path) -> Vec<PathBuf> {
    let mut all: Vec<PathBuf> = fs::read_dir(dir).into_iter().flatten().flatten().map(|e| e.path()).collect();
    all.sort();
    all
}

fn read_json(path: &Path) -> Option<Value> {
    serde_json::from_str(&fs::read_to_string(path).ok()?).ok()
}

fn themes() -> Vec<Value> {
    let files = theme_dirs().into_iter().flat_map(|d| sorted(&d)).filter(|f| f.extension().is_some_and(|e| e == "json"));
    let mut seen = BTreeSet::new();
    files.filter_map(|f| read_json(&f)).filter(|t| t["id"].as_str().is_some_and(|id| seen.insert(id.to_string()))).collect()
}

fn extensions() -> BTreeMap<String, (Value, PathBuf)> {
    let mut found = BTreeMap::new();
    for base in [util::data_home().join("dmon/extensions"), "/usr/share/dmon/extensions".into()] {
        for dir in sorted(&base) {
            let Some(manifest) = read_json(&dir.join("dmon-extension.json")) else { continue };
            if let Some(id) = manifest["id"].as_str().map(str::to_string) {
                found.entry(id).or_insert((manifest, dir));
            }
        }
    }
    found
}

fn tokens_file() -> PathBuf {
    conf::theme_out().join("tokens.json")
}

fn or(value: &Value, default: impl Into<Value>) -> Value {
    if value.is_null() { default.into() } else { value.clone() }
}

fn sway_gone(error: std::io::Error) -> Failure {
    unavailable(format!("sway is not reachable: {error}"))
}

fn config_get(params: &Value) -> Answer {
    let text = match fs::read_to_string(conf::conf_file()) {
        Ok(text) => text,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => String::new(),
        Err(e) => return Err((INTERNAL_ERROR, e.to_string())),
    };
    let config: toml::Table = toml::from_str(&text).map_err(|e| (INTERNAL_ERROR, format!("config.toml is invalid: {}", e.message())))?;
    let config = conf::to_json(&config);
    let key = &params["key"];
    if key.is_null() || key == "" {
        return Ok(config);
    }
    let found = self::text(key).split('.').try_fold(&config, |node, part| node.get(part)).cloned();
    found.ok_or_else(|| bad(format!("no config key {}", shown(key))))
}

fn system_status() -> Answer {
    let supplies = sorted(Path::new("/sys/class/power_supply"));
    let batteries: Vec<Value> = supplies.iter().filter_map(|supply| {
        let read = |name: &str| fs::read_to_string(supply.join(name)).ok().map(|t| t.trim().to_string());
        (read("type")? == "Battery").then_some(())?;
        Some(json!({"name": supply.file_name()?.to_string_lossy(), "capacity": read("capacity")?.parse::<i64>().ok()?,
                    "status": read("status")?}))
    }).collect();
    let profile = which("powerprofilesctl").map(|_| run(&["powerprofilesctl", "get"], 2)).filter(|r| r.0 == 0).map(|r| r.1);
    let numbers = |path: &str| -> Vec<f64> {
        fs::read_to_string(path).unwrap_or_default().split_whitespace().map_while(|n| n.parse().ok()).collect()
    };
    Ok(json!({"hostname": util::read_trim("/proc/sys/kernel/hostname"), "batteries": batteries, "power_profile": profile,
              "load": numbers("/proc/loadavg").into_iter().take(3).collect::<Vec<_>>(),
              "uptime_s": numbers("/proc/uptime").first()}))
}

fn notify(params: &Value) -> Answer {
    let summary = params["summary"].as_str().filter(|s| !s.is_empty()).ok_or_else(|| bad("summary is required"))?;
    let urgency = or(&params["urgency"], "normal");
    let Some(urgency @ ("low" | "normal" | "critical")) = urgency.as_str() else {
        return Err(bad("urgency must be low, normal or critical"));
    };
    if which("notify-send").is_none() {
        return Err(unavailable("notify-send (libnotify) not installed"));
    }
    let (app, body) = (text(&or(&params["app"], "Dmon")), text(&or(&params["body"], "")));
    let mut args = vec!["notify-send", "-a", &app, "-u", urgency, "--", summary];
    if !body.is_empty() {
        args.push(&body);
    }
    match run(&args, 5) {
        (0, ..) => Ok(json!({"sent": true})),
        (_, _, error) => Err(unavailable(if error.is_empty() { "notification failed".into() } else { error })),
    }
}

fn sway_event(event: &Value) -> Option<(&'static str, Value)> {
    let change = event["change"].as_str()?;
    if let Some(window) = event.get("container") {
        return Some(("sway.window", json!({"change": change, "id": window["id"], "app_id": window["app_id"],
                                            "name": window["name"], "focused": window["focused"]})));
    }
    if event.get("current").is_some() || ["focus", "init", "empty", "rename", "urgent", "move"].contains(&change) {
        let current = &event["current"];
        return Some(("sway.workspace", json!({"change": change, "name": current["name"], "output": current["output"]})));
    }
    Some(("sway.output", json!({"change": change})))
}

impl Core {
    fn new(socket: PathBuf) -> Core {
        Core {
            socket,
            started: Instant::now(),
            subscribers: Mutex::default(),
            tokens: Mutex::default(),
            children: Mutex::default(),
            tasks: Mutex::default(),
        }
    }

    fn emit(&self, topic: &str, event: &str, data: Value) {
        let message = json!({"event": event, "topic": topic, "data": data});
        locked(&self.subscribers).retain(|_, s| !s.topics.contains(topic) || s.outbox.send(&message));
    }

    fn call(&self, method: &str, params: &Value, client: &Client) -> Answer {
        match method {
            "core.version" => {
                let uptime = (self.started.elapsed().as_secs_f64() * 10.0).round() / 10.0;
                Ok(json!({"api": API, "dmon_core": VERSION, "pid": std::process::id(), "uptime_s": uptime}))
            }
            "core.methods" => Ok(METHODS.iter().map(|m| m.0).collect()),
            "theme.list" => Ok(themes().iter().map(|t| {
                json!({"id": t["id"], "name": or(&t["name"], t["id"].clone()), "mode": or(&t["mode"], "dark"),
                       "description": or(&t["description"], "")})
            }).collect()),
            "theme.get" => read_json(&tokens_file())
                .ok_or_else(|| unavailable(format!("no rendered theme at {}; run `dmon init`", tokens_file().display()))),
            "theme.apply" => self.apply_theme(&params["id"]),
            "config.get" => config_get(params),
            "sway.workspaces" => sway::ask("workspaces", "").map_err(sway_gone),
            "sway.outputs" => sway::ask("outputs", "").map_err(sway_gone),
            "sway.tree" => sway::ask("tree", "").map_err(sway_gone),
            "sway.command" => {
                let command = params["command"].as_str().filter(|c| !c.trim().is_empty() && !c.contains('\n'));
                let command = command.ok_or_else(|| bad("command must be one line of sway commands"))?;
                sway::ask("command", command).map_err(sway_gone)
            }
            "system.status" => system_status(),
            "notify.send" => notify(params),
            "task.begin" => self.task_begin(params),
            "task.update" => self.task_update(params),
            "task.end" => self.task_end(params),
            "task.list" => Ok(locked(&self.tasks).values().cloned().collect()),
            "extensions.list" => Ok(self.extensions_list()),
            "extensions.start" => self.extension_start(&params["id"]),
            "extensions.stop" => self.extension_stop(&params["id"]),
            _ => self.subscribe(&params["topics"], client),
        }
    }

    fn apply_theme(&self, id: &Value) -> Answer {
        let known = id.as_str().filter(|id| themes().iter().any(|t| t["id"] == **id));
        let known = known.ok_or_else(|| bad(format!("unknown theme {}", shown(id))))?;
        let dmon = which("dmon").ok_or_else(|| unavailable("the dmon CLI is not installed"))?;
        let (code, out, error) = run(&[&dmon.to_string_lossy(), "theme", "set", known], 60);
        if code == 0 {
            return Ok(json!({"applied": known}));
        }
        let why = if error.is_empty() { out } else { error };
        Err((INTERNAL_ERROR, why.chars().skip(why.chars().count().saturating_sub(400)).collect()))
    }

    fn subscribe(&self, topics: &Value, client: &Client) -> Answer {
        let wanted: Option<Vec<&'static str>> = topics.as_array().filter(|t| !t.is_empty()).and_then(|topics| {
            topics.iter().map(|t| ipc::TOPICS.into_iter().find(|known| t == *known)).collect()
        });
        let wanted = wanted.ok_or_else(|| bad(format!("topics must be a non-empty subset of {}", ipc::TOPICS.join(", "))))?;
        let mut subscribers = locked(&self.subscribers);
        let mine = subscribers.entry(client.id).or_insert_with(|| Subscriber { outbox: client.outbox.clone(), topics: BTreeSet::new() });
        mine.topics.extend(wanted);
        Ok(json!({"subscribed": mine.topics}))
    }

    // ---- tasks: real operations report progress, Dmon Pulse shows it

    fn task_begin(&self, params: &Value) -> Answer {
        let title = params["title"].as_str().filter(|t| !t.is_empty()).ok_or_else(|| bad("title is required"))?;
        let id = random_hex(6).map_err(|e| (INTERNAL_ERROR, e.to_string()))?;
        let task = json!({"id": id, "title": title, "icon": or(&params["icon"], ""), "detail": or(&params["detail"], ""),
                          "progress": null, "state": "running", "started": util::now()});
        locked(&self.tasks).insert(id, task.clone());
        self.emit("task", "task.begin", task.clone());
        Ok(task)
    }

    fn task_update(&self, params: &Value) -> Answer {
        let mut tasks = locked(&self.tasks);
        let task = params["id"].as_str().and_then(|id| tasks.get_mut(id)).ok_or_else(|| bad("unknown task id"))?;
        if let Some(progress) = params.get("progress") {
            if !progress.is_null() && !progress.as_f64().is_some_and(|p| (0.0..=1.0).contains(&p)) {
                return Err(bad("progress is a fraction 0..1 or null (indeterminate)"));
            }
            task["progress"] = progress.clone();
        }
        if let Some(detail) = params.get("detail") {
            task["detail"] = text(detail).into();
        }
        let task = task.clone();
        drop(tasks);
        self.emit("task", "task.update", task.clone());
        Ok(task)
    }

    fn task_end(&self, params: &Value) -> Answer {
        let state = or(&params["state"], "done");
        let mut tasks = locked(&self.tasks);
        let id = params["id"].as_str().filter(|id| tasks.contains_key(*id)).ok_or_else(|| bad("unknown task id"))?;
        if !["done", "error", "cancelled"].iter().any(|s| state == *s) {
            return Err(bad("state must be done, error or cancelled"));
        }
        let mut task = tasks.shift_remove(id).unwrap_or_default();
        drop(tasks);
        task["state"] = state;
        if let Some(detail) = params.get("detail") {
            task["detail"] = text(detail).into();
        }
        task["ended"] = util::now().into();
        self.emit("task", "task.end", task.clone());
        Ok(task)
    }

    // ---- extensions

    fn extensions_list(&self) -> Value {
        let children = locked(&self.children);
        extensions().iter().map(|(id, (m, path))| {
            json!({"id": id, "name": or(&m["name"], id.as_str()), "version": m["version"], "type": m["type"],
                   "permissions": or(&m["permissions"], json!([])),
                   "running": children.get(id).is_some_and(Running::alive), "path": path})
        }).collect()
    }

    fn extension_start(&self, id: &Value) -> Answer {
        let mut all = extensions();
        let (id, (manifest, dir)) = id.as_str().and_then(|id| all.remove_entry(id)).ok_or_else(|| bad("unknown extension"))?;
        let entry = manifest["entry"].as_str().filter(|e| !e.is_empty() && manifest["type"] == "service");
        let entry = entry.ok_or_else(|| bad("only service extensions with an entry can be started"))?;
        // held until the end, so two requests cannot start it twice
        let mut children = locked(&self.children);
        if let Some(running) = children.get(&id).filter(|c| c.alive()) {
            return Ok(json!({"id": id, "pid": running.pid, "already_running": true}));
        }
        let inside = dir.canonicalize().and_then(|d| Ok((dir.join(entry).canonicalize()?, d)));
        let program = inside.ok().filter(|(entry, dir)| entry.starts_with(dir) && entry.is_file()).map(|p| p.0);
        let program = program.ok_or_else(|| bad("extension entry must be a file inside the extension"))?;
        let token = random_hex(24).map_err(|e| (INTERNAL_ERROR, e.to_string()))?;
        let mut command = Command::new(&program);
        command.current_dir(&dir).stdin(Stdio::null());
        command.env("DMON_CORE_TOKEN", &token).env("DMON_CORE_SOCKET", &self.socket).env("DMON_EXTENSION_ID", &id);
        let known = |scope: &&str| METHODS.iter().any(|m| m.1 == Some(*scope));
        let scopes = manifest["permissions"].as_array().into_iter().flatten().filter_map(Value::as_str).filter(known);
        let grant = Grant { extension: id.clone(), scopes: scopes.map(str::to_string).collect() };
        {
            // known before the extension can use it; an earlier run's is void
            let mut tokens = locked(&self.tokens);
            tokens.retain(|_, g| g.extension != id);
            tokens.insert(token, grant);
        }
        let child = command.spawn().map_err(|e| {
            locked(&self.tokens).retain(|_, g| g.extension != id);
            (INTERNAL_ERROR, format!("{}: {e}", program.display()))
        })?;
        let running = Running::watch(child);
        let pid = running.pid;
        children.insert(id.clone(), running);
        Ok(json!({"id": id, "pid": pid}))
    }

    fn extension_stop(&self, id: &Value) -> Answer {
        let running = id.as_str().and_then(|id| locked(&self.children).get(id).cloned()).filter(Running::alive);
        running.ok_or_else(|| bad("extension is not running"))?.stop();
        // it may have been started again meanwhile: that run keeps its token
        let children = locked(&self.children);
        if !id.as_str().and_then(|id| children.get(id)).is_some_and(Running::alive) {
            locked(&self.tokens).retain(|_, g| *id != g.extension);
        }
        Ok(json!({"stopped": id}))
    }

    // ---- requests

    fn dispatch(&self, line: &[u8], client: &Client) -> Value {
        let refuse = |id: &Value, code: i32, message: String| json!({"id": id, "error": {"code": code, "message": message}});
        let none = Value::Null;
        let Ok(request) = serde_json::from_slice::<Value>(line) else {
            return refuse(&none, PARSE_ERROR, "invalid JSON".into());
        };
        let Some(method) = request["method"].as_str() else {
            return refuse(&none, INVALID_REQUEST, "method is required".into());
        };
        let id = &request["id"];
        let params = request.get("params").cloned().unwrap_or_else(|| json!({}));
        if !params.is_object() {
            return refuse(id, INVALID_PARAMS, "params must be an object".into());
        }
        let Some((_, scope)) = METHODS.iter().find(|m| m.0 == method) else {
            return refuse(id, METHOD_NOT_FOUND, format!("unknown method {method}"));
        };
        if !request["token"].is_null() {
            let tokens = locked(&self.tokens);
            let Some(grant) = request["token"].as_str().and_then(|t| tokens.get(t)) else {
                return refuse(id, PERMISSION_DENIED, "unknown token".into());
            };
            if method.starts_with("extensions.") || scope.is_some_and(|s| !grant.scopes.contains(s)) {
                let what = scope.unwrap_or(method);
                return refuse(id, PERMISSION_DENIED, format!("extension {} lacks {what}", grant.extension));
            }
        }
        match self.call(method, &params, client) {
            Ok(result) => json!({"id": id, "result": result}),
            Err((code, message)) => refuse(id, code, message),
        }
    }

    fn serve(&self, stream: UnixStream, id: u64) {
        match peer(&stream) {
            // SAFETY: getuid cannot fail.
            Some(uid) if uid == unsafe { libc::getuid() } => {}
            uid => return eprintln!("dmon-core: refused connection from uid {uid:?}"),
        }
        let Ok(reading) = stream.try_clone() else { return };
        let Ok(outbox) = Outbox::new(stream) else { return };
        let client = Client { id, outbox };
        let mut reader = BufReader::new(reading);
        loop {
            let mut line = Vec::new();
            let read = reader.by_ref().take(LONGEST_LINE as u64 + 1).read_until(b'\n', &mut line);
            if !read.is_ok_and(|n| n > 0 && n <= LONGEST_LINE) || !client.outbox.send(&self.dispatch(&line, &client)) {
                break;
            }
        }
        // dropping the last sender lets the writer finish and close the connection
        locked(&self.subscribers).remove(&id);
    }

    // ---- what is watched

    fn watch_files(&self) {
        let stamp = |path: &Path| path.metadata().and_then(|m| m.modified()).ok();
        let files = [("theme", tokens_file()), ("config", conf::conf_file())];
        let mut last = files.each_ref().map(|f| stamp(&f.1));
        loop {
            thread::sleep(Duration::from_secs(1));
            for ((topic, path), last) in files.iter().zip(&mut last) {
                let now = stamp(path);
                if now == *last {
                    continue;
                }
                *last = now;
                let theme = read_json(path).filter(|t| *topic == "theme" && t.is_object());
                let data = theme.map_or(json!({}), |t| json!({"id": t["id"], "name": t["name"], "mode": t["mode"]}));
                self.emit(topic, &format!("{topic}.changed"), data);
            }
        }
    }

    fn watch_sway(&self) {
        loop {
            if let Ok(mut events) = sway::Events::subscribe(r#"["workspace","window","output"]"#) {
                while let Ok(event) = events.next_event() {
                    if let Some((topic, data)) = sway_event(&event) {
                        self.emit(topic, &format!("{topic}.{}", data["change"].as_str().unwrap_or_default()), data);
                    }
                }
            }
            thread::sleep(Duration::from_secs(2)); // not started yet, restarted or gone
        }
    }
}

fn peer(stream: &UnixStream) -> Option<u32> {
    let mut credentials = libc::ucred { pid: 0, uid: u32::MAX, gid: 0 };
    let mut size = size_of::<libc::ucred>() as libc::socklen_t;
    // SAFETY: the pointer and size describe `credentials`.
    let rc = unsafe {
        libc::getsockopt(stream.as_raw_fd(), libc::SOL_SOCKET, libc::SO_PEERCRED, (&raw mut credentials).cast(), &mut size)
    };
    (rc == 0).then_some(credentials.uid)
}

fn listen(socket: &Path) -> Result<UnixListener, String> {
    let failed = |e: std::io::Error| format!("{}: {e}", socket.display());
    let dir = socket.parent().unwrap_or(Path::new("."));
    if !dir.is_dir() {
        fs::DirBuilder::new().recursive(true).mode(0o700).create(dir).map_err(failed)?;
    }
    fs::set_permissions(dir, fs::Permissions::from_mode(0o700)).map_err(failed)?;
    if UnixStream::connect(socket).is_ok() {
        return Err(format!("already running at {}", socket.display()));
    }
    if socket.symlink_metadata().is_ok() {
        fs::remove_file(socket).map_err(failed)?;
    }
    let listener = UnixListener::bind(socket).map_err(failed)?;
    fs::set_permissions(socket, fs::Permissions::from_mode(0o600)).map_err(failed)?;
    Ok(listener)
}

/// Dmon Core IPC service, API 1
#[derive(Parser)]
#[command(name = "dmon-core", version = "0.3.0 (API 1.0)")]
struct Options {
    #[arg(long)]
    socket: Option<PathBuf>,
    #[arg(short, long)]
    verbose: bool,
}

pub fn main() -> i32 {
    let options = Options::parse();
    let socket = options.socket.unwrap_or_else(ipc::socket_path);
    let listener = match listen(&socket) {
        Ok(listener) => listener,
        Err(why) => {
            eprintln!("dmon-core: {why}");
            return 1;
        }
    };
    if options.verbose || util::env_path("INVOCATION_ID").is_some() {
        eprintln!("dmon-core: listening on {} (API {API})", socket.display());
    }
    let core: &'static Core = Box::leak(Box::new(Core::new(socket)));
    thread::spawn(|| core.watch_files());
    thread::spawn(|| core.watch_sway());
    thread::spawn(move || {
        for (id, stream) in (0..).zip(listener.incoming()) {
            match stream {
                Ok(stream) => drop(thread::Builder::new().spawn(move || core.serve(stream, id))),
                Err(_) => thread::sleep(Duration::from_millis(100)), // out of file descriptors
            }
        }
    });
    let ending = glib::MainLoop::new(None, false);
    for signal in [libc::SIGTERM, libc::SIGINT] {
        let ending = ending.clone();
        glib::unix_signal_add(signal, move || {
            ending.quit();
            glib::ControlFlow::Break
        });
    }
    ending.run();
    for running in locked(&core.children).values() {
        running.signal(libc::SIGTERM);
    }
    let _ = fs::remove_file(&core.socket);
    0
}

#[cfg(test)]
mod tests {
    use super::*;

    fn client() -> (Core, Client, UnixStream) {
        let (ours, theirs) = UnixStream::pair().unwrap();
        (Core::new("unused".into()), Client { id: 1, outbox: Outbox::new(ours).unwrap() }, theirs)
    }

    fn ask(core: &Core, client: &Client, request: Value) -> Value {
        core.dispatch(request.to_string().as_bytes(), client)
    }

    #[test]
    fn wrong_requests_get_protocol_errors() {
        let (core, client, _theirs) = client();
        for (fields, code) in [
            (json!({"method": "core.version", "params": []}), INVALID_PARAMS),
            (json!({"method": "core.version", "token": []}), PERMISSION_DENIED),
            (json!({"method": "core.version", "token": "x"}), PERMISSION_DENIED),
            (json!({"method": "events.subscribe", "params": {"topics": "theme"}}), INVALID_PARAMS),
            (json!({"method": "events.subscribe", "params": {"topics": ["nope"]}}), INVALID_PARAMS),
            (json!({"method": "nope"}), METHOD_NOT_FOUND),
            (json!({"method": "task.end", "params": {"id": "x"}}), INVALID_PARAMS),
        ] {
            let mut request = fields.clone();
            request["id"] = 7.into();
            let reply = ask(&core, &client, request);
            assert_eq!((&reply["id"], &reply["error"]["code"]), (&json!(7), &json!(code)), "{fields}");
        }
        assert_eq!(core.dispatch(b"{", &client)["error"]["code"], PARSE_ERROR);
        assert_eq!(core.dispatch(b"[]", &client)["error"]["code"], INVALID_REQUEST);
        assert_eq!(ask(&core, &client, json!({"id": 1, "method": "core.version"}))["result"]["api"], API);
    }

    #[test]
    fn tokens_only_open_what_was_granted() {
        let (core, client, _theirs) = client();
        let grant = Grant { extension: "a.b".into(), scopes: ["task".to_string()].into() };
        locked(&core.tokens).insert("t".into(), grant);
        let with = |method: &str| ask(&core, &client, json!({"id": 1, "method": method, "token": "t"}));
        assert_eq!(with("task.list")["result"], json!([]));
        assert_eq!(with("sway.command")["error"]["message"], "extension a.b lacks sway.command");
        assert_eq!(with("extensions.start")["error"]["message"], "extension a.b lacks extensions.start");
        assert_eq!(with("core.version")["result"]["api"], API);
    }

    #[test]
    fn a_client_that_does_not_read_cannot_block_the_others() {
        let (core, slow, _unread) = client();
        let (ours, theirs) = UnixStream::pair().unwrap();
        let good = Client { id: 2, outbox: Outbox::new(ours).unwrap() };
        for client in [&slow, &good] {
            ask(&core, client, json!({"id": 1, "method": "events.subscribe", "params": {"topics": ["theme"]}}));
        }
        let reader = thread::spawn(move || BufReader::new(theirs).lines().take(40).map(|l| l.unwrap().len()).sum::<usize>());
        let start = Instant::now();
        for _ in 0..40 {
            core.emit("theme", "theme.changed", "x".repeat(60_000).into());
            thread::sleep(Duration::from_millis(5));
        }
        assert!(start.elapsed() < Duration::from_secs(3));
        assert!(reader.join().unwrap() > 40 * 60_000);
        assert_eq!(locked(&core.subscribers).keys().copied().collect::<Vec<_>>(), [2]);
    }

    #[test]
    fn tasks_run_from_begin_to_end() {
        let (core, client, _theirs) = client();
        let call = |method: &str, params: Value| ask(&core, &client, json!({"id": 1, "method": method, "params": params}));
        let id = call("task.begin", json!({"title": "Copy"}))["result"]["id"].clone();
        assert_eq!(call("task.update", json!({"id": id, "progress": 0.5}))["result"]["progress"], 0.5);
        assert_eq!(call("task.update", json!({"id": id, "progress": 2}))["error"]["code"], INVALID_PARAMS);
        assert_eq!(call("task.list", json!({}))["result"].as_array().unwrap().len(), 1);
        assert_eq!(call("task.end", json!({"id": id, "state": "odd"}))["error"]["code"], INVALID_PARAMS);
        assert_eq!(call("task.end", json!({"id": id}))["result"]["state"], "done");
        assert_eq!(call("task.list", json!({}))["result"], json!([]));
    }

    #[test]
    fn sway_events_are_sorted_into_topics() {
        let topic = |event: Value| sway_event(&event).map(|e| e.0);
        assert_eq!(topic(json!({"change": "new", "container": {"id": 3}})), Some("sway.window"));
        assert_eq!(topic(json!({"change": "focus", "current": {"name": "2"}})), Some("sway.workspace"));
        assert_eq!(topic(json!({"change": "unspecified"})), Some("sway.output"));
        assert_eq!(topic(json!({"success": true})), None);
    }
}
