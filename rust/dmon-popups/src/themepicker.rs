//! Theme picker (Super+S): every theme as a small desktop in its own colours.
//! It stays open and recolours with the desktop, so themes can be tried in a row.
use crate::host::{Handle, Popup};
use crate::theme::{self, rounded_rect};
use crate::ui::{self, boxed, label};
use crate::{hub, motion, util};
use gtk::cairo::{Context, Error, LinearGradient};
use gtk::gdk::keys::constants as key;
use gtk::gio;
use gtk::glib;
use gtk::prelude::*;
use gtk_layer_shell::KeyboardMode;
use serde_json::Value;
use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;
use std::process::Command;
use std::rc::Rc;

const TILE: (f64, f64) = (220.0, 132.0);
const COLUMNS: u32 = 4;
/// Short: a click also starts the theme change, which takes a picture of this.
const GLIDE_MS: f64 = 150.0;
/// x, y, width, height
type Area = [f64; 4];

/// The outline of the selected tile, drawn below the tiles so that it can glide
/// from one to the next.
#[derive(Default)]
struct Glide {
    from: Cell<Area>,
    shown: Cell<Option<Area>>,
    progress: Cell<f64>,
    /// Counts glides, so that a newer one ends an older one.
    run: Cell<u32>,
}

fn between(from: Area, to: Area, t: f64) -> Area {
    std::array::from_fn(|i| from[i] + (to[i] - from[i]) * t)
}

impl Glide {
    /// Go from where the outline is now to the tile selected last.
    fn start(self: &Rc<Self>, grid: &gtk::FlowBox) {
        let run = self.run.get() + 1;
        self.run.set(run);
        let Some(from) = self.shown.get().filter(|_| motion::motion_enabled() && grid.is_mapped()) else {
            self.progress.set(1.0);
            return grid.queue_draw();
        };
        self.from.set(from);
        let (alive, step, end) = (self.clone(), self.clone(), self.clone());
        let last = grid.clone();
        motion::animate(
            grid.upcast_ref(),
            GLIDE_MS,
            move || alive.run.get() == run,
            move |grid, t| {
                step.progress.set(motion::settle(t));
                grid.queue_draw();
            },
            move || {
                end.progress.set(1.0);
                last.queue_draw();
            },
        );
    }

    fn draw(&self, grid: &gtk::FlowBox, cr: &Context) -> Result<(), Error> {
        let Some(child) = grid.selected_children().into_iter().next() else { return Ok(()) };
        let place = child.allocation();
        // the tile's own margin
        let target = [place.x() + 2, place.y() + 2, place.width() - 4, place.height() - 4].map(f64::from);
        let area = between(self.from.get(), target, self.progress.get());
        self.shown.set(Some(area));
        let style = grid.style_context();
        let colour = |name: &str| style.lookup_color(name).map_or((0.5, 0.5, 0.5), |c| (c.red(), c.green(), c.blue()));
        let [x, y, w, h] = area;
        rounded_rect(cr, x + 0.5, y + 0.5, w - 1.0, h - 1.0, 14.0);
        let (r, g, b) = colour("overlay");
        cr.set_source_rgba(r, g, b, 0.09);
        cr.fill_preserve()?;
        let (r, g, b) = colour("accent");
        cr.set_source_rgba(r, g, b, 0.85);
        cr.set_line_width(1.5);
        cr.stroke()
    }
}

#[derive(Clone, Debug, PartialEq)]
struct Theme {
    id: String,
    name: String,
    about: String,
    light: bool,
    colours: BTreeMap<String, String>,
    /// Dark to bright, what the theme does to a wallpaper.
    ramp: Vec<String>,
}

fn parse(id: &str, data: &Value) -> Option<Theme> {
    let mut colours = theme::void();
    for (name, value) in data["colors"].as_object()? {
        colours.insert(name.clone(), value.as_str()?.to_string());
    }
    let words = |key: &str| data[key].as_str().unwrap_or("").to_string();
    let name = words("name");
    Some(Theme {
        id: id.into(),
        name: if name.is_empty() { id.into() } else { name },
        about: words("description"),
        light: data["mode"] == "light",
        colours,
        ramp: data["wallpaper"].as_array().into_iter().flatten().filter_map(|c| Some(c.as_str()?.to_string())).collect(),
    })
}

/// Dmon's own themes and the user's, dark ones first.
fn themes() -> Vec<Theme> {
    let mut found = BTreeMap::new();
    // like `dmon theme`: a theme of Dmon wins over one of the user with its name
    for dir in [util::config_home().join("dmon/themes"), hub::data_dir().join("branding/themes")] {
        for path in std::fs::read_dir(dir).into_iter().flatten().flatten().map(|e| e.path()) {
            let id = path.file_stem().unwrap_or_default().to_string_lossy().into_owned();
            let text = path.extension().filter(|e| *e == "json").and_then(|_| std::fs::read_to_string(&path).ok());
            if let Some(theme) = text.and_then(|t| parse(&id, &serde_json::from_str(&t).ok()?)) {
                found.insert(id, theme);
            }
        }
    }
    let mut all: Vec<Theme> = found.into_values().collect();
    all.sort_by_key(|t| t.light);
    all
}

