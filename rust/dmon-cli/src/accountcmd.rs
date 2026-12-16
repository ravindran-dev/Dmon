//! dmon account
use crate::account::{self, events, explain_error, granted, settings};
use crate::google::{self, PhotoProgress, latest_videos, missing_addons, photos_dir};
use crate::out::{self, detach, dmon_run, fail, have, info, line, ok, quoted, run, warn};
use crate::signin::{self, Keyring};
use crate::util;
use crate::web::{self, Failure};
use serde_json::{Value, json};
use std::path::{Path, PathBuf};
use std::process::Command;

pub const ACTIONS: [&str; 15] = [
    "status", "connect", "sync", "disconnect", "watch", "join", "tasks", "event", "contacts", "mail", "youtube",
    "drive", "photos", "calendars", "settings",
];

pub struct Args<'a> {
    pub action: &'a str,
    pub words: &'a [String],
    pub json: bool,
    pub quiet: bool,
}

fn s<'a>(value: &'a Value, key: &str) -> &'a str {
    value[key].as_str().unwrap_or("")
}

fn rows<'a>(value: &'a Value, key: &str) -> &'a [Value] {
    value[key].as_array().map_or(&[], Vec::as_slice)
}

fn cut(text: &str, most: usize) -> String {
    text.chars().take(most).collect()
}

fn show(url: &str) {
    info("opening Google in your browser; if nothing opens, visit:");
    line(url);
    if have("xdg-open") {
        detach(Command::new("xdg-open").arg(url));
    }
}

fn need(data: &Value, addon: &str, what: &str) -> Result<(), Failure> {
    if granted(data, addon) {
        return Ok(());
    }
    Err(format!("{what} is not allowed for Dmon yet. Run: dmon account connect (and tick {what} on Google's screen)"))
}

fn sync() -> Result<Value, Failure> {
    google::sync(&Keyring, &web::send, &latest_videos)
}

fn token() -> Result<String, Failure> {
    signin::access_token(&Keyring, &web::send)
}

fn addon_errors(data: &Value) {
    for (name, error) in data["errors"].as_object().into_iter().flatten() {
        let (summary, link) = explain_error(error.as_str().unwrap_or(""));
        warn(format!("{name}: {summary}{}", if link.is_empty() { String::new() } else { format!("\n      {link}") }));
    }
}

fn expanded(path: &str) -> PathBuf {
    match path.strip_prefix("~/") {
        Some(rest) => util::home().join(rest),
        None => PathBuf::from(path),
    }
}

pub fn command(args: Args) -> i32 {
    match handle(&args) {
        Ok(code) => code,
        Err(why) => {
            if args.json && matches!(args.action, "photos" | "connect") {
                let stage = if args.action == "connect" && why == signin::SETUP { "setup" } else { "error" };
                line(json!({"stage": stage, "message": why}));
            } else {
                eprintln!("{why}");
            }
            1
        }
    }
}

