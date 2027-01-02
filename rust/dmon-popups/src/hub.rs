//! Dmon Command Hub: search, pinned apps, recent files, system load and settings.
use crate::host::{self, Handle, Popup};
use crate::search::{self, IndexedItem, Item, normalized};
use crate::theme::{self, rgb};
use crate::ui::{self, Card, boxed, empty, set_class};
use crate::{anchor, desktop_widgets, hub_workspaces, launch, motion, symbols, util};
use cairo::{Filter, Format, ImageSurface};
use gtk::gdk::{self, keys::constants as key, prelude::*};
use gtk::gdk_pixbuf::{InterpType, Pixbuf};
use gtk::gio::{self, SubprocessFlags};
use gtk::glib;
use gtk::prelude::*;
use gtk_layer_shell::{KeyboardMode, Layer, LayerShell};
use serde_json::{Value, json};
use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;
use std::ffi::OsStr;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

const RADIUS: f64 = 28.0;
const PANEL: (i32, i32) = (968, 724);
const PIN_COLUMNS: usize = 6;
const PINNABLE_TOOLS: [&str; 3] = ["@settings", "@themes", "@monitor"];
const SLEEP_TOOL: &str = "@suspend";
const HUB_SEARCH: &str = "Search apps, files, settings, commands…";

/// Shorter names for the tiles of the home page.
const PIN_NAMES: [(&str, &str); 9] = [
    ("kitty.desktop", "Terminal"), ("thunar.desktop", "Files"), ("firefox.desktop", "Firefox"),
    ("nvim.desktop", "Neovim"), ("@settings", "Settings"), ("@themes", "Themes"), ("@monitor", "Monitor"),
    ("@wallpaper", "Wallpapers"), ("onlyoffice-desktopeditors.desktop", "ONLYOFFICE"),
];
/// Themed icon names. A name ending in .svg may be replaced by a file in the user's icon folder.
const PIN_ICONS: [(&str, &str); 4] = [
    ("kitty.desktop", "dmon-kitty.svg"),
    ("@settings", "dmon-settings.svg"),
    ("@themes", "preferences-desktop-theme"),
    ("@monitor", "utilities-system-monitor"),
];
const SECTIONS: [(&str, &str, &str); 6] = [
    ("home", "Apps", "view-grid-symbolic"), ("recent", "Recent", "dmon-clock"), ("files", "Files", "folder-symbolic"),
    ("system", "System", "dmon-layers"), ("workspaces", "Workspaces", "dmon-screen"),
    ("preferences", "Settings", "preferences-desktop-symbolic"),
];

/// id, title, description, symbol, tone, search words
type Tool = (&'static str, &'static str, &'static str, &'static str, &'static str, &'static str);
const POWER: [Tool; 5] = [
    ("@lock", "Lock", "Secure this session", "system-lock-screen-symbolic", "", "screen"),
    (SLEEP_TOOL, "Sleep", "Turn off the display, suspend, and wake to the lock screen", "weather-clear-night-symbolic", "", "lock screen suspend"),
    ("@logout", "Logout", "Log out of Dmon Desktop", "system-log-out-symbolic", "", "sign out exit"),
    ("@restart", "Restart", "Reboot the computer", "system-reboot-symbolic", "", "reboot"),
    ("@shutdown", "Shutdown", "Power off the computer", "system-shutdown-symbolic", "danger", "power off"),
];
const QUICK: [Tool; 8] = [
    ("@themes", "Themes", "Change the desktop palette", "applications-graphics-symbolic", "violet", "appearance"),
    ("@wallpaper", "Wallpapers", "Choose a desktop background", "image-x-generic-symbolic", "blue", "wallpaper"),
    ("@shortcuts", "Keybindings", "Search every Dmon shortcut", "input-keyboard-symbolic", "lime", "keyboard shortcuts"),
    ("@shield", "Dmon Shield", "Firewall, security updates and open ports", "security-high-symbolic", "mint",
        "security firewall ports updates protect"),
    ("@focus", "Focus mode", "Timer, muted notifications and blocked websites", "alarm-symbolic", "violet",
        "timer pomodoro study block sites distraction concentrate"),
    ("@textgrab", "Text grab", "Copy or translate text from anywhere on the screen", "edit-select-all-symbolic", "blue",
        "ocr copy translate screen read"),
    ("@account", "Google account", "Calendar, meetings, tasks, mail, YouTube, Drive", "dmon-clock", "blue",
        "gmail sign in calendar events meet tasks contacts youtube drive photos"),
    ("@about", "About Dmon", "Desktop and system information", "dialog-information-symbolic", "lime",
        "version system information"),
];
const INTERNAL: [Tool; 6] = [
    ("@settings", "Settings", "Dmon desktop preferences", "preferences-desktop-symbolic", "lime", "settings preferences"),
    ("@panel-style", "Toggle liquid panels", "Switch between liquid glass and classic Waybar", "applications-graphics-symbolic", "violet",
        "liquid glass classic waybar panel style"),
    ("@pins", "Edit pinned apps", "Add, remove or reorder apps", "view-grid-symbolic", "lime", "favorites recent"),
    ("@monitor", "System monitor", "Open btop", "utilities-system-monitor-symbolic", "mint", "cpu ram memory"),
    ("@autolock", "Toggle auto-lock", "Enable or disable automatic screen lock", "changes-prevent-symbolic", "lime",
        "idle screen lock"),
    ("@screenshot-sound", "Screenshot sound", "Toggle camera shutter sound", "camera-photo-symbolic", "blue",
        "capture photo click shutter audio"),
];
const SETTINGS: [Tool; 12] = [
    ("@desktop-widgets", "Desktop widgets", "Media, weather, activity, clock, calendar and system rings", "dmon-screen", "lime", "desktop widget clock calendar system weather media activity wallpaper"),
    ("@wifi-settings", "Wi-Fi", "Join networks and manage connections", "network-wireless-symbolic", "blue", "wifi network settings"),
    ("@hotspot-settings", "Hotspot", "Sharing, password and connected devices", "network-wireless-hotspot-symbolic", "lime", "hotspot wifi settings"),
    ("@sound-settings", "Sound", "Output, category volumes and capture", "audio-volume-high-symbolic", "violet", "audio volume settings"),
    ("@notification-settings", "Notifications", "Control when notifications appear", "preferences-system-notifications-symbolic", "blue", "notifications mute settings"),
    ("@exam-settings", "Focus & exam mode", "Focus timer, and exams without interruptions", "alarm-symbolic", "lime",
        "exam test focus timer settings fullscreen interruptions"),
    ("@tool-record", "Screen recorder", "Record the screen, an area or one window", "media-record-symbolic", "violet",
        "record video capture screencast microphone sound"),
    ("@tool-phone", "Phone", "Pair a phone, send files and the clipboard", "phone-symbolic", "blue",
        "kde connect android iphone pair share files clipboard ring battery"),
    ("@tool-screens", "Screens", "Arrange monitors; each set is remembered", "video-display-symbolic", "lime",
        "display monitor dock resolution scale rotate external"),
    ("@tool-restore", "Restore points", "Go back to before an update", "document-open-recent-symbolic", "mint",
        "snapshot undo rollback update packages downgrade"),
    ("@tool-privacy", "App permissions", "Camera, microphone, network and files", "camera-web-symbolic", "blue",
        "privacy permissions camera microphone location flatpak"),
    ("@tool-access", "Accessibility", "Text and pointer size, magnifier, screen reader", "preferences-desktop-accessibility-symbolic", "lime",
        "a11y zoom magnifier larger text cursor orca reader animations"),
];

fn tools(list: &[Tool]) -> Vec<Item> {
    list.iter().map(|t| Item::new(t.0, t.1, t.2, t.3, t.4, t.5)).collect()
}

/// (name, symbol, text the opened window must match or what is being done)
type Toast<'a> = (&'a str, &'a str, &'a str);

// ---- small widgets ------------------------------------------------------------

pub fn row_box(spacing: i32, class: &str) -> gtk::Box {
    boxed(gtk::Orientation::Horizontal, spacing, if class.is_empty() { &[] } else { std::slice::from_ref(&class) })
}

pub fn column(spacing: i32, class: &str) -> gtk::Box {
    boxed(gtk::Orientation::Vertical, spacing, if class.is_empty() { &[] } else { std::slice::from_ref(&class) })
}

pub fn text(content: &str, class: &str) -> gtk::Label {
    ui::text(content, if class.is_empty() { &[] } else { std::slice::from_ref(&class) }, 0.0, None)
}

pub fn centered(content: &str, class: &str) -> gtk::Label {
    let l = text(content, class);
    l.set_xalign(0.5);
    l
}

/// Text that takes the width it is given instead of asking for its own.
pub fn flexible(content: &str, class: &str) -> gtk::Label {
    let l = text(content, class);
    l.set_max_width_chars(1);
    l.set_hexpand(true);
    l
}

pub fn middle<W: IsA<gtk::Widget>>(widget: W) -> W {
    widget.set_valign(gtk::Align::Center);
    widget
}

fn surface_bytes(surface: ImageSurface) -> Option<(Vec<u8>, i32, i32, i32)> {
    let (w, h, stride) = (surface.width(), surface.height(), surface.stride());
    let mut surface = surface;
    let data = surface.data().ok()?.to_vec();
    Some((data, w, h, stride))
}

// ---- data -----------------------------------------------------------------------

fn load_json(path: &Path) -> Value {
    let value = std::fs::read_to_string(path).ok().and_then(|t| serde_json::from_str::<Value>(&t).ok());
    value.filter(Value::is_object).unwrap_or_else(|| json!({}))
}

fn ids(value: &Value) -> Vec<String> {
    let mut found: Vec<String> = Vec::new();
    for id in value.as_array().into_iter().flatten().filter_map(Value::as_str) {
        if !found.iter().any(|f| f == id) {
            found.push(id.into());
        }
    }
    found
}

/// What the user pinned, in `hub.json`, and the apps opened last.
struct Preferences {
    pins: Vec<String>,
    show_recent: bool,
    confirm_power: bool,
    recent: Vec<String>,
}

impl Preferences {
    fn path() -> PathBuf {
        util::config_home().join("dmon/hub.json")
    }

    fn recent_path() -> PathBuf {
        let state = util::env_path("XDG_STATE_HOME").unwrap_or_else(|| util::home().join(".local/state"));
        state.join("dmon/hub-recent.json")
    }

    fn load(defaults: Vec<String>) -> Self {
        let stored = load_json(&Self::path());
        let show_recent = stored["show_recent"] == true;
        let mut recent = if show_recent { ids(&load_json(&Self::recent_path())["recent"]) } else { Vec::new() };
        recent.truncate(12);
        Self {
            pins: stored.get("pins").map_or(defaults, ids),
            show_recent,
            confirm_power: stored["confirm_power"] != false,
            recent,
        }
    }

    fn write(path: &Path, value: &Value) -> Result<(), String> {
        let text = serde_json::to_string_pretty(value).map_err(|e| e.to_string())?;
        util::write_atomic(path, format!("{text}\n").as_bytes()).map_err(|e| e.to_string())
    }

    fn save(&mut self, pins: Vec<String>, show_recent: bool) -> Result<(), String> {
        let value = json!({"pins": pins, "show_recent": show_recent, "confirm_power": self.confirm_power});
        Self::write(&Self::path(), &value)?;
        (self.pins, self.show_recent) = (pins, show_recent);
        Ok(())
    }

    fn remember(&mut self, id: &str) -> Result<(), String> {
        if !self.show_recent {
            return Ok(());
        }
        let mut recent = vec![id.to_string()];
        recent.extend(self.recent.iter().filter(|r| *r != id).take(11).cloned());
        Self::write(&Self::recent_path(), &json!({"recent": recent}))?;
        self.recent = recent;
        Ok(())
    }
}

fn hex_rgb(hex: &str) -> Option<(u8, u8, u8)> {
    let h = hex.strip_prefix('#')?;
    if h.len() != 6 {
        return None;
    }
    Some((
        u8::from_str_radix(&h[0..2], 16).ok()?,
        u8::from_str_radix(&h[2..4], 16).ok()?,
        u8::from_str_radix(&h[4..6], 16).ok()?,
    ))
}

/// Render the lion mark and recolour only its lime border/highlight pixels to `accent`,
/// preserving pixel luminance and alpha so the silver/black artwork stays crisp.
fn tinted_mark_surface(svg: &str, size: i32, scale: i32, (ar, ag, ab): (u8, u8, u8)) -> Option<cairo::Surface> {
    use gtk::gdk_pixbuf::{Colorspace, Pixbuf, PixbufLoader};
    let loader = PixbufLoader::with_type("svg").ok()?;
    loader.set_size(size * scale, size * scale);
    let written = loader.write(svg.as_bytes());
    loader.close().ok()?;
    written.ok()?;
    let pb = loader.pixbuf()?.add_alpha(false, 0, 0, 0).ok()?;
    let (w, h, stride) = (pb.width() as usize, pb.height() as usize, pb.rowstride() as usize);
    let src = pb.read_pixel_bytes();
    let max_a = ar.max(ag).max(ab).max(1) as f64;
    let mut out = vec![0u8; w * h * 4];
    for y in 0..h {
        for x in 0..w {
            let si = y * stride + x * 4;
            let di = (y * w + x) * 4;
            let [r, g, b, a] = [src[si], src[si + 1], src[si + 2], src[si + 3]];
            out[di + 3] = a;
            let (rf, gf, bf) = (r as f64, g as f64, b as f64);
            // Match the lion's yellow-green border/eye/mouth glow (high R & G over B).
            let chroma = rf.min(gf) - bf;
            if a > 8 && chroma > 12.0 && gf >= rf - 25.0 {
                let strength = ((chroma - 12.0) / 55.0).clamp(0.0, 1.0);
                let lum = (0.299 * rf + 0.587 * gf + 0.114 * bf).clamp(0.0, 255.0);
                let gain = lum / max_a;
                let tr = (ar as f64 * gain).clamp(0.0, 255.0);
                let tg = (ag as f64 * gain).clamp(0.0, 255.0);
                let tb = (ab as f64 * gain).clamp(0.0, 255.0);
                out[di] = (rf + (tr - rf) * strength).round() as u8;
                out[di + 1] = (gf + (tg - gf) * strength).round() as u8;
                out[di + 2] = (bf + (tb - bf) * strength).round() as u8;
            } else {
                out[di] = r;
                out[di + 1] = g;
                out[di + 2] = b;
            }
        }
    }
    let tinted = Pixbuf::from_bytes(&glib::Bytes::from_owned(out), Colorspace::Rgb, true, 8, w as i32, h as i32, (w * 4) as i32);
    tinted.create_surface(scale, None::<&gdk::Window>)
}

#[derive(Clone, PartialEq)]
pub struct Palette {
    id: String,
    name: String,
    light: bool,
    pub colors: BTreeMap<String, String>,
}

