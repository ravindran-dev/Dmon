//! Dmon Launcher (Super+D): a search bar over a grid of apps, tools and files.
use crate::account;
use crate::host::{Handle, Popup};
use crate::launch;
use crate::search::{self, Item, contains};
use crate::theme::{self, tokens};
use crate::ui::{self, Card, boxed};
use crate::{anchor, motion, symbols, util};
use gtk::gdk::{self, keys::constants as key};
use gtk::gio::{self, prelude::*};
use gtk::glib;
use gtk::prelude::*;
use gtk_layer_shell::LayerShell;
use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::rc::Rc;

const COLUMNS: i32 = 5;
const WIDTH: i32 = 800;
const HEIGHT: i32 = 384;
const FILE_LIMIT: usize = 4000;
const TILE_TARGET: &str = "application/x-dmon-launcher-tile";
const FOLDERS: [&str; 6] = ["Documents", "Downloads", "Pictures", "Videos", "Music", "Desktop"];
const COPY: &str = "printf \"%s\" \"$1\" | wl-copy && notify-send -a Contacts -t 2000 \"Copied\" \"$1\"";
const REPORT: &str = "out=$(\"$@\" 2>&1); notify-send -a \"Google\" -t 3000 \"Google\" \"$out\"";

/// id, title, symbol, tone, search words
const TOOLS: [(&str, &str, &str, &str, &str); 5] = [
    ("@settings", "Settings", "preferences-system-symbolic", "fg", "preferences display system"),
    ("@control", "Dmon Control", "preferences-desktop-symbolic", "lime", "command hub power lock settings"),
    ("@studio", "Dmon Studio", "applications-graphics-symbolic", "violet", "wallpaper appearance background"),
    ("@clip", "Dmon Clip", "dmon-clipboard", "blue", "clipboard history paste"),
    ("@capture", "Dmon Capture", "dmon-camera", "blue", "screenshot screen grab"),
];

fn tool_command(id: &str) -> Option<Vec<String>> {
    let sway = util::config_home().join("sway");
    let popup = |name: &str| vec![sway.join("waybar/scripts/popup.sh").to_string_lossy().into_owned(), name.into()];
    Some(match id {
        "@settings" => {
            let mut command = popup("hub");
            command.extend(["--settings".into(), "general".into()]);
            command
        }
        "@control" => popup("hub"),
        "@studio" => popup("wallpaper"),
        "@clip" => popup("clipboard"),
        // the short wait lets the launcher leave the screen before the capture
        "@capture" => {
            let script = sway.join("screenshot.sh").to_string_lossy().into_owned();
            vec!["sh".into(), "-c".into(), "sleep 0.3; exec \"$0\" area".into(), script]
        }
        _ => return None,
    })
}

fn dmon() -> String {
    glib::find_program_in_path("dmon")
        .unwrap_or_else(|| util::home().join(".local/bin/dmon"))
        .to_string_lossy()
        .into_owned()
}

/// Literal app matches, then literal file matches, then loose app matches.
fn rank(apps: &[Item], files: &[Item], query: &str, limit: usize) -> Vec<Item> {
    let (literal, loose): (Vec<Item>, Vec<Item>) =
        search::search(apps, query, apps.len()).into_iter().partition(|i| contains(i, query));
    let files = search::search(files.iter().filter(|i| contains(i, query)), query, limit);
    literal.into_iter().chain(files).chain(loose).take(limit).collect()
}

fn preferences_path() -> PathBuf {
    util::config_home().join("dmon/launcher.json")
}

fn move_tile(ids: &mut Vec<String>, id: &str, destination: &str) -> bool {
    let Some(from) = ids.iter().position(|item| item == id) else { return false };
    let Some(to) = ids.iter().position(|item| item == destination) else { return false };
    if from == to {
        return false;
    }
    let item = ids.remove(from);
    ids.insert(to, item);
    true
}

fn grid_neighbor(index: usize, count: usize, pressed: gdk::keys::Key) -> Option<usize> {
    let columns = COLUMNS as usize;
    match pressed {
        key::Left if !index.is_multiple_of(columns) => Some(index - 1),
        key::Right if !(index + 1).is_multiple_of(columns) && index + 1 < count => Some(index + 1),
        key::Up => index.checked_sub(columns),
        key::Down if (index / columns + 1) * columns < count => Some((index + columns).min(count - 1)),
        key::Home => Some(0),
        key::End => count.checked_sub(1),
        _ => None,
    }
}

