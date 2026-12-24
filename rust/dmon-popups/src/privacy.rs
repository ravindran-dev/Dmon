//! What apps may use: Flatpak limits, answers given to portals, and who has the
//! camera or microphone open right now.
use crate::util;
use gtk::gio;
use gtk::glib::{self, ToVariant};
use std::collections::{BTreeMap, BTreeSet};
use std::process::Command;
use std::time::Duration;

const QUICK: Duration = Duration::from_secs(5);
const STORE: &str = "org.freedesktop.impl.portal.PermissionStore";
const STORE_PATH: &str = "/org/freedesktop/impl/portal/PermissionStore";

/// name shown, detail, what flatpak calls it: (option, value)
pub const LIMITS: [(&str, &str, &str); 4] = [
    ("Network", "share", "network"),
    ("Camera and devices", "device", "all"),
    ("Microphone and sound", "socket", "pulseaudio"),
    ("Your files", "filesystem", "home"),
];

pub struct App {
    pub id: String,
    pub name: String,
    /// One answer for each of LIMITS; `None` when the app never asks for it.
    pub allowed: [Option<bool>; 4],
}

pub struct Answer {
    pub table: &'static str,
    pub item: String,
    pub app: String,
    pub allowed: bool,
}

#[derive(Default)]
pub struct Privacy {
    /// App, what it uses.
    pub using: Vec<(String, &'static str)>,
    pub muted: Option<bool>,
    pub apps: Vec<App>,
    pub answers: Vec<Answer>,
}

type Context = BTreeMap<String, BTreeSet<String>>;

/// The [Context] lists of a metadata or override file.
fn context(text: &str) -> Context {
    let mut inside = false;
    let mut found = Context::new();
    for line in text.lines().map(str::trim) {
        if line.starts_with('[') {
            inside = line == "[Context]";
        } else if let Some((key, values)) = line.split_once('=').filter(|_| inside) {
            found.insert(key.into(), values.split(';').filter(|v| !v.is_empty()).map(String::from).collect());
        }
    }
    found
}

/// Whether each limit is open, after the user's own overrides.
fn allowed(base: &Context, overrides: &[Context]) -> [Option<bool>; 4] {
    LIMITS.map(|(_, option, value)| {
        let key = match option {
            "share" => "shared",
            "device" => "devices",
            "socket" => "sockets",
            _ => "filesystems",
        };
        // `host` contains the home folder, and `home:ro` is still reading it
        let same = |v: &str| {
            let plain = v.split(':').next().unwrap_or(v);
            plain == value || (option == "filesystem" && plain == "host")
        };
        let mut open = base.get(key).is_some_and(|all| all.iter().any(|v| same(v)));
        let asks = open;
        let mut touched = false;
        for one in overrides {
            for v in one.get(key).into_iter().flatten() {
                match v.strip_prefix('!') {
                    Some(v) if same(v) => (open, touched) = (false, true),
                    None if same(v) => (open, touched) = (true, true),
                    _ => {}
                }
            }
        }
        (asks || touched).then_some(open)
    })
}

fn apps() -> Vec<App> {
    if glib::find_program_in_path("flatpak").is_none() {
        return Vec::new();
    }
    let (ok, list) = util::run(&["flatpak", "list", "--app", "--columns=application,name"], QUICK);
    if !ok {
        return Vec::new();
    }
    let folder = util::data_home().join("flatpak/overrides");
    let read = |name: &str| std::fs::read_to_string(folder.join(name)).map(|t| context(&t)).unwrap_or_default();
    let global = read("global");
    list.lines()
        .filter_map(|line| {
            let (id, name) = line.split_once('\t').unwrap_or((line, line));
            let (ok, text) = util::run(&["flatpak", "info", "--show-metadata", id], QUICK);
            ok.then(|| App { id: id.into(), name: name.into(), allowed: allowed(&context(&text), &[global.clone(), read(id)]) })
        })
        .collect()
}

/// The override that opens or closes one limit.
fn limit_option(limit: usize, on: bool) -> Vec<String> {
    let (_, option, value) = LIMITS[limit];
    let word = match (option, on) {
        ("share", false) => "unshare",
        ("filesystem", false) => "nofilesystem",
        ("device", false) => "nodevice",
        ("socket", false) => "nosocket",
        _ => option,
    };
    let mut options = vec![format!("--{word}={value}")];
    if option == "filesystem" && !on {
        options.push("--nofilesystem=host".into());
    }
    options
}

/// Applies when the app is started again.
pub fn limit(app: &str, limit: usize, on: bool) -> Result<(), String> {
    let out = Command::new("flatpak").args(["override", "--user"]).args(limit_option(limit, on)).arg(app).output().map_err(|e| e.to_string())?;
    if out.status.success() { Ok(()) } else { Err(String::from_utf8_lossy(&out.stderr).trim().to_string()) }
}

fn store(method: &str, body: &glib::Variant) -> Result<glib::Variant, String> {
    let bus = gio::bus_get_sync(gio::BusType::Session, gio::Cancellable::NONE).map_err(|e| e.to_string())?;
    bus.call_sync(Some(STORE), STORE_PATH, STORE, method, Some(body), None, gio::DBusCallFlags::NONE, 4000, gio::Cancellable::NONE)
        .map_err(|e| e.message().to_string())
}

fn answers() -> Vec<Answer> {
    let mut found = Vec::new();
    for table in ["devices", "location", "background", "notifications"] {
        let Ok(items) = store("List", &(table,).to_variant()) else { continue };
        for item in items.child_value(0).get::<Vec<String>>().unwrap_or_default() {
            let Ok(entry) = store("Lookup", &(table, item.as_str()).to_variant()) else { continue };
            for (app, words) in entry.child_value(0).get::<BTreeMap<String, Vec<String>>>().unwrap_or_default() {
                if let Some(word) = words.first() {
                    let allowed = !["no", "NONE"].contains(&word.as_str());
                    found.push(Answer { table, item: item.clone(), app, allowed });
                }
            }
        }
    }
    found
}

/// The app has to ask again next time.
pub fn forget(table: &str, item: &str, app: &str) -> Result<(), String> {
    store("DeletePermission", &(table, item, app).to_variant()).map(drop)
}

/// Processes of this user that hold a camera open.
fn cameras() -> BTreeSet<String> {
    let mut found = BTreeSet::new();
    for process in std::fs::read_dir("/proc").into_iter().flatten().flatten() {
        if !process.file_name().to_string_lossy().bytes().all(|b| b.is_ascii_digit()) {
            continue;
        }
        let files = std::fs::read_dir(process.path().join("fd")).into_iter().flatten().flatten();
        let open = files.filter_map(|f| std::fs::read_link(f.path()).ok()).any(|to| to.to_string_lossy().starts_with("/dev/video"));
        // sound and video servers keep the device for others
        let name = util::read_trim(process.path().join("comm"));
        if open && !["wireplumber", "pipewire"].contains(&name.as_str()) {
            found.insert(name);
        }
    }
    found
}

fn microphones(json: &str) -> BTreeSet<String> {
    let streams: Vec<serde_json::Value> = serde_json::from_str(json).unwrap_or_default();
    let recording = streams.iter().filter(|s| s["corked"] != true && s["mute"] != true);
    recording
        .filter_map(|s| {
            let names = ["application.name", "node.name"].map(|k| s["properties"][k].as_str());
            names.into_iter().flatten().next().map(str::to_string)
        })
        .collect()
}

/// Blocks: use a worker thread.
pub fn look() -> Privacy {
    let (heard, streams) = util::run(&["pactl", "-f", "json", "list", "source-outputs"], QUICK);
    let (known, mute) = util::run(&["pactl", "get-source-mute", "@DEFAULT_SOURCE@"], QUICK);
    let mut using: Vec<(String, &'static str)> = cameras().into_iter().map(|a| (a, "Camera")).collect();
    using.extend(microphones(if heard { &streams } else { "" }).into_iter().map(|a| (a, "Microphone")));
    if crate::record::running().is_some() {
        using.push(("Dmon Recorder".into(), "Screen"));
    }
    // the words are translated; an English one is asked for by LC_ALL elsewhere
    let muted = known.then(|| mute.trim().ends_with("yes"));
    Privacy { using, muted, apps: apps(), answers: answers() }
}

pub fn mute(on: bool) -> Result<(), String> {
    if util::run(&["pactl", "set-source-mute", "@DEFAULT_SOURCE@", if on { "1" } else { "0" }], QUICK).0 {
        Ok(())
    } else {
        Err("The microphone could not be changed.".into())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn overrides_win_over_what_the_app_asks_for() {
        let base = context("[Application]\nname=x\n[Context]\nshared=network;ipc;\nsockets=wayland;\ndevices=all;\nfilesystems=host:ro;\n[Other]\nshared=no;\n");
        assert_eq!(allowed(&base, &[]), [Some(true), Some(true), None, Some(true)]);
        let closed = context("[Context]\nshared=!network;\nfilesystems=!home;!host;~/.themes;\nsockets=pulseaudio;\n");
        assert_eq!(allowed(&base, std::slice::from_ref(&closed)), [Some(false), Some(true), Some(true), Some(false)]);
        // the app's own override is read after the one for all apps
        let open = context("[Context]\nshared=network;\n");
        assert_eq!(allowed(&base, &[closed, open])[0], Some(true));
    }

    #[test]
    fn closes_with_the_words_flatpak_knows() {
        assert_eq!(limit_option(0, false), ["--unshare=network"]);
        assert_eq!(limit_option(1, true), ["--device=all"]);
        assert_eq!(limit_option(3, false), ["--nofilesystem=home", "--nofilesystem=host"]);
    }

    #[test]
    fn only_running_recordings_count() {
        let json = r#"[{"corked":false,"mute":false,"properties":{"application.name":"Firefox"}},{"corked":true,"properties":{"application.name":"Idle"}},
            {"corked":false,"properties":{"node.name":"cava"}}]"#;
        assert_eq!(microphones(json).into_iter().collect::<Vec<_>>(), ["Firefox", "cava"]);
        assert!(microphones("").is_empty());
    }
}