impl Palette {
    /// The active theme, or None while its file is missing or half written.
    fn read() -> Option<Self> {
        let data = load_json(&theme::tokens_path());
        let given = data["colors"].as_object()?;
        let mode = data["mode"].as_str().filter(|m| ["light", "dark"].contains(m))?;
        let valid = |c: &&str| c.len() == 7 && c.starts_with('#') && c[1..].bytes().all(|b| b.is_ascii_hexdigit());
        let mut colors = theme::void();
        for (name, color) in &mut colors {
            if let Some(c) = given.get(name).and_then(Value::as_str).filter(valid) {
                *color = c.into();
            }
        }
        theme::light_icons(&mut colors, &data);
        let text = |k: &str, default: &str| data[k].as_str().unwrap_or(default).to_string();
        Some(Self { id: text("id", "void"), name: text("name", "Dmon Void"), light: mode == "light", colors })
    }

    fn void() -> Self {
        Self { id: "void".into(), name: "Dmon Void".into(), light: false, colors: theme::void() }
    }

    fn sheet(&self) -> String {
        let border = if self.id == "void" { "#303740" } else { "mix(@border,@faint,0.18)" };
        theme::css("hub", &format!("@define-color hub_border {border};\n"), &self.colors)
    }
}

pub fn data_dir() -> PathBuf {
    let shared = || util::data_home().join("dmon");
    util::env_path("DMON_DATA")
        .or_else(|| {
            // the configuration may be a link into a checkout of the repository
            let repo = std::fs::canonicalize(host::popup_dir("hub")).ok()?.parent()?.parent()?.to_path_buf();
            repo.join("branding/themes").is_dir().then_some(repo)
        })
        .unwrap_or_else(shared)
}

/// (busy, total) jiffies from the first line of /proc/stat.
pub(crate) fn cpu_times(stat: &str) -> Option<(u64, u64)> {
    let values: Vec<u64> = stat.lines().next()?.split_whitespace().skip(1).take(8).map_while(|v| v.parse().ok()).collect();
    let total: u64 = values.iter().sum();
    Some((total - values.get(3)? - values.get(4)?, total))
}

/// (used, total) bytes from /proc/meminfo.
pub(crate) fn memory(meminfo: &str) -> Option<(u64, u64)> {
    let field = |name: &str| -> Option<u64> {
        let line = meminfo.lines().find_map(|l| l.strip_prefix(name))?;
        Some(line.trim_start_matches(':').split_whitespace().next()?.parse::<u64>().ok()? * 1024)
    };
    let total = field("MemTotal")?;
    Some((total - field("MemAvailable")?, total))
}

fn disk(path: &Path) -> Option<(u64, u64)> {
    let path = std::ffi::CString::new(path.as_os_str().as_encoded_bytes()).ok()?;
    // SAFETY: statvfs only fills the zeroed struct we pass.
    let info = unsafe {
        let mut info: libc::statvfs = std::mem::zeroed();
        (libc::statvfs(path.as_ptr(), &mut info) == 0).then_some(info)?
    };
    Some(((info.f_blocks - info.f_bfree) * info.f_frsize, info.f_blocks * info.f_frsize))
}

fn age(when: SystemTime) -> String {
    let seconds = SystemTime::now().duration_since(when).map_or(0, |d| d.as_secs());
    match seconds {
        0..60 => "now".into(),
        60..3600 => format!("{} min ago", seconds / 60),
        3600..86400 => format!("{} h ago", seconds / 3600),
        _ => format!("{} d ago", seconds / 86400),
    }
}

type Recent = Vec<(PathBuf, SystemTime)>;

fn newest(paths: &[PathBuf], count: usize) -> Recent {
    let stamped = paths.iter().filter_map(|p| Some((p.clone(), p.metadata().ok()?.modified().ok()?)));
    let mut stamped: Recent = stamped.collect();
    stamped.sort_by(|a, b| (b.1, &b.0).cmp(&(a.1, &a.0)));
    stamped.truncate(count);
    stamped
}

/// The path with the home folder shown as `~`.
fn short(path: &Path) -> String {
    path.to_string_lossy().replacen(&*util::home().to_string_lossy(), "~", 1)
}

// ---- the blurred wallpaper behind the panel ---------------------------------------

/// Wallpaper, its modification time in ns, panel width and height, scale.
#[derive(Clone)]
struct FileEntry {
    path: PathBuf,
    name: String,
    name_norm: String,
    folder: String,
}

#[derive(Clone)]
struct AppCatalog {
    apps: BTreeMap<String, gio::DesktopAppInfo>,
    aliases: Vec<Item>,
    items: Vec<Item>,
    indexed_items: Vec<IndexedItem>,
}

fn load_catalog() -> AppCatalog {
    thread_local! {
        static CACHE: RefCell<Option<AppCatalog>> = const { RefCell::new(None) };
        static MONITOR: RefCell<Option<gio::AppInfoMonitor>> = const { RefCell::new(None) };
    }
    if MONITOR.with(|m| m.borrow().is_none()) {
        let monitor = gio::AppInfoMonitor::get();
        monitor.connect_changed(|_| {
            CACHE.with(|c| *c.borrow_mut() = None);
        });
        MONITOR.with(|m| *m.borrow_mut() = Some(monitor));
    }
    if let Some(cached) = CACHE.with(|c| c.borrow().clone()) {
        return cached;
    }
    let apps: BTreeMap<String, gio::DesktopAppInfo> = gio::AppInfo::all()
        .into_iter()
        .filter(|a| a.should_show())
        .filter_map(|a| Some((a.id().filter(|i| !i.is_empty())?.to_string(), a.downcast().ok()?)))
        .collect();
    let mut items: Vec<Item> = apps.iter().map(|(id, app)| ui::app_item(id, app.upcast_ref())).collect();
    items.extend([QUICK.as_slice(), &INTERNAL, &POWER, &SETTINGS].into_iter().flat_map(tools));
    let indexed_items: Vec<IndexedItem> = items.iter().cloned().map(IndexedItem::new).collect();
    let aliases = default_apps(&apps);
    let catalog = AppCatalog { apps, aliases, items, indexed_items };
    CACHE.with(|c| *c.borrow_mut() = Some(catalog.clone()));
    catalog
}

type BackdropKey = (PathBuf, u128, i32, i32, i32);

thread_local! {
    static CACHED_FILES: RefCell<Option<(Rc<Vec<FileEntry>>, Recent)>> = const { RefCell::new(None) };
    static CACHED_BACKDROP: RefCell<Option<(BackdropKey, ImageSurface)>> = const { RefCell::new(None) };
}

fn wallpaper_files() -> [PathBuf; 2] {
    let dir = util::config_home().join("sway/graphite");
    [dir.join("wallpaper.json"), dir.join("wallpaper.png")]
}

fn wallpaper() -> Option<PathBuf> {
    let [state, fallback] = wallpaper_files();
    let state = load_json(&state);
    let chosen = ["image", "path"].iter().filter_map(|k| state[*k].as_str()).map(PathBuf::from);
    chosen.chain([fallback]).find(|p| p.is_file())
}

fn load_cached(path: &Path) -> Option<ImageSurface> {
    ImageSurface::create_from_png(&mut std::fs::File::open(path).ok()?).ok()
}

/// Runs on a worker thread. The picture is kept for the next time it is needed.
fn blurred((path, modified, width, height, scale): &BackdropKey) -> Option<ImageSurface> {
    let (width, height, scale) = (*width, *height, *scale);
    let cache = util::env_path("XDG_CACHE_HOME").unwrap_or_else(|| util::home().join(".cache")).join("dmon-hub");
    let key = format!("{}:{modified}:{width}x{height}@{scale}", path.display());
    let key = glib::compute_checksum_for_bytes(glib::ChecksumType::Sha1, &glib::Bytes::from_owned(key.into_bytes()))?;
    let cached = cache.join(format!("bg-{}.png", &key[..16]));
    if let Some(found) = load_cached(&cached) {
        return Some(found);
    }

    // cover the panel's shape, then shrink twice: bilinear scaling back up is the blur
    let picture = Pixbuf::from_file_at_scale(path, 320, 320, true).ok()?;
    let (w, h) = (picture.width(), picture.height());
    let wanted = width as f64 / height.max(1) as f64;
    let cropped = if w as f64 / h.max(1) as f64 > wanted {
        let cw = ((h as f64 * wanted) as i32).max(1);
        picture.new_subpixbuf((w - cw) / 2, 0, cw, h)
    } else {
        let ch = ((w as f64 / wanted) as i32).max(1);
        picture.new_subpixbuf(0, (h - ch) / 2, w, ch)
    };
    let shrunk = |width_: i32, least: i32| {
        let height_ = (width_ as f64 * height as f64 / width.max(1) as f64).round_ties_even() as i32;
        (width_, height_.max(least))
    };
    let (first, second) = (shrunk(144, 24), shrunk(64, 16));
    let small = cropped
        .scale_simple(first.0, first.1, InterpType::Bilinear)?
        .scale_simple(second.0, second.1, InterpType::Bilinear)?;
    let surface = ImageSurface::create(Format::ARgb32, width * scale, height * scale).ok()?;
    let cr = cairo::Context::new(&surface).ok()?;
    cr.scale((width * scale) as f64 / second.0 as f64, (height * scale) as f64 / second.1 as f64);
    cr.set_source_pixbuf(&small, 0.0, 0.0);
    cr.source().set_filter(Filter::Bilinear);
    cr.paint().ok()?;
    drop(cr);

    let store = || -> std::io::Result<()> {
        std::fs::create_dir_all(&cache)?;
        let staged = cached.with_extension(format!("{}.tmp", std::process::id()));
        let written = surface.write_to_png(&mut std::fs::File::create(&staged)?);
        if written.is_err() || std::fs::rename(&staged, &cached).is_err() {
            return std::fs::remove_file(&staged);
        }
        for old in std::fs::read_dir(&cache)?.flatten() {
            let name = old.file_name().to_string_lossy().into_owned();
            if name.starts_with("bg-") && name.ends_with(".png") && old.path() != cached {
                std::fs::remove_file(old.path())?;
            }
        }
        Ok(())
    };
    let _ = store(); // only a cache
    Some(surface)
}

// ---- the hub ------------------------------------------------------------------------

struct Meter {
    value: gtk::Label,
    bar: gtk::DrawingArea,
    fraction: Rc<Cell<f64>>,
}

struct NavEntry {
    page: &'static str,
    button: gtk::Button,
    glyph: gtk::Box,
    symbol: &'static str,
}

type Symbol = (glib::WeakRef<gtk::Image>, String, i32, String);

pub struct Hub {
    pub handle: Handle,
    window: gtk::Window,
    pub scale: i32,
    output: Option<Value>,
    monitor: Option<gdk::Monitor>,
    pub panel_width: i32,
    panel_height: i32,
    apps: BTreeMap<String, gio::DesktopAppInfo>,
    /// Terminal, Files and Browser as whatever the user's defaults are.
    aliases: Vec<Item>,
    items: Vec<Item>,
    indexed_items: Vec<IndexedItem>,
    prefs: RefCell<Preferences>,
    palette: RefCell<Palette>,
    provider: gtk::CssProvider,
    symbols: RefCell<Vec<Symbol>>,

    panel: gtk::Box,
    logo: gtk::Image,
    entry: gtk::Entry,
    notice: gtk::Label,
    content: gtk::Box,
    scroller: gtk::ScrolledWindow,
    nav: RefCell<Vec<NavEntry>>,
    pub identity: gtk::Box,
    pub next_event: gtk::Box,

    pub page: Cell<&'static str>,
    active_nav: Cell<&'static str>,
    settings_cleanup: RefCell<Option<Box<dyn FnOnce()>>>,
    grid: RefCell<Vec<(gtk::Button, Item)>>,
    workspaces: RefCell<Option<Vec<hub_workspaces::Group>>>,
    selected: Cell<usize>,
    sleep_key: Cell<Option<gdk::keys::Key>>,
    columns: Cell<usize>,
    files: RefCell<Option<Rc<Vec<FileEntry>>>>,
    recent_files: RefCell<Recent>,
    file_cards: RefCell<Vec<(gtk::Box, usize)>>,
    theme_rows: RefCell<Vec<(String, gtk::Button, gtk::Stack)>>,
    meters: RefCell<Vec<Meter>>,
    cpu: Cell<Option<(u64, u64)>>,
    meter_timer: RefCell<Option<glib::SourceId>>,
    pending: Cell<bool>,
    sound_guard: Cell<bool>,
    version: RefCell<String>,
    compositor: RefCell<String>,

    backdrop: RefCell<Option<ImageSurface>>,
    backdrop_key: RefCell<Option<BackdropKey>>,
    backdrop_loading: Cell<bool>,
    panel_bg: RefCell<Option<ImageSurface>>,
    watches: RefCell<Vec<gio::FileMonitor>>,
    appearance_timer: RefCell<Option<glib::SourceId>>,
    palette_timer: RefCell<Option<glib::SourceId>>,
    dismissers: RefCell<Vec<gtk::Window>>,

    pub account_tab: Cell<&'static str>,
    pub youtube_limit: Cell<usize>,
    pub drive_group: Cell<&'static str>,
    pub account_generation: Cell<u32>,
}

impl Hub {
    // ---- building blocks ----

    pub fn symbol(&self, name: &str, size: i32, tone: &str) -> gtk::Image {
        let image = symbols::image(name, size, &self.palette.borrow().colors, tone, self.scale);
        self.symbols.borrow_mut().push((image.downgrade(), name.into(), size, tone.into()));
        image
    }

    pub fn symbol_surface(&self, name: &str, size: i32, tone: &str) -> Option<cairo::Surface> {
        symbols::surface(name, size, &self.palette.borrow().colors, tone, self.scale)
    }

    fn icon(&self, gicon: Option<&gio::Icon>, name: &str, size: i32, tone: &str) -> gtk::Image {
        let image = match gicon {
            Some(icon) => {
                if let Some(image) = ui::gicon_image(Some(icon), size, self.scale) {
                    return image;
                }
                gtk::Image::from_gicon(icon, gtk::IconSize::Dnd)
            }
            None if symbols::exists(name) => return self.symbol(name, size, tone),
            None => {
                let name = if name.is_empty() { "application-x-executable-symbolic" } else { name };
                gtk::Image::from_icon_name(Some(name), gtk::IconSize::Dnd)
            }
        };
        image.set_pixel_size(size);
        if !tone.is_empty() {
            set_class(&image, tone, true);
        }
        image
    }

    /// A button whose action may replace the page it is on.
    pub fn button(
        self: &Rc<Self>, name: &str, child: &impl IsA<gtk::Widget>, classes: &[&str], action: impl Fn(&Rc<Self>) + 'static,
    ) -> gtk::Button {
        let button = gtk::Button::new();
        button.add(child);
        ui::accessible_name(&button, name);
        for class in classes {
            set_class(&button, class, true);
        }
        let (hub, action) = (Rc::downgrade(self), Rc::new(action));
        button.connect_clicked(move |_| {
            if let Some(hub) = hub.upgrade() {
                let action = action.clone();
                hub.later(move |hub| action(hub));
            }
        });
        button
    }

