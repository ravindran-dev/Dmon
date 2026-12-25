mod actions;
mod icons;
mod pages;
pub mod widgets;

use crate::{discovery, downloads, platform, state, stores, telemetry};
use gtk::{gio, glib, prelude::*};
use serde_json::{Value, json};
use std::cell::{Cell, RefCell};
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::Duration;
use widgets::*;

const PAGES: [(&str, &str); 8] = [
    ("Home", "go-home-symbolic"),
    ("Library", "view-grid-symbolic"),
    ("Store", "system-software-install-symbolic"),
    ("Game Pass", "applications-games-symbolic"),
    ("Achievements", "emblem-favorite-symbolic"),
    ("Friends & Party", "system-users-symbolic"),
    ("Downloads", "folder-download-symbolic"),
    ("Settings", "emblem-system-symbolic"),
];
const ACHIEVEMENTS: [(&str, &str, &str); 4] = [
    (
        "First Launch",
        "Launch a game from Dmon.",
        "media-playback-start-symbolic",
    ),
    ("Collector", "Favorite three games.", "starred-symbolic"),
    (
        "Game Hopper",
        "Launch three different games from Dmon.",
        "view-grid-symbolic",
    ),
    (
        "Player One",
        "Connect a controller while using the hub.",
        "input-gaming-symbolic",
    ),
];
const CLIENTS: &[&str] = &[
    "steam.desktop",
    "com.valvesoftware.Steam.desktop",
    "lutris.desktop",
    "net.lutris.Lutris.desktop",
    "heroic.desktop",
    "com.heroicgameslauncher.hgl.desktop",
    "com.usebottles.bottles.desktop",
];
const GENRES: &[(&str, &str)] = &[
    ("ActionGame", "Action"),
    ("AdventureGame", "Adventure"),
    ("ArcadeGame", "Arcade"),
    ("BoardGame", "Board"),
    ("CardGame", "Card"),
    ("PuzzleGame", "Puzzle"),
    ("RolePlaying", "RPG"),
    ("Shooter", "FPS"),
    ("Simulation", "Simulation"),
    ("SportsGame", "Sports"),
    ("StrategyGame", "Strategy"),
    ("KidsGame", "Kids"),
    ("LogicGame", "Puzzle"),
    ("BlocksGame", "Puzzle"),
];

#[derive(Clone, Default)]
struct Game {
    key: String,
    name: String,
    kind: String,
    status: String,
    installed: bool,
    id: String,
    cover: Option<PathBuf>,
    banner: Option<PathBuf>,
    location: Option<PathBuf>,
    command: String,
    genre: String,
    app: Option<gio::AppInfo>,
    uri: String,
    description: String,
    runner: String,
    size: u64,
    version: String,
    last_played: u64,
    executable: Option<PathBuf>,
}
#[derive(Clone)]
struct Meter {
    row: Row,
    value: gtk::Label,
    detail: gtk::Label,
    area: gtk::DrawingArea,
    fraction: Rc<Cell<f64>>,
}
impl Meter {
    fn new(name: &str) -> Self {
        let row = style(col(4), "metric-tile");
        add(&row, &label(name, "muted metric-label"));
        let value = label("—", "metric-value");
        add(&row, &value);
        let (area, fraction) = meter(0.);
        add(&row, &area);
        let detail = clipped("—", "muted metric-detail", 14);
        add(&row, &detail);
        Self {
            row,
            value,
            detail,
            area,
            fraction,
        }
    }
    fn update(&self, value: Option<f64>, detail: &str) {
        self.value.set_text(
            &value
                .map(|n| format!("{:.0}%", 100. * n))
                .unwrap_or_else(|| "—".into()),
        );
        self.detail
            .set_text(if detail.is_empty() { "—" } else { detail });
        self.detail
            .set_tooltip_text((!detail.is_empty()).then_some(detail));
        self.fraction.set(value.unwrap_or_default());
        self.area.queue_draw();
    }
}

