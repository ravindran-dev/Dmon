//! Notification centre: the focused window, quick actions, mako's list and media.
use crate::host::{Handle, Popup};
use crate::media::Island;
use crate::ui::{self, boxed, set_class};
use crate::{anchor, arrivals, motion, sway, symbols, theme, util};
use gtk::gdk::keys::constants as key;
use gtk::gdk_pixbuf::Pixbuf;
use gtk::gio::{self, prelude::*};
use gtk::glib;
use gtk::pango;
use gtk::prelude::*;
use gtk_layer_shell::KeyboardMode;
use serde_json::{Value, json};
use std::cell::{Cell, RefCell};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::path::Path;
use std::rc::Rc;
use std::time::Duration;

const HISTORY: usize = 30;
/// The sender's icon beside its notifications.
const ICON: i32 = 32;
const TIMEOUT: Duration = Duration::from_secs(2);

// ---- mako ---------------------------------------------------------------

fn mako(args: &[&str]) -> Option<String> {
    let mut command = vec!["makoctl"];
    command.extend_from_slice(args);
    let (ok, out) = util::run(&command, TIMEOUT);
    ok.then_some(out)
}

/// makoctl changed its JSON shape over time: a list, or lists inside "data".
fn parse_list(text: &str) -> Vec<Value> {
    let mut value: Value = serde_json::from_str(text).unwrap_or(Value::Null);
    if value.is_object() {
        value = value["data"].take();
    }
    match value {
        Value::Array(mut list) if list.first().is_some_and(Value::is_array) => {
            list.swap_remove(0).as_array().cloned().unwrap_or_default()
        }
        Value::Array(list) => list,
        _ => Vec::new(),
    }
}

/// A field that may be plain, or wrapped as {"type": …, "data": …}.
fn field<'a>(item: &'a Value, keys: &[&str]) -> &'a Value {
    let value = keys.iter().map(|k| &item[*k]).find(|v| !v.is_null()).unwrap_or(&Value::Null);
    if value.is_object() { &value["data"] } else { value }
}

fn string(item: &Value, keys: &[&str]) -> String {
    match field(item, keys) {
        Value::String(s) => s.clone(),
        Value::Null => String::new(),
        other => other.to_string(),
    }
}

#[derive(Clone, Debug, PartialEq)]
struct Note {
    id: Option<i64>,
    app: String,
    desktop: String,
    icon: String,
    summary: String,
    body: String,
    critical: bool,
    unread: bool,
    actions: Vec<(String, String)>,
}

impl Note {
    fn command_status(&self) -> Option<(&str, bool)> {
        if !self.app.eq_ignore_ascii_case("zsh") {
            return None;
        }
        let summary = self.summary.strip_prefix("✗ ")
            .or_else(|| self.summary.strip_prefix("✓ "))
            .unwrap_or(&self.summary);
        let (status, duration) = summary.split_once(" · ")?;
        duration.strip_suffix('s')?.parse::<u64>().ok()?;
        if status == "Done" {
            Some((summary, false))
        } else {
            status.strip_prefix("Exit ")?.parse::<u32>().ok()?;
            Some((summary, true))
        }
    }
}

fn note(item: &Value, unread: bool) -> Note {
    let app = string(item, &["app_name", "app-name"]);
    let urgency = field(item, &["urgency"]);
    let actions = if item["actions"]["data"].is_object() { &item["actions"]["data"] } else { &item["actions"] };
    let id = field(item, &["id"]);
    Note {
        id: id.as_i64().or_else(|| id.as_str()?.parse().ok()),
        app: if app.is_empty() { "Notification".into() } else { app },
        desktop: string(item, &["desktop_entry", "desktop-entry"]),
        icon: string(item, &["app_icon", "app-icon"]),
        summary: string(item, &["summary"]),
        body: string(item, &["body"]).trim().to_string(),
        critical: *urgency == 2 || *urgency == "critical",
        unread,
        actions: actions
            .as_object()
            .into_iter()
            .flatten()
            .filter_map(|(k, v)| Some((k.clone(), v.as_str().filter(|l| !l.is_empty() && k != "default")?.to_string())))
            .take(3)
            .collect(),
    }
}

/// Changes when mako restarts: its notification ids start again at 1.
fn mako_instance() -> String {
    for entry in std::fs::read_dir("/proc").into_iter().flatten().flatten() {
        let pid = entry.file_name().to_string_lossy().into_owned();
        if !pid.bytes().all(|b| b.is_ascii_digit()) {
            continue;
        }
        let stat = std::fs::read_to_string(entry.path().join("stat")).unwrap_or_default();
        if stat.contains("(mako)") {
            let started = stat.rsplit(')').next().and_then(|s| s.split_whitespace().nth(19)).unwrap_or("");
            return format!("{pid}:{started}");
        }
    }
    String::new()
}

/// Notifications the user cleared; mako's own history cannot forget single ones.
#[derive(Default)]
struct Cleared {
    ids: BTreeSet<i64>,
    before: i64,
}

impl Cleared {
    fn path() -> std::path::PathBuf {
        util::runtime_dir().join("notifications-cleared.json")
    }

