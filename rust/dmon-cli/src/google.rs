//! What Dmon reads from Google, and `dmon account watch`.
//!
//! Every add-on is optional: it runs only when Google granted its permission.
//! Everything shown on the desktop is cached in private files under
//! ~/.cache/dmon/account, so panels never need the network or the keyring.
//! Mail is sender and subject only; Drive is file names only.
use crate::account::{self, Event, cache_dir, granted, settings, when};
use crate::out;
use crate::signin::{self, Keys};
use crate::util;
use crate::web::{self, Failure, Request, Send, query, quote};
use glib::DateTime;
use regex::Regex;
use serde_json::{Map, Value, json};
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

const USERINFO: &str = "https://openidconnect.googleapis.com/v1/userinfo";
const CALENDAR: &str = "https://www.googleapis.com/calendar/v3";
const TASKS: &str = "https://tasks.googleapis.com/tasks/v1";
const PEOPLE: &str = "https://people.googleapis.com/v1";
const YOUTUBE: &str = "https://www.googleapis.com/youtube/v3";
const DRIVE: &str = "https://www.googleapis.com/drive/v3";
const GMAIL: &str = "https://gmail.googleapis.com/gmail/v1/users/me";
const PICKER: &str = "https://photospicker.googleapis.com/v1";
const DAYS_AHEAD: i32 = 90;

pub fn photos_dir() -> PathBuf {
    util::home().join("Pictures/wallpapers/Google Photos")
}

/// A text field, or "".
fn s<'a>(value: &'a Value, key: &str) -> &'a str {
    value[key].as_str().unwrap_or("")
}

fn items<'a>(value: &'a Value, key: &str) -> &'a [Value] {
    value[key].as_array().map_or(&[], Vec::as_slice)
}

fn or<'a>(text: &'a str, other: &'a str) -> &'a str {
    if text.is_empty() { other } else { text }
}

pub fn missing_addons(data: &Value) -> Vec<&'static str> {
    account::ADDONS.iter().map(|a| a.0).filter(|name| !granted(data, name)).collect()
}

// ---- cache ----------------------------------------------------------------

fn save(name: &str, value: &Value) -> Result<(), Failure> {
    use std::os::unix::fs::DirBuilderExt;
    let dir = cache_dir();
    let _ = std::fs::DirBuilder::new().recursive(true).mode(0o700).create(&dir);
    util::write_atomic(&dir.join(name), value.to_string().as_bytes()).map_err(|e| format!("{}: {e}", dir.display()))
}

pub fn forget_cache() {
    for name in ["account.json", "avatar", "contacts.json", "watch-state.json"] {
        let _ = std::fs::remove_file(cache_dir().join(name));
    }
    let _ = std::fs::remove_dir_all(cache_dir().join("thumbs"));
}

// ---- calendar ---------------------------------------------------------------

/// Video link of a Calendar event: Meet, Zoom, Teams or Webex.
fn meeting_link(raw: &Value) -> String {
    if !s(raw, "hangoutLink").is_empty() {
        return s(raw, "hangoutLink").into();
    }
    for entry in items(&raw["conferenceData"], "entryPoints") {
        if s(entry, "entryPointType") == "video" && s(entry, "uri").starts_with("https://") {
            return s(entry, "uri").into();
        }
    }
    let link = Regex::new(
        r#"(?i)https://(?:meet\.google\.com/[a-z0-9-]+|[\w.-]*zoom\.us/(?:j|my|w)/[\w?=&./-]+|teams\.microsoft\.com/l/meetup-join/[^\s"<>]+|[\w.-]*webex\.com/[^\s"<>]+)"#,
    )
    .expect("static regex");
    let found = ["location", "description"].iter().find_map(|key| link.find(s(raw, key)));
    found.map_or(String::new(), |m| m.as_str().trim_end_matches(['.', ',', ')']).to_string())
}

/// What Dmon keeps of an event. None for cancelled and declined ones.
fn event(raw: &Value, calendar: &Value) -> Option<Value> {
    let moment = |side: &str| or(s(&raw[side], "dateTime"), s(&raw[side], "date")).to_string();
    let declined = |a: &Value| a["self"] == true && s(a, "responseStatus") == "declined";
    if s(raw, "status") == "cancelled" || moment("start").is_empty() || items(raw, "attendees").iter().any(declined) {
        return None;
    }
    Some(json!({
        "title": or(s(raw, "summary"), "(No title)"),
        "allDay": raw["start"].get("date").is_some(),
        "start": moment("start"),
        "end": moment("end"),
        "location": s(raw, "location"),
        "link": s(raw, "htmlLink"),
        "calendar": calendar_name(calendar),
        "id": s(raw, "id"),
        "calendarId": s(calendar, "id"),
        "color": s(calendar, "backgroundColor"),
        "meet": meeting_link(raw),
    }))
}

fn calendar_name(calendar: &Value) -> &str {
    or(s(calendar, "summaryOverride"), s(calendar, "summary"))
}

fn is_hidden(calendar: &Value, hidden: &Value) -> bool {
    let shown = calendar["selected"] == true || calendar["primary"] == true;
    !shown || items(hidden, "hidden_calendars").contains(&calendar["id"])
}