fn current() -> String {
    let text = std::fs::read_to_string(theme::tokens_path()).unwrap_or_default();
    let data: Value = serde_json::from_str(&text).unwrap_or_default();
    data["id"].as_str().unwrap_or("void").to_string()
}

/// A desktop in small: wallpaper, bar, and a focused window with text and a button.
fn preview(cr: &Context, theme: &Theme) -> Result<(), Error> {
    let (w, h) = TILE;
    let set = |name: &str, alpha: f64| {
        let (r, g, b) = theme::rgb(&theme.colours, name);
        cr.set_source_rgba(r, g, b, alpha);
    };
    let block = |x: f64, y: f64, bw: f64, bh: f64, r: f64, name: &str| {
        rounded_rect(cr, x, y, bw, bh, r);
        set(name, 1.0);
        cr.fill()
    };
    rounded_rect(cr, 0.0, 0.0, w, h, 10.0);
    cr.clip();
    set("bg0", 1.0);
    cr.paint()?;
    if theme.ramp.len() > 1 {
        let sky = LinearGradient::new(0.0, h, w, 0.0);
        for (at, colour) in theme.ramp.iter().enumerate() {
            let (r, g, b) = theme::rgb(&BTreeMap::from([("c".to_string(), colour.clone())]), "c");
            sky.add_color_stop_rgba(at as f64 / (theme.ramp.len() - 1) as f64, r, g, b, 0.75);
        }
        cr.set_source(&sky)?;
        cr.paint()?;
    }

    // the bar
    block(8.0, 7.0, w - 16.0, 14.0, 5.0, "bg1")?;
    block(13.0, 11.0, 12.0, 6.0, 3.0, "accent")?;
    block(28.0, 11.0, 6.0, 6.0, 3.0, "faint")?;
    block(37.0, 11.0, 6.0, 6.0, 3.0, "faint")?;
    block(w / 2.0 - 17.0, 12.0, 34.0, 4.0, 2.0, "fg2")?;
    for (at, name) in ["success", "warning", "error"].iter().enumerate() {
        block(w - 40.0 + 10.0 * at as f64, 11.0, 6.0, 6.0, 3.0, name)?;
    }

    // the focused window, with the border it really gets
    let (x, y, ww, wh) = (24.0, 32.0, w - 48.0, h - 44.0);
    rounded_rect(cr, x, y, ww, wh, 7.0);
    set("bg1", 1.0);
    cr.fill_preserve()?;
    set("accent", 1.0);
    cr.set_line_width(1.5);
    cr.stroke()?;
    block(x + 8.0, y + 8.0, 34.0, wh - 16.0, 4.0, "surface")?;
    for (line, name) in ["accent", "faint", "faint", "faint"].iter().enumerate() {
        block(x + 13.0, y + 15.0 + 12.0 * line as f64, 24.0, 4.0, 2.0, name)?;
    }
    block(x + 52.0, y + 12.0, 62.0, 6.0, 3.0, "fg")?;
    block(x + 52.0, y + 25.0, 104.0, 4.0, 2.0, "fg2")?;
    block(x + 52.0, y + 34.0, 86.0, 4.0, 2.0, "fg2")?;
    block(x + 52.0, y + wh - 28.0, 44.0, 16.0, 5.0, "accent")?;
    block(x + 62.0, y + wh - 22.0, 24.0, 4.0, 2.0, "on_accent")?;
    block(x + 102.0, y + wh - 28.0, 44.0, 16.0, 5.0, "elevated")?;
    block(x + 112.0, y + wh - 22.0, 24.0, 4.0, 2.0, "fg3")?;
    cr.reset_clip();
    Ok(())
}

struct Tile {
    theme: Theme,
    child: gtk::FlowBoxChild,
    badge: gtk::Label,
}

impl Tile {
    fn new(theme: Theme) -> Self {
        let child = gtk::FlowBoxChild::new();
        child.style_context().add_class("theme-tile");
        ui::accessible_name(&child, &theme.name);
        let content = boxed(gtk::Orientation::Vertical, 6, &[]);
        let area = gtk::DrawingArea::new();
        area.set_size_request(TILE.0 as i32, TILE.1 as i32);
        let drawn = theme.clone();
        area.connect_draw(move |_, cr| {
            let _ = preview(cr, &drawn);
            glib::Propagation::Proceed
        });
        content.pack_start(&area, false, false, 0);
        let foot = boxed(gtk::Orientation::Horizontal, 6, &[]);
        let short = theme.name.strip_prefix("Dmon ").unwrap_or(&theme.name);
        foot.pack_start(&label(short, &["theme-name"], 0.0), true, true, 0);
        let badge = label("Active", &["theme-badge"], 0.5);
        badge.set_no_show_all(true);
        foot.pack_end(&badge, false, false, 0);
        content.pack_start(&foot, false, false, 0);
        child.add(&content);
        Self { theme, child, badge }
    }
}

