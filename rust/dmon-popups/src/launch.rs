//! The "Opening…" toast for apps, files and commands. Only decoration: every
//! failure here is ignored.
use crate::{sway, ui};
use gtk::gio::{self, prelude::*};
use std::collections::BTreeSet;
use std::path::Path;

/// Keep launch feedback and the desktop's Qt appearance in the same context.
pub fn context() -> Option<gtk::gdk::AppLaunchContext> {
    use gtk::gdk::prelude::*;
    let context = gtk::gdk::Display::default()?.app_launch_context()?;
    if std::env::var_os("QT_QPA_PLATFORMTHEME").is_none()
        && ["qt5ct", "qt6ct"].iter().any(|version| crate::util::config_home().join(version).join("colors/Dmon.conf").is_file())
    {
        context.setenv("QT_QPA_PLATFORMTHEME", "qt6ct:qt5ct:gtk3");
    }
    Some(context)
}

const GENERIC: [&str; 10] =
    ["app", "application", "browser", "desktop", "for", "new", "open", "system", "the", "web"];

/// Existing container ids and the focused one, so the toast can spot the new window.
fn snapshot() -> Option<(String, i64)> {
    let tree = sway::tree()?;
    let (mut ids, mut focused) = (Vec::new(), 0);
    sway::walk(&tree, |node, _| {
        if let (true, Some(id)) = (node["type"] == "con" || node["type"] == "floating_con", node["id"].as_i64()) {
            ids.push(id.to_string());
            if node["focused"] == true {
                focused = id;
            }
        }
    });
    Some((ids.join(","), focused))
}

struct Toast<'a> {
    name: &'a str,
    icon: &'a str,
    matching: &'a str,
    pid: i32,
    sub: &'a str,
    done: &'a str,
    delay: f64,
    single: &'a str,
    origin: Origin,
}

#[derive(Clone, Copy)]
pub enum Origin {
    Hub,
    Launcher,
}

/// This program's path, also right after an update replaced the file.
pub fn own_program() -> std::path::PathBuf {
    let path = std::env::current_exe().unwrap_or_default();
    let text = path.to_string_lossy();
    text.strip_suffix(" (deleted)").map_or_else(|| path.clone(), Into::into)
}

fn toast(t: Toast) {
    if std::env::var_os("WAYLAND_DISPLAY").is_none() {
        return;
    }
    let mut args: Vec<String> = [&*own_program().to_string_lossy(), "launch-toast"]
        .into_iter()
        .chain(["--icon", t.icon, "--match", t.matching, "--sub", t.sub, "--done", t.done, "--timeout", "30.0"])

        .map(String::from)
        .collect();
    if matches!(t.origin, Origin::Hub) {
        args.push("--upper-right".into());
    }
    let mut add = |flag: &str, value: String| args.extend([flag.to_string(), value]);
    let mut delay = t.delay;
    if t.pid > 0 {
        add("--pid", t.pid.to_string());
    } else if let Some((ids, focused)) = snapshot() {
        add("--before-ids", ids);
        add("--before-focus", focused.to_string());
    }
    if !t.single.is_empty() {
        add("--single-instance-id", t.single.to_string());
        delay = delay.max(0.15);
    }
    if delay > 0.0 {
        add("--delay", delay.to_string());
    }
    args.extend(["--".to_string(), t.name.to_string()]);
    ui::spawn(&args.iter().map(String::as_str).collect::<Vec<_>>());
}

