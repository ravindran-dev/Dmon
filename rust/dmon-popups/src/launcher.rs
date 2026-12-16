//! Dmon Launcher (Super+D): a search bar over a grid of apps, tools and files.
use crate::account;
use crate::host::{Handle, Popup};
use crate::launch;
use crate::search::{self, Item, contains};
use crate::theme::{self, tokens};
use crate::ui::{self, Card, boxed};
use crate::{anchor, motion, symbols, util};
use gtk::gdk::keys::constants as key;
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

struct View {
    handle: Handle,
    colors: BTreeMap<String, String>,
    scale: i32,
    apps: RefCell<BTreeMap<String, gio::AppInfo>>,
    items: Vec<Item>,
    files: RefCell<Option<Rc<Vec<Item>>>>,
    tiles: RefCell<Vec<(Item, gtk::Button)>>,
    selected: Cell<usize>,
    keyboard_used: Cell<bool>,
    all_apps: Cell<bool>,
    entry: gtk::Entry,
    grid: gtk::FlowBox,
    scroller: gtk::ScrolledWindow,
}

impl View {
    fn query(&self) -> String {
        self.entry.text().trim().to_string()
    }

    // ---- what the grid shows ------------------------------------------

    fn home(&self) -> Vec<Item> {
        let first = |names: &[&str]| names.iter().find_map(|n| self.apps.borrow().get(*n).cloned());
        let web = gio::AppInfo::default_for_uri_scheme("https");
        let firefox = web.as_ref().and_then(|w| w.id()).is_some_and(|id| id.to_lowercase().contains("firefox"));
        let picks = [
            (Some("Terminal"), "dmon-prompt", "lime", first(&["kitty.desktop", "foot.desktop", "Alacritty.desktop"])),
            (Some("Files"), "folder-symbolic", "lime", gio::AppInfo::default_for_type("inode/directory", false)),
            (firefox.then_some("Firefox"), "", "", web),
            (Some("Code"), "", "", first(&[
                "code.desktop", "code-oss.desktop", "codium.desktop", "cursor.desktop", "dev.zed.Zed.desktop", "nvim.desktop",
            ])),
        ];
        let mut items = Vec::new();
        for (title, icon, tone, app) in picks {
            let Some(app) = app.filter(|a| a.id().is_some_and(|i| !i.is_empty())) else { continue };
            let id = format!("@home-{}", items.len());
            let title = title.map_or_else(|| app.display_name().to_string(), String::from);
            items.push(Item::new(&id, &title, "", icon, tone, ""));
            self.apps.borrow_mut().insert(id, app);
        }
        items.extend(self.items.iter().filter(|i| i.id.starts_with('@')).cloned());
        if items.len() < (2 * COLUMNS - 1) as usize
            && let Some(calculator) = first(&[
                "org.localmind.Calculator.desktop", "org.gnome.Calculator.desktop",
                "org.kde.kcalc.desktop", "qalculate-gtk.desktop", "galculator.desktop",
            ])
        {
            let id = "@home-calculator";
            items.push(Item::new(id, "Calculator", "", "accessories-calculator-symbolic", "", ""));
            self.apps.borrow_mut().insert(id.into(), calculator);
        }
        items.push(Item::new("@more", "More Apps", "", "view-grid-symbolic", "", ""));
        items
    }

    fn show_home(self: &Rc<Self>) {
        self.all_apps.set(false);
        self.fill(self.home());
    }

    fn show_all_apps(self: &Rc<Self>) {
        self.all_apps.set(true);
        let mut apps: Vec<Item> = self.items.iter().filter(|i| !i.id.starts_with('@')).cloned().collect();
        apps.sort_by_cached_key(|i| i.title.to_lowercase());
        self.fill(apps);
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

    fn query_changed(self: &Rc<Self>) {
        let query = self.query();
        if query.is_empty() {
            return self.show_home();
        }
        let mut found = google_items(&query);
        found.extend(rank(&self.items, &self.file_items(), &query, 20));
        self.fill(found);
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
            self.apps.borrow().get(&item.id).and_then(|a| a.icon())
        };
        ui::gicon_image(icon.as_ref(), 42, self.scale).unwrap_or_else(fallback)
    }

    fn fill(self: &Rc<Self>, items: Vec<Item>) {
        ui::empty(&self.grid);
        self.selected.set(0);
        self.keyboard_used.set(false);
        let mut tiles = Vec::new();
        for item in items {
            let column = boxed(gtk::Orientation::Vertical, 9, &[]);
            let holder = boxed(gtk::Orientation::Horizontal, 0, &["icon-box"]);
            holder.set_halign(gtk::Align::Center);
            holder.set_center_widget(Some(&self.image_for(&item)));
            column.pack_start(&holder, false, false, 0);
            let name = ui::text(&item.title, &["tile-label"], 0.5, None);
            name.set_max_width_chars(14);
            column.pack_start(&name, false, false, 0);
            let button = gtk::Button::new();
            button.set_relief(gtk::ReliefStyle::None);
            button.set_can_focus(false);
            button.style_context().add_class("tile");
            let tip = match item.id.strip_prefix("@file:") {
                Some(path) => path.to_string(),
                None if !item.description.is_empty() => format!("{}\n{}", item.title, item.description),
                None => item.title.clone(),
            };
            button.set_tooltip_text(Some(&tip));
            button.add(&column);
            let (view, chosen) = (Rc::downgrade(self), item.clone());
            button.connect_clicked(move |_| {
                if let Some(view) = view.upgrade() {
                    view.run_later(chosen.clone());
                }
            });
            self.grid.add(&button);
            tiles.push((item, button));
        }
        if tiles.is_empty() {
            self.grid.add(&ui::label("Nothing found", &["empty"], 0.5));
        }
        self.tiles.replace(tiles);
        self.grid.show_all();
        self.scroller.vadjustment().set_value(0.0);
        self.mark();
    }