fn tile_target() -> [gtk::TargetEntry; 1] {
    [gtk::TargetEntry::new(TILE_TARGET, gtk::TargetFlags::SAME_APP, 0)]
}

struct View {
    handle: Handle,
    colors: BTreeMap<String, String>,
    scale: i32,
    apps: BTreeMap<String, gio::AppInfo>,
    items: Vec<Item>,
    defaults: Vec<Item>,
    files: RefCell<Option<Rc<Vec<Item>>>>,
    tiles: RefCell<Vec<(Item, gtk::Button)>>,
    selected: Cell<usize>,
    all_apps: Cell<bool>,
    entry: gtk::Entry,
    navigation: gtk::Button,
    grid: gtk::FlowBox,
    scroller: gtk::ScrolledWindow,
}

impl View {
    fn query(&self) -> String {
        self.entry.text().trim().to_string()
    }

    fn at_home(&self) -> bool {
        !self.all_apps.get() && self.query().is_empty()
    }

    fn home_ids(&self) -> Vec<String> {
        std::fs::read_to_string(preferences_path())
            .ok()
            .and_then(|text| serde_json::from_str(&text).ok())
            .unwrap_or_else(|| self.defaults.iter().map(|item| item.id.clone()).collect())
    }

    fn navigate(self: &Rc<Self>, all_apps: bool) {
        self.all_apps.set(all_apps);
        self.entry.grab_focus();
        if self.entry.text().is_empty() {
            self.refresh();
        } else {
            self.entry.set_text("");
        }
    }

    fn home_item(&self, id: &str) -> Option<&Item> {
        self.defaults.iter().chain(&self.items).find(|item| item.id == id)
    }

    fn file_items(&self) -> Rc<Vec<Item>> {
        self.files
            .borrow_mut()
            .get_or_insert_with(|| {
                let paths = search::user_files(&util::home(), &FOLDERS, FILE_LIMIT);
                let item = |p: &PathBuf| {
                    let name = p.file_name().unwrap_or_default().to_string_lossy();
                    Item::new(&format!("@file:{}", p.display()), &name, "", "", "", "")
                };
                Rc::new(paths.iter().map(item).collect())
            })
            .clone()
    }

    fn refresh(self: &Rc<Self>) {
        let query = self.query();
        let home = self.at_home();
        self.navigation.set_label(if home { "More Apps" } else { "Home" });
        self.navigation.set_tooltip_text(Some(if home {
            "Browse installed apps"
        } else {
            "Return home · Drop an app here to pin it"
        }));
        self.entry.set_icon_from_icon_name(
            gtk::EntryIconPosition::Secondary,
            (!self.entry.text().is_empty()).then_some("edit-clear-symbolic"),
        );
        let items = if !query.is_empty() {
            let mut found = google_items(&query);
            found.extend(rank(&self.items, &self.file_items(), &query, 20));
            found
        } else if self.all_apps.get() {
            let mut apps: Vec<Item> = self.items.iter()
                .filter(|item| self.apps.get(&item.id).is_some_and(gio::AppInfo::should_show))
                .cloned()
                .collect();
            apps.sort_by_cached_key(|item| item.title.to_lowercase());
            apps
        } else {
            self.home_ids().iter().filter_map(|id| self.home_item(id).cloned()).collect()
        };
        self.fill(items, home);
    }

    fn save_home(&self, ids: &[String]) -> bool {
        let data = serde_json::to_vec_pretty(ids).expect("launcher item IDs can be serialized");
        if let Err(error) = util::write_atomic(&preferences_path(), &data) {
            ui::spawn(&["notify-send", "-a", "Dmon Launcher", "Could not save launcher tiles", &error.to_string()]);
            return false;
        }
        true
    }

    fn change_home(self: &Rc<Self>, id: &str, destination: Option<&str>, toggle: bool) -> bool {
        if self.home_item(id).is_none() {
            return false;
        }
        let mut ids = self.home_ids();
        let removed = if let Some(destination) = destination {
            if !self.at_home() || !move_tile(&mut ids, id, destination) {
                return false;
            }
            false
        } else if let Some(index) = ids.iter().position(|item| item == id) {
            if !toggle {
                return false;
            }
            ids.remove(index);
            true
        } else {
            ids.push(id.into());
            false
        };
        if !self.save_home(&ids) {
            return false;
        }

        // Let GTK finish the drop before rebuilding the source and target widgets.
        let view = Rc::downgrade(self);
        let id = id.to_string();
        glib::idle_add_local_once(move || {
            if let Some(view) = view.upgrade().filter(|view| view.handle.is_open()) {
                view.navigate(false);
                if !removed {
                    let index = view.tiles.borrow().iter().position(|(item, _)| item.id == id);
                    if let Some(index) = index {
                        view.select(index);
                    }
                }
            }
        });
        true
    }