    fn later(self: &Rc<Self>, action: impl FnOnce(&Rc<Self>) + 'static) {
        let hub = self.clone();
        glib::idle_add_local_once(move || {
            if hub.handle.is_open() {
                action(&hub);
            }
        });
    }

    pub fn row_content(&self, item: &Item, chevron: bool) -> gtk::Box {
        let content = row_box(10, "");
        let glyph = self.icon(None, &item.icon, 18, &item.tone);
        set_class(&glyph, "icon-chip", true);
        content.pack_start(&glyph, false, false, 0);
        let titles = column(2, "");
        titles.pack_start(&text(&item.title, ""), false, false, 0);
        if !item.description.is_empty() {
            titles.pack_start(&text(&item.description, "secondary"), false, false, 0);
        }
        content.pack_start(&titles, true, true, 0);
        if chevron {
            content.pack_end(&self.symbol("go-next-symbolic", 14, ""), false, false, 0);
        }
        content
    }

    pub fn row(self: &Rc<Self>, item: &Item, chevron: bool, action: impl Fn(&Rc<Self>) + 'static) -> gtk::Button {
        self.button(&item.title, &self.row_content(item, chevron), &["hub-row"], action)
    }

    fn card(&self, title: &str, symbol: &str, action: Option<&gtk::Button>) -> gtk::Box {
        let card = column(10, "card");
        let head = row_box(10, "");
        head.pack_start(&self.symbol(symbol, 18, "lime"), false, false, 0);
        head.pack_start(&text(title, "card-title"), true, true, 0);
        if let Some(action) = action {
            head.pack_end(action, false, false, 0);
        }
        card.pack_start(&head, false, false, 0);
        card
    }

    pub fn add(&self, widget: &impl IsA<gtk::Widget>) {
        self.content.pack_start(widget, false, false, 0);
        widget.show_all();
    }

    pub fn error(&self, message: &str) {
        self.notice.set_text(&message.chars().take(220).collect::<String>());
        self.notice.show();
    }

    fn pins(&self) -> Vec<String> {
        self.prefs.borrow().pins.clone()
    }

    fn item(&self, id: &str) -> Option<Item> {
        self.aliases.iter().chain(&self.items).find(|i| i.id == id).cloned()
    }

    // ---- running things ----

    /// Run a command; its output if it succeeded, else what it complained about.
    pub async fn output(args: &[&str]) -> Result<String, String> {
        let argv: Vec<&OsStr> = args.iter().map(OsStr::new).collect();
        let process = gio::Subprocess::newv(&argv, SubprocessFlags::STDOUT_PIPE | SubprocessFlags::STDERR_PIPE)
            .map_err(|e| e.message().to_string())?;
        Self::finish(&process).await
    }

    async fn finish(process: &gio::Subprocess) -> Result<String, String> {
        let (out, err) = process.communicate_utf8_future(None).await.map_err(|e| e.message().to_string())?;
        if process.is_successful() {
            Ok(out.unwrap_or_default().trim().to_string())
        } else {
            Err(err.unwrap_or_default().trim().to_string())
        }
    }

    /// Run a command and show `applied` when it worked; without it, close.
    pub fn run_checked(self: &Rc<Self>, args: &[&str], toast: Option<Toast>, applied: Option<fn(&Rc<Self>)>) {
        if self.pending.get() {
            return;
        }
        let argv: Vec<&OsStr> = args.iter().map(OsStr::new).collect();
        let process = match gio::Subprocess::newv(&argv, SubprocessFlags::STDOUT_PIPE | SubprocessFlags::STDERR_PIPE) {
            Ok(process) => process,
            Err(e) => return self.error(e.message()),
        };
        self.pending.set(true);
        if let Some((name, symbol, doing)) = toast {
            let pid = process.identifier().and_then(|p| p.parse().ok()).unwrap_or(0);
            launch::announce_action(name, symbol, pid, doing);
        }
        let hub = self.clone();
        glib::spawn_future_local(async move {
            let result = Self::finish(&process).await;
            hub.pending.set(false);
            if !hub.handle.is_open() {
                return;
            }
            match (result, applied) {
                (Ok(_), Some(applied)) => applied(&hub),
                (Ok(_), None) => hub.handle.close(),
                (Err(e), _) if e.is_empty() => hub.error("The system declined this action."),
                (Err(e), _) => hub.error(&e),
            }
        });
    }

    pub fn run_external(&self, args: &[&str], (name, symbol, matching): Toast) {
        let argv: Vec<&OsStr> = args.iter().map(OsStr::new).collect();
        launch::announce_command(name, symbol, matching);
        match gio::Subprocess::newv(&argv, SubprocessFlags::NONE) {
            Ok(_) => self.handle.close(),
            Err(e) => self.error(e.message()),
        }
    }

    fn open_uri(&self, target: &str, uri: &str, label: &str) {
        launch::announce_uri(target, label);
        match gio::AppInfo::launch_default_for_uri(uri, None::<&gio::AppLaunchContext>) {
            Ok(()) => self.handle.close(),
            Err(e) => self.error(e.message()),
        }
    }

    pub fn open_link(&self, link: &str) {
        if link.starts_with("https://") {
            self.open_uri(link, link, "");
        }
    }

    fn open_path(&self, path: &Path) {
        let name = path.file_name().unwrap_or_default().to_string_lossy();
        self.open_uri(&path.to_string_lossy(), &gio::File::for_path(path).uri(), &name);
    }

    fn run_item(self: &Rc<Self>, item: &Item) {
        if self.pending.get() {
            return;
        }
        if let Some(path) = item.id.strip_prefix("@file:") {
            return self.open_path(Path::new(path));
        }
        if let Some(name) = item.id.strip_prefix("@ws:") {
            return self.run_checked(&["swaymsg", "workspace", &Value::from(name).to_string()], None, None);
        }
        if let Some(id) = item.id.strip_prefix("@win:").and_then(|id| id.parse::<u64>().ok()) {
            return self.run_checked(&["swaymsg", &format!("[con_id={id}] focus")], None, None);
        }
        if let Some(app) = self.apps.get(&item.id) {
            launch::announce(app.upcast_ref());
            let context = launch::context();
            if let Err(e) = app.launch(&[], context.as_ref()) {
                return self.error(e.message());
            }
            if let Err(e) = self.prefs.borrow_mut().remember(&item.id) {
                eprintln!("Dmon Command Hub: {e}");
            }
            return self.handle.close();
        }
        let dmon = dmon();
        match item.id.as_str() {
            "@settings" => self.show_preferences(),
            "@desktop-widgets" => self.show_desktop_widgets(),
            "@wifi-settings" => self.show_wifi_settings(),
            "@hotspot-settings" => self.show_hotspot_settings(None, false),
            "@sound-settings" => self.show_sound_settings(),
            "@notification-settings" => self.show_notification_settings(),
            "@exam-settings" => self.show_exam_settings(),
            "@pins" => self.show_pins(None),
            "@shield" => ui::open_popup_from(self.handle, &["shield"]),
            "@focus" => ui::open_popup_from(self.handle, &["focus"]),
            "@textgrab" => self.grab_text(),
            "@tool-record" => ui::open_popup_from(self.handle, &["tools", "record"]),
            "@tool-phone" => ui::open_popup_from(self.handle, &["tools", "phone"]),
            "@tool-screens" => ui::open_popup_from(self.handle, &["tools", "screens"]),
            "@tool-restore" => ui::open_popup_from(self.handle, &["tools", "restore"]),
            "@tool-privacy" => ui::open_popup_from(self.handle, &["tools", "privacy"]),
            "@tool-access" => ui::open_popup_from(self.handle, &["tools", "access"]),
            "@themes" => self.show_themes(),
            "@about" => self.show_about(),
            "@account" => self.show_account(),
            "@restart" | "@shutdown" if self.prefs.borrow().confirm_power => self.confirm_power(item),
            "@wallpaper" => self.run_external(
                &[&dmon, "wallpaper", "pick"],
                ("Dmon Studio", "applications-graphics-symbolic", "wallpaper"),
            ),
            "@shortcuts" => {
                let script = util::config_home().join("sway/show_keybindings.sh");
                self.run_external(&[&script.to_string_lossy()], ("Keybindings", "input-keyboard-symbolic", "wofi"));
            }
            "@autolock" => {
                let toast = ("Auto-lock", "changes-prevent-symbolic", "Updating");
                self.run_checked(&[&dmon, "autolock", "toggle"], Some(toast), None);
            }
            "@panel-style" => {
                let script = util::config_home().join("sway/panel-style.sh");
                let toast = ("Panel style", "applications-graphics-symbolic", "Switching");
                self.run_checked(&[&script.to_string_lossy(), "toggle"], Some(toast), Some(|hub| {
                    hub.style();
                    if hub.page.get() == "preferences" {
                        hub.show_preferences();
                    }
                }));
            }
            "@screenshot-sound" => {
                let value = if screenshot_sound() { "false" } else { "true" };
                let toast = ("Screenshot sound", "camera-photo-symbolic", "Saving");
                self.run_checked(&[&dmon, "config", "set", "sound.screenshot", value], Some(toast), None);
            }
            "@monitor" => match terminal().filter(|_| glib::find_program_in_path("btop").is_some()) {
                Some(terminal) => self.run_external(
                    &[terminal, "--title", "btop", "-e", "btop"],
                    ("System monitor", "utilities-system-monitor-symbolic", &format!("btop,{terminal}")),
                ),
                None => self.error("System monitor needs btop and a supported terminal."),
            },
            id => self.power(id),
        }
    }

    fn power(self: &Rc<Self>, id: &str) {
        let dmon = dmon();
        let lock = util::config_home().join("sway/lock.sh");
        let lock = lock.to_string_lossy();
        let command: &[&str] = match id {
            "@lock" => &[&dmon, "lock"],
            SLEEP_TOOL => &[lock.as_ref(), "--sleep"],
            "@logout" => &crate::power::LOG_OUT,
            "@restart" => &["systemctl", "reboot"],
            "@shutdown" => &["systemctl", "poweroff"],
            _ => return,
        };
        self.run_checked(command, None, None);
    }

    /// Ask before something that cannot be undone.
    pub fn confirm(
        self: &Rc<Self>, question: &str, detail: &str, accept: &str, cancel: fn(&Rc<Self>),
        action: impl Fn(&Rc<Self>) + 'static,
    ) {
        self.reset("confirm");
        self.add(&text(question, "heading"));
        self.add(&text(detail, "secondary"));
        let row = row_box(8, "");
        let cancel = self.button("Cancel", &text("Cancel", ""), &[], cancel);
        row.pack_end(&self.button(accept, &text(accept, ""), &["danger"], action), false, false, 0);
        row.pack_end(&cancel, false, false, 0);
        self.add(&row);
        cancel.grab_focus();
    }

    fn confirm_power(self: &Rc<Self>, item: &Item) {
        let (question, id) = (format!("{} this computer?", item.title), item.id.clone());
        self.confirm(&question, "Save your work before continuing.", &item.title, Self::back, move |hub| hub.power(&id));
    }

    // ---- pages ----

    pub fn reset(&self, page: &'static str) {
        self.cleanup_settings();
        let previous = self.page.replace(page);
        if previous != page && !(matches!(previous, "home" | "search") && matches!(page, "home" | "search")) {
            motion::enter_page(&self.content);
        }
        self.entry.set_placeholder_text(Some(if page == "workspaces" {
            "Find a window or workspace…"
        } else {
            HUB_SEARCH
        }));
        self.theme_rows.borrow_mut().clear();
        self.file_cards.borrow_mut().clear();
        self.grid.borrow_mut().clear();
        self.selected.set(0);
        self.columns.set(2);
        self.stop_meters();
        self.notice.hide();
        empty(&self.content);
        self.symbols.borrow_mut().retain(|s| s.0.upgrade().is_some());
        self.scroller.vadjustment().set_value(0.0);
        self.update_nav();
    }

    fn update_nav(&self) {
        let active = match self.page.get() {
            "search" | "apps" | "pins" => "home",
            "themes" | "about" | "account" | "exam-settings" | "wifi-settings" | "hotspot-settings" | "sound-settings" | "notification-settings" | "desktop-widgets-settings" => "preferences",
            page => page,
        };
        if self.active_nav.replace(active) == active && !self.nav.borrow().is_empty() {
            return;
        }
        for entry in self.nav.borrow().iter() {
            set_class(&entry.button, "is-active", entry.page == active);
            empty(&entry.glyph);
            let image = self.symbol(entry.symbol, 20, if entry.page == active { "on_accent" } else { "fg" });
            entry.glyph.pack_start(&image, false, false, 0);
            image.show();
        }
    }

    pub fn page_header(self: &Rc<Self>, title: &str) -> gtk::Button {
        let row = row_box(6, "");
        let back = self.button("Back", &self.symbol("go-previous-symbolic", 17, ""), &[], Self::back);
        row.pack_start(&back, false, false, 0);
        row.pack_start(&text(title, "heading"), true, true, 0);
        self.add(&row);
        back
    }

    fn back(self: &Rc<Self>) {
        if self.page.get().ends_with("-settings") {
            self.show_preferences();
            return;
        }
        self.search_changed();
        self.entry.grab_focus();
    }

    fn go_home(self: &Rc<Self>) {
        if self.entry.text().is_empty() {
            self.build_home();
        } else {
            self.entry.set_text("");
        }
        self.entry.grab_focus();
    }

    fn build_home(self: &Rc<Self>) {
        self.reset("home");
        self.add(&self.pinned_card());
        let lower = row_box(14, "");
        lower.pack_start(&self.files_card(3), true, true, 0);
        let system = self.system_card();
        system.set_size_request(268, -1);
        lower.pack_start(&system, false, false, 0);
        self.add(&lower);
    }

    fn tile(self: &Rc<Self>, title: &str, picture: &gtk::Image, class: &str, action: impl Fn(&Rc<Self>) + 'static) -> gtk::Button {
        let content = column(6, "");
        let holder = row_box(0, "tile-icon");
        holder.set_halign(gtk::Align::Center);
        holder.set_center_widget(Some(picture));
        content.pack_start(&holder, false, false, 0);
        let name = centered(title, "tile-name");
        name.set_max_width_chars(11);
        content.pack_start(&name, false, false, 0);
        let button = self.button(title, &content, &["tile"], action);
        if !class.is_empty() {
            set_class(&button, class, true);
        }
        button
    }