struct View {
    handle: Handle,
    root: gtk::Box,
    tiles: Vec<Tile>,
    grid: gtk::FlowBox,
    status: gtk::Label,
    /// The theme chosen last: marked at once, applied right after.
    active: RefCell<String>,
    glide: Rc<Glide>,
    busy: Cell<bool>,
}

impl View {
    fn mark(&self) {
        for tile in &self.tiles {
            let active = tile.theme.id == *self.active.borrow();
            tile.badge.set_visible(active);
            if active {
                // dark themes outline the picker in their accent
                ui::set_class(&self.root, "dark-theme", !tile.theme.light);
            }
        }
    }

    fn selected(&self) -> Option<&Tile> {
        let child = self.grid.selected_children().into_iter().next()?;
        self.tiles.get(usize::try_from(child.index()).ok()?)
    }

    fn describe(&self) {
        if let Some(tile) = self.selected().filter(|_| !self.busy.get()) {
            self.status.set_text(&tile.theme.about);
        }
    }

    fn select(&self, at: usize) {
        if let Some(tile) = self.tiles.get(at) {
            self.grid.select_child(&tile.child);
            tile.child.grab_focus();
        }
    }

    fn apply(self: &Rc<Self>, at: usize) {
        let Some(theme) = self.tiles.get(at).map(|t| t.theme.clone()) else { return };
        if theme.id == *self.active.borrow() {
            return;
        }
        self.active.replace(theme.id);
        self.mark();
        self.status.set_text(&format!("Applying {}…", theme.name));
        if self.busy.replace(true) {
            return; // the switch under way goes on with this one
        }
        let view = self.clone();
        glib::spawn_future_local(async move {
            let done = loop {
                let id = view.active.borrow().clone();
                let wanted = id.clone();
                let done = gio::spawn_blocking(move || Command::new(hub::dmon()).args(["theme", "set", &id]).output()).await;
                if *view.active.borrow() == wanted {
                    break done;
                }
            };
            view.busy.set(false);
            let failed = !matches!(&done, Ok(Ok(out)) if out.status.success());
            if failed {
                view.active.replace(current());
            }
            if !view.handle.is_open() {
                return;
            }
            match done {
                Ok(Ok(out)) if out.status.success() => view.describe(),
                Ok(Ok(out)) => {
                    let why = String::from_utf8_lossy(&out.stderr);
                    view.status.set_text(&format!("Failed: {}", why.lines().last().unwrap_or("dmon theme stopped")));
                }
                _ => view.status.set_text("Failed: the dmon command did not start"),
            }
            if failed {
                view.mark();
            }
        });
    }

    /// Another theme than the active one.
    fn random(self: &Rc<Self>) {
        let others: Vec<usize> =
            (0..self.tiles.len()).filter(|at| self.tiles[*at].theme.id != *self.active.borrow()).collect();
        if let Some(at) = others.get(glib::random_int_range(0, others.len().max(1) as i32) as usize) {
            self.select(*at);
            self.apply(*at);
        }
    }
}

