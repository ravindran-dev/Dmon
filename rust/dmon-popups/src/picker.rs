//! Wallpaper picker (Super+W): a thumbnail grid with a theme filter.
use crate::host::{Handle, Popup};
use crate::ui::{self, boxed, label};
use crate::wallpaper::{self, Grade, Wallpaper};
use crate::{motion, util};
use gtk::gdk::{keys::constants as key, prelude::GdkContextExt};
use gtk::gdk_pixbuf::{Colorspace, Pixbuf};
use gtk::gio;
use gtk::glib;
use gtk::pango;
use gtk::prelude::*;
use gtk_layer_shell::KeyboardMode;
use std::cell::{Cell, RefCell};
use std::rc::Rc;

const TILE_W: i32 = 220;
const TILE_H: i32 = 124;
const COLUMNS: u32 = 4;
const RADIUS: f64 = 10.0;

/// A rounded thumbnail (GTK3 CSS cannot round an image) above its name.
struct Tile {
    child: gtk::FlowBoxChild,
    area: gtk::DrawingArea,
    path: String,
    current: bool,
    pixbuf: RefCell<Option<Pixbuf>>,
}

fn rounded(cr: &gtk::cairo::Context, inset: f64, r: f64) {
    use std::f64::consts::PI;
    let (left, top) = (inset, inset);
    let (right, bottom) = (TILE_W as f64 - inset, TILE_H as f64 - inset);
    cr.new_sub_path();
    cr.arc(right - r, top + r, r, -PI / 2.0, 0.0);
    cr.arc(right - r, bottom - r, r, 0.0, PI / 2.0);
    cr.arc(left + r, bottom - r, r, PI / 2.0, PI);
    cr.arc(left + r, top + r, r, PI, 3.0 * PI / 2.0);
    cr.close_path();
}

fn graded(picture: &Pixbuf, style: &Grade) -> Option<Pixbuf> {
    let (width, height) = (picture.width(), picture.height());
    let (channels, row) = (picture.n_channels() as usize, picture.rowstride() as usize);
    let from = picture.read_pixel_bytes();
    let mut data = Vec::with_capacity((width * height * 3) as usize);
    for line in from.chunks(row).take(height as usize) {
        for pixel in line.chunks_exact(channels).take(width as usize) {
            let colour = style.colour([pixel[0], pixel[1], pixel[2]].map(|v| f64::from(v) / 255.0));
            data.extend(colour.map(|v| (v * 255.0).round() as u8));
        }
    }
    let whole = data.len() == (width * height * 3) as usize;
    let bytes = glib::Bytes::from_owned(data);
    whole.then(|| Pixbuf::from_bytes(&bytes, Colorspace::Rgb, false, 8, width, height, width * 3))
}

impl Tile {
    fn new(item: &Wallpaper, current: bool) -> Rc<Self> {
        let child = gtk::FlowBoxChild::new();
        child.style_context().add_class("wp-tile");
        let content = boxed(gtk::Orientation::Vertical, 6, &[]);
        let area = gtk::DrawingArea::new();
        area.set_size_request(TILE_W, TILE_H);
        content.pack_start(&area, false, false, 0);
        let name = label(&item.name, &["wp-name"], 0.5);
        name.set_ellipsize(pango::EllipsizeMode::End);
        name.set_max_width_chars(24);
        content.pack_start(&name, false, false, 0);
        child.add(&content);
        child.set_tooltip_text(Some(&item.path.replace(util::home().to_string_lossy().as_ref(), "~")));
        let tile = Rc::new(Self { child, area, path: item.path.clone(), current, pixbuf: RefCell::default() });
        let weak = Rc::downgrade(&tile);
        tile.area.connect_draw(move |_, cr| {
            if let Some(tile) = weak.upgrade() {
                let _ = tile.draw(cr);
            }
            glib::Propagation::Proceed
        });
        tile
    }