    fn pinned_card(self: &Rc<Self>) -> gtk::Box {
        let edit = row_box(6, "");
        edit.pack_start(&self.symbol("dmon-edit", 16, "lime"), false, false, 0);
        edit.pack_start(&text("Edit", ""), false, false, 0);
        let edit = self.button("Edit pinned applications", &edit, &["link"], |hub| hub.show_pins(None));
        let card = self.card("Pinned Applications", "dmon-pin", Some(&edit));
        let grid = gtk::Grid::new();
        grid.set_column_homogeneous(true);
        grid.set_column_spacing(4);
        grid.set_row_spacing(6);
        self.columns.set(PIN_COLUMNS);
        let place = |widget: &gtk::Button, index: usize| {
            grid.attach(widget, (index % PIN_COLUMNS) as i32, (index / PIN_COLUMNS) as i32, 1, 1);
        };
        let pinned: Vec<Item> = self.pins().iter().filter_map(|id| self.item(id)).collect();
        let count = pinned.len();
        for (index, item) in pinned.into_iter().enumerate() {
            let picture = match PIN_ICONS.iter().find(|p| p.0 == item.id) {
                Some((_, icon_name)) => {
                    let own = util::data_home().join("icons").join(icon_name);
                    let gicon: gio::Icon = if icon_name.ends_with(".svg") && own.is_file() {
                        gio::FileIcon::new(&gio::File::for_path(own)).upcast()
                    } else {
                        gio::ThemedIcon::new(icon_name.trim_end_matches(".svg")).upcast()
                    };
                    self.icon(Some(&gicon), "", 36, "")
                }
                None => {
                    let app = self.app_icon(&item);
                    self.icon(app.as_ref(), &item.icon, if app.is_some() { 36 } else { 28 }, &item.tone)
                }
            };
            let name = PIN_NAMES.iter().find(|p| p.0 == item.id).map_or(item.title.as_str(), |p| p.1);
            let chosen = item.clone();
            let tile = self.tile(name, &picture, "", move |hub| hub.run_item(&chosen));
            self.pin_on_right_click(&tile, &item.id);
            place(&tile, index);
            self.grid.borrow_mut().push((tile, item));
        }
        place(&self.tile("Add App", &self.symbol("dmon-plus", 28, "fg"), "add", Self::show_all_apps), count);
        card.pack_start(&grid, false, false, 0);
        card
    }

    fn app_icon(&self, item: &Item) -> Option<gio::Icon> {
        if let Some(path) = item.id.strip_prefix("@file:") {
            let kind = crate::ui::content_type(Path::new(path));
            return Some(gio::content_type_get_icon(&kind));
        }
        let app = self.apps.get(&item.id)?;
        if item.icon.is_empty() || self.aliases.iter().any(|a| a.id == item.id) { app.icon() } else { None }
    }

    fn can_pin(&self, id: &str) -> bool {
        self.apps.contains_key(id) || PINNABLE_TOOLS.contains(&id)
    }

    fn pin_on_right_click(self: &Rc<Self>, button: &gtk::Button, id: &str) {
        if !self.can_pin(id) {
            return;
        }
        button.add_events(gdk::EventMask::BUTTON_RELEASE_MASK);
        let (hub, id) = (Rc::downgrade(self), id.to_string());
        button.connect_button_release_event(move |_, event| {
            if let (3, Some(hub)) = (event.button(), hub.upgrade()) {
                let id = id.clone();
                hub.later(move |hub| hub.toggle_pin(&id));
                return glib::Propagation::Stop;
            }
            glib::Propagation::Proceed
        });
    }

    fn toggle_pin(self: &Rc<Self>, id: &str) {
        let mut pins = self.pins();
        match pins.iter().position(|p| p == id) {
            Some(at) => drop(pins.remove(at)),
            None => pins.push(id.into()),
        }
        if self.save_pins(pins) {
            self.back();
        }
    }

    fn save_pins(&self, pins: Vec<String>) -> bool {
        let mut prefs = self.prefs.borrow_mut();
        let recent = prefs.show_recent;
        let saved = prefs.save(pins, recent);
        drop(prefs);
        if let Err(e) = &saved {
            self.error(e);
        }
        saved.is_ok()
    }

    fn populate_grid(self: &Rc<Self>, items: Vec<Item>) {
        if items.is_empty() {
            self.add(&text("No matches. Try another app or action.", "secondary"));
            return;
        }
        let grid = gtk::Grid::new();
        grid.set_column_homogeneous(true);
        grid.set_column_spacing(12);
        grid.set_row_spacing(10);
        for (index, item) in items.into_iter().enumerate() {
            let button = self.grid_button(&item, index);
            grid.attach(&button, index as i32 % 2, index as i32 / 2, 1, 1);
            self.grid.borrow_mut().push((button, item));
        }
        self.add(&grid);
        self.select(0, false);
    }

    fn grid_button(self: &Rc<Self>, item: &Item, index: usize) -> gtk::Button {
        let cell = row_box(14, "");
        let app = self.app_icon(item);
        let glyph = middle(row_box(0, "glyph"));
        let size = if app.is_some() { 30 } else { 22 };
        glyph.set_center_widget(Some(&self.icon(app.as_ref(), &item.icon, size, &item.tone)));
        cell.pack_start(&glyph, false, false, 0);
        let titles = middle(column(3, ""));
        for (content, class) in [(&item.title, "item-title"), (&item.description, "item-detail")] {
            if let Some(line) = content.lines().next() {
                titles.pack_start(&flexible(line, class), false, false, 0);
            }
        }
        cell.pack_start(&titles, true, true, 0);
        let button = self.result_button(item, &cell, index, &["hub-item"]);
        self.pin_on_right_click(&button, &item.id);
        button
    }

    fn result_button(
        self: &Rc<Self>, item: &Item, content: &gtk::Box, index: usize, classes: &[&str],
    ) -> gtk::Button {
        let chosen = item.clone();
        let button = self.button(&item.title, content, classes, move |hub| hub.run_item(&chosen));
        button.add_events(gdk::EventMask::ENTER_NOTIFY_MASK);
        let hub = Rc::downgrade(self);
        button.connect_enter_notify_event(move |_, _| {
            if let Some(hub) = hub.upgrade() {
                hub.select(index, true);
            }
            glib::Propagation::Proceed
        });
        button
    }

    fn select(&self, index: usize, scroll: bool) {
        let grid = self.grid.borrow();
        let Some(last) = grid.len().checked_sub(1) else { return };
        let index = index.min(last);
        let previous = self.selected.replace(index);
        if previous != index {
            if let Some((button, _)) = grid.get(previous) {
                set_class(button, "is-selected", false);
            }
        }
        let (button, view) = (&grid[index].0, self.scroller.vadjustment());
        set_class(button, "is-selected", true);
        if let Some((_, y)) = button.translate_coordinates(&self.content, 0, 0).filter(|_| scroll) {
            let (top, bottom) = (y as f64, (y + button.allocated_height()) as f64);
            if top < view.value() {
                view.set_value(top);
            } else if bottom > view.value() + view.page_size() {
                view.set_value(bottom - view.page_size());
            }
        }
    }

    fn show_all_apps(self: &Rc<Self>) {
        self.reset("apps");
        self.page_header("Add an app");
        self.add(&text("Right-click an app to pin or unpin it.", "secondary"));
        let mut apps: Vec<Item> = self.items.iter().filter(|i| self.apps.contains_key(&i.id)).cloned().collect();
        apps.sort_by_cached_key(|i| i.title.to_lowercase());
        self.populate_grid(apps);
    }

    fn show_section(self: &Rc<Self>, page: &'static str) {
        self.reset(page);
        match page {
            "recent" => {
                let recent = self.prefs.borrow().recent.clone();
                let known = |id: &String| self.items.iter().find(|i| i.id == *id && self.apps.contains_key(id)).cloned();
                let apps: Vec<Item> = recent.iter().filter_map(known).take(6).collect();
                if !apps.is_empty() {
                    self.populate_grid(apps);
                }
                self.add(&self.files_card(6));
            }
            "files" => {
                let folders = search::FOLDERS.iter().map(|name| (name, util::home().join(name))).filter(|f| f.1.is_dir());
                let item = |(name, path): (&&str, PathBuf)| {
                    Item::new(&format!("@file:{}", path.display()), name, "Open folder", "folder-symbolic", "lime", "")
                };
                self.populate_grid(folders.map(item).collect());
                self.add(&self.files_card(3));
            }
            "system" => {
                self.add(&self.system_card());
                let wanted = ["@monitor", "@autolock", "@about"];
                let all = tools(&INTERNAL).into_iter().chain(tools(&QUICK));
                self.populate_grid(all.filter(|i| wanted.contains(&i.id.as_str())).collect());
            }
            _ => self.show_workspaces(),
        }
        self.entry.grab_focus();
    }

    fn show_workspaces(self: &Rc<Self>) {
        self.workspaces.replace(None);
        self.entry.set_text("");
        self.add(&text("Loading workspaces…", "secondary"));
        let hub = self.clone();
        glib::spawn_future_local(async move {
            let groups = gio::spawn_blocking(hub_workspaces::snapshot).await;
            if !hub.handle.is_open() || hub.page.get() != "workspaces" {
                return;
            }
            let Ok(Some(groups)) = groups else {
                empty(&hub.content);
                return hub.error("Could not read the open windows.");
            };
            hub.workspaces.replace(Some(groups));
            hub.render_workspaces();
        });
    }

    fn render_workspaces(self: &Rc<Self>) {
        let groups = self.workspaces.borrow();
        let Some(groups) = groups.as_ref() else { return };
        self.grid.borrow_mut().clear();
        self.selected.set(0);
        self.columns.set(1);
        empty(&self.content);
        self.symbols.borrow_mut().retain(|symbol| symbol.0.upgrade().is_some());
        self.scroller.vadjustment().set_value(0.0);
        let heading = row_box(8, "workspace-heading");
        heading.pack_start(&text("Workspaces", "page-title"), false, false, 0);
        heading.pack_end(&text("↑ ↓ Select   Enter Open", "workspace-keys"), false, false, 0);
        self.add(&heading);
        let query = self.entry.text();
        for group in groups {
            let windows: Vec<_> = group.windows.iter().filter(|item| search::contains(item, &query)).collect();
            let matches = search::contains(&group.workspace, &query);
            if !matches && windows.is_empty() {
                continue;
            }
            let section = column(4, "workspace-group");
            set_class(&section, "workspace-current", group.focused);
            let header = self.workspace_content(&group.workspace);
            let count = group.windows.len();
            let noun = if count == 1 { "window" } else { "windows" };
            header.pack_end(&text(&format!("{count} {noun}"), "workspace-count"), false, false, 0);
            if group.focused {
                header.pack_end(&text("Current", "workspace-badge"), false, false, 0);
            }
            if matches {
                self.workspace_row(&section, &group.workspace, &header, "workspace-header");
            } else {
                set_class(&header, "workspace-header-label", true);
                section.pack_start(&header, false, false, 0);
            }
            for item in windows {
                self.workspace_row(&section, item, &self.workspace_content(item), "workspace-window");
            }
            self.add(&section);
        }
        if self.grid.borrow().is_empty() {
            self.add(&text("No windows or workspaces match.", "secondary"));
        }
        self.select(0, false);
    }

    fn workspace_content(&self, item: &Item) -> gtk::Box {
        let row = row_box(9, "");
        row.pack_start(&self.symbol(&item.icon, 17, &item.tone), false, false, 0);
        let title = flexible(&item.title, "workspace-title");
        title.set_single_line_mode(true);
        row.pack_start(&title, true, true, 0);
        if !item.description.is_empty() {
            let detail = flexible(&item.description, "workspace-detail");
            detail.set_single_line_mode(true);
            detail.set_max_width_chars(24);
            detail.set_hexpand(false);
            row.pack_start(&detail, false, false, 0);
        }
        row
    }

    fn workspace_row(self: &Rc<Self>, section: &gtk::Box, item: &Item, content: &gtk::Box, class: &str) {
        let index = self.grid.borrow().len();
        let row = self.result_button(item, content, index, &["workspace-row", class]);
        section.pack_start(&row, false, false, 0);
        self.grid.borrow_mut().push((row, item.clone()));
    }

    fn show_preferences(self: &Rc<Self>) {
        self.reset("preferences");
        self.add_waybar_setting();
        self.add_tool_buttons();
        self.add_exam_settings();
        self.populate_grid(
            tools(&SETTINGS)
                .into_iter()
                // these have buttons above
                .chain(tools(&QUICK).into_iter().filter(|item| !["@shield", "@focus", "@textgrab"].contains(&item.id.as_str())))
                .chain(tools(&INTERNAL).into_iter().filter(|item| item.id != "@settings")).collect(),
        );
        self.add_notification_settings();
        self.entry.grab_focus();
    }

    fn add_waybar_setting(self: &Rc<Self>) {
        let card = self.card("Desktop", "dmon-screen", None);
        let row = row_box(10, "");
        let titles = column(2, "");
        titles.pack_start(&text("Show Waybar", ""), false, false, 0);
        titles.pack_start(&text("Open Hub with Super+Space when Waybar is hidden", "secondary"), false, false, 0);
        row.pack_start(&titles, true, true, 0);

        let hidden = util::config_home().join("dmon/waybar-hidden");
        let toggle = middle(gtk::Switch::new());
        toggle.set_active(!hidden.exists());
        ui::accessible_name(&toggle, "Show Waybar");
        let hub = Rc::downgrade(self);
        toggle.connect_state_set(move |toggle, show| {
            if toggle.state() == show {
                return glib::Propagation::Proceed;
            }
            toggle.set_sensitive(false);
            let (hub, toggle, hidden) = (hub.clone(), toggle.clone(), hidden.clone());
            glib::spawn_future_local(async move {
                let save = |show| {
                    if show {
                        std::fs::remove_file(&hidden).or_else(|error| {
                            if error.kind() == std::io::ErrorKind::NotFound { Ok(()) } else { Err(error) }
                        })
                    } else {
                        util::write_atomic(&hidden, b"")
                    }
                };
                let result = match save(show) {
                    Ok(()) => {
                        let command = r#"exec "${XDG_CONFIG_HOME:-$HOME/.config}/sway/waybar-run.sh""#;
                        Self::output(&["swaymsg", command]).await.map(|_| ()).map_err(|error| {
                            match save(!show) {
                                Ok(()) => error,
                                Err(restore) => format!("{error}. Could not restore Waybar setting: {restore}"),
                            }
                        })
                    }
                    Err(error) => Err(error.to_string()),
                };
                if let Err(error) = result {
                    if let Some(hub) = hub.upgrade() {
                        hub.error(&format!("Could not change Waybar visibility. {error}"));
                    }
                    toggle.set_active(toggle.state());
                } else {
                    toggle.set_state(show);
                }
                toggle.set_sensitive(true);
            });
            glib::Propagation::Stop
        });
        row.pack_end(&toggle, false, false, 0);
        card.pack_start(&row, false, false, 0);

        let liquid_row = row_box(10, "");
        let liquid_titles = column(2, "");
        liquid_titles.pack_start(&text("Liquid glass panels", ""), false, false, 0);
        liquid_titles.pack_start(&text("Translucent glass Waybar and popups; off uses classic solid panels", "secondary"), false, false, 0);
        liquid_row.pack_start(&liquid_titles, true, true, 0);

        let mode_path = util::config_home().join("sway/panel-styles/mode");
        let is_liquid = std::fs::read_to_string(&mode_path).map_or(true, |s| s.trim() != "classic");
        let liquid_toggle = middle(gtk::Switch::new());
        liquid_toggle.set_active(is_liquid);
        ui::accessible_name(&liquid_toggle, "Liquid glass panels");
        let hub = Rc::downgrade(self);
        liquid_toggle.connect_state_set(move |toggle, liquid| {
            if toggle.state() == liquid {
                return glib::Propagation::Proceed;
            }
            toggle.set_sensitive(false);
            let (hub, toggle) = (hub.clone(), toggle.clone());
            glib::spawn_future_local(async move {
                let script = util::config_home().join("sway/panel-style.sh");
                let target = if liquid { "liquid" } else { "classic" };
                let result = if script.is_file() {
                    Self::output(&[&script.to_string_lossy(), target]).await.map(|_| ())
                } else {
                    Err(format!("Missing panel-style toggle script at {}", script.display()))
                };
                if let Err(error) = result {
                    if let Some(hub) = hub.upgrade() {
                        hub.error(&format!("Could not change panel style. {error}"));
                    }
                    toggle.set_active(toggle.state());
                } else {
                    toggle.set_state(liquid);
                    if let Some(hub) = hub.upgrade() {
                        hub.style();
                    }
                }
                toggle.set_sensitive(true);
            });
            glib::Propagation::Stop
        });
        liquid_row.pack_end(&liquid_toggle, false, false, 0);
        card.pack_start(&liquid_row, false, false, 0);
        self.add(&card);
    }