/// (events, calendars) from the start of this month to three months ahead.
fn fetch_calendar(access: &str, send: Send) -> Result<(Vec<Value>, Vec<Value>), Failure> {
    let now = account::now();
    let stamp = |t: &DateTime| account::format(t, "%Y-%m-%dT%H:%M:%S%:z");
    let first = DateTime::from_local(now.year(), now.month(), 1, 0, 0, 0.0).unwrap_or_else(|_| now.clone());
    let last = now.add_days(DAYS_AHEAD).unwrap_or_else(|_| now.clone());
    let window = query(&[
        ("timeMin", &stamp(&first)),
        ("timeMax", &stamp(&last)),
        ("singleEvents", "true"),
        ("orderBy", "startTime"),
        ("maxResults", "250"),
    ]);
    let settings = settings();
    let listing = send(&Request::get(&format!("{CALENDAR}/users/me/calendarList?maxResults=50"), access))?;
    let mut events = Vec::new();
    for calendar in items(&listing, "items").iter().filter(|c| !is_hidden(c, &settings)) {
        let url = format!("{CALENDAR}/calendars/{}/events?{window}", quote(s(calendar, "id"), ""));
        match send(&Request::get(&url, access)) {
            Ok(rows) => events.extend(items(&rows, "items").iter().filter_map(|row| event(row, calendar))),
            Err(why) if calendar["primary"] == true => return Err(why),
            Err(_) => {} // a shared calendar may be gone
        }
    }
    events.sort_by_cached_key(|e| (when(s(e, "start")).map_or(0, |t| t.to_unix()), s(e, "title").to_string()));
    let calendars = items(&listing, "items").iter().map(|c| {
        json!({
            "id": s(c, "id"), "name": calendar_name(c), "color": s(c, "backgroundColor"),
            "primary": c["primary"] == true, "hidden": is_hidden(c, &settings),
        })
    });
    Ok((events, calendars.collect()))
}

/// Google's natural-language event creation: "Lunch with Sam Friday 1pm".
pub fn quick_add(access: &str, text: &str, send: Send) -> Result<Value, Failure> {
    let text = text.trim();
    if text.is_empty() {
        return Err("Describe the event, for example: Lunch with Sam Friday 1pm".into());
    }
    let url = format!("{CALENDAR}/calendars/primary/events/quickAdd?{}", query(&[("text", text)]));
    send(&Request { url: &url, token: access, method: "POST", ..Request::default() })
}

// ---- tasks --------------------------------------------------------------------

fn fetch_tasks(access: &str, send: Send) -> Result<Value, Failure> {
    let lists = send(&Request::get(&format!("{TASKS}/users/@me/lists?maxResults=20"), access))?;
    let mut tasks = Vec::new();
    for list in items(&lists, "items") {
        let url = format!("{TASKS}/lists/{}/tasks?showCompleted=false&maxResults=100", quote(s(list, "id"), ""));
        let rows = send(&Request::get(&url, access))?;
        tasks.extend(items(&rows, "items").iter().filter(|t| !s(t, "title").trim().is_empty()).map(|t| {
            json!({
                "id": s(t, "id"), "list": s(list, "id"), "listName": s(list, "title"), "title": s(t, "title").trim(),
                "notes": s(t, "notes"), "due": s(t, "due"), "position": s(t, "position"),
            })
        }));
    }
    tasks.sort_by_cached_key(|t| [or(s(t, "due"), "9999"), s(t, "listName"), s(t, "position")].map(String::from));
    Ok(tasks.into())
}

pub fn add_task(access: &str, title: &str, send: Send) -> Result<Value, Failure> {
    let title = title.trim();
    if title.is_empty() {
        return Err("A task needs a title".into());
    }
    let url = format!("{TASKS}/lists/@default/tasks");
    send(&Request { url: &url, token: access, body: Some(&json!({"title": title})), ..Request::default() })
}

pub fn complete_task(access: &str, list: &str, task: &str, send: Send) -> Result<Value, Failure> {
    let url = format!("{TASKS}/lists/{}/tasks/{}", quote(list, ""), quote(task, ""));
    let body = json!({"status": "completed"});
    send(&Request { url: &url, token: access, body: Some(&body), method: "PATCH", ..Request::default() })
}

// ---- contacts, YouTube, Drive ---------------------------------------------------

/// Every page of a listing, up to `most` pages.
fn pages(url: &str, pairs: &[(&str, &str)], key: &str, most: usize, access: &str, send: Send) -> Result<Vec<Value>, Failure> {
    let mut found = Vec::new();
    let mut next = String::new();
    for _ in 0..most {
        let mut pairs = pairs.to_vec();
        if !next.is_empty() {
            pairs.push(("pageToken", &next));
        }
        let page = send(&Request::get(&format!("{url}?{}", query(&pairs)), access))?;
        found.extend_from_slice(items(&page, key));
        next = s(&page, "nextPageToken").to_string();
        if next.is_empty() {
            break;
        }
    }
    Ok(found)
}

fn fetch_contacts(access: &str, send: Send) -> Result<Value, Failure> {
    let wanted = [
        ("personFields", "names,emailAddresses,phoneNumbers"),
        ("pageSize", "1000"),
        ("sortOrder", "FIRST_NAME_ASCENDING"),
    ];
    let people = pages(&format!("{PEOPLE}/people/me/connections"), &wanted, "connections", 5, access, send)?;
    let values = |p: &Value, key: &str| -> Vec<String> {
        items(p, key).iter().map(|v| s(v, "value").to_string()).filter(|v| !v.is_empty()).collect()
    };
    let rows = people.iter().filter_map(|p| {
        let (emails, phones) = (values(p, "emailAddresses"), values(p, "phoneNumbers"));
        let name = or(s(&p["names"][0], "displayName"), emails.first().map_or("", String::as_str)).to_string();
        (!name.is_empty()).then(|| json!({"name": name, "emails": emails, "phones": phones}))
    });
    Ok(rows.collect())
}

/// (id, title) of the channels the user follows.
fn fetch_subscriptions(access: &str, send: Send) -> Result<Vec<(String, String)>, Failure> {
    let wanted = [("mine", "true"), ("part", "snippet"), ("maxResults", "50"), ("order", "relevance")];
    let rows = pages(&format!("{YOUTUBE}/subscriptions"), &wanted, "items", 4, access, send)?;
    let channel = |row: &Value| (s(&row["snippet"]["resourceId"], "channelId").into(), s(&row["snippet"], "title").into());
    Ok(rows.iter().map(channel).filter(|(id, _): &(String, String)| !id.is_empty()).collect())
}