    fn set_thumb(&self, path: &std::path::Path, style: Option<&Grade>) {
        let pixbuf = Pixbuf::from_file_at_scale(path, TILE_W, TILE_H, false).ok();
        // the tile shows what the active theme makes of the picture
        let pixbuf = pixbuf.map(|p| style.and_then(|s| graded(&p, s)).unwrap_or(p));
        self.pixbuf.replace(pixbuf);
        self.area.queue_draw();
    }

    fn draw(&self, cr: &gtk::cairo::Context) -> Result<(), gtk::cairo::Error> {
        rounded(cr, 0.0, RADIUS);
        cr.clip();
        if let Some(pixbuf) = self.pixbuf.borrow().as_ref() {
            cr.set_source_pixbuf(pixbuf, 0.0, 0.0);
            cr.paint()?;
        } else {
            cr.set_source_rgb(0.10, 0.10, 0.11);
            cr.paint()?;
        }
        cr.reset_clip();
        if self.current {
            rounded(cr, 1.0, RADIUS - 1.0);
            cr.set_source_rgba(0.89, 0.89, 0.90, 0.95);
            cr.set_line_width(2.0);
            cr.stroke()?;
            cr.arc(TILE_W as f64 - 14.0, 14.0, 5.0, 0.0, std::f64::consts::TAU);
            cr.fill()?;
        }
        Ok(())
    }
}

struct View {
    handle: Handle,
    all: Vec<Wallpaper>,
    tiles: Vec<Rc<Tile>>,
    current: Option<String>,
    mono: Cell<bool>,
    run: Cell<u32>,
    busy: Cell<bool>,
    status: gtk::Label,
}

impl View {
    /// Thumbnails are made off the UI thread, one at a time.
    fn load_thumbs(self: &Rc<Self>) {
        let view = self.clone();
        let style = self.mono.get().then(Grade::active);
        // switched on and off again: only the last run goes on
        let run = self.run.get() + 1;
        self.run.set(run);
        glib::spawn_future_local(async move {
            for tile in &view.tiles {
                let path = tile.path.clone();
                let thumb = gio::spawn_blocking(move || wallpaper::thumb(&path)).await;
                if !view.handle.is_open() || view.run.get() != run {
                    return;
                }
                if let Ok(Ok(thumb)) = thumb {
                    tile.set_thumb(&thumb, style.as_ref());
                }
            }
        });
    }

    fn apply(self: &Rc<Self>, path: String) {
        if self.busy.get() {
            return;
        }
        let Ok(meta) = std::fs::metadata(&path) else {
            self.status.set_text("That image no longer exists");
            return;
        };
        self.busy.set(true);
        let mono = self.mono.get();
        self.status.set_text(if mono && meta.len() > 8_000_000 { "Matching the theme…" } else { "Applying…" });
        let view = self.clone();
        glib::spawn_future_local(async move {
            match gio::spawn_blocking(move || wallpaper::apply(&path, mono, true)).await {
                Ok(Ok(())) => view.handle.close(),
                Ok(Err(e)) => view.status.set_text(&format!("Failed: {e}")),
                Err(_) => view.status.set_text("Failed"),
            }
            view.busy.set(false);
        });
    }

    fn random(self: &Rc<Self>) {
        if let Some(path) = wallpaper::pick_random(&self.all, self.current.as_deref()) {
            self.apply(path);
        }
    }
}