    fn show_desktop_widgets(self: &Rc<Self>) {
        self.reset("desktop-widgets-settings");
        self.page_header("Desktop widgets");
        let config = desktop_widgets::load_config();

        let widgets_card = self.card("Widgets", "dmon-screen", None);
        let preset_row = row_box(12, "");
        let preset_info = column(2, "");
        preset_info.pack_start(&text("Bento layout preset", ""), false, false, 0);
        preset_info.pack_start(&text("Enable Media, Weather, System rings, Activity, Calendar and Clock", "secondary"), false, false, 0);
        preset_row.pack_start(&preset_info, true, true, 0);
        let preset_btn = self.button("Apply preset", &text("Apply preset", ""), &["acct-pill"], |hub| {
            if let Err(error) = desktop_widgets::enable_preset(&desktop_widgets::RECOMMENDED) {
                hub.error(&format!("Could not save desktop widgets. {error}"));
            } else {
                hub.show_desktop_widgets();
            }
        });
        preset_row.pack_end(&preset_btn, false, false, 0);
        widgets_card.pack_start(&preset_row, false, false, 0);

        let widget_icon = |w: desktop_widgets::Widget| match w {
            desktop_widgets::Widget::Media => ("dmon-play", "violet"),
            desktop_widgets::Widget::Weather => ("weather-clear-night-symbolic", "blue"),
            desktop_widgets::Widget::System => ("utilities-system-monitor-symbolic", "mint"),
            desktop_widgets::Widget::Activity => ("dmon-layers", "lime"),
            desktop_widgets::Widget::Calendar | desktop_widgets::Widget::CalendarMonth => ("dmon-clock", "blue"),
            desktop_widgets::Widget::Clock => ("dmon-clock", "lime"),
            desktop_widgets::Widget::Telemetry => ("dmon-ram", "mint"),
        };
        for (widget, title, detail, size) in desktop_widgets::CHOICES {
            let row = row_box(12, "");
            let (icon_name, tone) = widget_icon(widget);
            row.pack_start(&middle(self.symbol(icon_name, 16, tone)), false, false, 0);
            let titles = column(2, "");
            let heading = row_box(8, "");
            heading.pack_start(&text(title, "card-title"), false, false, 0);
            heading.pack_start(&text(size, "secondary"), false, false, 0);
            titles.pack_start(&heading, false, false, 0);
            titles.pack_start(&text(detail, "secondary"), false, false, 0);
            row.pack_start(&titles, true, true, 0);
            let toggle = middle(gtk::Switch::new());
            toggle.set_active(config.enabled.contains(widget.key()));
            ui::accessible_name(&toggle, title);
            let hub = Rc::downgrade(self);
            toggle.connect_state_set(move |toggle, on| {
                if on == toggle.state() {
                    return glib::Propagation::Proceed;
                }
                if let Err(error) = desktop_widgets::set(widget, on) {
                    toggle.set_active(toggle.state());
                    if let Some(hub) = hub.upgrade() {
                        hub.error(&format!("Could not save desktop widgets. {error}"));
                    }
                    return glib::Propagation::Stop;
                }
                glib::Propagation::Proceed
            });
            row.pack_end(&toggle, false, false, 0);
            widgets_card.pack_start(&row, false, false, 0);
        }
        self.add(&widgets_card);

        let style_card = self.card("Layout & style", "applications-graphics-symbolic", None);
        let pos_row = row_box(10, "");
        pos_row.pack_start(&middle(text("Position", "")), true, true, 0);
        let pos_group = row_box(6, "");
        for (pos, label_text) in desktop_widgets::Position::ALL {
            let classes: &[&str] = if config.position == pos { &["acct-pill", "busy"] } else { &["acct-pill"] };
            let btn = self.button(label_text, &text(label_text, ""), classes, move |hub| {
                if let Err(error) = desktop_widgets::update_config(|c| c.position = pos) {
                    hub.error(&format!("Could not save desktop widgets. {error}"));
                } else {
                    hub.show_desktop_widgets();
                }
            });
            pos_group.pack_start(&btn, false, false, 0);
        }
        pos_row.pack_end(&pos_group, false, false, 0);
        style_card.pack_start(&pos_row, false, false, 0);

        let shape_row = |label_text: &str, current: desktop_widgets::ClockShape, field: fn(&mut desktop_widgets::Config, desktop_widgets::ClockShape)| {
            let row = row_box(10, "");
            row.pack_start(&middle(text(label_text, "")), true, true, 0);
            let group = row_box(6, "");
            for (shape, name) in desktop_widgets::ClockShape::ALL {
                let classes: &[&str] = if current == shape { &["acct-pill", "busy"] } else { &["acct-pill"] };
                let btn = self.button(name, &text(name, ""), classes, move |hub| {
                    if let Err(error) = desktop_widgets::update_config(|c| field(c, shape)) {
                        hub.error(&format!("Could not save desktop widgets. {error}"));
                    } else {
                        hub.show_desktop_widgets();
                    }
                });
                group.pack_start(&btn, false, false, 0);
            }
            row.pack_end(&group, false, false, 0);
            style_card.pack_start(&row, false, false, 0);
        };
        shape_row("System shape", config.system_shape, |c, s| c.system_shape = s);
        shape_row("Calendar shape", config.calendar_shape, |c, s| c.calendar_shape = s);
        shape_row("Clock shape", config.clock_shape, |c, s| c.clock_shape = s);

        let hour_row = row_box(12, "");
        let hour_titles = column(2, "");
        hour_titles.pack_start(&text("12-hour clock", ""), false, false, 0);
        hour_titles.pack_start(&text("Show AM/PM alongside timezone badge", "secondary"), false, false, 0);
        hour_row.pack_start(&hour_titles, true, true, 0);
        let hour_toggle = middle(gtk::Switch::new());
        hour_toggle.set_active(config.twelve_hour);
        ui::accessible_name(&hour_toggle, "12-hour clock");
        let hub = Rc::downgrade(self);
        hour_toggle.connect_state_set(move |toggle, on| {
            if on == toggle.state() {
                return glib::Propagation::Proceed;
            }
            if let Err(error) = desktop_widgets::update_config(|c| c.twelve_hour = on) {
                toggle.set_active(toggle.state());
                if let Some(hub) = hub.upgrade() {
                    hub.error(&format!("Could not save desktop widgets. {error}"));
                }
                return glib::Propagation::Stop;
            }
            glib::Propagation::Proceed
        });
        hour_row.pack_end(&hour_toggle, false, false, 0);
        style_card.pack_start(&hour_row, false, false, 0);

        let edit_row = row_box(12, "");
        let edit_titles = column(2, "");
        edit_titles.pack_start(&text("Customize on desktop", ""), false, false, 0);
        edit_titles.pack_start(&text("Show remove badges directly on desktop widgets", "secondary"), false, false, 0);
        edit_row.pack_start(&edit_titles, true, true, 0);
        let edit_toggle = middle(gtk::Switch::new());
        edit_toggle.set_active(config.edit_mode);
        ui::accessible_name(&edit_toggle, "Customize on desktop");
        let hub = Rc::downgrade(self);
        edit_toggle.connect_state_set(move |toggle, on| {
            if on == toggle.state() {
                return glib::Propagation::Proceed;
            }
            if let Err(error) = desktop_widgets::update_config(|c| c.edit_mode = on) {
                toggle.set_active(toggle.state());
                if let Some(hub) = hub.upgrade() {
                    hub.error(&format!("Could not save desktop widgets. {error}"));
                }
                return glib::Propagation::Stop;
            }
            glib::Propagation::Proceed
        });
        edit_row.pack_end(&edit_toggle, false, false, 0);
        style_card.pack_start(&edit_row, false, false, 0);

        let city_row = row_box(10, "");
        city_row.pack_start(&middle(text("Weather city", "")), false, false, 0);
        let city_entry = gtk::Entry::new();
        city_entry.set_placeholder_text(Some("Auto by IP, or enter city…"));
        city_entry.set_text(&config.weather_city);
        city_entry.set_hexpand(true);
        let entry_ref = city_entry.clone();
        let hub_weak = Rc::downgrade(self);
        let save_city = move || {
            let city = entry_ref.text().trim().to_string();
            if let Err(error) = desktop_widgets::update_config(|c| c.weather_city = city) {
                if let Some(hub) = hub_weak.upgrade() {
                    hub.error(&format!("Could not save weather city. {error}"));
                }
            }
        };
        let save_enter = save_city.clone();
        city_entry.connect_activate(move |_| save_enter());
        let save_btn = gtk::Button::with_label("Save");
        save_btn.style_context().add_class("acct-pill");
        save_btn.connect_clicked(move |_| save_city());
        city_row.pack_start(&city_entry, true, true, 0);
        city_row.pack_end(&save_btn, false, false, 0);
        style_card.pack_start(&city_row, false, false, 0);

        self.add(&style_card);
    }

    fn show_wifi_settings(self: &Rc<Self>) {
        self.reset("wifi-settings");
        self.page_header("Wi-Fi Settings");
        let panel = column(0, "settings-panel");
        let hub = Rc::downgrade(self);
        let cleanup = crate::wifi::populate(self.handle, &panel, move |confirm| {
            if let Some(hub) = hub.upgrade().filter(|hub| hub.page.get() == "wifi-settings") {
                hub.show_hotspot_settings(None, confirm);
            }
        });
        self.settings_cleanup.replace(Some(cleanup));
        self.add(&panel);
    }

    fn show_hotspot_settings(self: &Rc<Self>, password: Option<bool>, confirm: bool) {
        self.reset("hotspot-settings");
        self.page_header("Hotspot");
        let panel = column(0, "settings-panel");
        let cleanup = crate::hotspotpanel::populate(self.handle, &panel, None, password, confirm);
        self.settings_cleanup.replace(Some(cleanup));
        self.add(&panel);
    }

    fn show_notification_settings(self: &Rc<Self>) {
        self.reset("notification-settings");
        self.page_header("Notification Settings");
        self.add_notification_settings();
    }

    fn add_notification_settings(&self) {
        let notifications = self.card("Notifications", "preferences-system-notifications-symbolic", None);
        notifications.pack_start(&crate::notification_mute::row(), false, false, 0);
        self.add(&notifications);
    }

    fn grab_text(&self) {
        // the Hub must be off the screen before the area is picked
        self.handle.close_now();
        ui::spawn(&[&util::config_home().join("sway/text-grab.sh").to_string_lossy()]);
    }

    fn add_tool_buttons(self: &Rc<Self>) {
        let card = self.card("Security & tools", "dmon-layers", None);
        let line = |title: &str, detail: &str, button: gtk::Button| {
            let row = row_box(10, "");
            let titles = column(2, "");
            titles.pack_start(&text(title, ""), false, false, 0);
            titles.pack_start(&text(detail, "secondary"), false, false, 0);
            row.pack_start(&titles, true, true, 0);
            row.pack_end(&middle(button), false, false, 0);
            card.pack_start(&row, false, false, 0);
        };
        line("Dmon Shield", "Firewall, security updates and open ports  ·  Super+Alt+S",
            self.button("Open Dmon Shield", &text("Open", ""), &["acct-pill"], |hub| {
                ui::open_popup_from(hub.handle, &["shield"]);
            }));
        line("Text grab", "Copy or translate text from the screen  ·  Super+Alt+T",
            self.button("Select text on the screen", &text("Select area", ""), &["acct-pill"], |hub| hub.grab_text()));
        self.add(&card);
    }

    fn show_exam_settings(self: &Rc<Self>) {
        self.reset("exam-settings");
        self.page_header("Focus & Exam Mode");
        self.add_exam_settings();
        let log = crate::exam::log();
        if !log.is_empty() {
            let card = self.card("Last focus changes in an exam", "dmon-clock", None);
            let lines = text(&log, "secondary");
            lines.set_line_wrap(true);
            card.pack_start(&lines, false, false, 0);
            self.add(&card);
        }
    }

    fn add_exam_settings(self: &Rc<Self>) {
        let card = self.card("Focus & exam", "dmon-clock", None);
        let line = |title: &str, detail: &str| {
            let row = row_box(10, "");
            let titles = column(2, "");
            titles.pack_start(&text(title, ""), false, false, 0);
            titles.pack_start(&text(detail, "secondary"), false, false, 0);
            row.pack_start(&titles, true, true, 0);
            card.pack_start(&row, false, false, 0);
            row
        };
        let left = crate::focus::session().map_or(0, |s| s.left(crate::focus::now()));
        let detail = match left.div_ceil(60) {
            0 => "Timer, muted notifications and blocked websites".to_string(),
            minutes => format!("Running, {minutes} min left"),
        };
        let open = self.button("Open Focus mode", &text("Open", ""), &["acct-pill"], |hub| {
            ui::open_popup_from(hub.handle, &["focus"]);
        });
        line("Focus mode", &detail).pack_end(&middle(open), false, false, 0);

        let toggle = middle(gtk::Switch::new());
        toggle.set_active(crate::exam::active());
        ui::accessible_name(&toggle, "Exam mode");
        let hub = Rc::downgrade(self);
        toggle.connect_state_set(move |toggle, on| {
            if toggle.state() == on {
                return glib::Propagation::Proceed;
            }
            toggle.set_sensitive(false);
            let (hub, toggle) = (hub.clone(), toggle.clone());
            glib::spawn_future_local(async move {
                let result = gio::spawn_blocking(move || crate::exam::set(on)).await;
                match result.unwrap_or_else(|_| Err("Exam mode could not be changed.".into())) {
                    Ok(()) => toggle.set_state(on),
                    Err(why) => {
                        toggle.set_active(toggle.state());
                        if let Some(hub) = hub.upgrade() {
                            hub.error(&why);
                        }
                    }
                }
                toggle.set_sensitive(true);
            });
            glib::Propagation::Stop
        });
        line("Exam mode", "No focus stealing, notifications muted, auto-lock off").pack_end(&toggle, false, false, 0);
        self.add(&card);
    }