pub fn build(handle: Handle) -> Popup {
    use gtk::Orientation::{Horizontal, Vertical};
    // opened from the keyboard: take it, so arrows and Enter work at once
    let window = ui::overlay("wifi-popup", "themes", KeyboardMode::Exclusive);
    window.style_context().add_class("wifi-popup");
    let root = boxed(Vertical, 0, &["wifi-popup-panel", "theme-panel"]);
    root.set_halign(gtk::Align::Center);
    root.set_valign(gtk::Align::Center);
    window.add(&root);

    let head = boxed(Horizontal, 10, &["theme-header"]);
    let titles = boxed(Vertical, 2, &[]);
    titles.pack_start(&label("Themes", &["title"], 0.0), false, false, 0);
    let status = label("", &["theme-about"], 0.0);
    titles.pack_start(&status, false, false, 0);
    head.pack_start(&titles, true, true, 0);
    let random = gtk::Button::with_label("\u{F049D}  Random");
    random.style_context().add_class("theme-random");
    random.set_valign(gtk::Align::Center);
    head.pack_end(&random, false, false, 0);
    root.pack_start(&head, false, false, 0);

    let scroller = gtk::ScrolledWindow::new(None::<&gtk::Adjustment>, None::<&gtk::Adjustment>);
    scroller.set_policy(gtk::PolicyType::Never, gtk::PolicyType::Automatic);
    scroller.set_max_content_height(3 * (TILE.1 as i32 + 48));
    scroller.set_propagate_natural_height(true);
    let grid = gtk::FlowBox::new();
    grid.style_context().add_class("theme-grid");
    grid.set_selection_mode(gtk::SelectionMode::Single);
    grid.set_max_children_per_line(COLUMNS);
    grid.set_min_children_per_line(COLUMNS);
    grid.set_homogeneous(true);
    grid.set_activate_on_single_click(true);
    let tiles: Vec<Tile> = themes().into_iter().map(Tile::new).collect();
    tiles.iter().for_each(|t| grid.add(&t.child));
    scroller.add(&grid);
    root.pack_start(&scroller, true, true, 0);
    root.pack_start(&label("↵ apply   ←↑↓→ move   R random   Esc close", &["theme-hint"], 0.5), false, false, 0);

    let view = Rc::new(View {
        handle, root: root.clone(), tiles, grid: grid.clone(), status, active: RefCell::new(current()),
        glide: Rc::default(), busy: Cell::new(false),
    });
    let glide = view.glide.clone();
    grid.connect_draw(move |grid, cr| {
        let _ = glide.draw(grid, cr);
        glib::Propagation::Proceed
    });
    let v = Rc::downgrade(&view);
    grid.connect_selected_children_changed(move |grid| {
        if let Some(view) = v.upgrade() {
            view.glide.start(grid);
            view.describe();
        }
    });
    let v = view.clone();
    grid.connect_child_activated(move |_, child| v.apply(child.index().max(0) as usize));
    let v = view.clone();
    random.connect_clicked(move |_| v.random());
    ui::close_on_outside_click(&window, &root, handle);
    let v = view.clone();
    window.connect_key_press_event(move |window, event| {
        match event.keyval() {
            key::Escape => ui::close_later(handle),
            key::Return | key::KP_Enter | key::space => {
                // FlowBox's own Enter acts on its cursor child, which focus moves do not set
                let focused = window.focused_widget();
                let at = v.tiles.iter().position(|t| focused.as_ref() == Some(t.child.upcast_ref()));
                let Some(at) = at else { return glib::Propagation::Proceed };
                v.apply(at);
            }
            key::r | key::R => v.random(),
            _ => return glib::Propagation::Proceed,
        }
        glib::Propagation::Stop
    });

    let shown = window.clone();
    Popup {
        window,
        show: Box::new(move || {
            view.glide.shown.set(None); // appears on the active theme, without a glide
            motion::show_centered(&shown, &root);
            view.mark();
            let at = view.tiles.iter().position(|t| t.theme.id == *view.active.borrow()).unwrap_or(0);
            let view = view.clone();
            glib::idle_add_local_once(move || view.select(at));
        }),
        cleanup: Box::new(|| {}),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;

    #[test]
    fn every_dmon_theme_can_be_read_and_drawn() {
        let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../branding/themes");
        let mut pictures = std::collections::BTreeSet::new();
        let mut count = 0;
        for path in std::fs::read_dir(dir).unwrap().flatten().map(|e| e.path()) {
            let id = path.file_stem().unwrap().to_string_lossy().into_owned();
            let data = serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
            let theme = parse(&id, &data).unwrap();
            assert!(!theme.about.is_empty(), "{id}");
            let mut surface = gtk::cairo::ImageSurface::create(gtk::cairo::Format::ARgb32, TILE.0 as i32, TILE.1 as i32).unwrap();
            preview(&Context::new(&surface).unwrap(), &theme).unwrap();
            surface.flush();
            pictures.insert(surface.data().unwrap().to_vec());
            count += 1;
        }
        assert!(count >= 10 && pictures.len() == count);
    }

    #[test]
    fn the_outline_starts_and_ends_on_a_tile() {
        let (from, to) = ([2.0, 2.0, 230.0, 170.0], [240.0, 180.0, 230.0, 170.0]);
        assert_eq!(between(from, to, 0.0), from);
        assert_eq!(between(from, to, 1.0), to);
        assert_eq!(between(from, to, 0.5), [121.0, 91.0, 230.0, 170.0]);
    }

    #[test]
    fn a_broken_theme_file_is_left_out() {
        assert_eq!(parse("x", &serde_json::json!({"name": "X"})), None);
        assert_eq!(parse("x", &serde_json::json!({"colors": {"fg": 3}})), None);
        let plain = parse("x", &serde_json::json!({"colors": {}, "wallpaper": "original"})).unwrap();
        assert_eq!((plain.name.as_str(), plain.ramp.len(), plain.light), ("x", 0, false));
    }
}