    fn load() -> Self {
        let data: Value =
            serde_json::from_str(&std::fs::read_to_string(Self::path()).unwrap_or_default()).unwrap_or(Value::Null);
        if data["mako"].as_str() != Some(&mako_instance()) {
            return Self::default();
        }
        Self {
            ids: data["ids"].as_array().into_iter().flatten().filter_map(Value::as_i64).collect(),
            before: data["before_id"].as_i64().unwrap_or(0),
        }
    }

    fn save(&self) {
        let skip = self.ids.len().saturating_sub(200);
        let ids: Vec<&i64> = self.ids.iter().skip(skip).collect();
        let data = json!({ "ids": ids, "before_id": self.before, "mako": mako_instance() });
        let _ = util::write_atomic(&Self::path(), data.to_string().as_bytes());
    }

    fn keeps(&self, note: &Note) -> bool {
        note.id.is_none_or(|id| id > self.before && !self.ids.contains(&id))
    }
}

// ---- grouping ------------------------------------------------------------

const FAMILIES: [(&str, &str, &[&str]); 6] = [
    ("browsers", "Web Browsers", &[
        "firefox", "librewolf", "zen", "waterfox", "chromium", "google-chrome", "chrome", "brave", "vivaldi", "opera",
        "edge", "microsoft-edge", "epiphany",
    ]),
    ("terminals", "Terminals & Agents", &[
        "kitty", "foot", "alacritty", "wezterm", "ghostty", "konsole", "gnome-terminal", "tmux", "claude",
        "claude-code", "opencode", "codex", "gemini", "aider", "antigravity",
    ]),
    ("editors", "Code & Editors", &[
        "code", "code-oss", "vscode", "visual-studio-code", "vscodium", "codium", "cursor", "zed", "neovim", "nvim",
        "pycharm", "idea",
    ]),
    ("chat", "Messages & Mail", &[
        "discord", "vesktop", "webcord", "slack", "telegram", "signal", "element", "riot", "teams", "microsoft-teams",
        "thunderbird", "whatsapp", "outlook",
    ]),
    ("media", "Media & Audio", &[
        "spotify", "vlc", "mpv", "rhythmbox", "clementine", "amberol", "elisa", "pavucontrol", "easyeffects", "obs",
        "obs-studio",
    ]),
    ("system", "System & Files", &[
        "thunar", "nautilus", "dolphin", "nemo", "pcmanfm", "dmon", "networkmanager", "nm-applet", "blueman", "udiskie",
        "pacman", "yay", "battery", "power", "screenshot", "volume", "brightness", "wifi", "bluetooth", "ai usage",
    ]),
];

fn app_token(app: &str, desktop: &str) -> String {
    let raw = if desktop.is_empty() { app } else { desktop }.trim().to_lowercase();
    let mut raw = raw.strip_suffix(".desktop").unwrap_or(&raw).to_string();
    if raw.matches('.').count() >= 2 {
        // org.mozilla.firefox -> firefox
        let common = ["", "org", "com", "net", "io", "app", "desktop"];
        if let Some(last) = raw.split('.').rfind(|p| !common.contains(p)) {
            raw = last.to_string();
        }
    }
    for suffix in ["-nightly", "-beta", "-dev", " developer edition", " (pwa)", " desktop", " client"] {
        raw = raw.replace(suffix, "");
    }
    raw.trim().replace(' ', "-")
}

/// (group key, family title): the same and similar apps share a stack.
fn group_of(note: &Note) -> (String, Option<&'static str>) {
    let token = app_token(&note.app, &note.desktop);
    let (app, summary) = (note.app.trim().to_lowercase(), note.summary.trim().to_lowercase());
    let generic = ["", "notification", "notify-send", "dunstify", "system"].contains(&token.as_str());
    let family = FAMILIES.iter().find(|(_, _, words)| {
        words.iter().any(|w| {
            let spaced = w.replace('-', " ");
            if generic { summary.contains(&spaced) || summary.contains(w) } else { token.contains(w) || app.contains(&spaced) }
        })
    });
    match family {
        Some((key, title, _)) => (format!("family:{key}"), Some(title)),
        None if generic => ("family:system".into(), Some("System & Alerts")),
        None => (format!("app:{}", if token.is_empty() { &app } else { &token }), None),
    }
}

type Ids = Vec<(Option<i64>, bool)>; // (id, still shown by mako)

struct Cluster {
    note: Note,
    ids: Ids,
    unread: bool,
}

/// Collapse repeats of one message inside a stack.
fn clusters(notes: &[Note]) -> Vec<Cluster> {
    let squeeze = |t: &str| t.split_whitespace().collect::<Vec<_>>().join(" ").to_lowercase();
    let mut out: Vec<Cluster> = Vec::new();
    let mut seen: HashMap<(String, String), usize> = HashMap::new();
    for note in notes {
        let index = *seen.entry((squeeze(&note.summary), squeeze(&note.body))).or_insert_with(|| {
            out.push(Cluster { note: note.clone(), ids: Vec::new(), unread: false });
            out.len() - 1
        });
        out[index].ids.push((note.id, note.unread));
        out[index].unread |= note.unread;
    }
    out
}