    fn show_sound_settings(self: &Rc<Self>) {
        self.reset("sound-settings");
        self.page_header("Sound Settings");
        let panel = column(0, "settings-panel");
        self.settings_cleanup.replace(Some(crate::volume::populate(&panel)));
        self.add(&panel);
        let card = self.card("Capture", "camera-photo-symbolic", None);
        let row = row_box(10, "");
        let titles = column(2, "");
        titles.pack_start(&text("Screenshot sound", ""), false, false, 0);
        titles.pack_start(&text("Play camera shutter click on screenshot", "secondary"), false, false, 0);
        row.pack_start(&titles, true, true, 0);
        let toggle = middle(gtk::Switch::new());
        toggle.set_active(screenshot_sound());
        ui::accessible_name(&toggle, "Screenshot sound");
        let hub = Rc::downgrade(self);
        toggle.connect_state_set(move |toggle, on| {
            if let Some(hub) = hub.upgrade() {
                hub.set_screenshot_sound(toggle, on);
            }
            glib::Propagation::Proceed
        });
        row.pack_end(&toggle, false, false, 0);
        card.pack_start(&row, false, false, 0);
        self.add(&card);
        let advanced = Item::new("", "Advanced audio controls", "Manage devices and stream routing", "audio-volume-high-symbolic", "fg", "");
        self.add(&self.row(&advanced, true, |hub| {
            match crate::volume::open_advanced() {
                Ok(()) => hub.handle.close(),
                Err(error) => hub.error(&error),
            }
        }));
    }

    fn cleanup_settings(&self) {
        if let Some(cleanup) = self.settings_cleanup.take() {
            cleanup();
        }
    }

    fn set_screenshot_sound(self: &Rc<Self>, toggle: &gtk::Switch, on: bool) {
        if self.sound_guard.get() {
            return;
        }
        let (hub, toggle) = (self.clone(), toggle.clone());
        glib::spawn_future_local(async move {
            let value = if on { "true" } else { "false" };
            let saved = Self::output(&[&dmon(), "config", "set", "sound.screenshot", value]).await;
            if let (Err(message), true) = (saved, hub.handle.is_open()) {
                hub.sound_guard.set(true);
                toggle.set_active(!on);
                hub.sound_guard.set(false);
                hub.error(if message.is_empty() { "Could not update sound setting." } else { &message });
            }
        });
    }

    fn show_power(self: &Rc<Self>) {
        self.reset("power");
        self.populate_grid(tools(&POWER));
        self.entry.grab_focus();
    }

    fn show_about(self: &Rc<Self>) {
        self.reset("about");
        let back = self.page_header("About Dmon");
        let output = self.output.as_ref().and_then(|o| o["name"].as_str());
        let rows = [
            ("Dmon Desktop", self.version.borrow().clone()),
            ("Compositor", self.compositor.borrow().clone()),
            ("Session", if self.output.is_some() { "Wayland · Active".into() } else { "Wayland".into() }),
            ("Output", output.unwrap_or("Unavailable").into()),
            ("Theme", self.palette.borrow().name.clone()),
            ("Host", os_name()),
        ];
        for (title, value) in rows {
            self.add(&self.row_content(&Item::new("", title, &value, "dialog-information-symbolic", "", ""), false));
        }
        back.grab_focus();
    }

    fn show_pins(self: &Rc<Self>, moved: Option<(usize, i32)>) {
        self.reset("pins");
        let back = self.page_header("Pinned applications");
        self.add(&text("Right-click any app or press Ctrl+P to pin/unpin it.", "secondary"));
        let pins = self.pins();
        let mut target = back;
        for (index, id) in pins.iter().enumerate() {
            let row = row_box(4, "");
            let title = self.item(id).map_or_else(|| id.clone(), |i| i.title);
            row.pack_start(&text(&title, ""), true, true, 4);
            let action = |name: &str, symbol: &str, step: i32| {
                let button = self.button(name, &self.symbol(symbol, 14, ""), &[], move |hub| hub.move_pin(index, step));
                if let Some(accessible) = button.accessible() {
                    accessible.set_property("accessible-description", &title);
                }
                row.pack_start(&button, false, false, 0);
                button
            };
            let up = action("Move up", "go-up-symbolic", -1);
            let down = action("Move down", "go-down-symbolic", 1);
            let remove = action("Remove pin", "list-remove-symbolic", 0);
            up.set_sensitive(index > 0);
            down.set_sensitive(index + 1 < pins.len());
            if let Some((_, step)) = moved.filter(|m| m.0 == index) {
                let wanted = if step == 1 { down } else { up };
                target = if wanted.is_sensitive() { wanted } else { remove };
            }
            self.add(&row);
        }
        let recent = row_box(0, "");
        recent.pack_start(&text("Show recent applications", ""), true, true, 4);
        let toggle = middle(gtk::Switch::new());
        toggle.set_active(self.prefs.borrow().show_recent);
        ui::accessible_name(&toggle, "Show recent applications");
        let hub = Rc::downgrade(self);
        toggle.connect_state_set(move |_, on| {
            let Some(hub) = hub.upgrade() else { return glib::Propagation::Proceed };
            let pins = hub.pins();
            let saved = hub.prefs.borrow_mut().save(pins, on);
            match saved {
                Ok(()) => glib::Propagation::Proceed,
                Err(e) => {
                    hub.error(&e);
                    glib::Propagation::Stop
                }
            }
        });
        recent.pack_end(&toggle, false, false, 4);
        self.add(&recent);
        target.grab_focus();
    }

    /// Step 0 removes the pin.
    fn move_pin(self: &Rc<Self>, index: usize, step: i32) {
        let mut pins = self.pins();
        let to = index.saturating_add_signed(step as isize);
        if index >= pins.len() || to >= pins.len() {
            return; // a second click on a button that has moved already
        }
        if step == 0 { drop(pins.remove(index)) } else { pins.swap(index, to) }
        if self.save_pins(pins) {
            self.show_pins(Some((to, step)));
        }
    }

    fn show_themes(self: &Rc<Self>) {
        self.reset("themes");
        let back = self.page_header("Themes");
        let mut paths: Vec<PathBuf> =
            std::fs::read_dir(data_dir().join("branding/themes")).into_iter().flatten().flatten().map(|e| e.path()).collect();
        paths.retain(|p| p.extension().is_some_and(|e| e == "json"));
        paths.sort();
        for path in paths {
            let theme = load_json(&path);
            let id = path.file_stem().unwrap_or_default().to_string_lossy().into_owned();
            let name = theme["name"].as_str().unwrap_or(&id);
            let detail = theme["description"].as_str().unwrap_or("");
            let content = self.row_content(&Item::new("", name, detail, "applications-graphics-symbolic", "fg", ""), false);
            let badge = row_box(5, "theme-badge");
            badge.pack_start(&self.symbol("object-select-symbolic", 13, "on_accent"), false, false, 0);
            badge.pack_start(&text("Active", ""), false, false, 0);
            let state = middle(gtk::Stack::new());
            let arrow = self.symbol("go-next-symbolic", 14, "");
            arrow.set_halign(gtk::Align::End);
            state.add_named(&arrow, "arrow");
            state.add_named(&badge, "active");
            content.pack_end(&state, false, false, 0);
            let chosen = id.clone();
            let row = self.button(name, &content, &["hub-row", "theme-row"], move |hub| {
                let toast = ("Applying theme", "applications-graphics-symbolic", "Applying");
                hub.run_checked(&[&dmon(), "theme", "set", &chosen], Some(toast), Some(Self::refresh_appearance));
            });
            self.add(&row);
            self.theme_rows.borrow_mut().push((id, row, state));
        }
        self.update_theme_rows();
        back.grab_focus();
    }

    fn update_theme_rows(&self) {
        let current = self.palette.borrow().id.clone();
        for (id, row, state) in self.theme_rows.borrow().iter() {
            set_class(row, "theme-current", *id == current);
            state.set_visible_child_name(if *id == current { "active" } else { "arrow" });
        }
    }

    // ---- recent files ----

    fn load_files(self: &Rc<Self>) {
        let hub = self.clone();
        glib::spawn_future_local(async move {
            let found = gio::spawn_blocking(|| {
                let paths = search::user_files(&util::home(), &search::FOLDERS, 4000);
                let recent = newest(&paths, 6);
                let entries: Vec<FileEntry> = paths
                    .into_iter()
                    .filter_map(|path| {
                        let name = path.file_name()?.to_string_lossy().into_owned();
                        let name_norm = normalized(&name);
                        let folder = path.parent().map(short).unwrap_or_default();
                        Some(FileEntry { path, name, name_norm, folder })
                    })
                    .collect();
                (entries, recent)
            });
            let Ok((entries, recent)) = found.await else { return };
            let entries = Rc::new(entries);
            CACHED_FILES.with(|c| *c.borrow_mut() = Some((entries.clone(), recent.clone())));
            if !hub.handle.is_open() {
                return;
            }
            let files_changed = *hub.recent_files.borrow() != recent;
            hub.files.replace(Some(entries));
            hub.recent_files.replace(recent);
            if files_changed {
                for (body, count) in hub.file_cards.borrow().iter() {
                    hub.fill_files(body, *count);
                }
            }
            if hub.page.get() == "search" {
                // the files join the results without moving the selection
                let chosen = hub.grid.borrow().get(hub.selected.get()).map(|e| e.1.id.clone());
                hub.search_changed();
                let at = hub.grid.borrow().iter().position(|e| Some(&e.1.id) == chosen.as_ref());
                if let Some(index) = at {
                    hub.select(index, true);
                }
            }
        });
    }

    fn files_card(self: &Rc<Self>, count: usize) -> gtk::Box {
        let card = self.card("Recent Files", "dmon-file", None);
        let body = column(10, "");
        card.pack_start(&body, false, false, 0);
        self.fill_files(&body, count);
        self.file_cards.borrow_mut().push((body, count));
        card
    }

    fn fill_files(self: &Rc<Self>, body: &gtk::Box, count: usize) {
        empty(body);
        for (path, when) in self.recent_files.borrow().iter().take(count) {
            let name = path.file_name().unwrap_or_default().to_string_lossy().into_owned();
            let row = row_box(12, "");
            let holder = row_box(0, "file-icon");
            let kind = self.app_icon(&Item::new(&format!("@file:{}", path.display()), "", "", "", "", ""));
            holder.set_center_widget(Some(&self.icon(kind.as_ref(), "", 24, "")));
            row.pack_start(&holder, false, false, 0);
            let names = middle(column(1, ""));
            names.pack_start(&flexible(&name, "file-name"), false, false, 0);
            let folder = format!("{}/", path.parent().map(short).unwrap_or_default());
            names.pack_start(&flexible(&folder, "secondary"), false, false, 0);
            row.pack_start(&names, true, true, 0);
            let stamp = ui::label(&age(*when), &["secondary"], 0.0);
            stamp.set_valign(gtk::Align::Start);
            row.pack_end(&stamp, false, false, 0);
            let path = path.clone();
            body.pack_start(&self.button(&name, &row, &["file-row"], move |hub| hub.open_path(&path)), false, false, 0);
        }
        if self.recent_files.borrow().is_empty() {
            let state = if self.files.borrow().is_none() { "Loading recent files…" } else { "No files yet." };
            body.pack_start(&text(state, "secondary"), false, false, 0);
        }
        body.show_all();
    }

    // ---- system load ----

    fn system_card(self: &Rc<Self>) -> gtk::Box {
        let card = self.card("System", "dmon-screen", None);
        let mut meters = Vec::new();
        for (title, symbol) in [("CPU", "computer-symbolic"), ("RAM", "dmon-ram"), ("Home", "dmon-disk")] {
            let row = row_box(12, "");
            row.pack_start(&self.symbol(symbol, 24, "fg"), false, false, 0);
            let name = text(title, "");
            name.set_size_request(38, -1);
            row.pack_start(&name, false, false, 0);
            let side = column(5, "");
            let value = ui::label("…", &["meter-value"], 1.0);
            let bar = gtk::DrawingArea::new();
            bar.set_size_request(-1, 8);
            let fraction = Rc::new(Cell::new(0.0));
            // drawn here so that the user's GTK theme cannot grey it
            let (hub, share) = (Rc::downgrade(self), fraction.clone());
            bar.connect_draw(move |bar, cr| {
                if let Some(hub) = hub.upgrade() {
                    let (w, h) = (bar.allocated_width() as f64, bar.allocated_height() as f64);
                    for (share, name) in [(1.0, "elevated"), (share.get(), "accent")] {
                        if share > 0.0 {
                            let (r, g, b) = rgb(&hub.palette.borrow().colors, name);
                            cr.set_source_rgb(r, g, b);
                            theme::rounded_rect(cr, 0.0, 0.0, h.max(w * share), h, h / 2.0);
                            let _ = cr.fill();
                        }
                    }
                }
                glib::Propagation::Proceed
            });
            side.pack_start(&value, false, false, 0);
            side.pack_start(&bar, false, false, 0);
            row.pack_start(&side, true, true, 0);
            card.pack_start(&row, false, false, 2);
            meters.push(Meter { value, bar, fraction });
        }
        self.meters.replace(meters);
        self.cpu.set(None);
        self.refresh_meters();
        let hub = Rc::downgrade(self);
        let timer = glib::timeout_add_local(Duration::from_secs(1), move || {
            let Some(hub) = hub.upgrade() else { return glib::ControlFlow::Break };
            hub.refresh_meters();
            glib::ControlFlow::Continue
        });
        self.meter_timer.replace(Some(timer));
        card
    }