    fn drop_target(self: &Rc<Self>, button: &gtk::Button, destination: Option<String>) {
        let action = if destination.is_some() { gdk::DragAction::MOVE } else { gdk::DragAction::COPY };
        button.drag_dest_set(gtk::DestDefaults::MOTION | gtk::DestDefaults::HIGHLIGHT, &tile_target(), action);
        button.connect_drag_drop(|button, context, _, _, time| {
            let Some(target) = button.drag_dest_find_target(context, None::<&gtk::TargetList>) else {
                return false;
            };
            button.drag_get_data(context, &target, time);
            true
        });
        let view = Rc::downgrade(self);
        button.connect_drag_data_received(move |_, context, _, _, data, _, time| {
            let accepted = view.upgrade().is_some_and(|view| {
                let bytes = data.data();
                let Ok(id) = std::str::from_utf8(&bytes) else { return false };
                if destination.is_none() && view.at_home() {
                    return false;
                }
                view.change_home(id, destination.as_deref(), false)
            });
            context.drag_finish(accepted, false, time);
        });
    }

    fn image_for(&self, item: &Item) -> gtk::Image {
        let fallback = || symbols::image("view-grid-symbolic", 34, &self.colors, "", self.scale);
        if symbols::exists(&item.icon) {
            return symbols::image(&item.icon, 34, &self.colors, &item.tone, self.scale);
        }
        if !item.icon.is_empty() {
            let image = gtk::Image::from_icon_name(Some(&item.icon), gtk::IconSize::Dnd);
            image.set_pixel_size(34);
            return image;
        }
        let icon = if item.id.starts_with("@file:") {
            let kind = crate::ui::content_type(Path::new(&item.title));
            Some(gio::content_type_get_icon(&kind))
        } else {
            self.apps.get(&item.id).and_then(|a| a.icon())
        };
        ui::gicon_image(icon.as_ref(), 42, self.scale).unwrap_or_else(fallback)
    }

    fn fill(self: &Rc<Self>, items: Vec<Item>, home: bool) {
        ui::empty(&self.grid);
        self.selected.set(0);
        let mut tiles = Vec::new();
        for item in items {
            let column = boxed(gtk::Orientation::Vertical, 9, &[]);
            let holder = boxed(gtk::Orientation::Horizontal, 0, &["icon-box"]);
            holder.set_halign(gtk::Align::Center);
            let image = self.image_for(&item);
            holder.set_center_widget(Some(&image));
            column.pack_start(&holder, false, false, 0);
            let name = ui::text(&item.title, &["tile-label"], 0.5, None);
            name.set_max_width_chars(14);
            column.pack_start(&name, false, false, 0);
            let button = gtk::Button::new();
            button.set_relief(gtk::ReliefStyle::None);
            button.set_focus_on_click(false);
            button.style_context().add_class("tile");
            let mut tip = match item.id.strip_prefix("@file:") {
                Some(path) => path.to_string(),
                None if !item.description.is_empty() => format!("{}\n{}", item.title, item.description),
                None => item.title.clone(),
            };
            if self.home_item(&item.id).is_some() {
                tip.push_str(if home {
                    "\nDrag to reorder · Ctrl+P to remove from Home"
                } else {
                    "\nDrag onto Home to pin · Ctrl+P to toggle pin"
                });
                let action = if home { gdk::DragAction::MOVE } else { gdk::DragAction::COPY };
                button.drag_source_set(gdk::ModifierType::BUTTON1_MASK, &tile_target(), action);
                if image.storage_type() == gtk::ImageType::Pixbuf && let Some(pixbuf) = image.pixbuf() {
                    button.drag_source_set_icon_pixbuf(&pixbuf);
                }
                let id = item.id.clone();
                button.connect_drag_data_get(move |_, _, data, _, _| data.set(&data.target(), 8, id.as_bytes()));
                if home {
                    self.drop_target(&button, Some(item.id.clone()));
                }
            }
            button.set_tooltip_text(Some(&tip));
            button.add(&column);
            let (view, chosen) = (Rc::downgrade(self), item.clone());
            button.connect_clicked(move |_| {
                if let Some(view) = view.upgrade() {
                    view.run_later(chosen.clone());
                }
            });
            self.grid.add(&button);
            if let Some(row_child) = button.parent() {
                row_child.set_can_focus(false);
            }
            tiles.push((item, button));
        }
        if tiles.is_empty() {
            let message = if home { "Pin apps from More Apps" } else { "Nothing found" };
            self.grid.add(&ui::label(message, &["empty"], 0.5));
        }
        self.tiles.replace(tiles);
        self.grid.show_all();
        self.scroller.vadjustment().set_value(0.0);
        self.mark();
    }