struct Group {
    key: String,
    family: Option<&'static str>,
    apps: Vec<String>,
    notes: Vec<Note>,
}

fn groups(notes: Vec<Note>) -> Vec<Group> {
    let mut out: Vec<Group> = Vec::new();
    for note in notes {
        let (key, family) = group_of(&note);
        let index = out.iter().position(|g| g.key == key).unwrap_or_else(|| {
            out.push(Group { key, family, apps: Vec::new(), notes: Vec::new() });
            out.len() - 1
        });
        if !out[index].apps.contains(&note.app) {
            out[index].apps.push(note.app.clone());
        }
        out[index].notes.push(note);
    }
    out
}

// ---- sway ------------------------------------------------------------------

#[derive(Clone)]
struct Window {
    app: String,
    title: String,
    workspace: String,
    floating: bool,
    details: String,
}

fn class_of(node: &Value) -> Option<&str> {
    let props = &node["window_properties"];
    [&node["app_id"], &props["class"], &props["instance"]].into_iter().find_map(|v| v.as_str().filter(|s| !s.is_empty()))
}

/// Call `visit(node, workspace name)` on every node until it returns something.
fn find<T>(node: &Value, workspace: &str, visit: &mut impl FnMut(&Value, &str) -> Option<T>) -> Option<T> {
    let workspace = if node["type"] == "workspace" { node["name"].as_str().unwrap_or("") } else { workspace };
    if let Some(found) = visit(node, workspace) {
        return Some(found);
    }
    let below = ["nodes", "floating_nodes"].iter().flat_map(|k| node[*k].as_array().into_iter().flatten());
    below.into_iter().find_map(|child| find(child, workspace, visit))
}

fn is_container(node: &Value) -> bool {
    node["type"] == "con" || node["type"] == "floating_con"
}

fn focused_window() -> Option<Window> {
    find(&sway::tree()?, "", &mut |node, workspace| {
        if node["focused"] != true || !is_container(node) {
            return None;
        }
        let mut details = Vec::new();
        let size = |k: &str| node["rect"][k].as_i64().filter(|n| *n > 0);
        if let (Some(w), Some(h)) = (size("width"), size("height")) {
            details.push(format!("{w}×{h}"));
        }
        if let Some(pid) = node["pid"].as_i64().filter(|p| *p > 0) {
            details.push(format!("PID {pid}"));
        }
        if node["window_properties"].as_object().is_some_and(|p| !p.is_empty()) {
            details.push("XWayland".into());
        }
        Some(Window {
            app: class_of(node).unwrap_or("Unknown app").into(),
            title: node["name"].as_str().unwrap_or("").into(),
            workspace: workspace.into(),
            floating: node["type"] == "floating_con",
            details: details.join(" · "),
        })
    })
}

/// How well a window fits the app that sent a notification.
fn fit(tokens: &[String], summary: &str, app: &str, title: &str) -> i32 {
    let mut score = 0;
    for token in tokens {
        if app == token {
            score += 10;
        } else if app.contains(token.as_str()) || (!app.is_empty() && token.contains(app)) {
            score += 6;
        }
        if title.contains(token.as_str()) {
            score += 3;
        }
    }
    score + if summary.chars().count() >= 4 && title.contains(summary) { 5 } else { 0 }
}

/// Invoke the notification's default action, or focus the window it came from.
fn go_to(note: &Note) {
    if let (true, Some(id)) = (note.unread, note.id) {
        mako(&["invoke", "-n", &id.to_string(), "default"]);
    }
    let app = note.app.trim().to_lowercase();
    if app == "ai usage" {
        return ui::spawn(&[&util::home().join(".local/bin/ai-usage-popup").to_string_lossy()]);
    }
    let desktop = note.desktop.trim().to_lowercase();
    let generic = ["", "notification", "notify-send", "system"];
    let mut tokens: Vec<String> =
        [desktop, app.clone()].into_iter().filter(|t| !generic.contains(&t.as_str())).collect();
    tokens.extend(app.replace('-', " ").split_whitespace().filter(|w| w.chars().count() >= 3).map(String::from));
    let summary = note.summary.trim().to_lowercase();
    let Some(tree) = sway::tree() else { return };
    let mut best: Option<(i32, i64, String)> = None;
    find(&tree, "", &mut |node, workspace| {
        let leaf = ["nodes", "floating_nodes"].iter().all(|k| node[*k].as_array().is_none_or(Vec::is_empty));
        if let (true, true, Some(id)) = (is_container(node), leaf, node["id"].as_i64()) {
            let title = node["name"].as_str().unwrap_or("").to_lowercase();
            let score = fit(&tokens, &summary, &class_of(node).unwrap_or("").to_lowercase(), &title);
            if score > best.as_ref().map_or(0, |b| b.0) {
                best = Some((score, id, workspace.to_string()));
            }
        }
        None::<()>
    });
    if let Some((_, id, workspace)) = best {
        if !workspace.is_empty() {
            let name = workspace.replace('\\', "\\\\").replace('"', "\\\"");
            sway::command(&format!("workspace \"{name}\""));
        }
        sway::command(&format!("[con_id={id}] focus"));
    }
}