/// The five newest videos in a channel's public feed.
fn feed_videos(feed: &str, channel: &str) -> Vec<Value> {
    let Ok(doc) = roxmltree::Document::parse(feed) else { return Vec::new() };
    let text = |entry: &roxmltree::Node, name: &str| {
        entry.children().find(|n| n.tag_name().name() == name).and_then(|n| n.text()).unwrap_or("").to_string()
    };
    let entries = doc.root_element().children().filter(|n| n.tag_name().name() == "entry").take(5);
    entries
        .map(|e| (text(&e, "videoId"), text(&e, "title"), text(&e, "published")))
        .filter(|(id, ..)| !id.is_empty())
        .map(|(id, title, published)| {
            let link = format!("https://www.youtube.com/watch?v={id}");
            json!({"id": id, "title": title, "channel": channel, "published": published, "link": link})
        })
        .collect()
}

/// Uploads of the last two weeks, newest first.
pub fn latest_videos(channels: &[(String, String)]) -> Vec<Value> {
    let channels = &channels[..channels.len().min(150)];
    let (next, found) = (AtomicUsize::new(0), Mutex::new(Vec::new()));
    std::thread::scope(|scope| {
        for _ in 0..8 {
            scope.spawn(|| {
                while let Some((id, title)) = channels.get(next.fetch_add(1, Ordering::Relaxed)) {
                    let url = format!("https://www.youtube.com/feeds/videos.xml?{}", query(&[("channel_id", id)]));
                    if let Ok(feed) = web::download(&url, "", 10, 2 * 1024 * 1024) {
                        let videos = feed_videos(&String::from_utf8_lossy(&feed), title);
                        found.lock().unwrap_or_else(|e| e.into_inner()).extend(videos);
                    }
                }
            });
        }
    });
    let oldest = util::now() as i64 - 14 * 86400;
    let mut videos = found.into_inner().unwrap_or_else(|e| e.into_inner());
    videos.retain(|v| when(s(v, "published")).is_some_and(|t| t.to_unix() >= oldest));
    videos.sort_by(|a, b| s(b, "published").cmp(s(a, "published")));
    videos.truncate(30);
    videos
}

fn fetch_drive(access: &str, send: Send) -> Result<Value, Failure> {
    let wanted = query(&[
        ("pageSize", "200"),
        ("orderBy", "viewedByMeTime desc"),
        ("q", "trashed = false"),
        ("fields", "files(id,name,mimeType,webViewLink,viewedByMeTime,modifiedTime)"),
    ]);
    let found = send(&Request::get(&format!("{DRIVE}/files?{wanted}"), access))?;
    let rows = items(&found, "files").iter().filter(|f| !s(f, "webViewLink").is_empty()).map(|f| {
        json!({
            "id": s(f, "id"), "name": s(f, "name"), "mime": s(f, "mimeType"), "link": s(f, "webViewLink"),
            "viewed": s(f, "viewedByMeTime"), "modified": s(f, "modifiedTime"),
        })
    });
    Ok(rows.collect())
}

// ---- Gmail (sender and subject only) ----------------------------------------------

fn mail_link(email: &str, thread: &str) -> String {
    let base = format!("https://mail.google.com/mail/u/?{}#inbox", query(&[("authuser", email)]));
    if thread.is_empty() { base } else { format!("{base}/{thread}") }
}

/// `"Asha" <asha@example.com>` -> `Asha`
fn sender_name(from: &str) -> String {
    let address = Regex::new(r"\s*<[^>]+>\s*$").expect("static regex");
    let name = address.replace(from, "");
    or(name.trim().trim_matches('"'), from).to_string()
}

pub fn fetch_mail(access: &str, email: &str, send: Send) -> Result<Value, Failure> {
    let inbox = send(&Request::get(&format!("{GMAIL}/labels/INBOX"), access))?;
    let unread = query(&[("labelIds", "INBOX"), ("labelIds", "UNREAD"), ("maxResults", "8")]);
    let listing = send(&Request::get(&format!("{GMAIL}/messages?{unread}"), access))?;
    let fields = query(&[("format", "metadata"), ("metadataHeaders", "From"), ("metadataHeaders", "Subject")]);
    let mut recent = Vec::new();
    for found in items(&listing, "messages") {
        let id = s(found, "id");
        let mail = send(&Request::get(&format!("{GMAIL}/messages/{}?{fields}", quote(id, "")), access))?;
        let header = |name: &str| {
            let all = items(&mail["payload"], "headers");
            all.iter().find(|h| s(h, "name").eq_ignore_ascii_case(name)).map_or("", |h| s(h, "value"))
        };
        recent.push(json!({
            "id": or(s(&mail, "id"), id),
            "thread": s(&mail, "threadId"),
            "from": sender_name(header("From")),
            "subject": or(header("Subject"), "(no subject)"),
            "time": s(&mail, "internalDate").parse::<i64>().unwrap_or(0) / 1000,
            "link": mail_link(email, s(&mail, "threadId")),
        }));
    }
    Ok(json!({"unread": inbox["messagesUnread"].as_i64().unwrap_or(0), "recent": recent, "checked": util::now()}))
}

// ---- Photos --------------------------------------------------------------------------