    // ---- keyboard and launching ---------------------------------------

    /// On the home grid the highlight appears only once the keyboard is used.
    fn mark(&self) {
        let visible = self.keyboard_used.get() || !self.query().is_empty();
        for (index, (_, button)) in self.tiles.borrow().iter().enumerate() {
            ui::set_class(button, "selected", visible && index == self.selected.get());
        }
    }

    fn step(&self, by: i32) {
        let tiles = self.tiles.borrow();
        if tiles.is_empty() {
            return;
        }
        if self.keyboard_used.get() || !self.query().is_empty() {
            let wanted = self.selected.get() as i32 + by;
            self.selected.set(wanted.clamp(0, tiles.len() as i32 - 1) as usize);
        }
        self.keyboard_used.set(true);
        self.mark();
        let button = &tiles[self.selected.get()].1;
        if let Some((_, y)) = button.translate_coordinates(&self.grid, 0, 0) {
            let bottom = y + button.allocated_height();
            self.scroller.vadjustment().clamp_page(y as f64, bottom as f64);
        }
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
        if item.id == "@more" {
            return self.show_all_apps();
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
        let app = self.apps.borrow().get(&item.id).cloned().ok_or("no such application")?;
        launch::announce(&app, launch::Origin::Launcher);
        let context = gtk::gdk::Display::default().and_then(|d| d.app_launch_context());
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
    let chip = ui::label("Super D", &["chip"], 0.5);
    chip.set_valign(gtk::Align::Center);
    bar.pack_end(&chip, false, false, 0);
    panel.pack_start(&bar, false, false, 0);

    let scroller = gtk::ScrolledWindow::new(None::<&gtk::Adjustment>, None::<&gtk::Adjustment>);
    scroller.set_policy(gtk::PolicyType::Never, gtk::PolicyType::Automatic);
    let grid = gtk::FlowBox::new();
    grid.set_min_children_per_line(COLUMNS as u32);
    grid.set_max_children_per_line(COLUMNS as u32);
    grid.set_homogeneous(true);
    grid.set_selection_mode(gtk::SelectionMode::None);
    grid.set_row_spacing(14);
    grid.set_column_spacing(8);
    grid.set_valign(gtk::Align::Start);
    scroller.add(&grid);
    panel.pack_start(&scroller, true, true, 0);
    reveal.add(&panel);

    let apps: BTreeMap<String, gio::AppInfo> = gio::AppInfo::all()
        .into_iter()
        .filter(|a| a.should_show())
        .filter_map(|a| Some((a.id().filter(|i| !i.is_empty())?.to_string(), a)))
        .collect();
    let mut items: Vec<Item> = apps.iter().map(|(id, app)| ui::app_item(id, app)).collect();
    items.extend(TOOLS.iter().map(|t| Item::new(t.0, t.1, "", t.2, t.3, t.4)));

    let view = Rc::new(View {
        handle,
        colors,
        scale,
        apps: RefCell::new(apps),
        items,
        files: RefCell::default(),
        tiles: RefCell::default(),
        selected: Cell::new(0),
        keyboard_used: Cell::new(false),
        all_apps: Cell::new(false),
        entry: entry.clone(),
        grid,
        scroller,
    });
    let v = view.clone();
    entry.connect_changed(move |_| v.query_changed());
    let v = view.clone();
    entry.connect_activate(move |_| {
        let chosen = v.tiles.borrow().get(v.selected.get()).map(|t| t.0.clone());
        if let Some(item) = chosen {
            v.run_later(item);
        }
    });
    let v = view.clone();
    window.connect_key_press_event(move |_, event| {
        let typing = !v.entry.text().is_empty();
        match event.keyval() {
            key::Escape if typing => v.entry.set_text(""),
            key::Escape if v.all_apps.get() => v.show_home(),
            key::Escape => ui::close_later(handle),
            key::Down => v.step(COLUMNS),
            key::Up => v.step(-COLUMNS),
            key::Tab => v.step(1),
            key::ISO_Left_Tab => v.step(-1),
            key::Right if !typing => v.step(1),
            key::Left if !typing => v.step(-1),
            _ => return glib::Propagation::Proceed,
        }
        glib::Propagation::Stop
    });
    view.show_home();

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
    fn files_rank_between_literal_and_loose_apps() {
        let item = |id: &str, t: &str| Item::new(id, t, "", "", "", "");
        let apps = [item("a", "Notes"), item("b", "Network of Trees, extended sheets")];
        let files = [item("@file:/x/my notes.txt", "my notes.txt"), item("@file:/x/other", "other")];
        let ids: Vec<String> = rank(&apps, &files, "notes", 20).into_iter().map(|i| i.id).collect();
        assert_eq!(ids, ["a", "@file:/x/my notes.txt", "b"]);
    }
}