fn handle(args: &Args) -> Result<i32, Failure> {
    let words: Vec<&str> = args.words.iter().map(String::as_str).collect();
    match args.action {
        "connect" => {
            let file = words.first().map(|w| expanded(w));
            let browser = |url: &str| {
                if args.json {
                    line(json!({"stage": "browser", "url": url}));
                } else {
                    show(url);
                }
            };
            signin::connect(file.as_deref(), &browser, &Keyring, &web::send)?;
            if args.json {
                line(json!({"stage": "syncing"}));
            }
            let data = sync()?;
            let left = account::upcoming(&events(&data), &account::now()).len().min(99);
            if args.json {
                line(json!({"stage": "connected", "email": s(&data, "email"), "upcoming": left}));
                return Ok(0);
            }
            ok(format!("connected {} - {left} upcoming events", s(&data, "email")));
            let missing = missing_addons(&data);
            if !missing.is_empty() {
                info(format!("not granted: {} (run connect again to add them)", missing.join(", ")));
            }
            addon_errors(&data);
            return Ok(0);
        }
        "sync" => {
            let data = sync()?;
            if !args.quiet {
                ok(format!("synced {}", s(&data, "email")));
                addon_errors(&data);
            }
            return Ok(0);
        }
        "disconnect" => {
            ok(if signin::disconnect(&Keyring, &web::send)? {
                "disconnected"
            } else {
                "removed from this computer; check https://myaccount.google.com/permissions"
            });
            return Ok(0);
        }
        "watch" => return Ok(google::watch(&Keyring, &web::send)),
        _ => {}
    }
    let Some(data) = account::cached() else {
        if args.action == "photos" && args.json {
            return Err("No Google account connected.".into());
        }
        if args.json {
            line("{}");
        } else {
            info("no Google account connected");
            line(signin::SETUP);
        }
        return Ok((args.action != "status").into());
    };
    let data = &data;
    match args.action {
        "join" => {
            let Some(event) = account::joinable(&events(data), &account::now()) else {
                fail("no meeting with a video link is running or starting in the next 15 minutes", 1)
            };
            info(format!("joining {}", event.title));
            show(&event.meet);
        }
        "tasks" => tasks(data, &words, args.json)?,
        "event" => {
            need(data, "calendar_write", "Calendar editing")?;
            if words.first() != Some(&"add") || words.len() < 2 {
                fail("usage: dmon account event add \"Lunch with Sam Friday 1pm\"", 2);
            }
            let event = google::quick_add(&token()?, &words[1..].join(" "), &web::send)?;
            let start = &event["start"];
            let when = start["dateTime"].as_str().or(start["date"].as_str()).unwrap_or("");
            ok(format!("added: {} {when}", s(&event, "summary")));
            let _ = sync();
        }
        "contacts" => {
            need(data, "contacts", "Contacts")?;
            let found = account::search_contacts(&words.join(" "), if words.is_empty() { 50 } else { 8 });
            if args.json {
                let all = found.iter().map(|(n, e, p)| json!({"name": n, "emails": e, "phones": p}));
                line(all.collect::<Value>());
                return Ok(0);
            }
            for (name, emails, phones) in found {
                let emails = emails[..emails.len().min(2)].join(", ");
                line(format!("  {name:<28} {emails}  {}", phones.first().map_or("", String::as_str)));
            }
        }
        "mail" => {
            need(data, "gmail", "Gmail (sender and subject only)")?;
            let inbox = &data["mail"];
            if args.json {
                line(if inbox.is_null() { "{}".into() } else { inbox.to_string() });
                return Ok(0);
            }
            ok(format!("{} unread", inbox["unread"].as_i64().unwrap_or(0)));
            for mail in rows(inbox, "recent") {
                line(format!("  {:<26} {}", cut(s(mail, "from"), 26), s(mail, "subject")));
            }
        }
        "youtube" => {
            need(data, "youtube", "YouTube")?;
            let videos = rows(&data["youtube"], "videos");
            if args.json {
                line(json!(videos));
                return Ok(0);
            }
            for video in videos.iter().take(15) {
                line(format!("  {:<22} {}", cut(s(video, "channel"), 22), s(video, "title")));
            }
        }
        "drive" => {
            need(data, "drive", "Drive (file names only)")?;
            let query = words.join(" ").to_lowercase();
            let matching = |f: &&Value| query.split_whitespace().all(|w| s(f, "name").to_lowercase().contains(w));
            let files: Vec<&Value> = rows(data, "drive").iter().filter(matching).take(50).collect();
            if args.json {
                line(json!(files));
                return Ok(0);
            }
            for file in files.iter().take(15) {
                line(format!("  {:<7} {}", account::drive_kind(s(file, "mime")), s(file, "name")));
            }
        }
        "photos" => {
            need(data, "photos", "Google Photos picker")?;
            photos(args.json)?;
        }
        "calendars" => calendars(data, &words)?,
        "settings" => change_settings(&words)?,
        _ if args.json => line(data),
        _ => status(data),
    }
    Ok(0)
}

fn photos(as_json: bool) -> Result<(), Failure> {
    if !as_json {
        info("pick photos in the browser window, then press Done there");
    }
    let progress = |event: PhotoProgress<'_>| {
        use PhotoProgress::*;
        if as_json {
            line(match event {
                Browser(url) => json!({"stage": "browser", "url": url}),
                Downloading => json!({"stage": "downloading"}),
                Saved(_) => json!({"stage": "saved"}),
                Skipped(name, reason) => json!({"stage": "skipped", "name": name, "message": reason}),
            });
        } else {
            match event {
                Browser(url) => show(url),
                Downloading => {}
                Saved(name) => line(format!("  saved {name}")),
                Skipped(name, reason) => line(format!("  skipped {name}: {reason}")),
            }
        }
    };
    let saved = google::pick_photos(&token()?, &progress, &web::send)?;
    let first = saved.first().ok_or("No photos were saved.")?;
    if as_json {
        line(json!({"stage": "applying"}));
    } else {
        ok(format!("saved {} photo(s) to {}", saved.len(), photos_dir().display()));
    }
    let applied = run(&dmon_run(&["wallpaper", "set", &first.to_string_lossy(), "--color"])).ok;
    if as_json {
        line(json!({
            "stage": "finished", "count": saved.len(), "path": first.to_string_lossy(), "applied": applied,
        }));
    } else if applied {
        ok(format!("wallpaper: {}", name_of(first)));
    }
    Ok(())
}

fn name_of(path: &Path) -> String {
    path.file_name().unwrap_or_default().to_string_lossy().into_owned()
}