// ---- widgets ---------------------------------------------------------------

fn label(text: &str, classes: &[&str], xalign: f32) -> gtk::Label {
    let l = ui::text(text, classes, xalign, None);
    l.set_max_width_chars(38);
    l
}

fn wrapped(text: &str, class: &str, lines: i32) -> gtk::Label {
    let l = ui::text(text, &[class], 0.0, Some(40));
    if lines > 0 {
        l.set_lines(lines);
        l.set_ellipsize(pango::EllipsizeMode::End);
    }
    l
}

fn icon_button(glyph: &str, tip: &str, classes: &[&str], clicked: impl Fn() + 'static) -> gtk::Button {
    let button = gtk::Button::with_label(glyph);
    button.set_tooltip_text(Some(tip));
    ui::accessible_name(&button, tip);
    for class in classes {
        button.style_context().add_class(class);
    }
    button.connect_clicked(move |_| clicked());
    button
}

/// An icon with its name below.
fn quick_button(glyph: &str, caption: &str, tip: &str) -> (gtk::Button, gtk::Label) {
    let content = boxed(gtk::Orientation::Vertical, 2, &[]);
    let icon = label(glyph, &["quick-icon"], 0.5);
    content.pack_start(&icon, false, false, 0);
    content.pack_start(&label(caption, &["quick-caption"], 0.5), false, false, 0);
    let button = gtk::Button::new();
    button.add(&content);
    button.style_context().add_class("notif-quick-btn");
    button.set_tooltip_text(Some(tip));
    ui::accessible_name(&button, tip);
    (button, icon)
}

/// The sender's icon: its desktop entry, then the notification's, then by name.
fn app_icon(app: &str, desktop: &str, icon: &str, size: i32) -> Option<Pixbuf> {
    let theme = gtk::IconTheme::default()?;
    let force = gtk::IconLookupFlags::FORCE_SIZE;
    let named = |name: &str| theme.has_icon(name).then(|| theme.load_icon(name, size, force).ok().flatten()).flatten();
    let entry = [desktop.to_string(), app.to_lowercase().replace(' ', "-")]
        .iter()
        .filter(|d| !d.is_empty())
        .find_map(|d| gio::DesktopAppInfo::new(&format!("{}.desktop", d.trim_end_matches(".desktop")))?.icon());
    if let Some(gicon) = entry {
        if let Some(file) = gicon.downcast_ref::<gio::FileIcon>() {
            if let Some(path) = file.file().path() {
                if let Ok(pix) = Pixbuf::from_file_at_size(path, size, size) {
                    return Some(pix);
                }
            }
        }
        if let Some(found) = theme.lookup_by_gicon(&gicon, size, force).and_then(|info| info.load_icon().ok()) {
            return Some(found);
        }
    }
    let icon = icon.trim_start_matches("file://");
    if Path::new(icon).is_absolute() && Path::new(icon).exists() {
        return Pixbuf::from_file_at_size(icon, size, size).ok();
    }
    Some(icon).filter(|i| !i.is_empty()).and_then(named).or_else(|| named(&app.to_lowercase()))
}

/// A one-colour icon in the theme's text colour.
fn plain_icon(name: &str, colors: &BTreeMap<String, String>, scale: i32) -> Option<gtk::Image> {
    const SIZE: i32 = 18;
    let surface = symbols::surface(name, SIZE, colors, "fg", scale).or_else(|| {
        let (r, g, b) = theme::rgb(colors, "fg");
        let info = gtk::IconTheme::default()?.lookup_icon_for_scale(name, SIZE, scale, gtk::IconLookupFlags::FORCE_SIZE)?;
        let (picture, _) = info.load_symbolic(&gtk::gdk::RGBA::new(r, g, b, 1.0), None, None, None).ok()?;
        picture.create_surface(scale, None::<&gtk::gdk::Window>)
    })?;
    Some(gtk::Image::from_surface(Some(&surface)))
}

struct View {
    handle: Handle,
    window_box: gtk::Box,
    last_window: RefCell<Option<Window>>,
    mute: gtk::Button,
    mute_icon: gtk::Label,
    count: gtk::Label,
    clear: gtk::Button,
    list: gtk::Box,
    expanded: RefCell<HashSet<String>>,
    queued: Cell<bool>,
}

impl View {
    /// Rebuilding destroys the button that was clicked: do it once that is over.
    fn reload_later(self: &Rc<Self>) {
        if self.queued.replace(true) {
            return;
        }
        let view = self.clone();
        glib::idle_add_local_once(move || {
            view.queued.set(false);
            if view.handle.is_open() {
                view.reload();
            }
        });
    }

