//! Captures on disk: the recent strip, the gallery page and everything done to a file.
use crate::imaging::{self, Adjustments, Image};
use crate::settings::{Settings, xdg};
use crate::system::{self, Pulse, which};
use crate::widgets::{self, Choice, Dialog, Menu, Slider, caption, column, label, row};
use crate::{playback, theme};
use gtk::prelude::*;
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::rc::Rc;
use std::sync::Mutex;
use std::time::{Duration, SystemTime};

pub fn is_video(path: &Path) -> bool {
    let extension = path.extension().and_then(|e| e.to_str()).unwrap_or("").to_lowercase();
    ["mp4", "mkv", "webm"].contains(&extension.as_str())
}

/// The user's XDG folder of this kind, as Qt's standard locations read it.
pub fn user_dir(key: &str, fallback: &str) -> PathBuf {
    let dirs = std::fs::read_to_string(xdg("XDG_CONFIG_HOME", ".config").join("user-dirs.dirs")).unwrap_or_default();
    let home = crate::settings::home();
    dirs.lines()
        .find_map(|line| line.trim().strip_prefix(key)?.strip_prefix("=\""))
        .and_then(|v| v.strip_suffix('"'))
        .map(|v| match v.strip_prefix("$HOME") {
            Some(rest) => home.join(rest.trim_start_matches('/')),
            None => PathBuf::from(v),
        })
        .unwrap_or_else(|| home.join(fallback))
}

pub fn folder(prefs: &Settings, key: &str) -> PathBuf {
    let (user, fallback) = match key {
        "videoDir" => ("XDG_VIDEOS_DIR", "Videos"),
        "documentDir" => ("XDG_DOCUMENTS_DIR", "Documents"),
        _ => ("XDG_PICTURES_DIR", "Pictures"),
    };
    let chosen = prefs.text(key, "");
    if chosen.is_empty() { user_dir(user, fallback).join("Dmon Camera") } else { PathBuf::from(chosen) }
}

pub fn name(path: &Path) -> String {
    path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()
}

fn stem(path: &Path) -> String {
    path.file_stem().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()
}