#[derive(Default)]
struct Session {
    games: Vec<Game>,
    local: BTreeMap<String, discovery::LocalTitle>,
    steam: Vec<discovery::SteamTitle>,
    samples: HashMap<String, (u64, std::time::Instant)>,
    rates: HashMap<String, f64>,
    transfers: BTreeMap<String, stores::Transfer>,
    saved: Value,
    aliases: HashMap<String, String>,
    page: String,
    query: String,
    filter: String,
    selection: String,
    detail_back: (String, f64),
    library_limit: usize,
    searched: String,
    offers: Vec<stores::Offer>,
    search_pending: bool,
    error: String,
    query_seq: u64,
    controllers: Vec<String>,
    artwork_inflight: BTreeSet<(String, String, String)>,
    artwork_tried: BTreeSet<(String, String, String)>,
    steam_misses: BTreeSet<String>,
    pending: BTreeSet<String>,
    profile: String,
    profiles: Vec<String>,
    devices: Vec<platform::Gpu>,
    old_cpu: Option<(i64, i64)>,
    fans: Option<PathBuf>,
    polling: bool,
}
struct Hub {
    win: gtk::ApplicationWindow,
    page: Row,
    page_scroll: gtk::ScrolledWindow,
    sidebar: Row,
    downloads: Row,
    controller: Row,
    info: gtk::InfoBar,
    notice: gtk::Label,
    search: gtk::SearchEntry,
    profile_status: gtk::Label,
    header_settings: gtk::Button,
    logo: gtk::Image,
    nav: RefCell<HashMap<String, gtk::Button>>,
    cpu: Meter,
    gpu: Meter,
    ram: Meter,
    fan_status: gtk::Label,
    profile: gtk::ComboBoxText,
    fan: gtk::ComboBoxText,
    size: gtk::SizeGroup,
    hero: RefCell<Option<gtk::Overlay>>,
    widgets_loading: Cell<bool>,
    data: RefCell<Session>,
    provider: gtk::CssProvider,
    tray: RefCell<Option<actions::Tray>>,
    closed: Cell<bool>,
    sway_restore: RefCell<Option<String>>,
}
fn saved_object() -> Value {
    let mut saved = state::load(&platform::settings_path())["data"].clone();
    if !saved.is_object() {
        saved = json!({})
    }
    for key in ["favorites", "recent", "milestones", "played"] {
        if !saved[key].is_array() {
            saved[key] = json!([])
        }
    }
    for key in ["stores", "options", "custom"] {
        if !saved[key].is_object() {
            saved[key] = json!({})
        }
    }
    saved
}
// Installed first, then most recently played, then by name.
fn sort_games(games: &mut [Game]) {
    games.sort_by(|a, b| {
        b.installed
            .cmp(&a.installed)
            .then(b.last_played.cmp(&a.last_played))
            .then(a.name.to_lowercase().cmp(&b.name.to_lowercase()))
    });
}
fn current_epoch() -> i64 {
    chrono::Utc::now().timestamp()
}
fn thousands(value: impl std::fmt::Display) -> String {
    let digits = value.to_string();
    let mut out = String::new();
    for (place, digit) in digits.chars().enumerate() {
        if place > 0 && (digits.len() - place).is_multiple_of(3) {
            out.push(',');
        }
        out.push(digit);
    }
    out
}
fn titles(data: &Value, provider: &str) -> stores::Titles {
    data["stores"][provider]["games"]
        .as_object()
        .into_iter()
        .flatten()
        .filter_map(|(key, name)| name.as_str().map(|name| (key.clone(), name.to_owned())))
        .collect()
}
fn uri_key(command: &str) -> Option<String> {
    static STEAM: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| {
        regex::Regex::new(r"(?:steam://(?:rungameid|run)/|\bsteam\s+-applaunch\s+)([0-9]{1,10})\b")
            .unwrap()
    });
    static LUTRIS: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| {
        regex::Regex::new(r"lutris:(?://)?rungameid/([0-9]{1,12})\b").unwrap()
    });
    if let Some(found) = STEAM.captures(command) {
        return Some(format!("steam:{}", &found[1]));
    }
    if let Some(found) = LUTRIS.captures(command) {
        return Some(format!(
            "{}:{}",
            if command.contains("net.lutris.Lutris") {
                "lutris-flatpak"
            } else {
                "lutris"
            },
            &found[1]
        ));
    }
    let tail = command.split("heroic://launch?").nth(1)?;
    let query = tail.split([' ', '\'', '"']).next()?;
    let items: BTreeMap<_, _> = url::form_urlencoded::parse(query.as_bytes()).collect();
    let id = items.get("appName")?;
    if !stores::EPIC_ID.is_match(id) {
        return None;
    }
    match items.get("runner")?.as_ref() {
        "legendary" => Some(format!("epic:{id}")),
        "gog" => Some(format!("gog:{id}")),
        _ => None,
    }
}
fn async_task<T: Send + 'static>(
    task: impl FnOnce() -> T + Send + 'static,
    finish: impl FnOnce(T) + 'static,
) {
    let (sender, receiver) = std::sync::mpsc::sync_channel(1);
    std::thread::spawn(move || {
        let _ = sender.send(task());
    });
    let mut finish = Some(finish);
    glib::timeout_add_local(Duration::from_millis(32), move || {
        match receiver.try_recv() {
            Ok(value) => {
                if let Some(finish) = finish.take() {
                    finish(value);
                }
                glib::ControlFlow::Break
            }
            Err(std::sync::mpsc::TryRecvError::Empty) => glib::ControlFlow::Continue,
            Err(std::sync::mpsc::TryRecvError::Disconnected) => glib::ControlFlow::Break,
        }
    });
}