    fn reload_window(&self) {
        ui::empty(&self.window_box);
        if let Some(found) = focused_window() {
            self.last_window.replace(Some(found));
        }
        let window = self.last_window.borrow();
        let Some(w) = window.as_ref() else {
            self.window_box.pack_start(&label("Desktop", &["win-title"], 0.0), true, true, 0);
            return self.window_box.show_all();
        };
        if let Some(pix) = app_icon(&w.app, &w.app, "", 20) {
            self.window_box.pack_start(&gtk::Image::from_pixbuf(Some(&pix)), false, false, 0);
        }
        let title = label(if w.title.is_empty() { &w.app } else { &w.title }, &["win-title"], 0.0);
        self.window_box.pack_start(&title, true, true, 0);
        if !w.workspace.is_empty() {
            let place = label(&format!("Workspace {}", w.workspace), &["win-place"], 1.0);
            self.window_box.pack_end(&place, false, false, 0);
        }
        // the details for those who want them
        let floating = if w.floating { " · floating" } else { "" };
        self.window_box.set_tooltip_text(Some(&format!("{}\n{} · {}{floating}", w.title, w.app, w.details)));
        self.window_box.show_all();
    }

    fn reload(self: &Rc<Self>) {
        self.reload_window();
        let (ok, volume) = util::run(&["wpctl", "get-volume", "@DEFAULT_AUDIO_SINK@"], Duration::from_millis(1500));
        let muted = ok && volume.contains("[MUTED]");
        set_class(&self.mute, "active", muted);
        self.mute_icon.set_text(if muted { "\u{F075F}" } else { "\u{F057E}" });
        let tip = if muted { "Turn the sound on" } else { "Turn the sound off" };
        self.mute.set_tooltip_text(Some(tip));
        ui::accessible_name(&self.mute, tip);

        let cleared = Cleared::load();
        let read = |command: &str, unread: bool| -> Vec<Note> {
            let list = parse_list(&mako(&[command, "-j"]).unwrap_or_default());
            list.iter().map(|i| note(i, unread)).filter(|n| cleared.keeps(n)).collect()
        };
        let mut notes = read("list", true);
        notes.extend(read("history", false).into_iter().take(HISTORY));
        self.count.set_text(&notes.len().to_string());
        self.count.set_visible(!notes.is_empty());
        self.clear.set_visible(!notes.is_empty());
        ui::empty(&self.list);
        if notes.is_empty() {
            let empty = boxed(gtk::Orientation::Vertical, 4, &["notif-empty-box"]);
            for (text, class) in [
                ("\u{F009A}", "notif-empty-icon"),
                ("All caught up", "notif-empty"),
                ("New notifications will appear here", "notif-empty-sub"),
            ] {
                empty.pack_start(&label(text, &[class], 0.5), false, false, 0);
            }
            self.list.pack_start(&empty, false, false, 0);
        }
        let colors = theme::tokens();
        for group in groups(notes) {
            self.list.pack_start(&self.group(&group, &colors), false, false, 0);
        }
        self.list.show_all();
    }

    fn group(self: &Rc<Self>, g: &Group, colors: &BTreeMap<String, String>) -> gtk::Box {
        use gtk::Orientation::{Horizontal, Vertical};
        let clusters = clusters(&g.notes);
        let can_expand = clusters.len() > 1;
        let first = &g.notes[0];
        let several_apps = g.apps.len() > 1;
        let title = g.family.filter(|_| several_apps).unwrap_or(&first.app);
        let expanded = can_expand && self.expanded.borrow().contains(&g.key);
        let unread = clusters.iter().any(|c| c.unread);

        let outer = boxed(Vertical, 0, &["notif-stack-wrap"]);
        let stack = boxed(Horizontal, 12, &["notif-group"]);
        set_class(&stack, "unread", unread);
        set_class(&stack, "critical", g.notes.iter().any(|n| n.critical && n.unread));
        let scale = self.window_box.scale_factor().max(1);
        let plain = first.command_status().map(|_| "utilities-terminal-symbolic").or_else(|| {
            // a one-colour icon would stay black on a dark theme
            first.icon.ends_with("-symbolic").then_some(first.icon.as_str())
        });
        let icon: gtk::Widget = if let Some(image) = plain.and_then(|name| plain_icon(name, colors, scale)) {
            image.style_context().add_class("notif-app-fallback");
            image.upcast()
        } else if let Some(icon) = app_icon(&first.app, &first.desktop, &first.icon, ICON) {
            gtk::Image::from_pixbuf(Some(&icon)).upcast()
        } else {
            let letter: String = title.chars().take(1).flat_map(char::to_uppercase).collect();
            label(&letter, &["notif-app-fallback"], 0.5).upcast()
        };
        icon.set_valign(gtk::Align::Start);
        icon.set_size_request(ICON, ICON);
        stack.pack_start(&icon, false, false, 0);
        let column = boxed(Vertical, 2, &[]);
        let head = boxed(Horizontal, 7, &["notif-group-head"]);
        if unread {
            let dot = boxed(Horizontal, 0, &["notif-dot"]);
            dot.set_valign(gtk::Align::Center);
            head.pack_start(&dot, false, false, 0);
        }
        head.pack_start(&label(title, &["notif-app"], 0.0), false, false, 0);
        if let Some(ago) = arrivals::ago(first.id).filter(|_| !expanded) {
            head.pack_start(&label(&ago, &["notif-time"], 0.0), false, false, 0);
        }
        let total = g.notes.len();
        if can_expand {
            let tip = if expanded { "Collapse stack".to_string() } else { format!("Expand {total} notifications") };
            let (view, key) = (Rc::downgrade(self), g.key.clone());
            let toggle = move || {
                let Some(view) = view.upgrade() else { return };
                let mut open = view.expanded.borrow_mut();
                if !open.remove(&key) {
                    open.insert(key.clone());
                }
                drop(open);
                view.reload_later();
            };
            let glyph = format!("{total} {}", if expanded { "▴" } else { "▾" });
            let button = icon_button(&glyph, &tip, &["notif-badge-btn"], toggle);
            set_class(&button, "unread", unread);
            head.pack_start(&button, false, false, 0);
        }
        head.pack_start(&boxed(Horizontal, 0, &[]), true, true, 0);
        let ids = g.notes.iter().map(|n| (n.id, n.unread)).collect();
        let tip = if total == 1 { format!("Dismiss {title} notification") } else { format!("Dismiss all from {title}") };
        head.pack_start(&self.dismiss_button(&tip, ids), false, false, 0);
        column.pack_start(&head, false, false, 0);

        let shown = if expanded { clusters.len() } else { 1 };
        for cluster in clusters.iter().take(shown) {
            let app = &cluster.note.app;
            let source = (several_apps && app.to_lowercase() != title.to_lowercase()).then_some(app.as_str());
            column.pack_start(&self.item(cluster, source, expanded, colors), false, false, 0);
        }
        stack.pack_start(&column, true, true, 0);
        outer.pack_start(&stack, false, false, 0);
        if can_expand && !expanded {
            // the edge of the next card beneath
            let layer = boxed(Horizontal, 0, &["notif-stack-layer"]);
            layer.set_size_request(-1, 5);
            outer.pack_start(&layer, false, false, 0);
        }
        outer
    }

