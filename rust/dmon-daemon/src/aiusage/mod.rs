//! AI usage monitor: how much of the Claude Code, Codex and Antigravity limits is left.
//!
//! Watches the files those tools write, recomputes on a change and every few
//! seconds (countdowns only), writes one state file and pokes Waybar when the
//! bar would look different. SIGUSR1 refreshes at once.
mod alerts;
mod antigravity;
mod claude;
mod codex;
mod live;
mod logs;
mod text;

use crate::{aiconf, util};
use gio::prelude::*;
use serde_json::{json, Value};
use std::cell::RefCell;
use std::collections::HashMap;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::rc::Rc;
use std::time::Duration;

const MIN_GAP: f64 = 120.0;
const MANUAL_GAP: f64 = 15.0;
const MAX_HOLD: f64 = 1800.0;
const WAYBAR_SIGNAL: &str = "-RTMIN+9";

/// What the provider itself answered: when, and its limit windows.
type Live = (f64, Vec<Value>);

/// The live side of one provider: the last answer and when to ask again.
#[derive(Default)]
struct Feed {
    answer: Option<Live>,
    error: Option<String>,
    retry_at: Option<f64>,
    next: f64,
    hold: f64,
    last: f64,
    strikes: u32,
    running: bool,
}

#[derive(Default)]
struct Monitor {
    claude: claude::Collector,
    codex: codex::Collector,
    antigravity: antigravity::Collector,
    feeds: HashMap<&'static str, Feed>,
    watched: HashMap<PathBuf, gio::FileMonitor>,
    results: HashMap<&'static str, Value>,
    pending: bool,
    last_bar: String,
    last_tick: f64,
}

type Shared = Rc<RefCell<Monitor>>;

const LIVE: [&str; 2] = ["claude", "antigravity"];

fn saving_power() -> bool {
    util::runtime_dir().join("graphite-saver").exists()
}

fn agy_dir() -> PathBuf {
    util::home().join(".gemini/antigravity-cli")
}

fn watch(shared: &Shared, path: PathBuf) {
    if shared.borrow().watched.contains_key(&path) || !path.exists() {
        return;
    }
    let file = gio::File::for_path(&path);
    let flags = gio::FileMonitorFlags::NONE;
    let monitor = if path.is_dir() {
        file.monitor_directory(flags, gio::Cancellable::NONE)
    } else {
        file.monitor_file(flags, gio::Cancellable::NONE)
    };
    let Ok(monitor) = monitor else { return };
    let weak = Rc::downgrade(shared);
    monitor.connect_changed(move |_, file, _, _| {
        if let (Some(shared), Some(path)) = (weak.upgrade(), file.path()) {
            changed(&shared, &path);
        }
    });
    shared.borrow_mut().watched.insert(path, monitor);
}

/// Attach monitors to everything that exists by now; cheap to repeat.
fn rewatch(shared: &Shared) {
    let home = util::home();
    let projects = home.join(".claude/projects");
    let sessions = home.join(".codex/sessions");
    let mut paths = vec![
        home.join(".claude.json"),
        home.join(".claude/.credentials.json"),
        home.clone(), // ~/.claude.json is replaced, not rewritten
        projects.clone(),
        sessions.clone(),
    ];
    paths.extend(logs::entries(&projects).into_iter().filter(|p| p.is_dir()));
    if let Ok(today) = glib::DateTime::now_local() {
        for format in ["%Y", "%Y/%m", "%Y/%m/%d"] {
            paths.extend(today.format(format).map(|day| sessions.join(day.as_str())));
        }
    }
    let agy = agy_dir();
    paths.extend(["history.jsonl", "antigravity-oauth-token", "settings.json"].map(|name| agy.join(name)));
    paths.push(agy);
    for path in paths {
        watch(shared, path);
    }
}

