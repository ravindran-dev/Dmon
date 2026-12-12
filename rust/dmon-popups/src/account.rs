//! The Google account cache `dmon account sync` writes, and its settings.
//! Nothing here touches the network or the keyring.
use crate::util;
use gtk::glib::{self, DateTime};
use regex::Regex;
use serde_json::{Value, json};
use std::path::PathBuf;

pub const STALE_AFTER: i64 = 10 * 60;

pub const ADDONS: [(&str, &str, &str); 7] = [
    ("calendar_write", "calendar.events", "new events"),
    ("tasks", "tasks", "Tasks"),
    ("contacts", "contacts.readonly", "Contacts"),
    ("youtube", "youtube.readonly", "YouTube"),
    ("photos", "photospicker.mediaitems.readonly", "Photos"),
    ("drive", "drive.metadata.readonly", "Drive"),
    ("gmail", "gmail.metadata", "Gmail"),
];

pub fn cache_dir() -> PathBuf {
    let base = util::env_path("XDG_CACHE_HOME").unwrap_or_else(|| util::home().join(".cache"));
    base.join("dmon/account")
}

pub fn avatar() -> Option<PathBuf> {
    Some(cache_dir().join("avatar")).filter(|p| p.is_file())
}

pub fn granted(account: &Value, addon: &str) -> bool {
    let Some((_, scope, _)) = ADDONS.iter().find(|a| a.0 == addon) else { return false };
    let scope = format!("https://www.googleapis.com/auth/{scope}");
    account["granted"].as_array().is_some_and(|g| g.iter().any(|s| *s == scope))
}

pub fn is_stale(account: &Value) -> bool {
    now().to_unix() as f64 - account["synced"].as_f64().unwrap_or(0.0) > STALE_AFTER as f64
}

/// Events that are not over yet.
pub fn upcoming(events: &[Event], now: &DateTime) -> Vec<Event> {
    events.iter().filter(|e| e.end.to_unix() > now.to_unix()).cloned().collect()
}

/// The meeting to join now: one in progress, else one starting within 15 minutes.
pub fn joinable(events: &[Event], now: &DateTime) -> Option<Event> {
    let t = now.to_unix();
    let timed = || events.iter().filter(|e| !e.all_day);
    timed()
        .find(|e| e.start.to_unix() <= t && t < e.end.to_unix())
        .filter(|e| !e.meet.is_empty())
        .or_else(|| timed().find(|e| !e.meet.is_empty() && e.start.to_unix() > t && e.start.to_unix() <= t + 900))
        .cloned()
}

pub fn drive_kind(mime: &str) -> String {
    let known = match mime.strip_prefix("application/vnd.google-apps.").unwrap_or(mime) {
        "document" => "Doc",
        "spreadsheet" => "Sheet",
        "presentation" => "Slides",
        "folder" => "Folder",
        "form" => "Form",
        "application/pdf" => "PDF",
        "" => "File",
        _ => return mime.rsplit(['/', '.']).next().unwrap_or(mime).to_uppercase(),
    };
    known.into()
}

/// (name, emails, phones) of up to `limit` contacts matching every word.
pub fn search_contacts(query: &str, limit: usize) -> Vec<(String, Vec<String>, Vec<String>)> {
    let text = std::fs::read_to_string(cache_dir().join("contacts.json")).unwrap_or_default();
    let people: Vec<Value> = serde_json::from_str(&text).unwrap_or_default();
    let list = |v: &Value| -> Vec<String> {
        v.as_array().into_iter().flatten().filter_map(|s| s.as_str().map(String::from)).collect()
    };
    let query = query.to_lowercase();
    people
        .iter()
        .map(|p| (p["name"].as_str().unwrap_or("").to_string(), list(&p["emails"]), list(&p["phones"])))
        .filter(|(name, emails, phones)| {
            let hay = format!("{name} {} {}", emails.join(" "), phones.join(" ")).to_lowercase();
            query.split_whitespace().all(|w| hay.contains(w))
        })
        .take(limit)
        .collect()
}

/// Short summary of a stored add-on error and the page that fixes it, if any.
pub fn explain_error(text: &str) -> (String, String) {
    let disabled = Regex::new(
        r"(?s)Google: (.+?) has not been used in project \d+ before or it is disabled.*?(https://console\.developers\.google\.com/\S+)",
    )
    .expect("static regex");
    if let Some(m) = disabled.captures(text) {
        return (format!("Turn on {} in your Google Cloud project", &m[1]), m[2].to_string());
    }
    let url = Regex::new(r"https://\S+").expect("static regex").find(text);
    let summary = text.split(". ").next().unwrap_or("").chars().take(120).collect();
    (summary, url.map_or(String::new(), |u| u.as_str().trim_end_matches(['.', ',', ')']).to_string()))
}

fn settings_path() -> PathBuf {
    util::config_home().join("dmon/google.json")
}

pub fn settings() -> Value {
    let mut value = json!({
        "hidden_calendars": [], "meeting_reminders": true, "reminder_minutes": 5,
        "dnd_in_meetings": true, "mail_notifications": true,
    });
    let stored: Value =
        serde_json::from_str(&std::fs::read_to_string(settings_path()).unwrap_or_default()).unwrap_or(Value::Null);
    if let (Some(known), Some(stored)) = (value.as_object_mut(), stored.as_object()) {
        for (key, slot) in known.iter_mut() {
            if let Some(v) = stored.get(key) {
                *slot = v.clone();
            }
        }
    }
    value
}

pub fn save_setting(key: &str, value: Value) -> std::io::Result<()> {
    let mut all = settings();
    all[key] = value;
    util::write_atomic(&settings_path(), format!("{}\n", serde_json::to_string_pretty(&all)?).as_bytes())
}