/// Words a window of this app may carry in its app id, class or title.
fn tokens(app: &gio::AppInfo) -> String {
    let mut found = BTreeSet::new();
    let id = app.id().unwrap_or_default();
    let id = id.trim_end_matches(".desktop");
    if id.matches('.').count() >= 2 {
        found.extend(id.rsplit('.').next().map(String::from));
    }
    found.insert(id.to_string());
    if let Some(class) = app.downcast_ref::<gio::DesktopAppInfo>().and_then(|d| d.startup_wm_class()) {
        found.insert(class.to_string());
    }
    let executable = app.executable();
    if let Some(name) = executable.file_name() {
        found.insert(name.to_string_lossy().into_owned());
        let resolved = gtk::glib::find_program_in_path(&executable).unwrap_or(executable.clone());
        let target = std::fs::canonicalize(&resolved).unwrap_or(resolved);
        let text = |s: Option<&std::ffi::OsStr>| s.unwrap_or_default().to_string_lossy().into_owned();
        let stem = text(target.file_stem());
        if let Some(short) = stem.strip_suffix("-launcher") {
            found.insert(short.to_string());
        }
        found.extend([text(target.file_name()), stem]);
    }
    let command = app.commandline().unwrap_or_default().to_string_lossy().into_owned();
    let class = regex::Regex::new(r#"--(?:class|app-id)=([^\s"']+)"#).expect("static regex");
    found.extend(class.captures_iter(&command).map(|c| c[1].to_string()));
    let word = regex::Regex::new("[A-Za-z0-9_-]{3,}").expect("static regex");
    for name in [app.name(), app.display_name()] {
        found.extend(
            word.find_iter(&name).map(|w| w.as_str().to_string()).filter(|w| !GENERIC.contains(&w.to_lowercase().as_str())),
        );
        found.insert(name.to_string());
    }
    found.into_iter().filter(|t| t.chars().count() >= 3).collect::<Vec<_>>().join(",")
}

fn icon_name(app: &gio::AppInfo) -> Option<String> {
    app.icon().and_then(|i| IconExt::to_string(&i)).map(|s| s.to_string())
}

pub fn announce(app: &gio::AppInfo, origin: Origin) {
    let id = app.id().unwrap_or_default();
    let id = id.trim_end_matches(".desktop");
    let single = app.downcast_ref::<gio::DesktopAppInfo>().is_some_and(|d| d.boolean("X-Dmon-SingleInstance"));
    toast(Toast {
        name: &app.display_name(),
        icon: &icon_name(app).unwrap_or_default(),
        matching: &tokens(app),
        pid: 0,
        sub: "Opening",
        done: "Ready",
        delay: 0.0,
        single: if single { id } else { "" },
        origin,
    });
}

/// A command or tool that opens a window.
pub fn announce_command(name: &str, icon: &str, matching: &str, origin: Origin) {
    toast(Toast { name, icon, matching, pid: 0, sub: "Opening", done: "Ready", delay: 0.0, single: "", origin });
}

/// A background action, tracked by its process id.
pub fn announce_action(name: &str, icon: &str, pid: i32, sub: &str) {
    if pid > 0 {
        toast(Toast { name, icon, matching: "", pid, sub, done: "Done", delay: 0.12, single: "", origin: Origin::Hub });
    }
}

/// A file, folder or link opened with its default application.
pub fn announce_uri(target: &str, label: &str, origin: Origin) {
    let link = target.split_once("://").filter(|(scheme, _)| *scheme != "file");
    let (handler, fallback, icon) = if let Some((scheme, rest)) = link {
        (gio::AppInfo::default_for_uri_scheme(scheme), rest.split('/').next().unwrap_or("Link").to_string(), "web-browser")
    } else {
        let path = Path::new(target.trim_start_matches("file://"));
        let name = path.file_name().unwrap_or_default().to_string_lossy().into_owned();
        if path.is_dir() {
            (gio::AppInfo::default_for_type("inode/directory", false), name, "folder")
        } else {
            let kind = crate::ui::content_type(path);
            (gio::AppInfo::default_for_type(&kind, false), name, "text-x-generic")
        }
    };
    let fallback = if label.is_empty() { fallback } else { label.to_string() };
    match handler {
        Some(app) => {
            let shown = if label.is_empty() { app.display_name().to_string() } else { label.to_string() };
            let icon = icon_name(&app).unwrap_or_else(|| icon.into());
            announce_command(&shown, &icon, &tokens(&app), origin);
        }
        None => announce_command(&fallback, icon, &fallback, origin),
    }
}