fn local(time: SystemTime, format: &str) -> String {
    let seconds = time.duration_since(SystemTime::UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(0);
    glib::DateTime::from_unix_local(seconds).and_then(|d| d.format(format)).map(|s| s.to_string()).unwrap_or_default()
}

fn minutes(seconds: i64) -> String {
    format!("{}:{:02}", seconds / 60, seconds % 60)
}

pub fn pixbuf(image: &Image) -> gtk::gdk_pixbuf::Pixbuf {
    let mut rgb = image.data.clone();
    for p in rgb.chunks_exact_mut(4) {
        p.swap(0, 2);
    }
    gtk::gdk_pixbuf::Pixbuf::from_bytes(
        &glib::Bytes::from_owned(rgb),
        gtk::gdk_pixbuf::Colorspace::Rgb,
        true,
        8,
        image.width as i32,
        image.height as i32,
        image.width as i32 * 4,
    )
}

#[derive(Clone)]
struct Thumbnail {
    image: Option<Image>,
    duration: Option<i64>,
}

#[derive(Clone)]
pub struct Entry {
    pub path: PathBuf,
    modified: SystemTime,
    size: u64,
    thumb: Thumbnail,
}

fn thumbnail(path: &Path) -> Thumbnail {
    let mut result = Thumbnail { image: None, duration: None };
    if !is_video(path) {
        result.image = Image::load(path).ok().map(|i| i.fitted(180, 110));
        return result;
    }
    if let Some(ffmpeg) = which("ffmpeg") {
        let picture = system::output(
            Command::new(ffmpeg)
                .args(["-v", "error", "-nostdin", "-protocol_whitelist", "file,pipe", "-i"])
                .arg(path)
                .args(["-an", "-frames:v", "1", "-vf", "scale=180:110:force_original_aspect_ratio=decrease"])
                .args(["-c:v", "png", "-f", "image2pipe", "pipe:1"]),
            Duration::from_millis(2500),
        );
        result.image = picture.and_then(|data| {
            let decoded = image::load_from_memory(&data).ok()?.to_rgba8();
            let (w, h) = decoded.dimensions();
            let mut data = decoded.into_raw();
            for p in data.chunks_exact_mut(4) {
                p.swap(0, 2);
                p[3] = 255;
            }
            Some(Image::from_bgra(w as usize, h as usize, data))
        });
    }
    result.duration = playback::probe(path).map(|clip| clip.seconds.round() as i64);
    result
}

/// Every capture in the three folders, newest first.
fn scan(roots: Vec<PathBuf>) -> Vec<Entry> {
    static CACHE: Mutex<Option<HashMap<(PathBuf, SystemTime, u64), Thumbnail>>> = Mutex::new(None);
    let mut found: Vec<Entry> = Vec::new();
    let mut seen = Vec::new();
    for root in roots {
        if !root.is_absolute() || seen.contains(&root) {
            continue;
        }
        for entry in std::fs::read_dir(&root).into_iter().flatten().flatten() {
            let path = entry.path();
            let extension = path.extension().and_then(|e| e.to_str()).unwrap_or("").to_lowercase();
            if name(&path).starts_with('.') || !["jpg", "jpeg", "png", "webp", "mp4", "mkv", "webm"].contains(&extension.as_str()) {
                continue;
            }
            let Ok(meta) = path.symlink_metadata() else { continue };
            if !meta.is_file() {
                continue;
            }
            let modified = meta.modified().unwrap_or(SystemTime::UNIX_EPOCH);
            found.push(Entry { path, modified, size: meta.len(), thumb: Thumbnail { image: None, duration: None } });
        }
        seen.push(root);
    }
    found.sort_by(|a, b| b.modified.cmp(&a.modified));
    let mut videos = 0;
    for entry in &mut found {
        if is_video(&entry.path) {
            videos += 1;
            if videos > 24 {
                continue;
            }
        }
        let key = (entry.path.clone(), entry.modified, entry.size);
        let cached = CACHE.lock().unwrap().get_or_insert_default().get(&key).cloned();
        entry.thumb = cached.unwrap_or_else(|| {
            let thumb = thumbnail(&entry.path);
            let mut cache = CACHE.lock().unwrap();
            let cache = cache.get_or_insert_default();
            if cache.len() > 2000 {
                cache.clear();
            }
            cache.insert(key, thumb.clone());
            thumb
        });
    }
    found
}

/// One thumbnail, drawn like the Qt delegate: rounded crop, badge and caption.
fn tile(entry: &Entry, favourite: bool, captions: bool) -> gtk::DrawingArea {
    let area = gtk::DrawingArea::new();
    if captions { area.set_size_request(168, 122) } else { area.set_size_request(104, 66) }
    let mut text = if favourite { format!("★ {}", stem(&entry.path)) } else { stem(&entry.path) };
    if let Some(seconds) = entry.thumb.duration {
        text = format!("{} · {text}", minutes(seconds));
    }
    widgets::named(&area, &text);
    let details = format!("{} · {} · {}", name(&entry.path), local(entry.modified, "%x %R"), system::size_text(entry.size));
    area.set_tooltip_text(Some(&details));
    let picture = entry.thumb.image.as_ref().and_then(|i| i.surface().ok());
    let duration = entry.thumb.duration;
    let video = is_video(&entry.path);
    area.connect_draw(move |area, cr| {
        let flags = area.parent().map(|p| p.state_flags()).unwrap_or_else(gtk::StateFlags::empty) | area.state_flags();
        let layout = area.create_pango_layout(None);
        layout.set_text("Ag");
        let line = layout.pixel_size().1 as f64;
        let caption = if captions { line + 6.0 } else { 0.0 };
        let (w, h) = (area.allocated_width() as f64, area.allocated_height() as f64);
        let (tx, ty, tw, th) = (4.0, 3.0, w - 9.0, h - 7.0 - caption);
        let _ = cr.save();
        widgets::rounded(cr, tx, ty, tw, th, 9.0);
        cr.clip();
        theme::set(cr, "surface", 1.0);
        let _ = cr.paint();
        if let Some(picture) = &picture {
            let (pw, ph) = (picture.width() as f64, picture.height() as f64);
            let scale = (tw / pw).max(th / ph);
            cr.translate(tx + (tw - pw * scale) / 2.0, ty + (th - ph * scale) / 2.0);
            cr.scale(scale, scale);
            let _ = cr.set_source_surface(picture, 0.0, 0.0);
            let _ = cr.paint();
        } else {
            let side = 26.0_f64.min(th - 4.0);
            cr.translate(tx + (tw - side) / 2.0, ty + (th - side) / 2.0);
            cr.scale(side / 24.0, side / 24.0);
            theme::set(cr, "fg2", 1.0);
            crate::icons::draw(cr, if video { "camera-video" } else { "gallery" });
        }
        let _ = cr.restore();
        if let Some(seconds) = duration {
            layout.set_text(&minutes(seconds));
            let (lw, lh) = layout.pixel_size();
            let (bw, bh) = (lw as f64 + 13.0, lh as f64 + 3.0);
            let (bx, by) = (tx + tw - bw - 5.0, ty + th - bh - 4.0);
            theme::set(cr, "bg0", 1.0);
            widgets::rounded(cr, bx, by, bw, bh, 5.0);
            let _ = cr.fill();
            theme::set(cr, "fg", 1.0);
            cr.move_to(bx + 6.5, by + 1.5);
            pangocairo::functions::show_layout(cr, &layout);
        }
        let selected = flags.intersects(gtk::StateFlags::SELECTED | gtk::StateFlags::FOCUSED);
        if selected || flags.contains(gtk::StateFlags::PRELIGHT) {
            theme::set(cr, if selected { "accent" } else { "faint" }, 1.0);
            cr.set_line_width(if selected { 2.0 } else { 1.0 });
            widgets::rounded(cr, tx, ty, tw, th, 9.0);
            let _ = cr.stroke();
        }
        if captions {
            layout.set_text(&text);
            layout.set_width(((w - 10.0) * gtk::pango::SCALE as f64) as i32);
            layout.set_ellipsize(gtk::pango::EllipsizeMode::Middle);
            layout.set_alignment(gtk::pango::Alignment::Center);
            theme::set(cr, "fg", 1.0);
            cr.move_to(5.0, h - caption);
            pangocairo::functions::show_layout(cr, &layout);
        }
        glib::Propagation::Stop
    });
    area
}

/// A still shown at whatever size its place gives it.
#[derive(Clone)]
pub struct Picture {
    pub area: gtk::DrawingArea,
    surface: Rc<RefCell<Option<gtk::cairo::ImageSurface>>>,
}

impl Picture {
    pub fn new(width: i32, height: i32) -> Picture {
        let area = gtk::DrawingArea::new();
        area.set_size_request(width, height);
        let surface: Rc<RefCell<Option<gtk::cairo::ImageSurface>>> = Default::default();
        let shown = surface.clone();
        area.connect_draw(move |area, cr| {
            if let Some(picture) = shown.borrow().as_ref() {
                let (w, h) = (area.allocated_width() as f64, area.allocated_height() as f64);
                let (pw, ph) = (picture.width() as f64, picture.height() as f64);
                let scale = (w / pw).min(h / ph);
                let (x, y) = ((w - pw * scale) / 2.0, (h - ph * scale) / 2.0);
                widgets::rounded(cr, x, y, pw * scale, ph * scale, 12.0);
                cr.clip();
                cr.translate(x, y);
                cr.scale(scale, scale);
                let _ = cr.set_source_surface(picture, 0.0, 0.0);
                let _ = cr.paint();
            }
            glib::Propagation::Stop
        });
        Picture { area, surface }
    }

    pub fn set(&self, image: Option<&Image>) {
        *self.surface.borrow_mut() = image.and_then(|i| i.surface().ok());
        self.area.queue_draw();
    }
}

type StatusHandler = Box<dyn Fn(&str, bool)>;
type Refreshed = Box<dyn Fn()>;

pub struct Gallery {
    pub root: gtk::Box,
    pub strip: gtk::ScrolledWindow,
    strip_box: gtk::Box,
    prefs: Rc<Settings>,
    window: gtk::Window,
    search: gtk::SearchEntry,
    sort: Choice,
    kind: Choice,
    date: Choice,
    grid: gtk::FlowBox,
    content: gtk::Stack,
    empty: gtk::Label,
    details: gtk::Label,
    /// Path and details of each tile in the grid, in order.
    shown: RefCell<Vec<(PathBuf, String)>>,
    pub captures: RefCell<Vec<Entry>>,
    revision: Cell<u32>,
    pub on_status: RefCell<Option<StatusHandler>>,
    pub on_refreshed: RefCell<Option<Refreshed>>,
}

impl Gallery {
    pub fn new(prefs: Rc<Settings>, window: gtk::Window) -> Rc<Gallery> {
        let root = column(12);
        root.set_margin_start(8);
        root.set_margin_end(8);
        root.set_margin_top(8);
        root.pack_start(&label("Gallery", "page-title"), false, false, 0);
        let filters = row(8);
        let search = gtk::SearchEntry::new();
        search.set_placeholder_text(Some("Search captures"));
        widgets::named(&search, "Search captures");
        let sort = Choice::new("Sort", &["Newest first", "Oldest first", "Largest first"]);
        let kind = Choice::new("Kind", &["All captures", "Photos and scans", "Videos", "Favourites"]);
        let date = Choice::new("Capture date", &["All dates"]);
        filters.pack_start(&search, true, true, 0);
        filters.pack_start(&kind.widget, false, false, 0);
        filters.pack_start(&date.widget, false, false, 0);
        filters.pack_start(&sort.widget, false, false, 0);
        root.pack_start(&filters, false, false, 0);
        let grid = gtk::FlowBox::new();
        grid.set_selection_mode(gtk::SelectionMode::Multiple);
        grid.set_activate_on_single_click(false);
        grid.set_homogeneous(true);
        grid.set_column_spacing(3);
        grid.set_row_spacing(3);
        grid.set_max_children_per_line(40);
        grid.set_valign(gtk::Align::Start);
        widgets::named(&grid, "Media gallery");
        let scroll = gtk::ScrolledWindow::new(None::<&gtk::Adjustment>, None::<&gtk::Adjustment>);
        scroll.set_policy(gtk::PolicyType::Never, gtk::PolicyType::Automatic);
        scroll.add(&grid);
        let empty = gtk::Label::new(Some("No captures yet"));
        widgets::class(&empty, "muted");
        let content = gtk::Stack::new();
        content.add_named(&scroll, "grid");
        content.add_named(&empty, "empty");
        root.pack_start(&content, true, true, 0);
        let details = label("", "banner");
        details.set_line_wrap(true);
        details.set_no_show_all(true);
        root.pack_start(&details, false, false, 0);
        let strip_box = row(0);
        widgets::named(&strip_box, "Recent captures");
        let strip = gtk::ScrolledWindow::new(None::<&gtk::Adjustment>, None::<&gtk::Adjustment>);
        strip.set_policy(gtk::PolicyType::External, gtk::PolicyType::Never);
        strip.set_size_request(-1, 72);
        strip.add(&strip_box);

        let gallery = Rc::new(Gallery {
            root,
            strip,
            strip_box,
            prefs,
            window,
            search,
            sort,
            kind,
            date,
            grid,
            content,
            empty,
            details,
            shown: Default::default(),
            captures: Default::default(),
            revision: Default::default(),
            on_status: Default::default(),
            on_refreshed: Default::default(),
        });
        gallery.connect();
        gallery
    }

    fn connect(self: &Rc<Self>) {
        let debounce = Rc::new(Cell::new(0u32));
        let g = self.clone();
        self.search.connect_changed(move |_| {
            let request = debounce.get().wrapping_add(1);
            debounce.set(request);
            let (g, debounce) = (g.clone(), debounce.clone());
            glib::timeout_add_local_once(Duration::from_millis(160), move || {
                if debounce.get() == request {
                    g.fill();
                }
            });
        });
        for choice in [&self.sort, &self.kind, &self.date] {
            let g = self.clone();
            choice.connect(move |_| g.fill());
        }
        let g = self.clone();
        self.grid.connect_selected_children_changed(move |grid| {
            let selection = grid.selected_children();
            g.details.set_visible(!selection.is_empty());
            if let [one] = selection.as_slice() {
                if let Some((_, details)) = g.shown.borrow().get(one.index() as usize) {
                    g.details.set_text(details);
                }
            } else {
                g.details.set_text(&format!("{} captures selected", selection.len()));
            }
            grid.queue_draw();
        });
        let g = self.clone();
        self.grid.connect_child_activated(move |_, child| {
            let path = g.shown.borrow().get(child.index() as usize).map(|s| s.0.clone());
            if let Some(path) = path {
                g.open(&path);
            }
        });
        let g = self.clone();
        self.grid.connect_key_press_event(move |_, event| {
            use gtk::gdk::keys::constants as key;
            let files = g.selected();
            match event.keyval() {
                key::Delete if !files.is_empty() => {
                    g.trash(&files);
                }
                key::F2 if !files.is_empty() => g.rename(&files[0]),
                _ => return glib::Propagation::Proceed,
            }
            glib::Propagation::Stop
        });
        let g = self.clone();
        self.grid.add_events(gtk::gdk::EventMask::BUTTON_PRESS_MASK);
        self.grid.connect_button_press_event(move |grid, event| {
            if event.button() != 3 {
                return glib::Propagation::Proceed;
            }
            let (x, y) = event.position();
            if let Some(child) = grid.child_at_pos(x as i32, y as i32)
                && !child.is_selected()
            {
                grid.unselect_all();
                grid.select_child(&child);
            }
            let files = g.selected();
            if !files.is_empty() {
                let menu = Menu::new();
                g.menu(&menu, &files);
                menu.popup();
            }
            glib::Propagation::Stop
        });
    }

    fn status(&self, message: &str, error: bool) {
        if let Some(handler) = self.on_status.borrow().as_ref() {
            handler(message, error);
        }
    }

    fn folders(&self) -> Vec<PathBuf> {
        ["photoDir", "videoDir", "documentDir"].iter().map(|k| folder(&self.prefs, k)).collect()
    }

    pub fn count(&self) -> usize {
        self.captures.borrow().len()
    }

    pub fn latest(&self) -> Option<PathBuf> {
        self.captures.borrow().first().map(|e| e.path.clone())
    }

    pub fn latest_picture(&self) -> Option<Image> {
        self.captures.borrow().first().and_then(|e| e.thumb.image.clone())
    }

    pub fn refresh(self: &Rc<Self>) {
        let request = self.revision.get().wrapping_add(1);
        self.revision.set(request);
        let roots = self.folders();
        let g = self.clone();
        widgets::background(move || scan(roots), move |found| {
            if request != g.revision.get() {
                return;
            }
            let old = g.date.text();
            let mut dates = vec!["All dates".to_string()];
            for entry in &found {
                let date = local(entry.modified, "%x");
                if !dates.contains(&date) {
                    dates.push(date);
                }
            }
            let selected = dates.iter().position(|d| *d == old).unwrap_or(0);
            g.date.set_items(dates, selected);
            *g.captures.borrow_mut() = found;
            g.fill_strip();
            if let Some(handler) = g.on_refreshed.borrow().as_ref() {
                handler();
            }
            g.fill();
        });
    }

    fn favourites(&self) -> Vec<String> {
        self.prefs.list("favourites")
    }

    fn fill_strip(self: &Rc<Self>) {
        for child in self.strip_box.children() {
            self.strip_box.remove(&child);
        }
        let favourites = self.favourites();
        for entry in self.captures.borrow().iter().take(12) {
            let holder = gtk::EventBox::new();
            holder.set_above_child(true);
            holder.set_visible_window(false);
            holder.set_can_focus(true);
            holder.add(&tile(entry, favourites.contains(&entry.path.display().to_string()), false));
            holder.add_events(gtk::gdk::EventMask::BUTTON_PRESS_MASK | gtk::gdk::EventMask::ENTER_NOTIFY_MASK);
            let (g, path) = (self.clone(), entry.path.clone());
            holder.connect_button_press_event(move |holder, event| {
                holder.grab_focus();
                if event.button() == 3 {
                    let menu = Menu::new();
                    g.menu(&menu, std::slice::from_ref(&path));
                    menu.popup();
                } else if event.event_type() == gtk::gdk::EventType::DoubleButtonPress {
                    g.open(&path);
                }
                glib::Propagation::Stop
            });
            let (g, path) = (self.clone(), entry.path.clone());
            holder.connect_key_press_event(move |_, event| {
                use gtk::gdk::keys::constants as key;
                match event.keyval() {
                    key::Return => g.open(&path),
                    key::Delete => {
                        g.trash(std::slice::from_ref(&path));
                    }
                    key::F2 => g.rename(&path),
                    _ => return glib::Propagation::Proceed,
                }
                glib::Propagation::Stop
            });
            holder.connect_focus_in_event(|h, _| {
                h.queue_draw();
                glib::Propagation::Proceed
            });
            drag_source(&holder, vec![entry.path.clone()]);
            self.strip_box.pack_start(&holder, false, false, 0);
        }
        self.strip_box.show_all();
    }

    /// Rebuild the grid from what was found, applying the search and filters.
    fn fill(self: &Rc<Self>) {
        for child in self.grid.children() {
            // SAFETY: the grid owns its tiles and nothing else keeps them.
            unsafe { child.destroy() };
        }
        let favourites = self.favourites();
        let captures = self.captures.borrow();
        let mut list: Vec<&Entry> = captures.iter().collect();
        match self.sort.index() {
            1 => list.reverse(),
            2 => list.sort_by(|a, b| b.size.cmp(&a.size)),
            _ => {}
        }
        let needle = self.search.text().to_lowercase();
        let day = (self.date.index() > 0).then(|| self.date.text());
        let kind = self.kind.index();
        let mut shown = Vec::new();
        for entry in list {
            let favourite = favourites.contains(&entry.path.display().to_string());
            let video = is_video(&entry.path);
            if day.as_ref().is_some_and(|d| local(entry.modified, "%x") != *d)
                || (kind == 1 && video)
                || (kind == 2 && !video)
                || (kind == 3 && !favourite)
                || !name(&entry.path).to_lowercase().contains(&needle)
            {
                continue;
            }
            let details = format!("{} · {} · {}", name(&entry.path), local(entry.modified, "%x %R"), system::size_text(entry.size));
            shown.push((entry.path.clone(), details));
            let holder = gtk::EventBox::new();
            holder.set_visible_window(false);
            holder.add(&tile(entry, favourite, true));
            drag_source(&holder, vec![entry.path.clone()]);
            let child = gtk::FlowBoxChild::new();
            child.add(&holder);
            child.set_halign(gtk::Align::Start);
            self.grid.add(&child);
        }
        let any = !shown.is_empty();
        *self.shown.borrow_mut() = shown;
        self.empty.set_text(if captures.is_empty() { "No captures yet" } else { "No matching captures" });
        self.grid.show_all();
        self.details.set_visible(false);
        self.content.show_all();
        self.content.set_visible_child_name(if any { "grid" } else { "empty" });
    }

    fn selected(&self) -> Vec<PathBuf> {
        let shown = self.shown.borrow();
        self.grid
            .selected_children()
            .iter()
            .filter_map(|c| shown.get(c.index() as usize))
            .map(|s| s.0.clone())
            .filter(|p| self.owns(p))
            .collect()
    }

    /// Only plain files directly inside a capture folder may be acted on.
    fn owns(&self, path: &Path) -> bool {
        path.symlink_metadata().is_ok_and(|m| m.is_file()) && path.parent().is_some_and(|p| self.folders().iter().any(|f| f == p))
    }

    /// The actions offered for captures.
    pub fn menu(self: &Rc<Self>, menu: &Menu, files: &[PathBuf]) {
        let Some(path) = files.first().cloned() else { return };
        let single = files.len() == 1;
        let files = files.to_vec();
        let video = is_video(&path);
        let (g, p) = (self.clone(), path.clone());
        menu.item(Some("open"), "Open", "Return", true, move || g.open(&p));
        let (g, p) = (self.clone(), path.clone());
        menu.item(Some("edit"), if video { "Trim or export video…" } else { "Edit photo…" }, "", true, move || g.edit(&p));
        let liked = self.favourites().contains(&path.display().to_string());
        let (g, f) = (self.clone(), files.clone());
        menu.item(
            Some(if liked { "star-filled" } else { "star" }),
            if liked { "Remove from favourites" } else { "Add to favourites" },
            "",
            true,
            move || g.toggle_favourites(&f),
        );
        if single {
            let (g, p) = (self.clone(), path.clone());
            menu.item(Some("rename"), "Rename…", "F2", true, move || g.rename(&p));
        }
        menu.separator();
        if single && !video {
            let (g, p) = (self.clone(), path.clone());
            menu.item(Some("gallery"), "Copy image", "", true, move || match Image::load(&p) {
                Ok(image) => {
                    gtk::Clipboard::get(&gtk::gdk::SELECTION_CLIPBOARD).set_image(&pixbuf(&image));
                    g.status("Image copied", false);
                }
                Err(error) => g.status(&error, true),
            });
        }
        let (g, f) = (self.clone(), files.clone());
        menu.item(Some("copy"), if single { "Copy file path" } else { "Copy file paths" }, "", true, move || {
            let text: Vec<String> = f.iter().map(|p| p.display().to_string()).collect();
            gtk::Clipboard::get(&gtk::gdk::SELECTION_CLIPBOARD).set_text(&text.join("\n"));
            g.status("Path copied", false);
        });
        let (g, p) = (self.clone(), path.clone());
        menu.item(Some("folder"), "Show in folder", "", true, move || g.show_folder(&p));
        if let Some(email) = which("xdg-email") {
            let (g, f) = (self.clone(), files.clone());
            menu.item(Some("mail"), "Attach to email…", "", true, move || {
                let mut command = Command::new(&email);
                for file in &f {
                    command.arg("--attach").arg(file);
                }
                if !system::detach(&mut command) {
                    g.status("Could not open the default email composer.", true);
                }
            });
        }
        menu.separator();
        let g = self.clone();
        menu.item(Some("trash"), "Move to Trash", "Del", true, move || {
            g.trash(&files);
        });
    }

    fn edit(self: &Rc<Self>, path: &Path) {
        if is_video(path) { self.export_video(path) } else { self.edit_photo(path) }
    }

    fn toggle_favourites(self: &Rc<Self>, files: &[PathBuf]) {
        let mut values = self.favourites();
        for file in files {
            let file = file.display().to_string();
            match values.iter().position(|v| *v == file) {
                Some(at) => {
                    values.remove(at);
                }
                None => values.push(file),
            }
        }
        self.prefs.set_list("favourites", &values);
        self.refresh();
    }

    fn show_folder(&self, path: &Path) {
        if let Some(parent) = path.parent() {
            let uri = gtk::gio::File::for_path(parent).uri();
            let _ = gtk::gio::AppInfo::launch_default_for_uri(&uri, gtk::gio::AppLaunchContext::NONE);
        }
    }

    fn trash(self: &Rc<Self>, files: &[PathBuf]) -> bool {
        let question = match files {
            [one] => format!("Move “{}” to Trash?", name(one)),
            _ => format!("Move {} captures to Trash?", files.len()),
        };
        if !widgets::ask_confirm(&self.window, "Move to Trash", &question, "Move to Trash", true) {
            return false;
        }
        for file in files {
            if gtk::gio::File::for_path(file).trash(gtk::gio::Cancellable::NONE).is_err() {
                self.status(&format!("Could not move {} to Trash.", name(file)), true);
            }
        }
        self.refresh();
        true
    }

    fn rename(self: &Rc<Self>, path: &Path) {
        let Some(new) = widgets::ask_text(&self.window, "Rename capture", "New name", &stem(path), "Rename") else { return };
        if new.is_empty() || new == "." || new == ".." || new.contains('/') || new.starts_with('.') {
            self.status("That name cannot be used.", true);
            return;
        }
        let extension = path.extension().and_then(|e| e.to_str()).unwrap_or("");
        let target = path.with_file_name(format!("{new}.{extension}"));
        // never take the place of an existing capture
        if target != path && (target.exists() || std::fs::rename(path, &target).is_err()) {
            self.status("Could not rename the capture.", true);
        } else {
            let (old, new) = (path.display().to_string(), target.display().to_string());
            let mut favourites = self.favourites();
            if let Some(kept) = favourites.iter_mut().find(|f| **f == old) {
                *kept = new;
                self.prefs.set_list("favourites", &favourites);
            }
        }
        self.refresh();
    }

    pub fn open(self: &Rc<Self>, path: &Path) {
        if !path.symlink_metadata().is_ok_and(|m| m.is_file()) {
            return;
        }
        let paths: Rc<Vec<PathBuf>> = Rc::new(self.captures.borrow().iter().map(|e| e.path.clone()).collect());
        let dialog = Rc::new(Dialog::new(&self.window, "Capture", ""));
        let holder = column(0);
        dialog.body.pack_start(&holder, true, true, 0);
        let step_button = |text: &str, icon, tip: &str| {
            let (button, _) = widgets::button(text, Some(icon), "quiet");
            button.set_tooltip_text(Some(tip));
            dialog.lead.pack_start(&button, false, false, 0);
            button
        };
        let previous = step_button("Previous", "previous", "Previous capture (←)");
        let next = step_button("Next", "next", "Next capture (→)");
        let (favourite, favourite_face) = widgets::toggle("Favourite", Some(("star", 18)), "quiet", false);
        dialog.actions.pack_start(&favourite, false, false, 0);
        let edit = dialog.action("Edit", Some("edit"), "quiet");
        let folder_button = dialog.action("Show in folder", Some("folder"), "quiet");
        let trash = dialog.action("Trash", Some("trash"), "danger");
        let full = dialog.action("Fullscreen", Some("fullscreen"), "quiet");
        let current: Rc<RefCell<PathBuf>> = Default::default();
        let syncing = Rc::new(Cell::new(false));

        let show: Rc<dyn Fn(PathBuf)> = Rc::new({
            let (g, holder, current, paths, syncing) = (self.clone(), holder.clone(), current.clone(), paths.clone(), syncing.clone());
            let (title, subtitle) = (dialog.title.clone(), dialog.subtitle.clone());
            let (previous, next, favourite) = (previous.clone(), next.clone(), favourite.clone());
            move |path: PathBuf| {
                *current.borrow_mut() = path.clone();
                for child in holder.children() {
                    // SAFETY: the old preview belongs only to this holder.
                    unsafe { child.destroy() };
                }
                title.set_text(&stem(&path));
                let meta = path.metadata().ok();
                let mut facts = format!(
                    "{} · {} · {}",
                    path.extension().and_then(|e| e.to_str()).unwrap_or("").to_uppercase(),
                    system::size_text(meta.as_ref().map_or(0, |m| m.len())),
                    local(meta.and_then(|m| m.modified().ok()).unwrap_or(SystemTime::UNIX_EPOCH), "%x %R"),
                );
                if is_video(&path) {
                    holder.pack_start(&playback::widget(&path), true, true, 0);
                } else {
                    let picture = Picture::new(360, 260);
                    match Image::load(&path) {
                        Ok(image) => {
                            facts += &format!(" · {} × {}", image.width, image.height);
                            picture.set(Some(&image.fitted(1600, 1200)));
                        }
                        Err(error) => g.status(&error, true),
                    }
                    holder.pack_start(&picture.area, true, true, 0);
                }
                holder.show_all();
                subtitle.set_text(&facts);
                subtitle.show();
                let at = paths.iter().position(|p| *p == path);
                previous.set_sensitive(at.is_some_and(|i| i > 0));
                next.set_sensitive(at.is_some_and(|i| i + 1 < paths.len()));
                let liked = g.favourites().contains(&path.display().to_string());
                syncing.set(true);
                favourite.set_active(liked);
                syncing.set(false);
                if let Some(icon) = &favourite_face.icon {
                    icon.set(if liked { "star-filled" } else { "star" });
                }
            }
        });
        let step: Rc<dyn Fn(isize)> = Rc::new({
            let (current, paths, show) = (current.clone(), paths.clone(), show.clone());
            move |by| {
                let at = paths.iter().position(|p| *p == *current.borrow());
                if let Some(path) = at.and_then(|i| i.checked_add_signed(by)).and_then(|i| paths.get(i)) {
                    show(path.clone());
                }
            }
        });
        let s = step.clone();
        previous.connect_clicked(move |_| s(-1));
        let s = step.clone();
        next.connect_clicked(move |_| s(1));
        let s = step.clone();
        dialog.window.connect_key_press_event(move |_, event| {
            use gtk::gdk::keys::constants as key;
            match event.keyval() {
                key::Left => s(-1),
                key::Right => s(1),
                _ => return glib::Propagation::Proceed,
            }
            glib::Propagation::Stop
        });
        let (g, c, sh, sy) = (self.clone(), current.clone(), show.clone(), syncing.clone());
        favourite.connect_toggled(move |_| {
            if !sy.get() {
                let path = c.borrow().clone();
                g.toggle_favourites(std::slice::from_ref(&path));
                sh(path);
            }
        });
        let (g, c) = (self.clone(), current.clone());
        edit.connect_clicked(move |_| {
            let path = c.borrow().clone();
            g.edit(&path);
        });
        let (g, c) = (self.clone(), current.clone());
        folder_button.connect_clicked(move |_| g.show_folder(&c.borrow()));
        let (g, c, window) = (self.clone(), current.clone(), dialog.window.clone());
        trash.connect_clicked(move |_| {
            let path = c.borrow().clone();
            if g.trash(&[path]) {
                window.response(gtk::ResponseType::Accept);
            }
        });
        let window = dialog.window.clone();
        let is_full = Cell::new(false);
        full.connect_clicked(move |_| {
            is_full.set(!is_full.get());
            if is_full.get() { window.fullscreen() } else { window.unfullscreen() }
        });
        show(path.to_path_buf());
        dialog.window.set_default_size(900, 660);
        dialog.run();
        // stops playback before the window goes
        for child in holder.children() {
            // SAFETY: the preview belongs only to this holder.
            unsafe { child.destroy() };
        }
    }

    fn edit_photo(self: &Rc<Self>, path: &Path) {
        let source = match Image::load(path) {
            Ok(image) => Rc::new(image),
            Err(error) => return self.status(&error, true),
        };
        let editor = Dialog::new(&self.window, "Edit photo", "The original stays untouched; you export a copy.");
        let columns = row(16);
        editor.body.pack_start(&columns, true, true, 0);
        let preview = Picture::new(440, 340);
        columns.pack_start(&preview.area, true, true, 0);
        let side = column(6);
        side.set_size_request(270, -1);
        columns.pack_start(&side, false, false, 0);
        side.pack_start(&caption("Orientation"), false, false, 0);
        let turns = row(8);
        turns.set_homogeneous(true);
        let (turn, _) = widgets::button("Rotate", Some("rotate"), "");
        let (flip, _) = widgets::toggle("Flip", Some(("mirror", 18)), "", false);
        turns.pack_start(&turn, true, true, 0);
        turns.pack_start(&flip, true, true, 0);
        side.pack_start(&turns, false, false, 0);
        side.pack_start(&caption("Filter"), false, false, 0);
        let filter = Choice::new("Filter", &["None", "Monochrome", "Warm", "Auto exposure", "Low light", "Denoise", "Sharpen"]);
        side.pack_start(&filter.widget, false, false, 0);
        let slider = |name: &str, low, high, value| {
            side.pack_start(&caption(name), false, false, 0);
            let slider = Slider::new(name, low, high, value);
            side.pack_start(&slider.root, false, false, 0);
            slider
        };
        let crop = slider("Crop edges", 0, 45, 0);
        let light = slider("Brightness", -100, 100, 0);
        let contrast = slider("Contrast", -100, 100, 0);
        let saturation = slider("Saturation", -100, 100, 0);
        let intensity = slider("Intensity", 0, 100, 100);
        let original = gtk::ToggleButton::with_label("Compare with original");
        side.pack_end(&original, false, false, 0);
        let (reset, _) = widgets::button("Reset", Some("reset"), "quiet");
        editor.actions.pack_start(&reset, false, false, 0);
        let cancel = editor.action("Cancel", None, "quiet");
        let save = editor.action("Export copy…", Some("check"), "primary");
        editor.rejects(&cancel);
        editor.accepts(&save);

        let degrees = Rc::new(Cell::new(0));
        let options: Rc<dyn Fn() -> (Adjustments, i32)> = Rc::new({
            let (degrees, flip, filter, crop) = (degrees.clone(), flip.clone(), filter.clone(), crop.clone());
            let (light, contrast, saturation, intensity) = (light.clone(), contrast.clone(), saturation.clone(), intensity.clone());
            move || {
                let adjustment = Adjustments {
                    rotation: degrees.get(),
                    mirror: flip.is_active(),
                    brightness: light.value(),
                    contrast: contrast.value(),
                    saturation: saturation.value(),
                    intensity: intensity.value(),
                    filter: if filter.index() > 0 { filter.text() } else { String::new() },
                    ..Default::default()
                };
                (adjustment, crop.value())
            }
        });
        let sample = Rc::new(source.fitted(900, 700));
        let update: Rc<dyn Fn()> = Rc::new({
            let (preview, sample, original, options) = (preview.clone(), sample.clone(), original.clone(), options.clone());
            move || {
                if original.is_active() {
                    preview.set(Some(&sample));
                } else {
                    let (adjustment, percent) = options();
                    preview.set(Some(&imaging::adjust(&trimmed(&sample, percent), &adjustment)));
                }
            }
        });
        for control in [&crop, &light, &contrast, &saturation, &intensity] {
            let update = update.clone();
            control.connect(move |_| update());
        }
        let (d, u) = (degrees.clone(), update.clone());
        turn.connect_clicked(move |_| {
            d.set((d.get() + 90) % 360);
            u();
        });
        let u = update.clone();
        flip.connect_toggled(move |_| u());
        let u = update.clone();
        original.connect_toggled(move |_| u());
        let u = update.clone();
        filter.connect(move |_| u());
        let (d, u, flip_, original_, filter_) = (degrees.clone(), update.clone(), flip.clone(), original.clone(), filter.clone());
        let sliders = [crop.clone(), light.clone(), contrast.clone(), saturation.clone(), intensity.clone()];
        reset.connect_clicked(move |_| {
            d.set(0);
            flip_.set_active(false);
            original_.set_active(false);
            filter_.set_index(0);
            for slider in &sliders {
                slider.reset();
            }
            u();
        });
        update();
        if !editor.run() {
            return;
        }
        let start = path.with_file_name("Dmon-edit.png");
        let Some(target) = widgets::choose(&self.window, "Export photo", gtk::FileChooserAction::Save, &start, Some(("Images", &["*.png", "*.jpg", "*.webp"])))
        else {
            return;
        };
        if target.exists() {
            return self.status("Choose a new filename to preserve existing media.", true);
        }
        let (adjustment, percent) = options();
        let pulse = Pulse::new("Exporting photo");
        let source = (*source).clone();
        let g = self.clone();
        widgets::background(
            move || imaging::save(&imaging::adjust(&trimmed(&source, percent), &adjustment), &target, 92),
            move |result| {
                let error = result.err().unwrap_or_default();
                pulse.finish(error.is_empty(), &error);
                g.status(if error.is_empty() { "Photo exported" } else { &error }, !error.is_empty());
                g.refresh();
            },
        );
    }

    fn export_video(self: &Rc<Self>, path: &Path) {
        let Some(ffmpeg) = which("ffmpeg") else { return self.status("Install FFmpeg to export video.", true) };
        let options = Dialog::new(&self.window, "Export video", &name(path));
        options.body.pack_start(&caption("What to export"), false, false, 0);
        let choices = row(8);
        choices.set_homogeneous(true);
        let mut group: Vec<gtk::RadioButton> = Vec::new();
        for title in ["Clip", "Clip without sound", "Single frame"] {
            let choice = gtk::RadioButton::with_label(title);
            choice.set_mode(false);
            if let Some(first) = group.first() {
                choice.join_group(Some(first));
            }
            widgets::class(&choice, "segment");
            choices.pack_start(&choice, true, true, 0);
            group.push(choice);
        }
        options.body.pack_start(&choices, false, false, 0);
        let form = gtk::Grid::new();
        form.set_row_spacing(8);
        form.set_column_spacing(12);
        let seconds = |title: &str, at: i32| {
            let spin = gtk::SpinButton::with_range(0.0, 86400.0, 1.0);
            spin.set_digits(2);
            spin.set_numeric(false); // it also shows "s" and "To the end"
            spin.set_hexpand(true);
            widgets::named(&spin, title);
            let name = label(title, "");
            form.attach(&name, 0, at, 1, 1);
            form.attach(&spin, 1, at, 1, 1);
            (name, spin)
        };
        let (_, from) = seconds("Start at", 0);
        let (duration_name, duration) = seconds("Duration", 1);
        duration.connect_input(|spin| {
            let text = spin.text();
            let number = text.trim().trim_end_matches('s').trim();
            Some(Ok(number.parse().unwrap_or(0.0)))
        });
        from.connect_input(|spin| Some(Ok(spin.text().trim().trim_end_matches('s').trim().parse().unwrap_or(0.0))));
        for (spin, zero) in [(&from, "0.00 s"), (&duration, "To the end")] {
            spin.connect_output(move |spin| {
                spin.set_text(&if spin.value() == 0.0 { zero.to_string() } else { format!("{:.2} s", spin.value()) });
                glib::Propagation::Stop
            });
            spin.set_text(zero);
        }
        options.body.pack_start(&form, false, false, 0);
        let d = duration.clone();
        group[2].connect_toggled(move |frame| {
            d.set_visible(!frame.is_active());
            duration_name.set_visible(!frame.is_active());
        });
        let cancel = options.action("Cancel", None, "quiet");
        let go = options.action("Export…", Some("check"), "primary");
        options.rejects(&cancel);
        options.accepts(&go);
        if !options.run() {
            return;
        }
        let (frame, mute) = (group[2].is_active(), group[1].is_active());
        let (start, length) = (from.value(), if frame { 0.0 } else { duration.value() });
        let suggested = path.with_file_name(if frame { "Dmon-frame.png" } else { "Dmon-export.mp4" });
        let filter: (&str, &[&str]) = if frame { ("PNG image", &["*.png"]) } else { ("Video", &["*.mp4", "*.mkv", "*.webm"]) };
        let Some(target) = widgets::choose(&self.window, "Export copy", gtk::FileChooserAction::Save, &suggested, Some(filter)) else {
            return;
        };
        if target.exists() {
            return self.status("Choose a new filename to preserve existing media.", true);
        }
        let staged = imaging::Staged::beside(&target);
        let pulse = Pulse::new("Exporting video");
        let mut command = Command::new(ffmpeg);
        command.args(["-hide_banner", "-loglevel", "error", "-nostdin", "-progress", "pipe:1", "-ss", &start.to_string()]);
        command.args(["-protocol_whitelist", "file,pipe", "-i"]).arg(path).args(["-map", "0:v:0"]);
        if frame {
            command.args(["-frames:v", "1"]);
        } else {
            if length > 0.0 {
                command.args(["-t", &length.to_string()]);
            }
            if !mute {
                command.args(["-map", "0:a:0?"]);
            }
        }
        command.arg(&staged.path);
        command.stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped());
        let (tx, rx) = glib::MainContext::channel::<Result<f64, (bool, String)>>(glib::Priority::DEFAULT);
        std::thread::spawn(move || {
            use std::io::{BufRead, BufReader, Read};
            let mut child = match command.spawn() {
                Ok(child) => child,
                Err(error) => {
                    let _ = tx.send(Err((false, error.to_string())));
                    return;
                }
            };
            let errors = child.stderr.take().map(|mut pipe| {
                std::thread::spawn(move || {
                    let mut text = String::new();
                    let _ = pipe.read_to_string(&mut text);
                    text
                })
            });
            if let Some(progress) = child.stdout.take() {
                for line in BufReader::new(progress).lines().map_while(Result::ok) {
                    if let Some(done) = line.strip_prefix("out_time_us=").and_then(|v| v.parse::<f64>().ok())
                        && length > 0.0
                    {
                        let _ = tx.send(Ok(done / 1_000_000.0 / length));
                    }
                }
            }
            let ok = child.wait().is_ok_and(|s| s.success());
            let text = errors.and_then(|e| e.join().ok()).unwrap_or_default();
            let _ = tx.send(Err((ok, text.trim().to_string())));
        });
        let g = self.clone();
        let mut pulse_slot = Some((pulse, staged));
        rx.attach(None, move |message| match message {
            Ok(fraction) => {
                if let Some((pulse, _)) = pulse_slot.as_mut() {
                    pulse.progress("Encoding", Some(fraction));
                }
                glib::ControlFlow::Continue
            }
            Err((ok, why)) => {
                if let Some((pulse, staged)) = pulse_slot.take() {
                    let saved = ok && staged.publish(&target).is_ok();
                    let message = if saved { "Export saved".to_string() } else if why.is_empty() { "Video export failed.".into() } else { why };
                    pulse.finish(saved, &message);
                    g.status(&message, !saved);
                    g.refresh();
                }
                glib::ControlFlow::Break
            }
        });
    }
}

fn trimmed(image: &Image, percent: i32) -> Image {
    let (x, y) = (image.width * percent as usize / 100, image.height * percent as usize / 100);
    image.cropped(x, y, image.width - 2 * x, image.height - 2 * y)
}

/// Let captures be dragged into other applications.
fn drag_source(widget: &gtk::EventBox, files: Vec<PathBuf>) {
    let targets = [gtk::TargetEntry::new("text/uri-list", gtk::TargetFlags::OTHER_APP, 0)];
    widget.drag_source_set(gtk::gdk::ModifierType::BUTTON1_MASK, &targets, gtk::gdk::DragAction::COPY);
    widget.connect_drag_data_get(move |_, _, data, _, _| {
        let uris: Vec<glib::GString> = files.iter().map(|f| gtk::gio::File::for_path(f).uri()).collect();
        let list: Vec<&str> = uris.iter().map(|u| u.as_str()).collect();
        data.set_uris(&list);
    });
}