pub type Date = (i32, i32, i32);

pub fn date_of(t: &DateTime) -> Date {
    (t.year(), t.month(), t.day_of_month())
}

pub fn format(t: &DateTime, pattern: &str) -> String {
    t.format(pattern).map(|s| s.to_string()).unwrap_or_default()
}

pub fn now() -> DateTime {
    DateTime::now_local().expect("local time")
}

// ---- the cache `dmon account sync` writes --------------------------------

pub fn cached() -> Option<Value> {
    let text = std::fs::read_to_string(cache_dir().join("account.json")).ok()?;
    let data: Value = serde_json::from_str(&text).ok()?;
    data["email"].as_str().filter(|e| !e.is_empty())?;
    Some(data)
}

/// Event time as local time. All-day events carry a bare date.
pub fn when(value: &str) -> Option<DateTime> {
    let local = glib::TimeZone::local();
    let text = if value.len() == 10 { format!("{value}T00:00:00") } else { value.to_string() };
    DateTime::from_iso8601(&text, Some(&local)).ok()?.to_local().ok()
}

#[derive(Clone)]
pub struct Event {
    pub title: String,
    pub start: DateTime,
    pub end: DateTime,
    pub all_day: bool,
    pub color: String,
    pub meet: String,
    pub link: String,
}

pub fn events(account: &Value) -> Vec<Event> {
    let text = |e: &Value, k: &str| e[k].as_str().unwrap_or("").to_string();
    account["events"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|e| {
            let start = when(e["start"].as_str()?)?;
            let end = e["end"].as_str().and_then(when).unwrap_or_else(|| start.clone());
            Some(Event {
                title: text(e, "title"),
                start,
                end,
                all_day: e["allDay"] == true,
                color: text(e, "color"),
                meet: text(e, "meet"),
                link: text(e, "link"),
            })
        })
        .collect()
}

pub fn describe(event: &Event, now: &DateTime) -> String {
    let t = now.to_unix();
    let live = event.start.to_unix() <= t && t < event.end.to_unix();
    if live && !event.all_day {
        return format!("Now · until {}", format(&event.end, "%H:%M"));
    }
    let delta = if live { 0 } else { day_number(&event.start) - day_number(now) };
    let day = match delta {
        0 => "Today".to_string(),
        1 => "Tomorrow".to_string(),
        _ => format!("{} {} {}", format(&event.start, "%a"), event.start.day_of_month(), format(&event.start, "%b")),
    };
    if event.all_day { format!("{day} · all day") } else { format!("{day} {}", format(&event.start, "%H:%M")) }
}

pub fn day_number(t: &DateTime) -> i64 {
    let (y, m, d) = date_of(t);
    DateTime::from_utc(y, m, d, 12, 0, 0.0).map_or(0, |u| u.to_unix().div_euclid(86400))
}

pub fn status(events: &[Event], now: &DateTime) -> String {
    let t = now.to_unix();
    let timed: Vec<&Event> = events.iter().filter(|e| !e.all_day).collect();
    let live: Vec<&&Event> = timed.iter().filter(|e| e.start.to_unix() <= t && t < e.end.to_unix()).collect();
    if let Some(first) = live.first() {
        // back-to-back meetings count as one busy block
        let mut end = live.iter().map(|e| &e.end).max_by_key(|e| e.to_unix()).expect("non-empty").clone();
        for e in &timed {
            if e.start.to_unix() <= end.to_unix() && e.start.to_unix() > t && e.end.to_unix() > end.to_unix() {
                end = e.end.clone();
            }
        }
        return format!("In {} until {}", first.title, format(&end, "%H:%M"));
    }
    match timed.iter().find(|e| e.start.to_unix() > t) {
        Some(next) if date_of(&next.start) == date_of(now) => {
            format!("Free until {} · {}", format(&next.start, "%H:%M"), next.title)
        }
        _ => "Free for the rest of today".into(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(minutes: i64) -> DateTime {
        DateTime::from_unix_local(1_800_000_000 + minutes * 60).unwrap()
    }

    fn event(title: &str, start: i64, end: i64, meet: &str) -> Event {
        Event {
            title: title.into(), start: at(start), end: at(end), all_day: false,
            color: String::new(), meet: meet.into(), link: String::new(),
        }
    }

    #[test]
    fn joins_the_current_meeting_or_one_starting_soon() {
        let title = |events: &[Event]| joinable(events, &at(0)).map(|e| e.title);
        assert_eq!(title(&[event("live", -5, 20, "x"), event("next", 5, 20, "x")]).as_deref(), Some("live"));
        assert_eq!(title(&[event("room", -5, 20, ""), event("next", 5, 20, "x")]).as_deref(), Some("next"));
        assert_eq!(title(&[event("later", 16, 20, "x")]), None);
    }

    #[test]
    fn kinds_errors_and_grants() {
        for (mime, kind) in [("application/vnd.google-apps.document", "Doc"), ("application/pdf", "PDF"), ("image/png", "PNG"), ("", "File")] {
            assert_eq!(drive_kind(mime), kind);
        }
        let text = "403: Google: Tasks API has not been used in project 12 before or it is disabled. Enable it by visiting https://console.developers.google.com/apis/x?project=12 then retry.";
        assert_eq!(explain_error(text), ("Turn on Tasks API in your Google Cloud project".into(), "https://console.developers.google.com/apis/x?project=12".into()));
        assert_eq!(explain_error("No network. Try again"), ("No network".into(), String::new()));
        let account = json!({"granted": ["https://www.googleapis.com/auth/tasks"]});
        assert!(granted(&account, "tasks") && !granted(&account, "drive"));
    }
}