impl Hub {
    fn new(app: &gtk::Application) -> Rc<Self> {
        let win = style(gtk::ApplicationWindow::new(app), "gaming-window");
        win.set_title("Dmon Gaming Hub");
        win.set_default_size(1220, 740);
        win.set_size_request(960, 580);
        win.set_icon_name(Some("dmon-gaming"));
        let provider = gtk::CssProvider::new();
        css(&provider);
        gtk::StyleContext::add_provider_for_screen(
            &gtk::prelude::WidgetExt::screen(&win).expect("GTK display"),
            &provider,
            gtk::STYLE_PROVIDER_PRIORITY_USER + 1,
        );
        let shell = col(0);
        win.add(&shell);
        let body = row(0);
        fill(&shell, &body);
        let info = gtk::InfoBar::new();
        info.set_revealed(false);
        info.set_show_close_button(true);
        let notice = wrapped("", "");
        if let Ok(box_) = info.content_area().downcast::<gtk::Box>() {
            fill(&box_, &notice);
        }
        info.connect_response(|info, _| info.set_revealed(false));
        add(&shell, &info);
        let page = style(col(10), "work-area");
        let page_scroll = scroll(&page);
        let sidebar = style(col(9), "dashboard-side");
        let search = gtk::SearchEntry::new();
        search.set_placeholder_text(Some("Search games"));
        search.set_size_request(274, -1);
        let cpu = Meter::new("CPU");
        let gpu = Meter::new("GPU");
        let ram = Meter::new("RAM");
        let saved = saved_object();
        let mut transfers = stores::legendary()
            .map(|exe| stores::recover_downloads(&exe))
            .unwrap_or_default();
        let epic = titles(&saved, "epic");
        for (key, transfer) in &mut transfers {
            if let Some(name) = epic.get(key) {
                transfer.name = name.clone()
            }
        }
        let hub = Rc::new(Self {
            win,
            page,
            page_scroll,
            sidebar,
            downloads: col(6),
            controller: col(4),
            info,
            notice,
            search,
            profile_status: label("", "profile-label"),
            header_settings: style(gtk::Button::new(), "tool-icon header-settings"),
            logo: gtk::Image::new(),
            nav: RefCell::new(HashMap::new()),
            cpu,
            gpu,
            ram,
            fan_status: label("", "muted small-copy"),
            profile: gtk::ComboBoxText::new(),
            fan: gtk::ComboBoxText::new(),
            size: gtk::SizeGroup::new(gtk::SizeGroupMode::Vertical),
            hero: RefCell::new(None),
            widgets_loading: Cell::new(false),
            data: RefCell::new(Session {
                saved,
                transfers,
                page: "Home".into(),
                filter: "All Games".into(),
                library_limit: 30,
                detail_back: ("Library".into(), 0.),
                ..Default::default()
            }),
            provider,
            tray: RefCell::new(None),
            closed: Cell::new(false),
            sway_restore: RefCell::new(None),
        });
        hub.win.set_titlebar(Some(&hub.header()));
        add(&body, &hub.rail());
        fill(&body, &hub.page_scroll);
        let side = scroll(&hub.sidebar);
        side.set_size_request(276, -1);
        add(&body, &side);
        hub.make_sidebar();
        hub.refresh_library();
        hub.draw();
        hub.install_watchers();
        hub.refresh_metrics();
        hub.refresh_hardware();
        hub.refresh_profile();
        let monitor = gio::File::for_path(platform::config().join("dmon/theme"))
            .monitor_directory(gio::FileMonitorFlags::WATCH_MOVES, gio::Cancellable::NONE)
            .ok();
        if let Some(monitor) = monitor {
            let weak = Rc::downgrade(&hub);
            monitor.connect_changed(move |_, file, other, _| {
                if [Some(file), other].into_iter().flatten().any(|file| {
                    file.basename()
                        .is_some_and(|name| name == Path::new("tokens.json"))
                }) && let Some(hub) = weak.upgrade()
                {
                    hub.reload_theme();
                }
            });
            hub.win.connect_destroy(move |_| {
                monitor.cancel();
            });
        }
        let app_monitor = gio::AppInfoMonitor::get();
        let weak = Rc::downgrade(&hub);
        let handler = app_monitor.connect_changed(move |_| {
            if let Some(hub) = weak.upgrade() {
                hub.refresh_library();
                hub.draw();
            }
        });
        let handler = RefCell::new(Some(handler));
        hub.win.connect_destroy(move |_| {
            if let Some(id) = handler.borrow_mut().take() {
                app_monitor.disconnect(id);
            }
        });
        let weak = Rc::downgrade(&hub);
        hub.win.connect_destroy(move |_| {
            if let Some(hub) = weak.upgrade() {
                hub.closed.set(true);
            }
        });
        hub.win.show_all();
        hub.info.set_revealed(false);
        hub
    }
    fn reload_theme(&self) {
        css(&self.provider);
        if let Some(pix) = themed_logo(34) {
            self.logo.set_from_pixbuf(Some(&pix));
        }
        self.win.set_icon(themed_logo(256).as_ref());
        self.win.queue_draw();
    }
    fn notice(&self, text: &str, error: bool) {
        self.notice.set_text(text);
        self.info.set_message_type(if error {
            gtk::MessageType::Error
        } else {
            gtk::MessageType::Info
        });
        self.info.set_revealed(true);
    }
    fn save(&self) {
        let snapshot = self.data.borrow().saved.clone();
        let result = state::save(&platform::settings_path(), snapshot);
        if let Some(message) = result["error"].as_str() {
            self.notice(
                &format!("Could not save Gaming Hub settings. {message}"),
                true,
            );
        }
    }
    fn option(&self, key: &str) -> bool {
        self.data.borrow().saved["options"][key] == true
    }
    fn set_option(&self, key: &str, value: Value) {
        self.data.borrow_mut().saved["options"][key] = value;
        self.save();
    }
    fn favorites(&self) -> BTreeSet<String> {
        let data = self.data.borrow();
        data.saved["favorites"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .map(|id| {
                data.aliases
                    .get(id)
                    .cloned()
                    .unwrap_or_else(|| id.to_owned())
            })
            .collect()
    }
    fn favorite(self: &Rc<Self>, game: &Game) {
        let mut favorites = self.favorites();
        if !favorites.remove(&game.key) {
            favorites.insert(game.key.clone());
        }
        self.data.borrow_mut().saved["favorites"] = json!(favorites);
        self.unlock();
        self.save();
        self.draw();
    }
    fn unlock(&self) {
        let favorites = self.favorites().len();
        let mut session = self.data.borrow_mut();
        let played = session.saved["played"].as_array().map_or(0, Vec::len);
        let conditions = [
            played > 0,
            favorites >= 3,
            played >= 3,
            !session.controllers.is_empty(),
        ];
        let milestones = session.saved["milestones"]
            .as_array_mut()
            .expect("validated state");
        for ((name, _, _), active) in ACHIEVEMENTS.into_iter().zip(conditions) {
            if active && !milestones.iter().any(|v| v == name) {
                milestones.push(json!(name));
            }
        }
    }
    fn record_launch(self: &Rc<Self>, game: &Game) {
        self.record_named(&game.key, &game.name);
    }
    fn record_named(self: &Rc<Self>, key: &str, name: &str) {
        let mut session = self.data.borrow_mut();
        if let Some(recent) = session.saved["recent"].as_array_mut() {
            recent.insert(
                0,
                json!({"key":key,"name":name,"time":current_epoch()}),
            );
            recent.truncate(50);
        }
        if let Some(played) = session.saved["played"].as_array_mut()
            && !played.iter().any(|v| v == key) {
                played.push(json!(key));
            }
        if let Some(game) = session.games.iter_mut().find(|game| game.key == key) {
            game.last_played = current_epoch().max(0) as u64;
        }
        sort_games(&mut session.games);
        drop(session);
        self.unlock();
        self.save();
        if self.data.borrow().page == "Home" {
            self.draw();
        }
        self.notice(&format!("Launching {name}…"), false);
    }
    fn refresh_library(&self) {
        let mut data = self.data.borrow_mut();
        let mut games = BTreeMap::new();
        for item in &data.steam {
            let key = format!("steam:{}", item.appid);
            games.insert(
                key.clone(),
                Game {
                    key,
                    id: item.appid.clone(),
                    name: item.name.clone(),
                    kind: "Steam".into(),
                    installed: item.installed,
                    status: if item.installed {
                        "Installed"
                    } else if item.downloading() {
                        "Downloading"
                    } else {
                        "Ready to install"
                    }
                    .into(),
                    cover: item.cover.clone(),
                    banner: item.banner.clone(),
                    location: item.location.clone(),
                    size: item.size,
                    last_played: item.last_played,
                    ..Default::default()
                },
            );
        }
        for (provider, kind) in [("steam", "Steam"), ("epic", "Epic Games")] {
            let mut owned = titles(&data.saved, provider);
            if provider == "epic" {
                for (id, transfer) in &data.transfers {
                    owned.entry(id.clone()).or_insert(transfer.name.clone());
                }
            }
            for (id, name) in owned {
                let key = format!("{provider}:{id}");
                games.entry(key.clone()).or_insert(Game {
                    key,
                    id,
                    name,
                    kind: kind.into(),
                    status: "Ready to install".into(),
                    ..Default::default()
                });
            }
        }
        for (key, item) in &data.local {
            games.insert(
                key.clone(),
                Game {
                    key: key.clone(),
                    id: if item.source == "Epic Games" {
                        key.strip_prefix("epic:").unwrap_or_default().into()
                    } else {
                        String::new()
                    },
                    name: item.name.clone(),
                    kind: item.source.into(),
                    status: "Installed".into(),
                    installed: true,
                    location: item.location.clone(),
                    uri: item.uri.clone(),
                    runner: item.runner.clone(),
                    description: item.description.clone(),
                    cover: item.cover.clone(),
                    version: item.version.clone(),
                    size: item.size,
                    executable: item.executable.clone(),
                    ..Default::default()
                },
            );
        }
        let mut aliases = HashMap::new();
        for app in gio::AppInfo::all() {
            if !app.should_show() {
                continue;
            }
            let desktop = app.clone().downcast::<gio::DesktopAppInfo>().ok();
            let Some(desktop) = desktop else { continue };
            let Some(id) = app.id().map(|v| v.to_string()) else {
                continue;
            };
            if id == format!("{}.desktop", platform::APP_ID) {
                continue;
            }
            let classes = desktop
                .categories()
                .map(|v| v.to_string())
                .unwrap_or_default();
            let genre = GENRES
                .iter()
                .find(|(value, _)| classes.split(';').any(|part| part == *value))
                .map(|(_, name)| name.to_string())
                .unwrap_or_default();
            let command = app.commandline().unwrap_or_default();
            let mut target = uri_key(&command.to_string_lossy());
            if target.is_none() {
                let path = app.executable();
                if path
                    .extension()
                    .is_some_and(|ext| ext.eq_ignore_ascii_case("appimage"))
                {
                    target = Some(format!("appimage:{}", path.display()));
                }
            }
            if let Some(key) = &target
                && let Some(game) = games.get_mut(key)
            {
                game.app = Some(app.clone());
                aliases.insert(id, key.clone());
                if game.genre.is_empty() {
                    game.genre = genre;
                }
                if game.description.is_empty() {
                    game.description = app.description().unwrap_or_default().to_string();
                }
                continue;
            }
            let client = CLIENTS.contains(&id.as_str());
            if !client
                && !classes.split(';').any(|part| part == "Game")
                && genre.is_empty()
                && target.is_none()
            {
                continue;
            }
            let flatpak = desktop.string("X-Flatpak");
            games.insert(
                id.clone(),
                Game {
                    key: id,
                    id: flatpak
                        .as_ref()
                        .map(ToString::to_string)
                        .unwrap_or_default(),
                    name: app.display_name().to_string(),
                    description: app.description().unwrap_or_default().to_string(),
                    kind: if client {
                        "Launcher"
                    } else if flatpak.is_some() {
                        "Flatpak"
                    } else {
                        "System"
                    }
                    .into(),
                    status: if client { "Launcher" } else { "Installed" }.into(),
                    installed: !client,
                    app: Some(app),
                    genre,
                    ..Default::default()
                },
            );
        }
        if let Some(custom) = data.saved["custom"].as_object() {
            for (key, entry) in custom {
                let (Some(name), Some(command)) =
                    (entry["name"].as_str(), entry["command"].as_str())
                else {
                    continue;
                };
                let cover = entry["cover"]
                    .as_str()
                    .filter(|path| !path.is_empty())
                    .map(actions::expand_home);
                games.insert(
                    key.clone(),
                    Game {
                        key: key.clone(),
                        name: name.into(),
                        kind: "Custom".into(),
                        status: "Local shortcut".into(),
                        installed: true,
                        genre: entry["genre"].as_str().unwrap_or_default().into(),
                        command: command.into(),
                        cover,
                        ..Default::default()
                    },
                );
            }
        }
        for entry in data.saved["recent"].as_array().into_iter().flatten() {
            if let (Some(key), Some(time)) = (entry["key"].as_str(), entry["time"].as_u64())
                && let Some(game) =
                    games.get_mut(aliases.get(key).map(String::as_str).unwrap_or(key))
            {
                game.last_played = game.last_played.max(time);
            }
        }
        data.games = games.into_values().collect();
        sort_games(&mut data.games);
        if !data.games.iter().any(|g| g.key == data.selection) {
            data.selection = data
                .games
                .iter()
                .find(|g| g.installed || !g.id.is_empty())
                .map(|g| g.key.clone())
                .unwrap_or_default();
        }
        data.aliases = aliases;
    }
    fn selection(&self) -> Option<Game> {
        let data = self.data.borrow();
        data.games.iter().find(|g| g.key == data.selection).cloned()
    }
    fn navigate(self: &Rc<Self>, page: &str) {
        self.data.borrow_mut().page = page.into();
        self.draw();
        self.page_scroll.vadjustment().set_value(0.);
        self.resolve_steam();
    }
    fn select(self: &Rc<Self>, game: &Game) {
        if game.kind == "Launcher" {
            self.launch_game(game.clone());
            return;
        }
        let mut data = self.data.borrow_mut();
        if data.page != "Game" {
            data.detail_back = (data.page.clone(), self.page_scroll.vadjustment().value());
        }
        data.selection = game.key.clone();
        drop(data);
        self.navigate("Game");
    }
    /// Shows the page of an installed app, named by its desktop entry. The Archon store
    /// opens games this way.
    fn show_app(self: &Rc<Self>, id: &str) {
        let id = format!("{}.desktop", id.strip_suffix(".desktop").unwrap_or(id));
        self.refresh_library(); // it may have been installed a moment ago
        let data = self.data.borrow();
        let key = data.aliases.get(&id).unwrap_or(&id);
        let game = data.games.iter().find(|game| &game.key == key).cloned();
        drop(data);
        match game {
            Some(game) => self.select(&game),
            None => self.navigate("Library"),
        }
    }
    fn install_watchers(self: &Rc<Self>) {
        let hub = Rc::downgrade(self);
        self.search.connect_search_changed(move |entry| {
            if let Some(hub) = hub.upgrade() {
                let mut data = hub.data.borrow_mut();
                data.query = entry.text().trim().to_owned();
                data.library_limit = 30;
                let navigate = !data.query.is_empty();
                if navigate {
                    data.filter = "All Games".into();
                }
                let redraw = data.page == "Library";
                drop(data);
                if navigate {
                    hub.navigate("Library");
                } else if redraw {
                    hub.draw();
                }
            }
        });
        let hub = Rc::downgrade(self);
        self.win.connect_key_press_event(move |_, event| {
            let Some(hub) = hub.upgrade() else {
                return glib::Propagation::Proceed;
            };
            if event.keyval() == gdk::keys::constants::k
                && event.state().contains(gdk::ModifierType::CONTROL_MASK)
            {
                hub.search.grab_focus();
                return glib::Propagation::Stop;
            }
            if event.keyval() == gdk::keys::constants::Left
                && event.state().contains(gdk::ModifierType::MOD1_MASK)
                && hub.data.borrow().page == "Game"
            {
                hub.leave_game();
                return glib::Propagation::Stop;
            }
            if event.keyval() == gdk::keys::constants::Escape {
                if !hub.search.text().is_empty() {
                    hub.search.set_text("");
                    return glib::Propagation::Stop;
                }
                if hub.data.borrow().page == "Game" {
                    hub.leave_game();
                    return glib::Propagation::Stop;
                }
            }
            glib::Propagation::Proceed
        });
        for (seconds, tick) in [
            (1, (|hub: &Rc<Self>| hub.refresh_metrics()) as fn(&Rc<Self>)),
            (2, Self::refresh_transfers),
            (5, Self::refresh_hardware),
            (8, Self::refresh_profile),
        ] {
            let hub = Rc::downgrade(self);
            glib::timeout_add_seconds_local(seconds, move || match hub.upgrade() {
                Some(hub) if !hub.closed.get() => {
                    tick(&hub);
                    glib::ControlFlow::Continue
                }
                _ => glib::ControlFlow::Break,
            });
        }
    }
    fn refresh_metrics(&self) {
        let hw = Path::new("/sys/class/hwmon");
        let sensors: Vec<_> = platform::dirs(hw)
            .into_iter()
            .filter(|p| {
                matches!(
                    platform::read(p.join("name")).as_str(),
                    "coretemp" | "k10temp" | "zenpower" | "cpu_thermal"
                )
            })
            .collect();
        let snapshot = telemetry::snapshot(Path::new("/proc"), &sensors);
        let mut data = self.data.borrow_mut();
        let load = snapshot.cpu.and_then(|(total, idle)| {
            data.old_cpu
                .replace((total, idle))
                .and_then(|(old_total, old_idle)| {
                    (total > old_total).then(|| {
                        (1. - (idle - old_idle) as f64 / (total - old_total) as f64).clamp(0., 1.)
                    })
                })
        });
        self.cpu.update(
            load,
            &snapshot
                .temperature
                .map(|v| format!("{v:.0} °C"))
                .unwrap_or_default(),
        );
        if let Some((used, total)) = snapshot.memory {
            self.ram.update(
                Some(used as f64 / total as f64),
                &format!(
                    "{:.1} / {:.1} GiB",
                    used as f64 / 1_048_576.,
                    total as f64 / 1_048_576.
                ),
            );
        }
    }
    fn refresh_hardware(self: &Rc<Self>) {
        if self.data.borrow().polling {
            return;
        }
        self.data.borrow_mut().polling = true;
        let hub = Rc::downgrade(self);
        async_task(
            || {
                let devices = platform::gpus();
                let gpu = platform::gpu_metrics(
                    devices
                        .iter()
                        .find(|device| !device.boot_vga)
                        .or(devices.first()),
                );
                let local = discovery::installed_titles(
                    &platform::home(),
                    &platform::config(),
                    &platform::data(),
                    &platform::legendary_path(),
                );
                (
                    devices,
                    gpu,
                    local,
                    discovery::steam_titles(&platform::steam_roots()),
                    platform::controllers(),
                    platform::fan_control(),
                    telemetry::fans(Path::new("/sys/class/hwmon")),
                )
            },
            move |(devices, gpu, local, steam, controllers, fans, rpms)| {
                let Some(hub) = hub.upgrade() else { return };
                let mut data = hub.data.borrow_mut();
                let changed = data.local != local
                    || data
                        .steam
                        .iter()
                        .map(|g| (&g.appid, g.installed, g.downloading()))
                        .ne(steam
                            .iter()
                            .map(|g| (&g.appid, g.installed, g.downloading())));
                let first_controller = controllers != data.controllers && !controllers.is_empty();
                data.polling = false;
                data.local = local;
                let now = std::time::Instant::now();
                let mut samples = HashMap::new();
                let mut rates = HashMap::new();
                for item in steam.iter().filter(|item| item.downloading()) {
                    let bytes = item.downloaded;
                    if let Some(&(before, then)) = data.samples.get(&item.appid)
                        && bytes > before
                    {
                        let elapsed = now.duration_since(then).as_secs_f64();
                        if elapsed > 0. {
                            rates.insert(item.appid.clone(), (bytes - before) as f64 / elapsed);
                        }
                    }
                    samples.insert(item.appid.clone(), (bytes, now));
                }
                data.samples = samples;
                data.rates = rates;
                data.steam = steam;
                data.devices = devices;
                data.controllers = controllers;
                data.fans = fans;
                let fan = data.fans.clone();
                drop(data);
                hub.gpu.update(gpu.0, &gpu.1);
                hub.fan_status.set_text(&if rpms.is_empty() {
                    "Fan RPM unavailable".into()
                } else {
                    rpms.iter()
                        .enumerate()
                        .map(|(i, rpm)| format!("Fan {}  {} RPM", i + 1, thousands(rpm)))
                        .collect::<Vec<_>>()
                        .join("  ·  ")
                });
                hub.widgets_loading.set(true);
                let mode = fan
                    .as_ref()
                    .map(|path| match platform::read(path).as_str() {
                        "2" => "auto",
                        "0" => "max",
                        _ => "unknown",
                    });
                hub.fan.set_active_id(mode.or(Some("unknown")));
                hub.fan
                    .set_sensitive(fan.is_some() && platform::which("pkexec").is_some());
                hub.widgets_loading.set(false);
                hub.draw_controllers();
                hub.draw_download_widgets();
                if changed || first_controller {
                    hub.refresh_library();
                    hub.unlock();
                    if first_controller {
                        hub.save();
                    }
                    hub.draw();
                }
            },
        );
    }
    fn refresh_profile(self: &Rc<Self>) {
        let weak = Rc::downgrade(self);
        async_task(platform::profiles, move |(value, profiles)| {
            let Some(hub) = weak.upgrade() else { return };
            hub.widgets_loading.set(true);
            let mut data = hub.data.borrow_mut();
            if data.profiles != profiles {
                hub.profile.remove_all();
                for id in &profiles {
                    hub.profile.append(Some(id), platform::profile_name(id));
                }
            }
            data.profile = value.clone();
            data.profiles = profiles;
            hub.profile.set_active_id(Some(&value));
            hub.profile.set_sensitive(!data.profiles.is_empty());
            hub.profile_status.set_text(platform::profile_name(&value));
            hub.widgets_loading.set(false);
        });
    }
}

pub fn run() -> i32 {
    // Sway and the panel know the window by this name; without it GTK uses the file name.
    glib::set_prgname(Some(platform::APP_ID));
    let app = gtk::Application::new(Some(platform::APP_ID), gio::ApplicationFlags::HANDLES_COMMAND_LINE);
    let open = Rc::new(RefCell::new(None::<Rc<Hub>>));
    let shown = open.clone();
    // `show APP`: from this start or a later one, which reaches the open window
    app.connect_command_line(move |app, line| {
        app.activate();
        let hub = shown.borrow().clone();
        if let (Some(hub), [_, verb, id]) = (hub, &line.arguments()[..])
            && verb == "show"
            && let Some(id) = id.to_str()
        {
            hub.show_app(id);
        }
        0
    });
    app.connect_activate(move |app| {
        if let Some(hub) = open.borrow().as_ref() {
            hub.restore();
            return;
        }
        let hub = Hub::new(app);
        let remove = open.clone();
        hub.win.connect_destroy(move |_| {
            remove.borrow_mut().take();
        });
        hub.reload_theme();
        *open.borrow_mut() = Some(hub.clone());
        hub.win.present();
    });
    let args: Vec<String> = std::iter::once("dmon-gaming-engine".into())
        .chain(std::env::args_os().skip(1).filter_map(|arg| arg.into_string().ok()))
        .collect();
    app.run_with_args(&args).value()
}