    // ---- keyboard and launching ---------------------------------------

    fn mark(&self) {
        let selected = self.selected.get();
        let searching = !self.query().is_empty();
        for (index, (_, button)) in self.tiles.borrow().iter().enumerate() {
            button.set_can_focus(index == selected);
            ui::set_class(button, "selected", searching && index == selected);
        }
    }

    fn select(&self, index: usize) {
        self.selected.set(index);
        self.mark();
        let tiles = self.tiles.borrow();
        let button = &tiles[index].1;
        button.grab_focus();
        if let Some((_, y)) = button.translate_coordinates(&self.grid, 0, 0) {
            let bottom = y + button.allocated_height();
            self.scroller.vadjustment().clamp_page(y as f64, bottom as f64);
        }
    }

    fn key_press(self: &Rc<Self>, event: &gdk::EventKey) -> glib::Propagation {
        use gdk::ModifierType as Mod;
        let pressed = event.keyval();
        let mods = event.state() & (Mod::CONTROL_MASK | Mod::MOD1_MASK | Mod::SHIFT_MASK | Mod::SUPER_MASK);
        let activate = mods.is_empty() && matches!(pressed, key::Return | key::KP_Enter);
        if activate && self.navigation.is_focus() {
            self.navigate(self.at_home());
            return glib::Propagation::Stop;
        }
        let tiles = self.tiles.borrow();
        let index = self.selected.get();
        let current = tiles.get(index);
        let tile_focused = current.is_some_and(|(_, button)| button.is_focus());
        let search_focused = self.entry.is_focus();
        let neighbor = grid_neighbor(index, tiles.len(), pressed);
        if pressed == key::Escape || (pressed == key::Left && mods == Mod::MOD1_MASK) {
            drop(tiles);
            if !self.entry.text().is_empty() {
                self.entry.grab_focus();
                self.entry.set_text("");
            } else if self.all_apps.get() {
                self.navigate(false);
            } else if pressed == key::Escape {
                ui::close_later(self.handle);
            }
            return glib::Propagation::Stop;
        }
        if mods == Mod::CONTROL_MASK && pressed == key::p
            && (tile_focused || (search_focused && !self.query().is_empty()))
        {
            if let Some((item, _)) = current {
                self.change_home(&item.id, None, true);
            }
            return glib::Propagation::Stop;
        }
        if tile_focused && self.at_home() && mods == (Mod::CONTROL_MASK | Mod::SHIFT_MASK)
            && let Some((item, _)) = current && let Some(target) = neighbor
        {
            self.change_home(&item.id, Some(&tiles[target].0.id), false);
            return glib::Propagation::Stop;
        }
        if activate && let Some((item, _)) = current.filter(|_| tile_focused) {
            self.run_later(item.clone());
            return glib::Propagation::Stop;
        }
        if mods.is_empty() && current.is_some() {
            let target = if tile_focused {
                neighbor
            } else if search_focused && matches!(pressed, key::Up | key::Down) {
                Some(index)
            } else {
                None
            };
            if let Some(target) = target {
                drop(tiles);
                self.select(target);
                return glib::Propagation::Stop;
            }
            if tile_focused && matches!(pressed, key::Left | key::Right | key::Up | key::Down) {
                return glib::Propagation::Stop;
            }
        }
        if tile_focused && (mods - Mod::SHIFT_MASK).is_empty() && pressed != key::space
            && pressed.to_unicode().is_some_and(|c| !c.is_control())
        {
            drop(tiles);
            self.entry.grab_focus();
            self.entry.event(event);
            return glib::Propagation::Stop;
        }
        glib::Propagation::Proceed
    }