    fn item(self: &Rc<Self>, cluster: &Cluster, source: Option<&str>, show_dismiss: bool, colors: &BTreeMap<String, String>) -> gtk::Box {
        use gtk::Orientation::{Horizontal, Vertical};
        let note = &cluster.note;
        let row = boxed(Horizontal, 0, &["notif-item"]);

        let open = gtk::Button::new();
        open.style_context().add_class("notif-open-btn");
        let status = note.command_status();
        let summary = status.map_or(note.summary.as_str(), |(title, _)| title);
        let long = summary.chars().count() + note.body.chars().count() > 120;
        let tip = if long { format!("{summary}\n\n{}", note.body) } else { format!("Go to {}", note.app) };
        open.set_tooltip_text(Some(tip.trim()));
        let column = boxed(Vertical, 4, &[]);
        if !summary.is_empty() || source.is_some() {
            let line = boxed(Horizontal, 6, &[]);
            if let Some((_, failed)) = status {
                let (name, tone) = if failed { ("dialog-warning-symbolic", "amber") } else { ("dmon-check", "mint") };
                let scale = self.window_box.scale_factor().max(1);
                let image = symbols::image(name, 16, colors, tone, scale);
                image.set_valign(gtk::Align::Center);
                line.pack_start(&image, false, false, 0);
            }
            if !summary.is_empty() {
                line.pack_start(&wrapped(summary, "notif-summary", 2), true, true, 0);
            }
            if let Some(source) = source {
                line.pack_end(&label(source, &["notif-src-pill"], 0.0), false, false, 0);
            }
            if let Some(ago) = arrivals::ago(note.id).filter(|_| show_dismiss) {
                line.pack_end(&label(&ago, &["notif-time"], 0.0), false, false, 0);
            }
            column.pack_start(&line, false, false, 0);
        }
        if !note.body.is_empty() {
            let body = wrapped(&note.body, "notif-body", 3);
            set_class(&body, "notif-command", status.is_some());
            column.pack_start(&body, false, false, 0);
        }
        open.add(&column);
        let (handle, clicked) = (self.handle, note.clone());
        open.connect_clicked(move |_| {
            // leave the screen first, so the focus change lands on the window
            let note = clicked.clone();
            glib::idle_add_local_once(move || {
                handle.close();
                glib::idle_add_local_once(move || go_to(&note));
            });
        });
        let inner = boxed(Vertical, 6, &[]);
        inner.pack_start(&open, false, false, 0);
        // only a live notification's actions can still be invoked
        if let (true, Some(id), false) = (note.unread, note.id, note.actions.is_empty()) {
            let bar = boxed(Horizontal, 6, &[]);
            for (action, title) in &note.actions {
                let button = gtk::Button::with_label(title);
                button.style_context().add_class("notif-action");
                let action = action.clone();
                button.connect_clicked(move |_| {
                    mako(&["invoke", "-n", &id.to_string(), &action]);
                    ui::close_later(handle);
                });
                bar.pack_start(&button, false, false, 0);
            }
            inner.pack_start(&bar, false, false, 0);
        }
        row.pack_start(&inner, true, true, 0);
        if show_dismiss && cluster.ids.iter().any(|(id, _)| id.is_some()) {
            let button = self.dismiss_button("Dismiss this notification", cluster.ids.clone());
            button.set_valign(gtk::Align::Start);
            row.pack_start(&button, false, false, 0);
        }
        row
    }