fn status(data: &Value) {
    ok(format!("{} <{}>", s(data, "name"), s(data, "email")));
    let (events, now) = (events(data), account::now());
    line(format!("  {}", account::status(&events, &now)));
    if let Some(meeting) = account::joinable(&events, &now) {
        line(format!("  join now: {}  (dmon account join)", meeting.title));
    }
    for event in account::upcoming(&events, &now).iter().take(5) {
        line(format!("  {:<22} {}", account::describe(event, &now), event.title));
    }
    let tasks = rows(data, "tasks").len();
    if tasks > 0 {
        line(format!("  {tasks} open task(s)    dmon account tasks"));
    }
    if data["mail"].is_object() {
        line(format!("  {} unread email(s)   dmon account mail", data["mail"]["unread"].as_i64().unwrap_or(0)));
    }
    let missing = missing_addons(data);
    if !missing.is_empty() {
        info(format!("add-ons not granted: {} (dmon account connect)", missing.join(", ")));
    }
    addon_errors(data);
}

fn tasks(data: &Value, words: &[&str], as_json: bool) -> Result<(), Failure> {
    need(data, "tasks", "Google Tasks")?;
    let open = rows(data, "tasks");
    match words.first() {
        Some(&"add") => {
            let task = google::add_task(&token()?, &words[1..].join(" "), &web::send)?;
            ok(format!("added task: {}", s(&task, "title")));
            let _ = sync();
        }
        Some(&"done") => {
            let Some(wanted) = words.get(1) else { fail("usage: dmon account tasks done <number from the list>", 2) };
            let numbered = || wanted.parse::<usize>().ok().and_then(|n| open.get(n.checked_sub(1)?));
            let Some(task) = open.iter().find(|t| s(t, "id") == *wanted).or_else(numbered) else {
                fail("no such task (see: dmon account tasks)", 2)
            };
            google::complete_task(&token()?, s(task, "list"), s(task, "id"), &web::send)?;
            ok(format!("done: {}", s(task, "title")));
            let _ = sync();
        }
        _ if as_json => line(json!(open)),
        _ => {
            if open.is_empty() {
                info("no open tasks");
            }
            for (i, task) in open.iter().enumerate() {
                let due = cut(s(task, "due"), 10);
                let due = if due.is_empty() { due } else { format!("  due {due}") };
                line(format!("  {:>2}. {}{due}", i + 1, s(task, "title")));
            }
        }
    }
    Ok(())
}

fn saved(result: std::io::Result<()>) -> Result<(), Failure> {
    result.map_err(|e| format!("The setting could not be saved: {e}"))
}

fn calendars(data: &Value, words: &[&str]) -> Result<(), Failure> {
    let all = rows(data, "calendars");
    if let [action @ ("show" | "hide"), wanted, ..] = words {
        let Some(target) = all.iter().find(|c| s(c, "id") == *wanted || s(c, "name") == *wanted) else {
            fail(format!("no calendar {} (see: dmon account calendars)", quoted(wanted)), 2)
        };
        let mut hidden = rows(&settings(), "hidden_calendars").to_vec();
        hidden.retain(|id| *id != target["id"]);
        if *action == "hide" {
            hidden.push(target["id"].clone());
        }
        saved(account::save_setting("hidden_calendars", hidden.into()))?;
        ok(format!("{}: {}", s(target, "name"), if *action == "show" { "shown" } else { "hidden" }));
        let _ = sync();
        return Ok(());
    }
    for c in all {
        line(format!("  {} {:<32} {}", if c["hidden"] == true { "·" } else { "✓" }, s(c, "name"), s(c, "id")));
    }
    Ok(())
}

fn change_settings(words: &[&str]) -> Result<(), Failure> {
    let current = settings();
    let known = || current.as_object().into_iter().flatten().filter(|(key, _)| *key != "hidden_calendars");
    let [key, raw] = words else {
        for (key, value) in known() {
            line(format!("  {key:<20} {value}"));
        }
        return Ok(());
    };
    if !known().any(|(name, _)| name == key) {
        let names: Vec<&str> = known().map(|(name, _)| name.as_str()).collect();
        fail(format!("unknown setting {}; one of: {}", quoted(key), names.join(" ")), 2);
    }
    let value = match (*key, raw.to_lowercase().as_str()) {
        ("reminder_minutes", _) => match raw.parse::<u32>() {
            Ok(minutes) => json!(minutes),
            Err(_) => fail("reminder_minutes takes a number", 2),
        },
        (_, "on" | "true" | "yes" | "1") => json!(true),
        (_, "off" | "false" | "no" | "0") => json!(false),
        _ => fail(format!("{key} takes on or off"), 2),
    };
    saved(account::save_setting(key, value.clone()))?;
    out::ok(format!("{key} = {value}"));
    Ok(())
}