    /// Running rebuilds or closes the window the click came from.
    fn run_later(self: &Rc<Self>, item: Item) {
        let view = self.clone();
        glib::idle_add_local_once(move || view.run(&item));
    }

    fn run(self: &Rc<Self>, item: &Item) {
        if !self.handle.is_open() {
            return;
        }
        if let Err(message) = self.open(item) {
            ui::spawn(&["notify-send", "-a", "Dmon Launcher", "Dmon Launcher", &format!("{}: {message}", item.title)]);
        }
        self.handle.close();
    }

    fn open(&self, item: &Item) -> Result<(), String> {
        let uri = |uri: &str| {
            gio::AppInfo::launch_default_for_uri(uri, None::<&gio::AppLaunchContext>).map_err(|e| e.message().to_string())
        };
        if let Some(command) = tool_command(&item.id) {
            match item.id.as_str() {
                "@settings" | "@control" => {
                    launch::announce_command(&item.title, &item.icon, "dmon-command-hub", launch::Origin::Launcher)
                }
                "@studio" => launch::announce_command(&item.title, &item.icon, "wallpaper", launch::Origin::Launcher),
                _ => {}
            }
            if glib::find_program_in_path(&command[0]).is_none() {
                return Err(format!("{} is not installed", command[0]));
            }
            self.handle.close(); // the command may open another popup
            ui::spawn(&command.iter().map(String::as_str).collect::<Vec<_>>());
            return Ok(());
        }
        if let Some((kind, value)) = item.id.strip_prefix('@').and_then(|i| i.split_once(':')) {
            let dmon = dmon();
            match kind {
                "file" => {
                    launch::announce_uri(value, &item.title, launch::Origin::Launcher);
                    return uri(&gio::File::for_path(value).uri());
                }
                "drive" => {
                    launch::announce_uri(value, &item.title, launch::Origin::Launcher);
                    return uri(value);
                }
                "gtask" => ui::spawn(&["sh", "-c", REPORT, "dmon", &dmon, "account", "tasks", "add", value]),
                "gevent" => ui::spawn(&["sh", "-c", REPORT, "dmon", &dmon, "account", "event", "add", value]),
                _ => ui::spawn(&["sh", "-c", COPY, "dmon", value]),
            }
            return Ok(());
        }
        let app = self.apps.get(&item.id).ok_or("no such application")?;
        launch::announce(app, launch::Origin::Launcher);
        let context = launch::context();
        app.launch(&[], context.as_ref()).map_err(|e| e.message().to_string())
    }
}

/// Google add-ons: `task: …` and `event: …` quick add, contacts, Drive files.
fn google_items(query: &str) -> Vec<Item> {
    let Some(account) = account::cached() else { return Vec::new() };
    let lowered = query.to_lowercase();
    for (prefix, addon, kind, verb) in
        [("task:", "tasks", "gtask", "Add task"), ("event:", "calendar_write", "gevent", "Add event")]
    {
        if lowered.starts_with(prefix) && account::granted(&account, addon) {
            let text = query.get(prefix.len()..).unwrap_or("").trim();
            if text.is_empty() {
                return Vec::new();
            }
            return vec![Item::new(&format!("@{kind}:{text}"), &format!("{verb}: {text}"), "Google", "dmon-plus", "lime", "")];
        }
    }
    let mut found = Vec::new();
    if query.chars().count() < 2 {
        return found;
    }
    if account::granted(&account, "contacts") {
        for (name, emails, phones) in account::search_contacts(query, 3) {
            let detail: Vec<&String> = emails.iter().take(1).chain(phones.iter().take(1)).collect();
            let address = detail.first().map_or("", |s| s.as_str());
            let shown = detail.iter().map(|s| s.as_str()).collect::<Vec<_>>().join(", ");
            found.push(Item::new(&format!("@contact:{address}"), &name, &shown, "dmon-person", "blue", ""));
        }
    }
    if account::granted(&account, "drive") {
        let text = |f: &serde_json::Value, k: &str| f[k].as_str().unwrap_or("").to_string();
        let files = account["drive"].as_array().into_iter().flatten();
        for file in files.filter(|f| lowered.split_whitespace().all(|w| text(f, "name").to_lowercase().contains(w))).take(3) {
            let kind = format!("Google Drive · {}", account::drive_kind(&text(file, "mime")));
            found.push(Item::new(&format!("@drive:{}", text(file, "link")), &text(file, "name"), &kind, "dmon-drive", "blue", ""));
        }
    }
    found
}