    fn dismiss_button(self: &Rc<Self>, tip: &str, ids: Ids) -> gtk::Button {
        let view = Rc::downgrade(self);
        icon_button("×", tip, &["notif-close", "notif-dismiss"], move || {
            let mut cleared = Cleared::load();
            for (id, unread) in &ids {
                let Some(id) = id else { continue };
                if *unread {
                    mako(&["dismiss", "-n", &id.to_string()]);
                }
                cleared.ids.insert(*id);
            }
            cleared.save();
            if let Some(view) = view.upgrade() {
                view.reload_later();
            }
        })
    }

    fn clear_all(self: &Rc<Self>) {
        mako(&["dismiss", "--all"]);
        let lists = ["list", "history"].map(|c| parse_list(&mako(&[c, "-j"]).unwrap_or_default()));
        let newest = lists.iter().flatten().filter_map(|i| note(i, false).id).max().unwrap_or(0);
        let before = Cleared::load().before.max(newest);
        Cleared { ids: BTreeSet::new(), before }.save();
        self.reload_later();
    }
}

/// Close first: the command may open another popup, which must find no PID file.
fn close_then(handle: Handle, command: Vec<String>) {
    glib::idle_add_local_once(move || {
        handle.close();
        ui::spawn(&command.iter().map(String::as_str).collect::<Vec<_>>());
    });
}