    fn refresh_meters(&self) {
        let meters = self.meters.borrow();
        let put = |index: usize, text: String, share: f64| {
            meters[index].value.set_text(&text);
            meters[index].fraction.set(share.clamp(0.0, 1.0));
            meters[index].bar.queue_draw();
        };
        let gib = |bytes: u64| bytes as f64 / (1u64 << 30) as f64;
        if let Some(now) = cpu_times(&util::read_trim("/proc/stat")) {
            if let Some(before) = self.cpu.replace(Some(now)) {
                let share = now.0.saturating_sub(before.0) as f64 / now.1.saturating_sub(before.1).max(1) as f64;
                put(0, format!("{:.0}%", share * 100.0), share);
            }
        }
        if let Some((used, size)) = memory(&util::read_trim("/proc/meminfo")) {
            put(1, format!("{:.1} / {:.0} GB", gib(used), gib(size)), used as f64 / size.max(1) as f64);
        }
        if let Some((used, size)) = disk(&util::home()) {
            put(2, format!("{:.0} / {:.0} GB", gib(used), gib(size)), used as f64 / size.max(1) as f64);
        }
    }

    fn stop_meters(&self) {
        if let Some(timer) = self.meter_timer.take() {
            timer.remove();
        }
    }

    // ---- search and keys ----

    fn search_changed(self: &Rc<Self>) {
        let query = self.entry.text().trim().to_string();
        let side = gtk::EntryIconPosition::Secondary;
        self.entry.set_icon_from_icon_name(side, (!query.is_empty()).then_some("edit-clear-symbolic"));
        self.entry.set_icon_sensitive(side, !query.is_empty());
        if self.page.get() == "workspaces" {
            return self.render_workspaces();
        }
        if query.is_empty() {
            return self.build_home();
        }
        self.reset("search");
        let wanted = normalized(&query);
        let files: Vec<IndexedItem> = self.files.borrow().iter().flat_map(|f| f.iter()).filter_map(|entry| {
            wanted.split_whitespace().all(|w| entry.name_norm.contains(w)).then(|| IndexedItem {
                item: Item::new(&format!("@file:{}", entry.path.display()), &entry.name, &entry.folder, "", "", ""),
                title: entry.name_norm.clone(),
                details: String::new(),
                searchable: entry.name_norm.clone(),
            })
        }).collect();
        // literal app matches, then files, then scattered-letter app matches
        let found = search::search_indexed(&self.indexed_items, &wanted, 24);
        let (mut literal, mut loose) = (Vec::new(), Vec::new());
        for entry in found {
            if search::contains_terms(&entry.searchable, &wanted) {
                literal.push(entry.item.clone());
            } else {
                loose.push(entry.item.clone());
            }
        }
        let file_matches = search::search_indexed(&files, &wanted, 8).into_iter().map(|e| e.item.clone());
        self.populate_grid(literal.into_iter().chain(file_matches).chain(loose).collect());
    }

    fn key_pressed(self: &Rc<Self>, event: &gdk::EventKey) -> bool {
        let (pressed, ctrl) = (event.keyval(), event.state().contains(gdk::ModifierType::CONTROL_MASK));
        let letter = pressed.to_lower();
        let focus = self.window.focused_widget();
        let on_entry = focus.as_ref() == Some(self.entry.upcast_ref());
        let on_grid = focus.as_ref().is_some_and(|f| self.grid.borrow().iter().any(|e| e.0 == *f));
        let (index, count) = (self.selected.get(), self.grid.borrow().len());
        let chosen = self.grid.borrow().get(index).map(|e| e.1.clone());
        match pressed {
            key::Escape => {
                if self.page.get() == "workspaces" {
                    if self.entry.text().is_empty() {
                        ui::close_later(self.handle);
                    } else {
                        self.entry.set_text("");
                    }
                } else if !["home", "search"].contains(&self.page.get()) {
                    self.later(Self::back);
                } else if self.entry.text().is_empty() {
                    ui::close_later(self.handle);
                } else {
                    self.entry.set_text("");
                    self.entry.grab_focus();
                }
                return true;
            }
            key::slash if !focus.is_some_and(|f| f.is::<gtk::Entry>()) => {
                self.entry.grab_focus();
                return true;
            }
            _ if ctrl && letter == key::k => {
                self.entry.grab_focus();
                return true;
            }
            _ => {}
        }
        let Some(chosen) = chosen else { return false };
        match pressed {
            key::Left | key::Right if on_entry && self.page.get() == "workspaces" => false,
            _ if ctrl && letter == key::p && self.can_pin(&chosen.id) => {
                self.later(move |hub| hub.toggle_pin(&chosen.id));
                true
            }
            key::Return | key::KP_Enter => {
                let highlighted = || self.grid.borrow().iter().any(|e| e.0.style_context().has_class("is-selected"));
                let run = on_grid || (on_entry && (self.page.get() != "home" || highlighted()));
                if run && chosen.id == SLEEP_TOOL {
                    self.sleep_key.set(Some(pressed));
                } else if run {
                    self.later(move |hub| hub.run_item(&chosen));
                }
                run
            }
            key::Right | key::Left | key::Down | key::Up if on_entry || on_grid => {
                let columns = self.columns.get();
                match pressed {
                    key::Right => self.select(index + 1, true),
                    key::Left => self.select(index.saturating_sub(1), true),
                    key::Down if on_entry && index == 0 && self.page.get() != "workspaces" => {
                        let first = self.grid.borrow()[0].0.clone();
                        first.grab_focus();
                    }
                    key::Down if index + columns < count => self.select(index + columns, true),
                    key::Up if index >= columns => self.select(index - columns, true),
                    key::Up => self.entry.grab_focus(),
                    _ => {}
                }
                true
            }
            _ => false,
        }
    }

    // ---- appearance ----

    /// The Dmon lion with its lime border lines tinted to the active theme accent.
    fn load_mark(&self) {
        let accent = self
            .palette
            .borrow()
            .colors
            .get("accent")
            .and_then(|h| hex_rgb(h))
            .unwrap_or((0xB8, 0xF5, 0x3D));
        thread_local! {
            static MARK_CACHE: RefCell<Option<(i32, (u8, u8, u8), cairo::Surface)>> = const { RefCell::new(None) };
        }
        if let Some(surface) = MARK_CACHE.with(|c| {
            c.borrow().as_ref().and_then(|(s, a, surf)| (*s == self.scale && *a == accent).then(|| surf.clone()))
        }) {
            self.logo.set_from_surface(Some(&surface));
            return;
        }
        let svg = std::fs::read_to_string(data_dir().join("assets/brand/svg/dmon-mark.svg")).unwrap_or_default();
        match tinted_mark_surface(&svg, 58, self.scale, accent) {
            Some(mark) => {
                MARK_CACHE.with(|c| *c.borrow_mut() = Some((self.scale, accent, mark.clone())));
                self.logo.set_from_surface(Some(&mark));
            }
            None => self.logo.set_from_icon_name(Some("view-grid-symbolic"), gtk::IconSize::Dialog),
        }
    }

    fn style(&self) {
        let palette = self.palette.borrow();
        if let Some(settings) = gtk::Settings::default() {
            settings.set_gtk_application_prefer_dark_theme(!palette.light);
        }
        if let Err(e) = self.provider.load_from_data(palette.sheet().as_bytes()) {
            eprintln!("hub styles failed to load: {e}");
        }
    }

    fn panel_background(&self, w: i32, h: i32) -> Result<ImageSurface, cairo::Error> {
        let scale = self.scale.max(1);
        let needs_rebuild = self.panel_bg.borrow().as_ref().is_none_or(|bg| {
            bg.width() != w * scale || bg.height() != h * scale
        });
        if !needs_rebuild {
            if let Some(bg) = self.panel_bg.borrow().as_ref() {
                return Ok(bg.clone());
            }
        }
        let surface = ImageSurface::create(Format::ARgb32, w * scale, h * scale)?;
        surface.set_device_scale(scale as f64, scale as f64);
        let cr = cairo::Context::new(&surface)?;
        let (wf, hf) = (w as f64, h as f64);
        let palette = self.palette.borrow();
        cr.save()?;
        theme::rounded_rect(&cr, 0.5, 0.5, wf - 1.0, hf - 1.0, RADIUS);
        cr.clip();
        let backdrop = self.backdrop.borrow();
        if let Some(picture) = backdrop.as_ref() {
            cr.set_source_surface(picture, 0.0, 0.0)?;
            cr.paint()?;
        }
        let (r, g, b) = rgb(&palette.colors, if palette.light { "bg1" } else { "bg0" });
        let veil = if palette.light { 0.95 } else { 0.89 };
        cr.set_source_rgba(r, g, b, if backdrop.is_some() { veil } else { 1.0 });
        cr.paint()?;
        cr.restore()?;
        cr.save()?;
        theme::rounded_rect(&cr, 0.75, 0.75, wf - 1.5, hf - 1.5, RADIUS - 0.5);
        theme::stroke_edge(&cr, &palette.colors, (wf, hf), [0.9, 0.9, 0.7]);
        cr.restore()?;
        drop(cr);
        self.panel_bg.replace(Some(surface.clone()));
        Ok(surface)
    }

    fn draw(&self, cr: &cairo::Context) -> Result<(), cairo::Error> {
        let (w, h) = (self.panel.allocated_width(), self.panel.allocated_height());
        if w <= 0 || h <= 0 {
            return Ok(());
        }
        let bg = self.panel_background(w, h)?;
        cr.set_source_surface(&bg, 0.0, 0.0)?;
        cr.paint()
    }

    fn refresh_backdrop(self: &Rc<Self>) {
        let key = wallpaper().and_then(|path| {
            let modified = path.metadata().ok()?.modified().ok()?.duration_since(UNIX_EPOCH).ok()?.as_nanos();
            Some((path, modified, self.panel_width, self.panel_height, self.scale))
        });
        if key == *self.backdrop_key.borrow() {
            return;
        }
        self.backdrop_key.replace(key.clone());
        match key {
            None => {
                self.backdrop.replace(None);
                self.panel_bg.replace(None);
                self.panel.queue_draw();
            }
            Some(key) => {
                if let Some(cached) = CACHED_BACKDROP.with(|c| {
                    c.borrow().as_ref().and_then(|(k, surf)| (*k == key).then(|| surf.clone()))
                }) {
                    self.backdrop.replace(Some(cached));
                    self.panel_bg.replace(None);
                    self.panel.queue_draw();
                } else if !self.backdrop_loading.get() {
                    self.load_backdrop(key);
                }
            }
        }
    }

    fn load_backdrop(self: &Rc<Self>, key: BackdropKey) {
        self.backdrop_loading.set(true);
        let hub = self.clone();
        glib::spawn_future_local(async move {
            let wanted = key.clone();
            let pixels = gio::spawn_blocking(move || blurred(&wanted).and_then(surface_bytes)).await.ok().flatten();
            hub.backdrop_loading.set(false);
            if !hub.handle.is_open() {
                return;
            }
            let current = hub.backdrop_key.borrow().clone();
            if current.as_ref() != Some(&key) {
                return current.into_iter().for_each(|key| hub.load_backdrop(key));
            }
            let picture = pixels.and_then(|(data, w, h, stride)| {
                ImageSurface::create_for_data(data, Format::ARgb32, w, h, stride).ok()
            });
            if let Some(picture) = &picture {
                picture.set_device_scale(hub.scale as f64, hub.scale as f64);
                CACHED_BACKDROP.with(|c| *c.borrow_mut() = Some((key.clone(), picture.clone())));
            }
            hub.backdrop.replace(picture);
            hub.panel_bg.replace(None);
            hub.panel.queue_draw();
        });
    }

    fn watch_appearance(self: &Rc<Self>) {
        let [state, fallback] = wallpaper_files();
        let watched = Rc::new([theme::tokens_path(), state, fallback]);
        for directory in [watched[0].parent(), watched[1].parent()].into_iter().flatten() {
            let monitor = gio::File::for_path(directory)
                .monitor_directory(gio::FileMonitorFlags::WATCH_MOVES, None::<&gio::Cancellable>);
            let Ok(monitor) = monitor else { continue };
            let (hub, watched) = (Rc::downgrade(self), watched.clone());
            monitor.connect_changed(move |_, file, other, _| {
                let ours = |f: &gio::File| f.path().is_some_and(|p| watched.contains(&p));
                let Some(hub) = hub.upgrade() else { return };
                if !(ours(file) || other.is_some_and(ours)) || hub.appearance_timer.borrow().is_some() {
                    return;
                }
                // several files change together
                let later = hub.clone();
                let timer = glib::timeout_add_local_once(Duration::from_millis(35), move || {
                    later.appearance_timer.take();
                    later.refresh_appearance();
                });
                hub.appearance_timer.replace(Some(timer));
            });
            self.watches.borrow_mut().push(monitor);
        }
    }

    fn refresh_appearance(self: &Rc<Self>) {
        let changed = Palette::read().filter(|p| *p != *self.palette.borrow());
        if let Some(palette) = changed {
            set_class(&self.window, "hub-palette-switch", true);
            if let Some(timer) = self.palette_timer.take() {
                timer.remove();
            }
            let hub = self.clone();
            let timer = glib::timeout_add_local_once(Duration::from_millis(160), move || {
                hub.palette_timer.take();
                set_class(&hub.window, "hub-palette-switch", false);
            });
            self.palette_timer.replace(Some(timer));
            self.palette.replace(palette);
            self.panel_bg.replace(None);
            self.active_nav.set("");
            self.style();
            self.load_mark();
            for (image, name, size, tone) in self.symbols.borrow().iter() {
                let Some(image) = image.upgrade() else { continue };
                image.set_from_surface(self.symbol_surface(name, *size, tone).as_ref());
            }
            self.update_theme_rows();
            if self.page.get() == "about" {
                self.show_about();
            }
            self.panel.queue_draw();
        }
        self.refresh_backdrop();
    }

    // ---- opening and closing ----

    fn read_versions(self: &Rc<Self>) {
        let hub = self.clone();
        glib::spawn_future_local(async move {
            if let Ok(version) = Self::output(&[&dmon(), "--version"]).await {
                hub.version.replace(version.trim_start_matches("dmon ").to_string());
            }
            let info = Self::output(&["swaymsg", "-rt", "get_version"]).await.unwrap_or_default();
            if let Ok(info) = serde_json::from_str::<Value>(&info) {
                let fx = info["sway_original_version"].as_str().is_some_and(|v| !v.is_empty());
                let version = info["human_readable"].as_str().unwrap_or("");
                hub.compositor.replace(format!("{} {version}", if fx { "SwayFX" } else { "Sway" }).trim().to_string());
            }
            if hub.handle.is_open() && hub.page.get() == "about" {
                hub.show_about();
            }
        });
    }

