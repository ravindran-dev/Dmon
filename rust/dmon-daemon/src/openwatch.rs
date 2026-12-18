//! Loading toast while a file is being opened (GIO announces each launch).
use crate::{sway, util};
use std::cell::RefCell;
use std::collections::{BTreeSet, HashMap};
use std::path::Path;
use std::process::Command;
use std::time::{Duration, Instant};

fn unquote(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        let hex = bytes.get(i + 1..i + 3).and_then(|h| std::str::from_utf8(h).ok()).and_then(|h| u8::from_str_radix(h, 16).ok());
        match (bytes[i], hex) {
            (b'%', Some(b)) => {
                out.push(b);
                i += 3;
            }
            (b, _) => {
                out.push(b);
                i += 1;
            }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn file_name(uri: &str) -> String {
    let rest = uri.split_once(':').map_or(uri, |(_, r)| r);
    let rest = match rest.strip_prefix("//") {
        Some(r) => r.find('/').map_or("", |i| &r[i..]),
        None => rest,
    };
    let path = unquote(rest.split(['?', '#']).next().unwrap_or(""));
    let name = path.trim_end_matches('/').rsplit('/').next().unwrap_or("");
    if !name.is_empty() {
        return name.to_string();
    }
    let tail = uri.trim_end_matches('/').rsplit('/').next().unwrap_or("");
    if tail.is_empty() { uri.to_string() } else { tail.to_string() }
}

/// (name, icon, window identifiers) from the launched .desktop file.
fn app_details(desktop_file: &str) -> (String, String, String) {
    let keys = glib::KeyFile::new();
    if keys.load_from_file(desktop_file, glib::KeyFileFlags::NONE).is_err() {
        return ("app".into(), "text-x-generic".into(), String::new());
    }
    let get = |key: &str| {
        keys.locale_string("Desktop Entry", key, None).map(|s| s.to_string()).unwrap_or_default()
    };
    let exec = get("Exec");
    let program = exec.split_whitespace().find(|w| *w != "env" && !w.contains('=')).unwrap_or("");
    let program = program.rsplit('/').next().unwrap_or("");
    let stem = Path::new(desktop_file).file_stem().and_then(|s| s.to_str()).unwrap_or("").to_string();
    let tokens: BTreeSet<String> = [stem.as_str(), stem.rsplit('.').next().unwrap_or(""), &get("StartupWMClass"), program]
        .iter()
        .map(|t| t.to_lowercase())
        .filter(|t| t.chars().count() >= 3 && t != "desktop" && t != "org")
        .collect();
    let name = Some(get("Name")).filter(|s| !s.is_empty()).unwrap_or(stem);
    let icon = Some(get("Icon")).filter(|s| !s.is_empty()).unwrap_or_else(|| "text-x-generic".into());
    (name, icon, tokens.into_iter().collect::<Vec<_>>().join(","))
}

/// Arguments of the launch toast, or None for an app started without a file.
fn toast_args(desktop_file: &str, pid: i64, uris: &[String], before_ids: &str) -> Option<Vec<String>> {
    let first = uris.first()?;
    let (app, icon, matcher) = app_details(desktop_file);
    let mut name = file_name(first);
    if uris.len() > 1 {
        name.push_str(&format!(" +{}", uris.len() - 1));
    }
    let sub = format!("Opening in {app}");
    let mut args: Vec<String> = [
        "--icon", &icon, "--match", &matcher, "--sub", &sub, "--done", "Opened", "--before-ids", before_ids,
    ]
    .map(String::from)
    .to_vec();
    if pid > 0 {
        args.extend(["--pid".into(), pid.to_string()]);
    }
    // last, so a file called "--something" is still a name
    args.extend(["--".into(), name]);
    Some(args)
}

fn window_ids() -> String {
    let Some(tree) = sway::tree() else { return String::new() };
    let mut ids = Vec::new();
    sway::walk(&tree, |n, _| {
        if matches!(n["type"].as_str(), Some("con" | "floating_con")) {
            ids.push(n["id"].to_string());
        }
    });
    ids.join(",")
}

pub fn main() -> i32 {
    let Some(_lock) = util::single_instance(&util::runtime_dir().join("dmon-open-watch.lock")) else { return 0 };
    let Ok(bus) = gio::bus_get_sync(gio::BusType::Session, gio::Cancellable::NONE) else { return 1 };
    let last: RefCell<HashMap<(String, Vec<String>), Instant>> = Default::default();
    let _sub = bus.signal_subscribe(
        None,
        Some("org.gtk.gio.DesktopAppInfo"),
        Some("Launched"),
        Some("/org/gtk/gio/DesktopAppInfo"),
        None,
        gio::DBusSignalFlags::NONE,
        move |_, _, _, _, _, params| {
            if params.n_children() < 4 {
                return;
            }
            // Hub and Launcher already show their own toast before calling GIO.
            if params.try_child_value(4).and_then(|extra| extra.get::<HashMap<String, glib::Variant>>())
                .and_then(|extra| extra.get("origin-prgname")?.get::<Vec<u8>>())
                .is_some_and(|name| name.strip_suffix(&[0]).unwrap_or(&name) == b"dmon-popups")
            {
                return;
            }
            let raw = params.child_value(0);
            let Ok(bytes) = raw.fixed_array::<u8>() else { return };
            let end = bytes.iter().rposition(|&b| b != 0).map_or(0, |i| i + 1);
            let desktop = String::from_utf8_lossy(&bytes[..end]).into_owned();
            let pid = params.child_value(2).get::<i64>().unwrap_or(0);
            let uris = params.child_value(3).get::<Vec<String>>().unwrap_or_default();
            let now = Instant::now();
            let mut last = last.borrow_mut();
            last.retain(|_, at| now - *at < Duration::from_secs(1));
            if last.insert((desktop.clone(), uris.clone()), now).is_some() || uris.is_empty() {
                return;
            }
            if let Some(args) = toast_args(&desktop, pid, &uris, &window_ids()) {
                util::spawn_detached(Command::new(util::popups_program()).arg("launch-toast").args(args));
            }
        },
    );
    glib::MainLoop::new(None, false).run();
    0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn opening_a_file_builds_a_toast() {
        let entry = std::env::temp_dir().join("org.gnome.Evince.desktop");
        std::fs::write(&entry, "[Desktop Entry]\nType=Application\nName=Document Viewer\nExec=env X=1 evince %U\nIcon=evince\n").unwrap();
        let args = toast_args(entry.to_str().unwrap(), 42, &["file:///tmp/My%20Notes.pdf".into()], "1,2").unwrap();
        std::fs::remove_file(entry).unwrap();
        assert!(args.contains(&"Opening in Document Viewer".to_string()));
        assert_eq!(args[args.iter().position(|a| a == "--match").unwrap() + 1], "evince,org.gnome.evince");
        assert_eq!(args[args.len() - 2..], ["--", "My Notes.pdf"]);
        assert_eq!(args[args.len() - 4..args.len() - 2], ["--pid", "42"]);
        assert_eq!(toast_args("/nowhere.desktop", 1, &[], ""), None);
    }
}