pub fn build(handle: Handle) -> Popup {
    use gtk::Orientation::{Horizontal, Vertical};
    let window = ui::overlay("wifi-popup", "notifications", KeyboardMode::OnDemand);
    window.style_context().add_class("wifi-popup");
    let root = boxed(Vertical, 0, &["wifi-popup-panel", "notif-panel"]);
    root.set_halign(gtk::Align::Center);
    root.set_valign(gtk::Align::Start);
    root.set_margin_end(56);
    window.add(&root);
    let window_box = boxed(Horizontal, 10, &["win-section"]);
    root.pack_start(&window_box, false, false, 0);

    // ---- quick actions ----
    let quick = boxed(Horizontal, 6, &["notif-quick"]);
    quick.set_homogeneous(true);
    let dmon = glib::find_program_in_path("dmon").unwrap_or_else(|| util::home().join(".local/bin/dmon"));
    let popup = util::config_home().join("sway/waybar/scripts/popup.sh").to_string_lossy().into_owned();
    let runs = |glyph: &str, caption: &str, tip: &str, command: Vec<String>| {
        let (button, _) = quick_button(glyph, caption, tip);
        button.connect_clicked(move |_| close_then(handle, command.clone()));
        quick.pack_start(&button, true, true, 0);
        button
    };
    runs("\u{F033E}", "Lock", "Lock the screen", vec![dmon.to_string_lossy().into_owned(), "lock".into()]);
    let (mute, mute_icon) = quick_button("\u{F057E}", "Sound", "Turn the sound off");
    quick.pack_start(&mute, true, true, 0);
    runs("\u{F05A9}", "Wi-Fi", "Wi-Fi networks", vec![popup.clone(), "wifi".into()]);
    runs("\u{F00AF}", "Bluetooth", "Bluetooth devices", vec![popup.clone(), "bluetooth".into()]);
    runs("\u{F0425}", "Power", "Power menu", vec![popup, "power".into()]).style_context().add_class("danger");
    root.pack_start(&quick, false, false, 0);

    // ---- the list ----
    let head = boxed(Horizontal, 8, &["notif-head"]);
    head.pack_start(&label("Notifications", &["title"], 0.0), false, false, 0);
    let count = label("", &["notif-count-pill"], 0.5);
    count.set_valign(gtk::Align::Center);
    head.pack_start(&count, false, false, 0);
    let quiet = label("", &["notif-quiet"], 0.0);
    head.pack_start(&quiet, false, false, 0);
    let settings = icon_button("\u{F0493}", "Notification settings", &["notif-icon-btn"], move || {
        ui::open_popup_from(handle, &["hub", "--settings", "notifications"]);
    });
    head.pack_end(&settings, false, false, 0);
    head.pack_end(&crate::notification_mute::bell(&quiet), false, false, 0);
    let clear = gtk::Button::with_label("Clear all");
    ui::accessible_name(&clear, "Clear all notifications");
    clear.style_context().add_class("notif-clear");
    head.pack_end(&clear, false, false, 0);
    for hidden in [quiet.upcast_ref::<gtk::Widget>(), count.upcast_ref(), clear.upcast_ref()] {
        hidden.set_no_show_all(true);
    }
    if let Some(child) = clear.child() {
        child.show();
    }
    root.pack_start(&head, false, false, 0);
    let scroll = gtk::ScrolledWindow::new(None::<&gtk::Adjustment>, None::<&gtk::Adjustment>);
    scroll.set_policy(gtk::PolicyType::Never, gtk::PolicyType::Automatic);
    let screen = anchor::active_output().and_then(|o| o["rect"]["height"].as_i64()).unwrap_or(1080) as i32;
    scroll.set_max_content_height((screen * 45 / 100).clamp(240, 640));
    scroll.set_propagate_natural_height(true);
    let list = boxed(Vertical, 0, &["notif-list"]);
    scroll.add(&list);
    root.pack_start(&scroll, true, true, 0);

    // ---- media, hidden with its separator while nothing plays ----
    let separator = gtk::Separator::new(Horizontal);
    separator.style_context().add_class("notif-sep");
    separator.set_no_show_all(true);
    let follows = separator.clone();
    let island = Island::new(handle, true, move |visible| follows.set_visible(visible));
    island.widget.set_margin_start(12);
    island.widget.set_margin_end(12);
    island.widget.set_margin_top(6);
    island.widget.set_margin_bottom(2);
    root.pack_start(&island.widget, false, false, 0);
    root.pack_start(&separator, false, false, 0);

    let view = Rc::new(View {
        handle,
        window_box,
        last_window: RefCell::default(),
        mute: mute.clone(),
        mute_icon,
        count,
        clear: clear.clone(),
        list,
        expanded: RefCell::default(),
        queued: Cell::new(false),
    });
    let v = view.clone();
    mute.connect_clicked(move |_| {
        util::run(&["wpctl", "set-mute", "@DEFAULT_AUDIO_SINK@", "toggle"], Duration::from_millis(1500));
        v.reload_later();
    });
    let v = view.clone();
    clear.connect_clicked(move |_| v.clear_all());
    ui::close_on_outside_click(&window, &root, handle);
    window.connect_key_press_event(move |_, event| {
        if event.keyval() != key::Escape {
            return glib::Propagation::Proceed;
        }
        ui::close_later(handle);
        glib::Propagation::Stop
    });
    view.reload();
    let v = Rc::downgrade(&view);
    arrivals::follow(Some(Box::new(move || {
        if let Some(view) = v.upgrade() {
            view.reload_later();
        }
    })));

    let (shown, media) = (window.clone(), island.clone());
    Popup {
        window,
        show: Box::new(move || {
            motion::show_below_bar(&shown, &root);
            shown.set_focus(None::<&gtk::Widget>); // no frame before Tab is used
            media.refresh();
        }),
        cleanup: Box::new(move || {
            arrivals::follow(None);
            island.stop();
        }),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sent(app: &str, desktop: &str, summary: &str) -> Note {
        note(&json!({"id": 1, "app_name": app, "desktop_entry": desktop, "summary": summary}), true)
    }

    #[test]
    fn recognizes_current_and_legacy_terminal_statuses() {
        for (input, expected, failed) in [
            ("✗ Exit 1 · 12s", "Exit 1 · 12s", true),
            ("Exit 127 · 12s", "Exit 127 · 12s", true),
            ("✓ Done · 12s", "Done · 12s", false),
            ("Done · 12s", "Done · 12s", false),
        ] {
            assert_eq!(sent("zsh", "", input).command_status(), Some((expected, failed)));
            assert_eq!(sent("other", "", input).command_status(), None);
        }
        assert_eq!(sent("zsh", "", "✗ Exit without saving").command_status(), None);
    }

    #[test]
    fn reads_every_makoctl_shape() {
        for text in [r#"[{"id":1}]"#, r#"[[{"id":1}]]"#, r#"{"data":[{"id":1}]}"#, r#"{"data":[[{"id":1}]]}"#] {
            assert_eq!(parse_list(text), [json!({"id": 1})], "{text}");
        }
        assert!(parse_list("").is_empty() && parse_list("{}").is_empty());
        let n = note(&json!({"id": {"type": "u", "data": 7}, "app-name": "X", "urgency": 2,
            "actions": {"default": "Open", "reply": "Reply"}}), true);
        assert_eq!((n.id, n.app.as_str(), n.critical), (Some(7), "X", true));
        assert_eq!(n.actions, [("reply".to_string(), "Reply".to_string())]);
    }

    #[test]
    fn similar_apps_share_a_stack() {
        let key = |n: Note| group_of(&n).0;
        assert_eq!(key(sent("Firefox", "org.mozilla.firefox", "")), "family:browsers");
        assert_eq!(key(sent("notify-send", "", "Wifi lost")), "family:system");
        assert_eq!(key(sent("notify-send", "", "Claude is done")), "family:terminals");
        assert_eq!(key(sent("My Tool", "", "")), "app:my-tool");
        let same = [sent("A", "", "Build  done"), sent("A", "", "build done"), sent("A", "", "Other")];
        assert_eq!(clusters(&same).iter().map(|c| c.ids.len()).collect::<Vec<_>>(), [2, 1]);
    }

    #[test]
    fn the_best_window_is_the_sender() {
        let tokens = ["firefox".to_string()];
        assert!(fit(&tokens, "", "firefox", "docs") > fit(&tokens, "", "kitty", "firefox"));
        assert_eq!(fit(&tokens, "", "kitty", "shell"), 0);
    }
}