fn default_home(apps: &mut BTreeMap<String, gio::AppInfo>, items: &[Item]) -> Vec<Item> {
    let first = |names: &[&str]| names.iter().find_map(|name| apps.get(*name).cloned());
    let web = gio::AppInfo::default_for_uri_scheme("https");
    let firefox = web.as_ref().and_then(|app| app.id()).is_some_and(|id| id.to_lowercase().contains("firefox"));
    let picks = [
        (Some("Terminal"), "dmon-prompt", "lime", first(&["kitty.desktop", "foot.desktop", "Alacritty.desktop"])),
        (Some("Files"), "folder-symbolic", "lime", gio::AppInfo::default_for_type("inode/directory", false)),
        (firefox.then_some("Firefox"), "", "", web),
        (Some("Code"), "", "", first(&[
            "code.desktop", "code-oss.desktop", "codium.desktop", "cursor.desktop", "dev.zed.Zed.desktop", "nvim.desktop",
        ])),
    ];
    let mut home: Vec<Item> = Vec::new();
    for (title, icon, tone, app) in picks {
        let Some(app) = app else { continue };
        let Some(id) = app.id().filter(|id| !id.is_empty()) else { continue };
        if home.iter().all(|item| item.id != id) {
            let title = title.map_or_else(|| app.display_name().to_string(), String::from);
            home.push(Item::new(&id, &title, "", icon, tone, ""));
            apps.entry(id.to_string()).or_insert(app);
        }
    }
    home.extend(items.iter().filter(|item| item.id.starts_with('@')).cloned());
    if home.len() < (2 * COLUMNS - 1) as usize
        && let Some(id) = ["org.localmind.Calculator.desktop", "org.gnome.Calculator.desktop",
            "org.kde.kcalc.desktop", "qalculate-gtk.desktop", "galculator.desktop"]
            .into_iter().find(|id| apps.contains_key(*id))
        && home.iter().all(|item| item.id != id)
    {
        home.push(Item::new(id, "Calculator", "", "accessories-calculator-symbolic", "", ""));
    }
    home
}