fn changed(shared: &Shared, path: &Path) {
    let name = path.file_name().and_then(|n| n.to_str()).unwrap_or("");
    let parent = path.parent().unwrap_or(Path::new(""));
    if parent == util::home() && name != ".claude.json" {
        return;
    }
    if parent == agy_dir() && !["history.jsonl", "antigravity-oauth-token", "settings.json"].contains(&name) {
        return;
    }
    let renewed = match name {
        ".credentials.json" => Some("claude"),
        "antigravity-oauth-token" => Some("antigravity"),
        _ => None,
    };
    if let Some(provider) = renewed {
        let allowed = {
            let mut monitor = shared.borrow_mut();
            let feed = monitor.feeds.entry(provider).or_default();
            let allowed = util::now() >= feed.hold;
            if allowed {
                feed.next = 0.0;
            }
            allowed
        };
        if allowed {
            ask_providers(shared);
        }
    }
    if !std::mem::replace(&mut shared.borrow_mut().pending, true) {
        let shared = shared.clone();
        glib::timeout_add_local_once(Duration::from_millis(400), move || refresh(&shared));
    }
}

fn refresh(shared: &Shared) {
    let mut guard = shared.borrow_mut();
    let monitor = &mut *guard;
    monitor.pending = false;
    let config = aiconf::load();
    let none = Feed::default();
    let feed = |name: &str| monitor.feeds.get(name).unwrap_or(&none);
    let results = [
        ("claude", monitor.claude.collect(feed("claude"))),
        ("codex", monitor.codex.collect()),
        ("antigravity", monitor.antigravity.collect(feed("antigravity"))),
    ];
    let mut providers = serde_json::Map::new();
    for (name, mut result) in results {
        result["title"] = aiconf::title(name).into();
        result["error"] = Value::Null;
        monitor.results.insert(name, result.clone());
        providers.insert(name.into(), result);
    }
    let state = json!({"updated": util::now(), "config": config, "errors": {}, "providers": providers});
    let path = aiconf::state_file();
    let _ = std::fs::create_dir_all(aiconf::runtime());
    if let Err(e) = util::write_atomic(&path, state.to_string().as_bytes()) {
        eprintln!("{}: {e}", path.display());
    }
    if aiconf::is_on(&config, "notifications") {
        for name in aiconf::PROVIDERS {
            let result = &state["providers"][name];
            if result["available"] == true && aiconf::is_on(&config, &format!("show_{name}")) {
                alerts::check(name, &result["windows"], &config);
            }
        }
    }
    let bar = std::iter::once(text::combined(Some(&state)))
        .chain(aiconf::PROVIDERS.map(|p| text::provider(Some(&state), p)))
        .map(|v| v.to_string())
        .collect::<String>();
    if bar != monitor.last_bar {
        monitor.last_bar = bar;
        let _ = Command::new("pkill").args([WAYBAR_SIGNAL, "-x", "waybar"]).stderr(Stdio::null()).status();
    }
}

/// Used in the last ten minutes, or the popup is open.
fn in_use(result: Option<&Value>) -> bool {
    let last = result.and_then(|r| r["session"]["last_activity"].as_f64()).unwrap_or(0.0);
    let popup = util::read_trim(util::runtime_dir().join("ai-usage-popup.pid"));
    util::now() - last < 600.0 || popup.parse::<u32>().is_ok_and(|pid| Path::new(&format!("/proc/{pid}")).exists())
}

/// Start the live requests that are due.
fn ask_providers(shared: &Shared) {
    let config = aiconf::load();
    let mut started = false;
    for name in LIVE {
        let now = util::now();
        let interval = {
            let mut guard = shared.borrow_mut();
            let monitor = &mut *guard;
            let feed = monitor.feeds.entry(name).or_default();
            if !aiconf::is_on(&config, &format!("{name}_live")) || feed.running || now < feed.next {
                continue;
            }
            feed.running = true;
            feed.last = now;
            started = true;
            let interval = if in_use(monitor.results.get(name)) {
                aiconf::number(&config, "live_interval_seconds", 180.0)
            } else {
                aiconf::number(&config, "idle_interval_seconds", 600.0)
            };
            interval.max(if saving_power() { 900.0 } else { MIN_GAP })
        };
        let shared = shared.clone();
        glib::spawn_future_local(async move {
            let answer = gio::spawn_blocking(move || match name {
                "claude" => (None, claude::fetch()),
                _ => antigravity::fetch(),
            })
            .await;
            let (plan, answer) = answer.unwrap_or_else(|_| (None, Err(live::Failure::new("the request failed"))));
            {
                let mut guard = shared.borrow_mut();
                let monitor = &mut *guard;
                if plan.is_some() {
                    monitor.antigravity.plan = plan;
                }
                settle(monitor.feeds.entry(name).or_default(), answer, now, interval);
            }
            refresh(&shared);
        });
    }
    if started {
        refresh(shared);
    }
}