pub fn build(handle: Handle) -> Popup {
    use gtk::Orientation::{Horizontal, Vertical};
    // opened from the keyboard: take it, so arrows and Enter work at once
    let window = ui::overlay("wifi-popup", "wallpaper", KeyboardMode::Exclusive);
    window.style_context().add_class("wifi-popup");
    let root = boxed(Vertical, 0, &["wifi-popup-panel", "wp-panel"]);
    root.set_halign(gtk::Align::Center);
    root.set_valign(gtk::Align::Center);
    window.add(&root);

    let state = wallpaper::state();
    let mono = Cell::new(state.mono);

    let head = boxed(Horizontal, 10, &["wifi-header"]);
    let titles = boxed(Vertical, 2, &[]);
    titles.pack_start(&label("Wallpapers", &["title"], 0.0), false, false, 0);
    let status = label("~/Pictures/wallpapers", &["secondary"], 0.0);
    titles.pack_start(&status, false, false, 0);
    head.pack_start(&titles, true, true, 0);
    let random = gtk::Button::with_label("\u{F049D}  Random");
    random.style_context().add_class("hs-btn");
    head.pack_end(&random, false, false, 0);
    let filter_box = boxed(Horizontal, 8, &[]);
    filter_box.pack_start(&label("Match theme", &["wp-filter-label"], 0.0), false, false, 0);
    let filter = gtk::Switch::new();
    filter.set_active(state.mono);
    filter.set_valign(gtk::Align::Center);
    filter_box.pack_start(&filter, false, false, 0);
    head.pack_end(&filter_box, false, false, 12);
    root.pack_start(&head, false, false, 0);
    root.pack_start(&boxed(Horizontal, 0, &["wifi-separator"]), false, false, 0);

    let scroller = gtk::ScrolledWindow::new(None::<&gtk::Adjustment>, None::<&gtk::Adjustment>);
    scroller.set_policy(gtk::PolicyType::Never, gtk::PolicyType::Automatic);
    scroller.set_min_content_height(TILE_H * 2 + 120);
    scroller.set_max_content_height(TILE_H * 3 + 170);
    scroller.set_propagate_natural_height(true);
    let grid = gtk::FlowBox::new();
    grid.style_context().add_class("wp-grid");
    grid.set_selection_mode(gtk::SelectionMode::Single);
    grid.set_max_children_per_line(COLUMNS);
    grid.set_min_children_per_line(COLUMNS);
    grid.set_homogeneous(true);
    grid.set_activate_on_single_click(true);
    let all = wallpaper::wallpapers();
    let tiles: Vec<Rc<Tile>> =
        all.iter().map(|w| Tile::new(w, Some(&w.path) == state.path.as_ref())).collect();
    tiles.iter().for_each(|t| grid.add(&t.child));
    scroller.add(&grid);
    root.pack_start(&scroller, true, true, 0);
    let hint = label("↵ apply   ←↑↓→ move   R random   G filter   Esc close", &["wp-hint"], 0.5);
    root.pack_start(&hint, false, false, 0);

    let view = Rc::new(View { handle, all, tiles, current: state.path, mono, run: Cell::new(0), busy: Cell::new(false), status });
    let v = view.clone();
    grid.connect_child_activated(move |_, child| {
        if let Some(tile) = usize::try_from(child.index()).ok().and_then(|i| v.tiles.get(i)) {
            v.apply(tile.path.clone());
        }
    });
    let v = view.clone();
    random.connect_clicked(move |_| v.random());
    let v = view.clone();
    filter.connect_active_notify(move |switch| {
        v.mono.set(switch.is_active());
        v.load_thumbs();
    });
    ui::close_on_outside_click(&window, &root, handle);
    let v = view.clone();
    window.connect_key_press_event(move |window, event| {
        match event.keyval() {
            key::Escape => ui::close_later(handle),
            key::Return | key::KP_Enter | key::space => {
                // FlowBox's own Enter acts on its cursor child, which focus moves do not set
                let focused = window.focused_widget();
                let tile = v.tiles.iter().find(|t| focused.as_ref() == Some(t.child.upcast_ref()));
                let Some(tile) = tile else { return glib::Propagation::Proceed };
                v.apply(tile.path.clone());
            }
            key::r | key::R => v.random(),
            key::g | key::G => filter.set_active(!filter.is_active()),
            _ => return glib::Propagation::Proceed,
        }
        glib::Propagation::Stop
    });
    view.load_thumbs();

    let shown = window.clone();
    Popup {
        window,
        show: Box::new(move || {
            motion::show_centered(&shown, &root);
            if let Some(tile) = view.tiles.iter().find(|t| t.current).or(view.tiles.first()) {
                grid.select_child(&tile.child);
                let child = tile.child.clone();
                glib::idle_add_local_once(move || child.grab_focus());
            }
        }),
        cleanup: Box::new(|| {}),
    }
}
