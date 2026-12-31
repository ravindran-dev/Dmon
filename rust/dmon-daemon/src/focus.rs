//! Focus mode: a timer that mutes notifications and blocks websites.
//!
//! `focus run` lives for one session and puts everything back at its end. The
//! session is a file in the runtime directory, so the bar and the panel only
//! read. Blocked sites also expire by themselves (see shield/dmon-focus-sites).
use crate::util::{self, run};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

const HELPER: &str = "dmon-focus-sites";
pub const LONGEST: u32 = 240;
const SOUND: &str = "/usr/share/sounds/freedesktop/stereo/complete.oga";
const WAIT: Duration = Duration::from_secs(20);

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub minutes: u32,
    pub block: bool,
    pub sites: Vec<String>,
}

impl Default for Settings {
    fn default() -> Self {
        let sites = ["youtube.com", "instagram.com", "facebook.com", "x.com", "reddit.com", "tiktok.com", "netflix.com"];
        Self { minutes: 25, block: true, sites: sites.map(String::from).into() }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Session {
    pub started: u64,
    pub until: u64,
    pub blocked: usize,
}

impl Session {
    pub fn left(&self, now: u64) -> u64 {
        self.until.saturating_sub(now)
    }
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct TimerStatus {
    pub total: u64,
    pub until: u64,
    pub running: bool,
}

impl TimerStatus {
    pub fn left(&self, now: u64) -> u64 {
        if self.running { self.until.saturating_sub(now) } else { 0 }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct AlarmStatus {
    pub id: u64,
    pub at: u64,
    pub label: String,
    pub time_text: String,
    pub snoozed: bool,
    pub count: usize,
}

impl AlarmStatus {
    pub fn active(&self, now: u64) -> bool {
        self.at > now
    }
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ClockStatus {
    pub timer: Option<TimerStatus>,
    pub alarm: Option<AlarmStatus>,
}

pub fn now() -> u64 {
    util::now() as u64
}

fn settings_file() -> PathBuf {
    util::config_home().join("dmon/focus.json")
}

pub fn session_file() -> PathBuf {
    util::runtime_dir().join("dmon-focus.json")
}

pub fn clock_status_file() -> PathBuf {
    util::runtime_dir().join("dmon-clock.json")
}

fn read<T: serde::de::DeserializeOwned>(path: &Path) -> Option<T> {
    serde_json::from_str(&std::fs::read_to_string(path).ok()?).ok()
}

pub fn settings() -> Settings {
    read(&settings_file()).unwrap_or_default()
}

#[allow(dead_code)] // used by dmon-popups, which shares this file
pub fn save_settings(settings: &Settings) -> Result<(), String> {
    let text = serde_json::to_string_pretty(settings).map_err(|e| e.to_string())?;
    util::write_atomic(&settings_file(), format!("{text}\n").as_bytes()).map_err(|e| e.to_string())
}

pub fn session() -> Option<Session> {
    read(&session_file())
}

pub fn clock_status() -> Option<ClockStatus> {
    read(&clock_status_file())
}

fn save_session(session: &Session) -> Result<(), String> {
    let text = serde_json::to_string(session).map_err(|e| e.to_string())?;
    util::write_atomic(&session_file(), text.as_bytes()).map_err(|e| e.to_string())
}

pub fn can_block() -> bool {
    Path::new(&util::root_helper(HELPER, "libexec")).is_file()
}

/// `https://www.YouTube.com/feed` -> `youtube.com`
pub fn site(text: &str) -> Option<String> {
    let text = text.trim().to_lowercase();
    let host = text.split_once("://").map_or(text.as_str(), |(_, rest)| rest);
    let host = host.split(['/', '?', '#', ':']).next()?.trim_matches('.');
    let host = host.strip_prefix("www.").unwrap_or(host);
    let label = |l: &str| {
        (1..=63).contains(&l.len())
            && l.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
            && !l.starts_with('-')
            && !l.ends_with('-')
    };
    let ending = host.rsplit('.').next()?;
    let good = host.len() <= 240
        && host.contains('.')
        && host.split('.').all(label)
        && ending.len() >= 2
        && ending.starts_with(|c: char| c.is_ascii_alphabetic());
    good.then(|| host.to_string())
}

pub fn clock(seconds: u64) -> String {
    let (hours, minutes, seconds) = (seconds / 3600, seconds / 60 % 60, seconds % 60);
    if hours > 0 { format!("{hours}:{minutes:02}:{seconds:02}") } else { format!("{minutes:02}:{seconds:02}") }
}

/// What the bar shows: the time left, and as `pN` how many tenths are over.
pub fn bar(session: Option<&Session>, now: u64) -> serde_json::Value {
    bar_combined(session, None, now)
}

/// What the bar shows for focus, clock timer, and next alarm.
pub fn bar_combined(session: Option<&Session>, clock_state: Option<&ClockStatus>, now: u64) -> serde_json::Value {
    let focus_active = session.and_then(|s| {
        let left = s.left(now);
        (left > 0).then_some((s, left))
    });
    let timer_active = clock_state.and_then(|c| c.timer.as_ref()).and_then(|t| {
        let left = t.left(now);
        (left > 0).then_some((t, left))
    });
    let alarm_active = clock_state.and_then(|c| c.alarm.as_ref()).filter(|a| a.active(now));

    let count = usize::from(focus_active.is_some())
        + usize::from(timer_active.is_some())
        + usize::from(alarm_active.is_some());
    if count == 0 {
        return serde_json::json!({"text": "", "class": "idle", "tooltip": ""});
    }

    let mut classes = vec!["active".to_string()];
    let mut parts = Vec::new();
    let mut tip = Vec::new();
    let mut progress: Option<u64> = None;

    if let Some((session, left)) = focus_active {
        let whole = session.until.saturating_sub(session.started).max(1);
        let tenths = (whole.saturating_sub(left) * 10 / whole).min(10);
        progress = Some(tenths);
        let sites = match session.blocked {
            0 => String::new(),
            1 => "\n1 site blocked".into(),
            n => format!("\n{n} sites blocked"),
        };
        parts.push(if count > 1 { format!("\u{F04FE} {}", clock(left)) } else { clock(left) });
        tip.push(format!("Focus mode · notifications muted{sites}"));
        if count == 1 {
            classes.push("focus".into());
        }
    }

    if let Some((timer, left)) = timer_active {
        let whole = timer.total.max(1);
        let tenths = (whole.saturating_sub(left) * 10 / whole).min(10);
        if progress.is_none() {
            progress = Some(tenths);
        }
        parts.push(if count > 1 { format!("\u{F252} {}", clock(left)) } else { clock(left) });
        tip.push(format!("Timer · {} left", clock(left)));
        if count == 1 {
            classes.push("timer".into());
        }
    }

    if let Some(alarm) = alarm_active {
        let display = if alarm.time_text.is_empty() {
            clock(alarm.at.saturating_sub(now))
        } else {
            alarm.time_text.clone()
        };
        parts.push(if count > 1 { format!("\u{F0020} {display}") } else { display.clone() });
        let name = if alarm.label.is_empty() { "Alarm" } else { &alarm.label };
        let status = if alarm.snoozed { " (snoozed)" } else { "" };
        let more = if alarm.count > 1 { format!(" · {} total", alarm.count) } else { String::new() };
        tip.push(format!("{name} · {display}{status}{more}"));
        if count == 1 {
            classes.push("alarm".into());
        }
    }

    if count > 1 {
        classes.push("multi".into());
    }
    if let Some(tenths) = progress {
        classes.push(format!("p{tenths}"));
    }
    tip.push("Left click: open".into());
    if focus_active.is_some() {
        tip.push("Right click: stop focus".into());
    }

    serde_json::json!({
        "text": parts.join("   "),
        "class": classes,
        "tooltip": tip.join("\n"),
    })
}

fn script(name: &str) -> String {
    util::config_home().join("sway").join(name).to_string_lossy().into_owned()
}

fn helper(args: &[&str]) -> Result<(), String> {
    let mut command = Command::new("pkexec");
    command.args(["--disable-internal-agent", &util::root_helper(HELPER, "libexec")]).args(args).stdin(std::process::Stdio::null());
    let done = command.output().map_err(|e| e.to_string())?;
    if done.status.success() {
        return Ok(());
    }
    let why = String::from_utf8_lossy(&done.stderr).trim().to_string();
    Err(if why.is_empty() { "The websites could not be blocked.".into() } else { why })
}

fn block(settings: &Settings, minutes: u64) -> Result<usize, String> {
    let sites: Vec<String> = settings.sites.iter().filter_map(|s| site(s)).take(100).collect();
    if !settings.block || sites.is_empty() {
        return Ok(0);
    }
    if !can_block() {
        return Err("Website blocking is not installed. Run: sudo ~/dmon/shield/install.sh".into());
    }
    let minutes = minutes.to_string();
    let mut args = vec!["block", &minutes];
    args.extend(sites.iter().map(String::as_str));
    helper(&args).map(|()| sites.len())
}

pub fn keep_running() {
    let Ok(program) = std::env::current_exe() else { return };
    util::spawn_detached(Command::new(program).args(["focus", "run"]));
}

/// Start a session. `Ok(Some(..))` says what could not be done.
fn start(minutes: u32) -> Result<Option<String>, String> {
    if session().is_some_and(|s| s.left(now()) > 0) {
        return Err("A focus session is already running.".into());
    }
    let started = now();
    let mut session = Session { started, until: started + u64::from(minutes) * 60, blocked: 0 };
    let problem = match block(&settings(), u64::from(minutes)) {
        Ok(count) => {
            session.blocked = count;
            None
        }
        Err(why) => Some(why),
    };
    save_session(&session)?;
    run(&[&script("exam-mode.sh"), "on", "focus"], WAIT);
    keep_running();
    Ok(problem)
}

fn extend(minutes: u32) -> Result<(), String> {
    let mut session = session().filter(|s| s.left(now()) > 0).ok_or("No focus session is running.")?;
    session.until = (session.until + u64::from(minutes) * 60).min(now() + u64::from(LONGEST) * 60);
    if session.blocked > 0 {
        block(&settings(), session.left(now()).div_ceil(60))?;
    }
    save_session(&session)?;
    Ok(())
}

fn finish() -> Option<Session> {
    let session = session()?;
    if session.blocked > 0 {
        if let Err(why) = helper(&["clear"]) {
            eprintln!("focus: {why}"); // the helper's own timer still ends the block
        }
    }
    run(&[&script("exam-mode.sh"), "off", "focus"], WAIT);
    let _ = std::fs::remove_file(session_file());
    Some(session)
}

fn watch() -> i32 {
    let Some(_lock) = util::single_instance(&util::runtime_dir().join("dmon-focus.lock")) else { return 0 };
    // wall clock on purpose: a suspended laptop does not stretch the session
    while let Some(session) = session() {
        let left = session.left(now());
        if left == 0 {
            finish();
            let minutes = session.until.saturating_sub(session.started) / 60;
            run(&["notify-send", "-a", "Focus mode", "Focus session finished", &format!("{minutes} minutes done. Take a break.")], WAIT);
            if Path::new(SOUND).is_file() {
                run(&["pw-play", SOUND], WAIT);
            }
            return 0;
        }
        std::thread::sleep(Duration::from_secs(1));
    }
    0
}

pub fn main(args: &[String]) -> i32 {
    let minutes = |fallback: Option<u32>| {
        let given = args.get(1).map_or(fallback, |m| m.parse().ok());
        given.filter(|m| (1..=LONGEST).contains(m)).ok_or(format!("Choose 1 to {LONGEST} minutes."))
    };
    let done = match args.first().map(String::as_str) {
        Some("run") => return watch(),
        Some("start") => minutes(Some(settings().minutes)).and_then(start).map(|problem| {
            if let Some(why) = problem {
                println!("{why}");
            }
        }),
        Some("add") => minutes(Some(5)).and_then(extend),
        Some("stop") => {
            finish();
            Ok(())
        }
        Some("status") => {
            println!("{}", session().map_or("off".into(), |s| clock(s.left(now()))));
            return 0;
        }
        _ => {
            eprintln!("usage: dmon-daemon focus start [MINUTES]|add [MINUTES]|stop|status|bar");
            return 2;
        }
    };
    match done {
        Ok(()) => 0,
        Err(why) => {
            eprintln!("{why}");
            1
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_websites_the_way_people_type_them() {
        assert_eq!(site(" https://www.YouTube.com/feed?x=1 ").as_deref(), Some("youtube.com"));
        assert_eq!(site("news.ycombinator.com:443").as_deref(), Some("news.ycombinator.com"));
        for bad in ["", "localhost", "a b.com", "-x.com", "x..com", "1.2.3.4", "x.com;rm", "../etc"] {
            assert_eq!(site(bad), None, "{bad}");
        }
    }

    #[test]
    fn every_default_site_can_be_blocked() {
        assert!(Settings::default().sites.iter().all(|s| site(s).as_ref() == Some(s)));
    }

    #[test]
    fn the_bar_counts_down_and_hides() {
        let session = Session { started: 0, until: 1500, blocked: 2 };
        assert_eq!(bar(Some(&session), 0)["text"], "25:00");
        assert_eq!(bar(Some(&session), 1499)["text"], "00:01");
        assert_eq!(bar(Some(&session), 1500)["text"], "");
        assert_eq!(bar(None, 0)["text"], "");
        assert_eq!((&bar(Some(&session), 0)["class"][1], &bar(Some(&session), 1499)["class"][1]), (&"focus".into(), &"focus".into()));
        assert_eq!((&bar(Some(&session), 0)["class"][2], &bar(Some(&session), 1499)["class"][2]), (&"p0".into(), &"p9".into()));
        assert!(bar(Some(&session), 0)["tooltip"].as_str().unwrap().contains("2 sites blocked"));
    }

    #[test]
    fn bar_shows_clock_timer_alarm_and_collisions() {
        let timer = TimerStatus { total: 300, until: 300, running: true };
        let alarm = AlarmStatus { id: 1, at: 3600, label: "Standup".into(), time_text: "10:30 AM".into(), snoozed: false, count: 2 };
        let clock_timer = ClockStatus { timer: Some(timer.clone()), alarm: None };
        let only_timer = bar_combined(None, Some(&clock_timer), 0);
        assert_eq!(only_timer["text"], "05:00");
        assert_eq!(only_timer["class"], serde_json::json!(["active", "timer", "p0"]));

        let clock_alarm = ClockStatus { timer: None, alarm: Some(alarm.clone()) };
        let only_alarm = bar_combined(None, Some(&clock_alarm), 0);
        assert_eq!(only_alarm["text"], "10:30 AM");
        assert_eq!(only_alarm["class"], serde_json::json!(["active", "alarm"]));
        assert!(only_alarm["tooltip"].as_str().unwrap().contains("Standup"));

        let session = Session { started: 0, until: 1500, blocked: 0 };
        let both = ClockStatus { timer: Some(timer), alarm: Some(alarm) };
        let collided = bar_combined(Some(&session), Some(&both), 0);
        assert_eq!(collided["class"], serde_json::json!(["active", "multi", "p0"]));
        let text = collided["text"].as_str().unwrap();
        assert!(text.contains("\u{F04FE} 25:00"));
        assert!(text.contains("\u{F252} 05:00"));
        assert!(text.contains("\u{F0020} 10:30 AM"));
    }

    #[test]
    fn clocks() {
        assert_eq!((clock(65), clock(3665)), ("01:05".into(), "1:01:05".into()));
    }

    #[test]
    fn old_settings_keep_working() {
        let settings: Settings = serde_json::from_str(r#"{"minutes": 50}"#).unwrap();
        assert_eq!((settings.minutes, settings.block), (50, true));
    }
}