/// Record an answer and decide when to ask again.
fn settle(feed: &mut Feed, answer: Result<Vec<Value>, live::Failure>, now: f64, interval: f64) {
    feed.running = false;
    feed.retry_at = None;
    feed.next = now + interval;
    match answer {
        Ok(windows) => {
            feed.answer = Some((util::now(), windows));
            feed.error = None;
            feed.strikes = 0;
        }
        Err(e) if e.status == Some(429) => {
            feed.strikes += 1;
            let backoff = 300.0 * 2f64.powi(feed.strikes as i32 - 1);
            feed.hold = now + e.retry_after.unwrap_or(0.0).max(backoff).min(MAX_HOLD);
            feed.next = feed.hold;
            feed.error = Some("rate_limited".into());
            feed.retry_at = Some(feed.hold);
        }
        Err(e) => feed.error = Some(e.message),
    }
}

/// Take the last live numbers over from the previous run.
fn restore(feeds: &mut HashMap<&'static str, Feed>, state: &Value, now: f64) {
    for name in LIVE {
        let saved = &state["providers"][name];
        let feed = feeds.entry(name).or_default();
        if let Some(until) = saved["live_retry_at"].as_f64().filter(|t| *t > now) {
            feed.hold = until;
            feed.next = until;
            feed.error = Some("rate_limited".into());
            feed.retry_at = Some(until);
        }
        let Some(fetched) = saved["fetched_at"].as_f64().filter(|_| saved["source"] == "live") else { continue };
        let windows = saved["windows"].as_array().into_iter().flatten();
        let keys = ["id", "label", "minutes", "used", "resets_at", "severity"];
        let windows = windows.map(|w| keys.iter().map(|k| (k.to_string(), w[*k].clone())).collect()).collect();
        feed.answer = Some((fetched, windows));
        feed.last = fetched;
        feed.next = feed.next.max(fetched + MIN_GAP);
    }
}

fn tick(shared: &Shared) {
    let now = util::now();
    // saving power: file changes still refresh, the periodic pass is rarer
    if saving_power() && now - shared.borrow().last_tick < 60.0 {
        return;
    }
    shared.borrow_mut().last_tick = now;
    rewatch(shared);
    refresh(shared);
}

fn daemon() -> i32 {
    let _ = std::fs::create_dir_all(aiconf::runtime());
    let Some(mut lock) = util::single_instance(&aiconf::pid_file()) else {
        eprintln!("the AI usage monitor is already running");
        return 1;
    };
    let _ = lock.set_len(0);
    let _ = write!(lock, "{}", std::process::id());
    if !aiconf::config_file().exists() {
        let _ = aiconf::save(&Value::Null);
    }
    let shared = Shared::default();
    if let Some(state) = aiconf::read_json(aiconf::state_file()) {
        restore(&mut shared.borrow_mut().feeds, &state, util::now());
    }
    rewatch(&shared);
    refresh(&shared);
    let every = aiconf::number(&aiconf::load(), "tick_seconds", 10.0).max(1.0) as u32;
    let repeat = |seconds, work: fn(&Shared)| {
        let shared = shared.clone();
        glib::timeout_add_seconds_local(seconds, move || {
            work(&shared);
            glib::ControlFlow::Continue
        });
    };
    repeat(every, tick);
    repeat(5, ask_providers);
    ask_providers(&shared);

    let main_loop = glib::MainLoop::new(None, false);
    let on_refresh = shared.clone();
    glib::unix_signal_add_local(libc::SIGUSR1, move || {
        let now = util::now();
        for feed in on_refresh.borrow_mut().feeds.values_mut() {
            if now >= feed.hold && now - feed.last >= MANUAL_GAP {
                feed.next = 0.0;
            }
        }
        ask_providers(&on_refresh);
        refresh(&on_refresh);
        glib::ControlFlow::Continue
    });
    let quit = main_loop.clone();
    glib::unix_signal_add_local(libc::SIGTERM, move || {
        quit.quit();
        glib::ControlFlow::Break
    });
    main_loop.run();
    0
}