pub enum PhotoProgress<'a> {
    Browser(&'a str),
    Downloading,
    Saved(&'a str),
    Skipped(&'a str, &'a str),
}

/// Open Google's photo picker; download what was picked into the wallpaper folder.
pub fn pick_photos(access: &str, progress: &dyn Fn(PhotoProgress<'_>), send: Send) -> Result<Vec<PathBuf>, Failure> {
    let session = send(&Request { url: &format!("{PICKER}/sessions"), token: access, body: Some(&json!({})), ..Request::default() })?;
    let url = format!("{PICKER}/sessions/{}", quote(s(&session, "id"), ""));
    let saved = picked(&session, &url, access, progress, send);
    let _ = send(&Request { url: &url, token: access, method: "DELETE", ..Request::default() });
    saved
}

fn picked(
    session: &Value, url: &str, access: &str, progress: &dyn Fn(PhotoProgress<'_>), send: Send,
) -> Result<Vec<PathBuf>, Failure> {
    let page = s(session, "pickerUri");
    if !page.starts_with("https://") {
        return Err("Google: unexpected answer".into());
    }
    progress(PhotoProgress::Browser(&format!("{page}/autoclose")));
    let wait = s(&session["pollingConfig"], "pollInterval").trim_end_matches('s').parse().unwrap_or(5.0);
    let wait = Duration::from_secs_f64(f64::clamp(wait, 2.0, 10.0));
    let deadline = Instant::now() + Duration::from_secs(900);
    loop {
        std::thread::sleep(wait);
        if send(&Request::get(url, access))?["mediaItemsSet"] == true {
            break;
        }
        if Instant::now() > deadline {
            return Err("No photos were picked in time".into());
        }
    }
    progress(PhotoProgress::Downloading);
    let id = s(session, "id");
    let found = pages(&format!("{PICKER}/mediaItems"), &[("sessionId", id), ("pageSize", "100")], "mediaItems", 50, access, send)?;
    let folder = photos_dir();
    std::fs::create_dir_all(&folder).map_err(|e| format!("{}: {e}", folder.display()))?;
    let mut saved = Vec::new();
    for item in &found {
        let media = &item["mediaFile"];
        if !matches!(s(item, "type"), "" | "PHOTO") || !s(media, "baseUrl").starts_with("https://") {
            continue;
        }
        let mut name = photo_name(s(media, "filename"), s(item, "id"));
        if saved.contains(&folder.join(&name)) {
            name = format!("{}-{name}", saved.len() + 1); // cameras reuse names
        }
        let target = folder.join(&name);
        let photo = web::download(&format!("{}=w3840-h2160", s(media, "baseUrl")), access, 60, 80 * 1024 * 1024);
        match photo.and_then(|data| std::fs::write(&target, data).map_err(|e| e.to_string())) {
            Ok(()) => {
                progress(PhotoProgress::Saved(&name));
                saved.push(target);
            }
            Err(why) => progress(PhotoProgress::Skipped(&name, &why)),
        }
    }
    Ok(saved)
}

/// A plain file name: never a path, never hidden.
fn photo_name(given: &str, id: &str) -> String {
    let name = if given.is_empty() { format!("{}.jpg", or(id, "photo")) } else { given.to_string() };
    let odd = Regex::new(r"[^\w.-]+").expect("static regex");
    let clean = odd.replace_all(&name, "_").trim_start_matches('.').to_string();
    if clean.is_empty() { "photo.jpg".into() } else { clean }
}

// ---- sync -------------------------------------------------------------------------------

fn older_than(name: &str, seconds: u64) -> bool {
    let changed = cache_dir().join(name).metadata().and_then(|m| m.modified());
    changed.map_or(true, |t| t.elapsed().is_ok_and(|age| age > Duration::from_secs(seconds)))
}

/// Finds recent videos of channels. Tests pass their own.
pub type Videos<'a> = &'a dyn Fn(&[(String, String)]) -> Vec<Value>;

pub fn sync(keys: &dyn Keys, send: Send, videos: Videos) -> Result<Value, Failure> {
    let token = signin::refresh(keys, send)?;
    let access = s(&token, "access_token");
    let who = send(&Request::get(USERINFO, access))?;
    let (events, calendars) = fetch_calendar(access, send)?;
    let email = s(&who, "email");
    let scopes: Vec<&str> = or(s(&token, "scope"), signin::CALENDAR_SCOPE).split(' ').collect();
    let mut data = json!({
        "name": or(s(&who, "name"), email), "email": email, "events": events, "synced": util::now(),
        "granted": scopes, "calendars": calendars,
    });
    extras(access, &mut data, send, videos);
    fetch_avatar(s(&who, "picture"));
    save("account.json", &data)?;
    Ok(data)
}

/// Fetch every granted add-on; one failing (API not enabled...) never stops the rest.
fn extras(access: &str, data: &mut Value, send: Send, videos: Videos) {
    let previous = account::cached().unwrap_or_default();
    let email = s(data, "email").to_string();
    let mut errors = Map::new();
    let mut keep = |data: &mut Value, name: &str, fetched: Result<Value, Failure>| match fetched {
        Ok(value) => data[name] = value,
        Err(why) => {
            errors.insert(name.into(), why.into());
            if let Some(last_good) = previous.get(name) {
                data[name] = last_good.clone();
            }
        }
    };
    if granted(data, "tasks") {
        keep(data, "tasks", fetch_tasks(access, send));
    }
    if granted(data, "drive") {
        keep(data, "drive", fetch_drive(access, send));
    }
    if granted(data, "gmail") {
        keep(data, "mail", fetch_mail(access, &email, send));
    }
    if granted(data, "youtube") {
        if util::now() - previous["youtube"]["checked"].as_f64().unwrap_or(0.0) > 3600.0 {
            let fetched = fetch_subscriptions(access, send)
                .map(|subs| json!({"channels": subs.len(), "videos": videos(&subs), "checked": util::now()}));
            keep(data, "youtube", fetched);
        } else {
            data["youtube"] = previous["youtube"].clone();
        }
    }
    if granted(data, "contacts") && older_than("contacts.json", 24 * 3600) {
        if let Err(why) = fetch_contacts(access, send).and_then(|people| save("contacts.json", &people)) {
            errors.insert("contacts".into(), why.into());
        }
    }
    data["errors"] = Value::Object(errors);
}

fn fetch_avatar(url: &str) {
    let host = url.strip_prefix("https://").and_then(|rest| rest.split(['/', '?', '#']).next()).unwrap_or("");
    if !host.ends_with(".googleusercontent.com") || host.contains(['@', ':']) {
        return;
    }
    let small = format!("{}=s192-c", url.split('=').next().unwrap_or(url));
    if let Ok(picture) = web::download(&small, "", 15, 2 * 1024 * 1024) {
        let _ = util::write_atomic(&cache_dir().join("avatar"), &picture); // else the initial is shown
    }
}

// ---- dmon account watch -------------------------------------------------------------------

struct Note {
    app: &'static str,
    title: String,
    body: String,
    icon: &'static str,
    link: String,
    action: &'static str,
    urgency: &'static str,
}

/// Show a notification; with a link it gets a button that opens it.
fn notify(note: Note) {
    std::thread::spawn(move || {
        let mut command = Command::new("notify-send");
        command.args(["-a", note.app, "-i", note.icon, "-u", note.urgency]);
        if !note.link.is_empty() {
            command.arg("-A").arg(format!("open={}", note.action));
        }
        // "--": titles come from mail and calendars, and may start with a dash
        let clicked = command.args(["--", &note.title, &note.body]).stdin(Stdio::null()).stderr(Stdio::null()).output();
        if clicked.is_ok_and(|o| o.stdout.trim_ascii() == b"open") {
            out::detach(Command::new("xdg-open").arg(&note.link));
        }
    });
}

/// What the watcher does to the desktop. Tests record it instead.
trait Desktop {
    fn notify(&mut self, note: Note);
    /// Run `makoctl mode ...` and return the modes that are on.
    fn modes(&mut self, args: &[&str]) -> Option<String>;
}

struct Live;

impl Desktop for Live {
    fn notify(&mut self, note: Note) {
        notify(note);
    }

    fn modes(&mut self, args: &[&str]) -> Option<String> {
        let (ok, modes) = util::run(&[&["makoctl", "mode"], args].concat(), Duration::from_secs(3));
        ok.then_some(modes)
    }
}

fn dnd_flag() -> PathBuf {
    util::runtime_dir().join("dmon-meeting-dnd")
}

/// Do Not Disturb for meetings; only undoes what it did itself.
fn set_meeting_dnd(on: bool, desktop: &mut dyn Desktop) {
    const MODE: &str = "do-not-disturb";
    let flag = dnd_flag();
    if on == flag.exists() {
        return;
    }
    let Some(modes) = desktop.modes(&[]) else { return };
    let quiet = modes.split_whitespace().any(|m| m == MODE);
    if on && !quiet {
        desktop.modes(&["-a", MODE]);
        let _ = std::fs::write(flag, "meeting\n");
    } else if !on {
        let _ = std::fs::remove_file(flag);
        if quiet {
            desktop.modes(&["-r", MODE]);
        }
    }
}

type Fetch<'a> = &'a dyn Fn() -> Result<Value, Failure>;

/// One pass: sync when stale, reminders, Do Not Disturb, new mail.
fn tick(state: &mut Value, now: &DateTime, sync: Fetch, mail: Fetch, desktop: &mut dyn Desktop) {
    let mut data = account::cached();
    if data.as_ref().is_some_and(|d| account::is_stale(d) || items(d, "granted").is_empty()) {
        match sync() {
            Ok(fresh) => {
                data = Some(fresh);
                state["auth_warned"] = false.into();
            }
            Err(why) if why.contains("connect") && state["auth_warned"] != true && !why.starts_with("No connection") => {
                state["auth_warned"] = true.into();
                desktop.notify(Note {
                    app: "Dmon", title: "Google account needs you".into(), body: why,
                    icon: "dialog-warning-symbolic", link: String::new(), action: "Open", urgency: "normal",
                });
            }
            Err(_) => {}
        }
        // the sign-in may just have been removed
        data = data.filter(|_| account::cached().is_some());
    }
    let Some(data) = data else { return set_meeting_dnd(false, desktop) };
    let settings = settings();
    let timed: Vec<(Event, &Value)> = items(&data, "events")
        .iter()
        .filter_map(|raw| Some((account::events(&json!({"events": [raw]})).pop()?, raw)))
        .filter(|(event, _)| !event.all_day)
        .collect();

    if settings["meeting_reminders"] == true {
        remind(state, now, &settings, &timed, desktop);
    }
    let in_meeting = timed.iter().any(|(e, _)| e.start.to_unix() <= now.to_unix() && now.to_unix() < e.end.to_unix());
    set_meeting_dnd(in_meeting && settings["dnd_in_meetings"] == true, desktop);

    let due = util::now() - state["mail_checked"].as_f64().unwrap_or(0.0) >= 120.0;
    if granted(&data, "gmail") && settings["mail_notifications"] == true && due {
        state["mail_checked"] = util::now().into();
        if let Ok(inbox) = mail() {
            new_mail(state, &inbox, s(&data, "email"), desktop);
            if let Some(mut cache) = account::cached() {
                cache["mail"] = inbox;
                let _ = save("account.json", &cache);
            }
        }
    }
}

fn remind(state: &mut Value, now: &DateTime, settings: &Value, timed: &[(Event, &Value)], desktop: &mut dyn Desktop) {
    let lead = settings["reminder_minutes"].as_i64().unwrap_or(5).max(1) * 60;
    let mut reminded: Vec<Value> = items(state, "reminded").to_vec();
    for (event, raw) in timed {
        let left = event.start.to_unix() - now.to_unix();
        let key = json!(format!("{}@{}", or(s(raw, "id"), &event.title), s(raw, "start")));
        if left <= 0 || left > lead || reminded.contains(&key) {
            continue;
        }
        let minutes = ((left as f64 / 60.0).round() as i64).max(1);
        let mut body = format!("Starts at {} (in {minutes} min)", account::format(&event.start, "%H:%M"));
        let place = s(raw, "location").lines().next().unwrap_or("");
        let online = !event.meet.is_empty();
        if !place.is_empty() && !online {
            body += &format!(" · {place}");
        }
        desktop.notify(Note {
            app: "Google Calendar",
            title: event.title.clone(),
            body,
            icon: "x-office-calendar-symbolic",
            link: or(&event.meet, &event.link).to_string(),
            action: if online { "Join" } else { "Open" },
            urgency: if online { "critical" } else { "normal" },
        });
        reminded.push(key);
    }
    state["reminded"] = newest(reminded, 200);
}

/// The last `most` entries.
fn newest(mut list: Vec<Value>, most: usize) -> Value {
    list.drain(..list.len().saturating_sub(most));
    list.into()
}

fn new_mail(state: &mut Value, inbox: &Value, email: &str, desktop: &mut dyn Desktop) {
    let recent = items(inbox, "recent");
    let first_run = !state["mail_seen"].is_array();
    let mut seen = items(state, "mail_seen").to_vec();
    let fresh: Vec<&Value> = recent.iter().filter(|m| !seen.contains(&m["id"])).collect();
    let note = |title: String, body: String, link: String| Note {
        app: "Gmail", title, body, icon: "mail-unread-symbolic", link, action: "Open", urgency: "normal",
    };
    if !first_run {
        for m in fresh.iter().take(3) {
            desktop.notify(note(s(m, "from").into(), s(m, "subject").into(), s(m, "link").into()));
        }
        if fresh.len() > 3 {
            let title = format!("{} more new emails", fresh.len() - 3);
            desktop.notify(note(title, format!("{} unread", inbox["unread"]), mail_link(email, "")));
        }
    }
    seen.extend(fresh.iter().map(|m| m["id"].clone()));
    state["mail_seen"] = newest(seen, 300);
}

/// Runs for the whole session (single instance).
pub fn watch(keys: &dyn Keys, send: Send) -> i32 {
    let Some(_lock) = util::single_instance(&util::runtime_dir().join("dmon-google-watch.lock")) else { return 0 };
    let saved = std::fs::read_to_string(cache_dir().join("watch-state.json")).unwrap_or_default();
    let mut state: Value = serde_json::from_str(&saved).ok().filter(Value::is_object).unwrap_or(json!({}));
    // one access token, renewed five minutes before it ends
    let token = Mutex::new((String::new(), 0.0));
    let access = || -> Result<String, Failure> {
        let mut token = token.lock().unwrap_or_else(|e| e.into_inner());
        if token.0.is_empty() || util::now() > token.1 - 300.0 {
            let fresh = signin::refresh(keys, send)?;
            *token = (s(&fresh, "access_token").into(), util::now() + fresh["expires_in"].as_f64().unwrap_or(3600.0));
        }
        Ok(token.0.clone())
    };
    let mail = || fetch_mail(&access()?, s(&account::cached().unwrap_or_default(), "email"), send);
    loop {
        let before = state.clone();
        tick(&mut state, &account::now(), &|| sync(keys, send, &latest_videos), &mail, &mut Live);
        // an account that is not connected leaves no files behind
        if state != before && account::cached().is_some() {
            if let Err(why) = save("watch-state.json", &state) {
                eprintln!("dmon account watch: {why}");
            }
        }
        std::thread::sleep(Duration::from_secs(60));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::signin::{CALENDAR_SCOPE, TOKEN_URL};
    use std::sync::MutexGuard;

    /// Tests share the process's environment: one at a time, each in its own folder.
    struct Sandbox(#[allow(dead_code)] tempfile::TempDir, #[allow(dead_code)] MutexGuard<'static, ()>);

    fn sandbox() -> Sandbox {
        static ONE: Mutex<()> = Mutex::new(());
        let guard = ONE.lock().unwrap_or_else(|e| e.into_inner());
        let dir = tempfile::tempdir().unwrap();
        for (name, sub) in [("XDG_CACHE_HOME", "cache"), ("XDG_CONFIG_HOME", "config"), ("XDG_RUNTIME_DIR", "run")] {
            std::fs::create_dir(dir.path().join(sub)).unwrap();
            // SAFETY: only tests holding the guard read these.
            unsafe { std::env::set_var(name, dir.path().join(sub)) };
        }
        Sandbox(dir, guard)
    }

    struct Memory(Mutex<Value>);

    impl Keys for Memory {
        fn load(&self) -> Result<Value, Failure> {
            Ok(self.0.lock().unwrap().clone())
        }
        fn save(&self, value: &Value) -> Result<(), Failure> {
            *self.0.lock().unwrap() = value.clone();
            Ok(())
        }
        fn clear(&self) -> Result<(), Failure> {
            self.save(&Value::Null)
        }
    }

    fn keys() -> Memory {
        Memory(Mutex::new(json!({"client_id": "i", "client_secret": "s", "refresh_token": "SECRET"})))
    }

    /// 10:00 today plus some minutes, so "today" holds whenever the test runs.
    fn at(minutes: i32) -> DateTime {
        let now = account::now();
        DateTime::from_local(now.year(), now.month(), now.day_of_month(), 10, 0, 0.0).unwrap().add_minutes(minutes).unwrap()
    }

    fn iso(minutes: i32) -> String {
        account::format(&at(minutes), "%Y-%m-%dT%H:%M:%S%:z")
    }

    /// Answers the endpoints Dmon uses and records what was sent.
    struct Fake {
        scope: String,
        calls: Mutex<Vec<(String, String, Value)>>,
    }

    impl Fake {
        fn new() -> Fake {
            Fake { scope: signin::scopes().join(" "), calls: Mutex::default() }
        }

        fn answer(&self, r: &Request) -> Result<Value, Failure> {
            let method = match r.method {
                "" if r.form.is_some() || r.body.is_some() => "POST",
                "" => "GET",
                m => m,
            };
            let url = r.url;
            self.calls.lock().unwrap().push((method.into(), url.into(), r.body.cloned().unwrap_or_default()));
            let moment = |m: i32| json!({"dateTime": iso(m)});
            Ok(match url {
                TOKEN_URL => json!({"access_token": "a", "expires_in": 3600, "scope": self.scope}),
                USERINFO => json!({"name": "Ravi", "email": "r@example.com"}),
                u if u.contains("calendarList") => json!({"items": [
                    {"id": "me", "primary": true, "summary": "Ravi", "backgroundColor": "#4285f4"},
                    {"id": "team", "selected": true, "summary": "Team"}, {"id": "off", "summary": "Off"},
                    {"id": "broken#x", "selected": true}]}),
                u if u.contains("/calendars/me/events?") => json!({"items": [
                    {"id": "e2", "summary": "Design review", "start": moment(240), "end": moment(300),
                     "description": "Join: https://acme.zoom.us/j/123456789?pwd=x thanks"},
                    {"id": "e1", "summary": "Standup", "start": moment(0), "end": moment(15),
                     "hangoutLink": "https://meet.google.com/abc-defg-hij"},
                    {"summary": "Gone", "status": "cancelled", "start": {"date": "2026-12-09"}},
                    {"summary": "No", "start": {"date": "2026-12-09"},
                     "attendees": [{"self": true, "responseStatus": "declined"}]}]}),
                u if u.contains("/calendars/team/events?") => json!({"items": [
                    {"id": "t1", "summary": "Team lunch", "start": moment(120), "end": moment(180)}]}),
                u if u.contains("quickAdd") => json!({"id": "new", "summary": "Lunch with Sam"}),
                u if u.ends_with("/users/@me/lists?maxResults=20") => json!({"items": [{"id": "L1", "title": "My Tasks"}]}),
                u if u.contains("/lists/L1/tasks?") => json!({"items": [
                    {"id": "T2", "title": "Later", "position": "2"},
                    {"id": "T1", "title": "Pay rent", "due": "2026-12-09T00:00:00.000Z", "position": "1"},
                    {"id": "T3", "title": "  ", "position": "3"}]}),
                u if u.contains("/tasks") && r.body.is_some() => json!({"id": "T9"}),
                u if u.contains("people/me/connections") => json!({"connections": [
                    {"names": [{"displayName": "Sam Lee"}], "emailAddresses": [{"value": "sam@example.com"}],
                     "phoneNumbers": [{"value": "+91 98765 43210"}]}]}),
                u if u.contains("youtube/v3/subscriptions") =>
                    json!({"items": [{"snippet": {"title": "Chan", "resourceId": {"channelId": "UC1"}}}]}),
                u if u.contains("drive/v3/files") => json!({"files": [
                    {"id": "d1", "name": "Plan", "webViewLink": "https://docs.google.com/document/d/d1"}]}),
                u if u.ends_with("/labels/INBOX") => json!({"messagesUnread": 3}),
                u if u.contains("/messages?") => json!({"messages": [{"id": "m1"}]}),
                u if u.contains("/messages/m1?") => json!({"id": "m1", "threadId": "th1", "internalDate": "1765180800000",
                    "payload": {"headers": [{"name": "From", "value": "\"Asha\" <asha@example.com>"},
                                            {"name": "Subject", "value": "Invoice"}]}}),
                _ => return Err(format!("unexpected request {url}")),
            })
        }

        fn sync(&self, keys: &dyn Keys) -> Result<Value, Failure> {
            sync(keys, &|r| self.answer(r), &|_| vec![json!({"id": "v", "title": "New video", "channel": "Chan"})])
        }
    }

    fn titles(list: &Value) -> Vec<&str> {
        list.as_array().unwrap().iter().map(|e| s(e, "title")).collect()
    }

    #[test]
    fn sync_gathers_every_granted_addon_and_stays_private() {
        use std::os::unix::fs::PermissionsExt;
        let _home = sandbox();
        let fake = Fake::new();
        let data = fake.sync(&keys()).unwrap();
        // the broken calendar, cancelled and declined events are left out
        assert_eq!(titles(&data["events"]), ["Standup", "Team lunch", "Design review"]);
        assert_eq!(data["events"][0]["meet"], "https://meet.google.com/abc-defg-hij");
        assert_eq!(data["events"][0]["color"], "#4285f4");
        assert_eq!(data["events"][2]["meet"], "https://acme.zoom.us/j/123456789?pwd=x");
        assert_eq!(titles(&data["tasks"]), ["Pay rent", "Later"]); // blank dropped, due first
        assert_eq!(data["mail"]["unread"], 3);
        assert_eq!(data["mail"]["recent"][0]["from"], "Asha");
        assert!(s(&data["mail"]["recent"][0], "link").ends_with("authuser=r%40example.com#inbox/th1"));
        assert_eq!(data["drive"][0]["name"], "Plan");
        assert_eq!(data["youtube"]["videos"][0]["title"], "New video");
        assert_eq!(account::search_contacts("sam", 8)[0].1, ["sam@example.com"]);
        assert_eq!(data["errors"], json!({}));
        assert_eq!(data["calendars"].as_array().unwrap().len(), 4);
        // mail is read as metadata only
        let calls = fake.calls.lock().unwrap();
        assert!(calls.iter().filter(|c| c.1.contains("/messages/")).all(|c| c.1.contains("format=metadata")));
        let saved = cache_dir().join("account.json");
        assert_eq!(saved.metadata().unwrap().permissions().mode() & 0o777, 0o600);
        assert!(!std::fs::read_to_string(saved).unwrap().contains("SECRET"));
        assert_eq!(account::cached().unwrap()["email"], "r@example.com");
    }

    #[test]
    fn addons_that_were_not_granted_are_never_called() {
        let _home = sandbox();
        let fake = Fake { scope: format!("openid email profile {CALENDAR_SCOPE}"), ..Fake::new() };
        let data = fake.sync(&keys()).unwrap();
        let urls: String = fake.calls.lock().unwrap().iter().map(|c| c.1.clone()).collect();
        for host in ["tasks.googleapis", "people.googleapis", "youtube", "drive/v3", "gmail"] {
            assert!(!urls.contains(host), "{host}");
        }
        assert_eq!(missing_addons(&data).len(), account::ADDONS.len());
    }

    #[test]
    fn one_failing_addon_keeps_the_rest_and_the_last_good_copy() {
        let _home = sandbox();
        let fake = Fake::new();
        fake.sync(&keys()).unwrap();
        let broken = |r: &Request| match r.url.contains("tasks.googleapis") {
            true => Err("Google: Tasks API has not been used in project 1".into()),
            false => fake.answer(r),
        };
        let data = sync(&keys(), &broken, &|_| Vec::new()).unwrap();
        assert!(data["errors"]["tasks"].is_string());
        assert_eq!(data["mail"]["unread"], 3);
        assert_eq!(titles(&data["tasks"]), ["Pay rent", "Later"]);
    }

    #[test]
    fn sync_without_an_account_clears_the_cache() {
        let _home = sandbox();
        save("account.json", &json!({"email": "old@x"})).unwrap();
        assert!(Fake::new().sync(&Memory(Mutex::default())).is_err());
        assert!(account::cached().is_none());
    }

    #[test]
    fn hidden_calendars_are_skipped() {
        let _home = sandbox();
        account::save_setting("hidden_calendars", json!(["team"])).unwrap();
        let data = Fake::new().sync(&keys()).unwrap();
        assert_eq!(titles(&data["events"]), ["Standup", "Design review"]);
        let hidden: Vec<&Value> = items(&data, "calendars").iter().filter(|c| c["hidden"] == true).map(|c| &c["id"]).collect();
        assert_eq!(hidden, ["team", "off"]);
    }

    #[test]
    fn writes_send_the_right_requests() {
        let fake = Fake::new();
        let send = |r: &Request| fake.answer(r);
        add_task("a", " Buy milk ", &send).unwrap();
        complete_task("a", "L1", "T/1", &send).unwrap();
        quick_add("a", "Lunch with Sam Friday 1pm", &send).unwrap();
        assert!(add_task("a", "   ", &send).is_err() && quick_add("a", "", &send).is_err());
        let sent = fake.calls.lock().unwrap();
        assert_eq!(sent[0], ("POST".into(), format!("{TASKS}/lists/@default/tasks"), json!({"title": "Buy milk"})));
        assert_eq!(sent[1], ("PATCH".into(), format!("{TASKS}/lists/L1/tasks/T%2F1"), json!({"status": "completed"})));
        assert!(sent[2].0 == "POST" && sent[2].1.ends_with("quickAdd?text=Lunch+with+Sam+Friday+1pm"));
        assert_eq!(sent.len(), 3);
    }

    #[test]
    fn videos_come_from_the_channel_feed() {
        let feed = r#"<?xml version="1.0"?><feed xmlns:yt="http://www.youtube.com/xml/schemas/2015" xmlns="http://www.w3.org/2005/Atom">
            <title>Chan</title><entry><yt:videoId>abc</yt:videoId><title>A &amp; B</title><published>2026-12-08T10:00:00+00:00</published></entry>
            <entry><title>no id</title></entry></feed>"#;
        let videos = feed_videos(feed, "Chan");
        assert_eq!(titles(&json!(videos)), ["A & B"]);
        assert_eq!(videos[0]["link"], "https://www.youtube.com/watch?v=abc");
        assert!(feed_videos("<html", "x").is_empty());
    }

    #[test]
    fn photo_names_stay_in_the_folder() {
        assert_eq!(photo_name("../../.bashrc", "1"), "_.._.bashrc");
        assert_eq!(photo_name("a b.jpg", "1"), "a_b.jpg");
        assert_eq!(photo_name("", "id9"), "id9.jpg");
        assert_eq!(photo_name("..", ""), "photo.jpg");
    }

    #[derive(Default)]
    struct Recorder {
        notes: Vec<Note>,
        quiet: bool,
        changes: usize,
    }

    impl Desktop for Recorder {
        fn notify(&mut self, note: Note) {
            self.notes.push(note);
        }
        fn modes(&mut self, args: &[&str]) -> Option<String> {
            if let Some(change) = args.first() {
                self.quiet = *change == "-a";
                self.changes += 1;
            }
            Some(if self.quiet { "default\ndo-not-disturb\n" } else { "default\n" }.into())
        }
    }

    #[test]
    fn watch_reminds_once_toggles_dnd_and_reports_new_mail() {
        let _home = sandbox();
        Fake::new().sync(&keys()).unwrap();
        let mut desktop = Recorder::default();
        let mut state = json!({"mail_checked": util::now()});
        let inbox = Mutex::new(Value::Null);
        let pass = |state: &mut Value, minutes: i32, desktop: &mut Recorder| {
            tick(state, &at(minutes), &|| Err("offline".into()), &|| Ok(inbox.lock().unwrap().clone()), desktop);
        };
        pass(&mut state, -4, &mut desktop); // 4 minutes before standup
        pass(&mut state, -3, &mut desktop);
        assert_eq!(desktop.notes.iter().map(|n| n.title.as_str()).collect::<Vec<_>>(), ["Standup"]);
        assert_eq!(desktop.notes[0].link, "https://meet.google.com/abc-defg-hij");
        assert_eq!(desktop.notes[0].body, "Starts at 10:00 (in 4 min)");
        pass(&mut state, 5, &mut desktop); // in the meeting
        assert!(desktop.quiet);
        pass(&mut state, 30, &mut desktop); // meeting over
        assert!(!desktop.quiet);

        let mail = |id: &str, from: &str| json!({"id": id, "from": from, "subject": "Hi", "link": "L"});
        *inbox.lock().unwrap() = json!({"unread": 1, "recent": [mail("m1", "Asha")]});
        state["mail_checked"] = 0.into();
        desktop.notes.clear();
        pass(&mut state, 60, &mut desktop); // first run: silent
        assert!(desktop.notes.is_empty());
        *inbox.lock().unwrap() = json!({"unread": 2, "recent": [mail("m2", "Ben"), mail("m1", "Asha")]});
        state["mail_checked"] = 0.into();
        pass(&mut state, 65, &mut desktop);
        assert_eq!(desktop.notes.iter().map(|n| n.title.as_str()).collect::<Vec<_>>(), ["Ben"]);
        assert_eq!(account::cached().unwrap()["mail"]["unread"], 2);
    }

    #[test]
    fn dnd_never_removes_a_mode_it_did_not_set() {
        let _home = sandbox();
        let mut desktop = Recorder { quiet: true, ..Recorder::default() };
        set_meeting_dnd(true, &mut desktop); // already on (the user's own): leave it
        set_meeting_dnd(false, &mut desktop);
        assert_eq!(desktop.changes, 0);
    }
}