    /// Clicks on the other monitors close the hub as well.
    fn cover_other_monitors(&self) {
        let Some(display) = gdk::Display::default() else { return };
        for monitor in (0..display.n_monitors()).filter_map(|i| display.monitor(i)) {
            if Some(&monitor) == self.monitor.as_ref() {
                continue;
            }
            let window = gtk::Window::new(gtk::WindowType::Toplevel);
            window.set_decorated(false);
            window.set_app_paintable(true);
            window.set_visual(WidgetExt::screen(&window).and_then(|s| s.rgba_visual()).as_ref());
            set_class(&window, "dmon-hub-window", true);
            window.init_layer_shell();
            window.set_namespace("dmon-hub-dismiss");
            window.set_layer(Layer::Overlay);
            window.set_keyboard_mode(KeyboardMode::None);
            window.set_exclusive_zone(-1);
            motion::full_screen(&window);
            window.set_monitor(&monitor);
            ui::close_on_release(&window, self.handle, Rc::new(Cell::new(true)));
            motion::clear_background(&window, !self.palette.borrow().light);
            window.show();
            self.dismissers.borrow_mut().push(window);
        }
    }

    fn close(&self) {
        self.cleanup_settings();
        self.stop_meters();
        for timer in [&self.appearance_timer, &self.palette_timer] {
            if let Some(timer) = timer.take() {
                timer.remove();
            }
        }
        for monitor in self.watches.take() {
            monitor.cancel();
        }
        for window in self.dismissers.take() {
            // SAFETY: our own toplevel, referenced nowhere else.
            unsafe { window.destroy() };
        }
        let _ = std::fs::remove_file(output_file());
        refresh_bar_button();
    }
}

pub fn dmon() -> String {
    let found = glib::find_program_in_path("dmon").unwrap_or_else(|| util::home().join(".local/bin/dmon"));
    found.to_string_lossy().into_owned()
}

fn os_name() -> String {
    let info = std::fs::read_to_string("/etc/os-release").unwrap_or_default();
    let name = info.lines().find_map(|l| l.strip_prefix("PRETTY_NAME=")).map(|n| n.trim_matches(['"', '\'']));
    name.filter(|n| !n.is_empty()).unwrap_or("Linux").to_string()
}

fn terminal() -> Option<&'static str> {
    ["kitty", "foot"].into_iter().find(|t| glib::find_program_in_path(t).is_some())
}

fn screenshot_sound() -> bool {
    let text = std::fs::read_to_string(util::config_home().join("dmon/config.toml")).unwrap_or_default();
    let config = text.parse::<toml::Table>().unwrap_or_default();
    config.get("sound").and_then(|s| s.get("screenshot")).and_then(toml::Value::as_bool).unwrap_or(true)
}

/// Read by the bar button, to light up on the right monitor.
fn output_file() -> PathBuf {
    util::runtime_dir().join("dmon-hub-output")
}

fn refresh_bar_button() {
    ui::spawn(&["pkill", "-u", &util::uid().to_string(), "-RTMIN+17", "-x", "waybar"]);
}

/// Resolve the usual defaults to real desktop IDs, so they can be moved like any app.
fn default_apps(apps: &BTreeMap<String, gio::DesktopAppInfo>) -> Vec<Item> {
    let links: [(&str, &str, &str, Option<gio::AppInfo>, [&str; 3]); 3] = [
        ("Terminal", "utilities-terminal-symbolic", "lime", None,
            ["kitty.desktop", "foot.desktop", "org.gnome.Terminal.desktop"]),
        ("Files", "folder-symbolic", "amber", gio::AppInfo::default_for_type("inode/directory", false),
            ["org.gnome.Nautilus.desktop", "thunar.desktop", "org.kde.dolphin.desktop"]),
        ("Browser", "web-browser-symbolic", "blue", gio::AppInfo::default_for_uri_scheme("https"),
            ["firefox.desktop", "chromium.desktop", "org.mozilla.firefox.desktop"]),
    ];
    let mut found: Vec<Item> = Vec::new();
    for (title, symbol, tone, default, choices) in links {
        let default = default.and_then(|d| d.id()).map(|i| i.to_string());
        let id = default.into_iter().chain(choices.map(String::from)).find(|i| apps.contains_key(i));
        if let Some(id) = id {
            found.retain(|i| i.id != id);
            found.push(Item::new(&id, title, &apps[&id].display_name(), symbol, tone, ""));
        }
    }
    found
}

fn build_header(hub: &Rc<Hub>) -> gtk::Box {
    let header = row_box(18, "");
    header.pack_start(&hub.logo, false, false, 6);
    let titles = middle(column(2, ""));
    titles.pack_start(&text("Dmon Hub", "brand"), false, false, 0);
    titles.pack_start(&text("Launch · Create · Control", "tagline"), false, false, 0);
    header.pack_start(&titles, true, true, 0);
    let gear = hub.button("Preferences", &hub.symbol("preferences-system-symbolic", 22, "fg"), &["round"], Hub::show_preferences);
    header.pack_end(&middle(gear), false, false, 0);
    let chip = middle(row_box(8, "super-chip"));
    chip.pack_start(&hub.symbol("dmon-super", 16, "fg"), false, false, 0);
    chip.pack_start(&text("Super", ""), false, false, 0);
    header.pack_end(&chip, false, false, 0);
    header.pack_end(&hub.next_event, false, false, 0);
    header
}

fn build_sidebar(hub: &Rc<Hub>) -> gtk::Box {
    let sidebar = column(6, "");
    sidebar.set_size_request(188, -1);
    sidebar.set_hexpand(false); // the account labels must not widen the column
    for (page, title, symbol) in SECTIONS {
        let content = row_box(14, "");
        let glyph = row_box(0, "");
        content.pack_start(&glyph, false, false, 0);
        content.pack_start(&text(title, "nav-label"), true, true, 0);
        let button = hub.button(title, &content, &["nav"], move |hub| match page {
            "home" => hub.go_home(),
            "preferences" => hub.show_preferences(),
            _ => hub.show_section(page),
        });
        sidebar.pack_start(&button, false, false, 0);
        hub.nav.borrow_mut().push(NavEntry { page, button, glyph, symbol });
    }
    let user = row_box(4, "user-card");
    user.pack_start(&hub.identity, true, true, 0);
    let power = hub.symbol("system-shutdown-symbolic", 20, "fg");
    let power = hub.button("Power and session", &power, &["round-flat"], Hub::show_power);
    user.pack_end(&middle(power), false, false, 0);
    sidebar.pack_end(&user, false, false, 0);
    sidebar
}

fn build_search(hub: &Rc<Hub>) -> gtk::Overlay {
    let entry = &hub.entry;
    entry.set_placeholder_text(Some(HUB_SEARCH));
    set_class(entry, "hub-search", true);
    entry.set_icon_from_icon_name(gtk::EntryIconPosition::Primary, Some("system-search-symbolic"));
    entry.set_icon_sensitive(gtk::EntryIconPosition::Secondary, false);
    entry.connect_icon_release(|entry, position, _| {
        if position == gtk::EntryIconPosition::Secondary {
            entry.set_text("");
        }
    });
    let h = hub.clone();
    entry.connect_changed(move |_| h.search_changed());
    ui::accessible_name(entry, "Search Dmon Hub");
    let row = gtk::Overlay::new();
    row.add(entry);
    let chip = middle(text("Ctrl K", "key-chip"));
    chip.set_halign(gtk::Align::End);
    chip.set_margin_end(46);
    row.add_overlay(&chip);
    row.set_overlay_pass_through(&chip, true);
    row
}

pub fn build(handle: Handle) -> Popup {
    let workspaces = host::arg_value("--section").as_deref() == Some("workspaces");
    let Card { window, reveal } = ui::card(handle, "Dmon Command Hub", "dmon-hub-window", "dmon-command-hub");
    set_class(&window, "hub-window-reduced", !motion::motion_enabled());
    let monitor = anchor::active_monitor(&window);
    let bounds = monitor.as_ref().map_or((PANEL.0 + 48, PANEL.1 + 90), |m| (m.geometry().width(), m.geometry().height()));
    let catalog = load_catalog();
    let defaults = catalog.aliases.iter().map(|a| a.id.clone()).chain(PINNABLE_TOOLS.map(String::from)).collect();
    let (cached_files, cached_recent) = CACHED_FILES
        .with(|c| c.borrow().clone())
        .map_or((None, Vec::new()), |(f, r)| (Some(f), r));
    let notice = text("", "error");
    notice.set_line_wrap(true);
    notice.set_no_show_all(true);
    let provider = gtk::CssProvider::new();

    let hub = Rc::new(Hub {
        handle,
        window: window.clone(),
        scale: monitor.as_ref().map_or(1, |m| m.scale_factor()),
        output: anchor::active_output(),
        monitor,
        panel_width: PANEL.0.min(bounds.0 - 48).max(720),
        panel_height: PANEL.1.min(bounds.1 - 90).max(460),
        apps: catalog.apps,
        aliases: catalog.aliases,
        items: catalog.items,
        indexed_items: catalog.indexed_items,
        prefs: RefCell::new(Preferences::load(defaults)),
        palette: RefCell::new(Palette::read().unwrap_or_else(Palette::void)),
        provider: provider.clone(),
        symbols: RefCell::default(),
        panel: column(0, "hub"),
        logo: gtk::Image::new(),
        entry: gtk::Entry::new(),
        notice,
        content: column(14, ""),
        scroller: gtk::ScrolledWindow::new(None::<&gtk::Adjustment>, None::<&gtk::Adjustment>),
        nav: RefCell::default(),
        identity: row_box(0, ""),
        next_event: middle(row_box(0, "")),
        page: Cell::new("home"),
        active_nav: Cell::new(""),
        settings_cleanup: RefCell::default(),
        grid: RefCell::default(),
        workspaces: RefCell::default(),
        selected: Cell::new(0),
        sleep_key: Cell::new(None),
        columns: Cell::new(2),
        files: RefCell::new(cached_files),
        recent_files: RefCell::new(cached_recent),
        file_cards: RefCell::default(),
        theme_rows: RefCell::default(),
        meters: RefCell::default(),
        cpu: Cell::new(None),
        meter_timer: RefCell::default(),
        pending: Cell::new(false),
        sound_guard: Cell::new(false),
        version: RefCell::new("Unavailable".into()),
        compositor: RefCell::new("Unavailable".into()),
        backdrop: RefCell::default(),
        backdrop_key: RefCell::default(),
        backdrop_loading: Cell::new(false),
        panel_bg: RefCell::default(),
        watches: RefCell::default(),
        appearance_timer: RefCell::default(),
        palette_timer: RefCell::default(),
        dismissers: RefCell::default(),
        account_tab: Cell::new("overview"),
        youtube_limit: Cell::new(12),
        drive_group: Cell::new("All"),
        account_generation: Cell::new(0),
    });
    hub.style();
    host::install_css(provider);
    hub.load_mark();

    let panel = &hub.panel;
    panel.set_app_paintable(true);
    let painter = Rc::downgrade(&hub);
    panel.connect_draw(move |_, cr| {
        if let Some(Err(e)) = painter.upgrade().map(|hub| hub.draw(cr)) {
            eprintln!("hub background: {e}");
        }
        glib::Propagation::Proceed
    });
    reveal.add(panel);
    let frame = column(18, "hub-body");
    panel.pack_start(&frame, true, true, 0);
    frame.pack_start(&build_header(&hub), false, false, 0);
    frame.pack_start(&build_search(&hub), false, false, 0);
    let body = row_box(20, "");
    body.pack_start(&build_sidebar(&hub), false, false, 0);
    let main = column(8, "");
    main.pack_start(&hub.notice, false, false, 0);
    set_class(&hub.scroller, "hub-scroll", true);
    hub.scroller.set_policy(gtk::PolicyType::Never, gtk::PolicyType::Automatic);
    hub.scroller.add(&hub.content);
    main.pack_start(&hub.scroller, true, true, 0);
    body.pack_start(&main, true, true, 0);
    frame.pack_start(&body, true, true, 0);
    hub.fill_identity();
    hub.watch_appearance();

    let keyed = hub.clone();
    window.connect_key_press_event(move |_, event| {
        if keyed.key_pressed(event) { glib::Propagation::Stop } else { glib::Propagation::Proceed }
    });
    let keyed = hub.clone();
    window.connect_key_release_event(move |_, event| {
        if keyed.sleep_key.get() == Some(event.keyval()) {
            keyed.sleep_key.set(None);
            keyed.later(|hub| hub.power(SLEEP_TOOL));
            glib::Propagation::Stop
        } else {
            glib::Propagation::Proceed
        }
    });

    let (opened, shown) = (hub.clone(), window.clone());
    let settings = host::arg_value("--settings");
    Popup {
        window,
        show: Box::new(move || {
            let name = opened.output.as_ref().and_then(|o| o["name"].as_str()).unwrap_or("");
            if let Err(e) = std::fs::write(output_file(), name) {
                eprintln!("dmon-hub-output: {e}");
            }
            if let Some(monitor) = &opened.monitor {
                shown.set_monitor(monitor);
            }
            opened.panel.set_size_request(opened.panel_width, opened.panel_height);
            opened.refresh_backdrop();
            motion::clear_background(&shown, !opened.palette.borrow().light);
            shown.show_all();
            match settings.as_deref() {
                Some("wifi") => opened.show_wifi_settings(),
                Some("hotspot") => opened.show_hotspot_settings(None, false),
                Some("hotspot-edit") => opened.show_hotspot_settings(Some(false), false),
                Some("hotspot-password") => opened.show_hotspot_settings(Some(true), false),
                Some("sound") => opened.show_sound_settings(),
                Some("notifications") => opened.show_notification_settings(),
                Some("desktop-widgets") => opened.show_desktop_widgets(),
                Some("focus") => opened.show_exam_settings(),
                Some(_) => opened.show_preferences(),
                None if workspaces => opened.show_section("workspaces"),
                None => {
                    opened.build_home();
                    opened.entry.grab_focus();
                }
            }
            motion::show_card(&shown, &reveal);
            opened.cover_other_monitors();
            refresh_bar_button();
            let deferred = opened.clone();
            glib::timeout_add_local_once(Duration::from_millis(280), move || {
                if !deferred.handle.is_open() {
                    return;
                }
                deferred.load_files();
                deferred.read_versions();
                deferred.sync_account(false);
            });
        }),
        cleanup: Box::new(move || hub.close()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn system_load_figures() {
        assert_eq!(cpu_times("cpu  10 20 30 400 50 6 7 8 9 9\ncpu0 1"), Some((81, 531)));
        assert_eq!(cpu_times("garbage"), None);
        let text = "MemTotal:       100 kB\nMemFree: 5 kB\nMemAvailable:    40 kB\n";
        assert_eq!(memory(text), Some((60 * 1024, 100 * 1024)));
    }

    #[test]
    fn stored_ids_are_unique_strings() {
        assert_eq!(ids(&json!(["a", 3, "b", "a"])), ["a", "b"]);
        assert!(ids(&json!("a")).is_empty());
    }

    #[test]
    fn ages() {
        let ago = |s| age(SystemTime::now() - Duration::from_secs(s));
        assert_eq!([ago(5), ago(125), ago(7300), ago(200_000)], ["now", "2 min ago", "2 h ago", "2 d ago"]);
    }
}