pub fn build(handle: Handle) -> Popup {
    use gtk::Orientation::{Horizontal, Vertical};
    let colors = tokens();
    theme::install_sheet("launcher", "", &colors);
    let Card { window, reveal } = ui::card(handle, "Dmon Launcher", "dmon-launcher-window", "dmon-launcher", 130);
    let monitor = anchor::active_monitor(&window);
    if let Some(monitor) = &monitor {
        window.set_monitor(monitor);
    }
    let scale = monitor.as_ref().map_or(1, |m| m.scale_factor());

    let panel = boxed(Vertical, 18, &["launcher"]);
    let bounds = monitor.map(|m| m.geometry());
    let (w, h) = bounds.map_or((WIDTH, HEIGHT), |b| (WIDTH.min(b.width() - 32), HEIGHT.min(b.height() - 64)));
    panel.set_size_request(w, h);
    let painter = colors.clone();
    panel.connect_draw(move |w, cr| {
        theme::draw_card(&painter, 0.94, w, cr);
        glib::Propagation::Proceed
    });

    let bar = boxed(Horizontal, 12, &["searchbar"]);
    bar.pack_start(&symbols::image("dmon-search", 20, &colors, "fg", scale), false, false, 0);
    let entry = gtk::Entry::new();
    entry.set_placeholder_text(Some("Search apps, files, settings…"));
    entry.set_has_frame(false);
    ui::accessible_name(&entry, "Search apps, files and settings");
    bar.pack_start(&entry, true, true, 0);
    let navigation = gtk::Button::new();
    navigation.style_context().add_class("launcher-navigation");
    navigation.set_valign(gtk::Align::Center);
    bar.pack_start(&navigation, false, false, 0);
    panel.pack_start(&bar, false, false, 0);

    let scroller = gtk::ScrolledWindow::new(None::<&gtk::Adjustment>, None::<&gtk::Adjustment>);
    scroller.set_policy(gtk::PolicyType::Never, gtk::PolicyType::Automatic);
    scroller.set_can_focus(false);
    let grid = gtk::FlowBox::new();
    grid.set_min_children_per_line(COLUMNS as u32);
    grid.set_max_children_per_line(COLUMNS as u32);
    grid.set_homogeneous(true);
    grid.set_selection_mode(gtk::SelectionMode::None);
    grid.set_can_focus(false);
    grid.set_row_spacing(14);
    grid.set_column_spacing(8);
    grid.set_valign(gtk::Align::Start);
    scroller.add(&grid);
    panel.pack_start(&scroller, true, true, 0);
    reveal.add(&panel);

    let mut apps: BTreeMap<String, gio::AppInfo> = gio::AppInfo::all()
        .into_iter()
        .filter(|a| a.should_show())
        .filter_map(|a| Some((a.id().filter(|i| !i.is_empty())?.to_string(), a)))
        .collect();
    let mut items: Vec<Item> = apps.iter().map(|(id, app)| ui::app_item(id, app)).collect();
    items.extend(TOOLS.iter().map(|t| Item::new(t.0, t.1, "", t.2, t.3, t.4)));
    let defaults = default_home(&mut apps, &items);
    // A default handler can be hidden from application menus and still be pinnable from search.
    for item in &defaults {
        if !items.iter().any(|existing| existing.id == item.id) {
            items.push(item.clone());
        }
    }

    let view = Rc::new(View {
        handle,
        colors,
        scale,
        apps,
        items,
        defaults,
        files: RefCell::default(),
        tiles: RefCell::default(),
        selected: Cell::new(0),
        all_apps: Cell::new(false),
        entry: entry.clone(),
        navigation: navigation.clone(),
        grid,
        scroller,
    });
    let v = Rc::downgrade(&view);
    entry.connect_changed(move |_| {
        if let Some(view) = v.upgrade() {
            view.refresh();
        }
    });
    entry.connect_icon_release(|entry, position, _| {
        if position == gtk::EntryIconPosition::Secondary {
            entry.set_text("");
        }
    });
    let v = Rc::downgrade(&view);
    entry.connect_activate(move |_| {
        if let Some(view) = v.upgrade() {
            let chosen = view.tiles.borrow().get(view.selected.get()).map(|tile| tile.0.clone());
            if let Some(item) = chosen {
                view.run_later(item);
            }
        }
    });
    let v = Rc::downgrade(&view);
    navigation.connect_clicked(move |_| {
        if let Some(view) = v.upgrade() {
            view.navigate(view.at_home());
        }
    });
    view.drop_target(&navigation, None);
    let v = view.clone();
    window.connect_key_press_event(move |_, event| v.key_press(event));
    view.refresh();

    let shown = window.clone();
    Popup {
        window,
        show: Box::new(move || {
            motion::ensure_transparent(&shown, &reveal);
            reveal.set_opacity(1.0);
            shown.show_all();
            view.entry.grab_focus();
            reveal.set_reveal_child(true);
        }),
        cleanup: Box::new(|| {}),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn moves_tiles_in_both_directions_without_swapping_neighbors() {
        let mut ids = ["one", "two", "three", "four"].map(String::from).to_vec();
        assert!(move_tile(&mut ids, "one", "three"));
        assert_eq!(ids, ["two", "three", "one", "four"]);
        assert!(move_tile(&mut ids, "four", "three"));
        assert_eq!(ids, ["two", "four", "three", "one"]);
        assert!(!move_tile(&mut ids, "three", "three"));
        assert!(!move_tile(&mut ids, "missing", "three"));
    }

    #[test]
    fn grid_navigation_stays_in_row_and_handles_a_partial_last_row() {
        assert_eq!(grid_neighbor(4, 7, key::Right), None);
        assert_eq!(grid_neighbor(5, 7, key::Left), None);
        assert_eq!(grid_neighbor(4, 7, key::Down), Some(6));
        assert_eq!(grid_neighbor(6, 7, key::Up), Some(1));
        assert_eq!(grid_neighbor(6, 7, key::Down), None);
    }

    #[test]
    fn files_rank_between_literal_and_loose_apps() {
        let item = |id: &str, t: &str| Item::new(id, t, "", "", "", "");
        let apps = [item("a", "Notes"), item("b", "Network of Trees, extended sheets")];
        let files = [item("@file:/x/my notes.txt", "my notes.txt"), item("@file:/x/other", "other")];
        let ids: Vec<String> = rank(&apps, &files, "notes", 20).into_iter().map(|i| i.id).collect();
        assert_eq!(ids, ["a", "@file:/x/my notes.txt", "b"]);
    }
}