fn collect_once() -> i32 {
    let shared = Shared::default();
    let now = util::now();
    if let Some(state) = aiconf::read_json(aiconf::state_file()) {
        restore(&mut shared.borrow_mut().feeds, &state, now);
    }
    let config = aiconf::load();
    for name in LIVE {
        if !aiconf::is_on(&config, &format!("{name}_live")) {
            continue;
        }
        let mut guard = shared.borrow_mut();
        let feed = guard.feeds.entry(name).or_default();
        if now >= feed.hold && now - feed.last >= MANUAL_GAP {
            drop(guard);
            let (plan, answer) = match name {
                "claude" => (None, claude::fetch()),
                _ => antigravity::fetch(),
            };
            let mut guard = shared.borrow_mut();
            if plan.is_some() {
                guard.antigravity.plan = plan;
            }
            settle(guard.feeds.entry(name).or_default(), answer, now, MIN_GAP);
        }
    }
    refresh(&shared);
    0
}

pub fn main(args: &[String]) -> i32 {
    match args.iter().map(String::as_str).collect::<Vec<_>>()[..] {
        ["daemon"] => daemon(),
        ["once"] => collect_once(),
        ["status"] => {
            if aiconf::read_json(aiconf::state_file()).is_none() {
                collect_once();
            }
            if let Some(state) = aiconf::read_json(aiconf::state_file()) {
                util::emit(&state);
            }
            0
        }
        // Waybar runs this every few seconds and on the daemon's signal
        ["bar"] => {
            util::emit(&text::combined(aiconf::read_json(aiconf::state_file()).as_ref()));
            0
        }
        ["bar", provider] if aiconf::PROVIDERS.contains(&provider) => {
            util::emit(&text::provider(aiconf::read_json(aiconf::state_file()).as_ref(), provider));
            0
        }
        _ => {
            eprintln!("usage: dmon-daemon ai-usage daemon | once | status | bar [claude|codex|antigravity]");
            2
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn limited(retry_after: Option<f64>) -> Result<Vec<Value>, live::Failure> {
        Err(live::Failure { message: "HTTP 429".into(), status: Some(429), retry_after })
    }

    #[test]
    fn rate_limits_back_off_and_success_clears_them() {
        let mut feed = Feed::default();
        settle(&mut feed, limited(None), 1000.0, 180.0);
        assert_eq!((feed.hold, feed.next), (1300.0, 1300.0));
        settle(&mut feed, limited(None), 2000.0, 180.0);
        assert_eq!(feed.hold, 2600.0);
        settle(&mut feed, limited(Some(9999.0)), 3000.0, 180.0);
        assert_eq!(feed.hold, 3000.0 + MAX_HOLD);
        assert_eq!(feed.error.as_deref(), Some("rate_limited"));
        settle(&mut feed, Ok(vec![]), 9000.0, 180.0);
        assert_eq!((feed.error, feed.retry_at, feed.strikes, feed.next), (None, None, 0, 9180.0));
    }

    #[test]
    fn a_restart_keeps_live_numbers_and_the_pause() {
        let mut feeds = HashMap::new();
        let state = json!({"providers": {
            "claude": {"source": "live", "fetched_at": 500.0, "live_retry_at": 900.0,
                       "windows": [{"id": "session", "used": 12.0, "remaining": 88.0}]},
            "antigravity": {"source": null, "fetched_at": null}}});
        restore(&mut feeds, &state, 600.0);
        let claude = &feeds["claude"];
        assert_eq!((claude.hold, claude.next, claude.last), (900.0, 900.0, 500.0));
        let (_, windows) = claude.answer.as_ref().unwrap();
        assert_eq!(windows[0]["used"], 12.0);
        assert!(windows[0].get("remaining").is_none());
        assert!(feeds["antigravity"].answer.is_none());
    }
}
