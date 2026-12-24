//! Window switcher (Alt+Tab): every window as a live picture, last used first.
//! Letting go of Alt opens the chosen one.
use crate::capture::{Capture, Pixels, Target};
use crate::host::{self, Handle, Popup};
use crate::theme::rounded_rect;
use crate::ui::{self, boxed, label};
use crate::{motion, sharepicker, sway, util};
use gtk::cairo::{Context, Filter, ImageSurface};
use gtk::gdk::{self, ModifierType, keys::constants as key};
use gtk::glib;
use gtk::prelude::*;
use gtk_layer_shell::KeyboardMode;
use serde_json::Value;
use std::cell::{Cell, RefCell};
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, sync_channel};
use std::time::{Duration, Instant};

const PICTURE: (i32, i32) = (228, 142);
const COLUMNS: u32 = 5;
/// A moving window gets a new picture this often.
const REFRESH: Duration = Duration::from_millis(250);
/// Windows beyond this many show their icon.
const MOST: usize = 20;

#[derive(Clone, Debug, PartialEq)]
struct Window {
    id: i64,
    capture: String,
    title: String,
    app: String,
    workspace: String,
}

/// All windows, last used first: sway keeps the focus order of every container.
fn windows(tree: &Value) -> Vec<Window> {
    fn visit(node: &Value, workspace: &str, found: &mut Vec<Window>) {
        let named = node["name"].as_str().unwrap_or_default();
        let workspace = if node["type"] == "workspace" { named } else { workspace };
        let children: Vec<&Value> = ["nodes", "floating_nodes"].iter().flat_map(|k| node[k].as_array().into_iter().flatten()).collect();
        if children.is_empty() {
            if let (Some(id), Some(_)) = (node["id"].as_i64(), node["pid"].as_i64()) {
                let app = [&node["app_id"], &node["window_properties"]["class"]].iter().find_map(|n| n.as_str()).unwrap_or_default();
                found.push(Window {
                    id,
                    capture: node["foreign_toplevel_identifier"].as_str().unwrap_or_default().into(),
                    title: if named.is_empty() { app.into() } else { named.into() },
                    app: app.into(),
                    workspace: if workspace == "__i3_scratch" { "Scratchpad".into() } else { format!("Workspace {workspace}") },
                });
            }
            return;
        }
        let order: Vec<i64> = node["focus"].as_array().into_iter().flatten().filter_map(Value::as_i64).collect();
        let mut children = children;
        children.sort_by_key(|c| order.iter().position(|id| Some(*id) == c["id"].as_i64()).unwrap_or(usize::MAX));
        // the scratchpad's own output always comes last
        children.sort_by_key(|c| c["name"] == "__i3");
        children.into_iter().for_each(|c| visit(c, workspace, found));
    }
    let mut found = Vec::new();
    visit(tree, "", &mut found);
    found
}

/// There while pictures are taken. One left by another session means the
/// compositor went down meanwhile: from then on icons take their place.
struct Guard(PathBuf);

impl Guard {
    fn file() -> PathBuf {
        util::env_path("XDG_STATE_HOME").unwrap_or_else(|| util::home().join(".local/state")).join("dmon/switcher-pictures")
    }

    fn enter(file: PathBuf, session: &str) -> Option<Self> {
        match std::fs::read_to_string(&file) {
            Ok(left) if left != session => None,
            _ => util::write_atomic(&file, session.as_bytes()).ok().map(|()| Self(file)),
        }
    }
}

impl Drop for Guard {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

/// One stream for each window: after the first picture it only works when the
/// window changes. Ends when told to stop or when the popup is gone.
fn pictures(windows: Vec<(usize, String)>, stop: &Arc<AtomicBool>) -> Receiver<(usize, Pixels)> {
    let (tx, rx) = sync_channel(MOST);
    let session = std::env::var("SWAYSOCK").unwrap_or_default();
    let Some(guard) = Guard::enter(Guard::file(), &session).map(Arc::new) else { return rx };
    for (at, id) in windows.into_iter().take(MOST) {
        let (tx, stop, guard) = (tx.clone(), stop.clone(), guard.clone());
        std::thread::spawn(move || {
            let _guard = guard;
            let _ = watch(&id, &stop, |pixels| tx.send((at, pixels)).is_ok());
        });
    }
    rx
}

fn watch(id: &str, stop: &AtomicBool, mut found: impl FnMut(Pixels) -> bool) -> std::io::Result<()> {
    let mut capture = Capture::connect()?;
    let mut stream = capture.stream(&Target::Window(id.into()), false)?;
    while !stop.load(Ordering::Relaxed) {
        // short waits, so that closing the switcher ends this soon
        let Some(picture) = stream.next(Duration::from_millis(60))? else { continue };
        let (w, h) = (f64::from(picture.size.0), f64::from(picture.size.1));
        // twice the size drawn, for screens with a scale
        let scale = (2.0 * f64::from(PICTURE.0) / w).min(2.0 * f64::from(PICTURE.1) / h).min(1.0);
        if picture.scaled((0, 0, picture.size.0, picture.size.1), scale).is_some_and(|p| !found(p)) {
            break;
        }
        let next = Instant::now() + REFRESH;
        while Instant::now() < next && !stop.load(Ordering::Relaxed) {
            std::thread::sleep(Duration::from_millis(20));
        }
    }
    Ok(())
}

fn draw(cr: &Context, picture: &ImageSurface) -> Result<(), gtk::cairo::Error> {
    let (w, h) = (f64::from(picture.width()), f64::from(picture.height()));
    let scale = (f64::from(PICTURE.0) / w).min(f64::from(PICTURE.1) / h).min(1.0);
    cr.translate((f64::from(PICTURE.0) - w * scale) / 2.0, (f64::from(PICTURE.1) - h * scale) / 2.0);
    rounded_rect(cr, 0.0, 0.0, w * scale, h * scale, 8.0);
    cr.clip();
    cr.scale(scale, scale);
    cr.set_source_surface(picture, 0.0, 0.0)?;
    cr.source().set_filter(Filter::Good);
    cr.paint()
}

struct View {
    handle: Handle,
    windows: Vec<Window>,
    grid: gtk::FlowBox,
}

impl View {
    fn at(&self) -> usize {
        self.grid.selected_children().first().map_or(0, |c| c.index().max(0) as usize)
    }

    fn select(&self, at: usize) {
        if let Some(child) = self.grid.child_at_index(at as i32) {
            self.grid.select_child(&child);
            child.grab_focus(); // scrolls to it
        }
    }

    fn step(&self, by: isize) {
        let count = self.windows.len() as isize;
        if count > 0 {
            self.select((self.at() as isize + by).rem_euclid(count) as usize);
        }
    }

    /// Row up or down, staying inside.
    fn row(&self, by: isize) {
        let to = self.at() as isize + by * COLUMNS as isize;
        if (0..self.windows.len() as isize).contains(&to) {
            self.select(to as usize);
        }
    }

    fn open(&self) {
        if !self.handle.is_open() {
            return;
        }
        let chosen = self.windows.get(self.at()).map(|w| w.id);
        self.handle.close();
        if let Some(id) = chosen {
            sway::command(&format!("[con_id={id}] focus"));
        }
    }
}

thread_local!(static VIEW: RefCell<Option<Rc<View>>> = const { RefCell::new(None) });

/// Alt+Tab while the switcher is open.
pub fn step(back: bool) {
    if let Some(view) = VIEW.with_borrow(Clone::clone) {
        view.step(if back { -1 } else { 1 });
    }
}

fn alt_is_down() -> bool {
    let map = gdk::Display::default().and_then(|d| gdk::Keymap::for_display(&d));
    map.is_some_and(|m| ModifierType::from_bits_truncate(m.modifier_state()).contains(ModifierType::MOD1_MASK))
}

fn tile(window: &Window, picture: Rc<RefCell<Option<ImageSurface>>>) -> (gtk::FlowBoxChild, gtk::DrawingArea) {
    let child = gtk::FlowBoxChild::new();
    child.style_context().add_class("switch-tile");
    ui::accessible_name(&child, &format!("{}, {}", window.title, window.workspace));
    let content = boxed(gtk::Orientation::Vertical, 6, &[]);
    let area = gtk::DrawingArea::new();
    area.set_size_request(PICTURE.0, PICTURE.1);
    let icon = |size: i32| {
        let image = gtk::Image::new();
        match gtk::gio::Icon::for_string(&sharepicker::app_icon(&window.app)) {
            Ok(icon) => image.set_from_gicon(&icon, gtk::IconSize::Dialog),
            Err(_) => image.set_from_icon_name(Some("application-x-executable-symbolic"), gtk::IconSize::Dialog),
        }
        image.set_pixel_size(size);
        image
    };
    let stack = gtk::Overlay::new();
    stack.add(&area);
    let large = icon(64);
    stack.add_overlay(&large);
    area.connect_draw(move |_, cr| {
        if let Some(picture) = &*picture.borrow() {
            large.hide();
            let _ = draw(cr, picture);
        }
        glib::Propagation::Proceed
    });
    content.pack_start(&stack, false, false, 0);
    let foot = boxed(gtk::Orientation::Horizontal, 8, &[]);
    foot.pack_start(&icon(20), false, false, 0);
    let words = boxed(gtk::Orientation::Vertical, 0, &[]);
    for (words_of, class) in [(&window.title, "switch-title"), (&window.workspace, "switch-place")] {
        let line = label(words_of, &[class], 0.0);
        line.set_ellipsize(gtk::pango::EllipsizeMode::End);
        line.set_max_width_chars(1);
        line.set_hexpand(true);
        words.pack_start(&line, false, false, 0);
    }
    foot.pack_start(&words, true, true, 0);
    content.pack_start(&foot, false, false, 0);
    child.add(&content);
    (child, area)
}

pub fn build(handle: Handle) -> Popup {
    let window = ui::overlay("wifi-popup", "switcher", KeyboardMode::Exclusive);
    window.style_context().add_class("wifi-popup");
    let root = boxed(gtk::Orientation::Vertical, 0, &["wifi-popup-panel", "switch-panel"]);
    root.set_halign(gtk::Align::Center);
    root.set_valign(gtk::Align::Center);
    window.add(&root);

    let windows = sway::tree().map(|t| windows(&t)).unwrap_or_default();
    let scroller = gtk::ScrolledWindow::new(None::<&gtk::Adjustment>, None::<&gtk::Adjustment>);
    scroller.set_policy(gtk::PolicyType::Never, gtk::PolicyType::Automatic);
    scroller.set_max_content_height(3 * (PICTURE.1 + 66));
    scroller.set_propagate_natural_height(true);
    let grid = gtk::FlowBox::new();
    grid.set_selection_mode(gtk::SelectionMode::Browse);
    let columns = (windows.len() as u32).clamp(1, COLUMNS);
    grid.set_min_children_per_line(columns);
    grid.set_max_children_per_line(columns);
    grid.set_homogeneous(true);
    grid.set_activate_on_single_click(true);
    let mut shown = Vec::new();
    for window in &windows {
        let picture = Rc::new(RefCell::new(None));
        let (child, area) = tile(window, picture.clone());
        grid.add(&child);
        shown.push((area, picture));
    }
    scroller.add(&grid);
    if windows.is_empty() {
        root.pack_start(&label("No windows are open", &["switch-title"], 0.5), true, true, 24);
    } else {
        root.pack_start(&scroller, true, true, 0);
    }
    // opened without a key to hold, from the Tools menu
    let stays = host::has_arg("stay");
    let hint = if stays { "↵ open   ←↑↓→ move   Esc close" } else { "Tab next   Shift+Tab back   let go of Alt to open   Esc cancel" };
    root.pack_start(&label(hint, &["switch-hint"], 0.5), false, false, 0);

    let view = Rc::new(View { handle, windows, grid: grid.clone() });
    let count = view.windows.len();
    // the second window is the one used before this
    view.select(if host::has_arg("back") { count.saturating_sub(1) } else { usize::from(count > 1) });
    VIEW.set(Some(view.clone()));
    let v = view.clone();
    grid.connect_child_activated(move |_, child| {
        v.select(child.index().max(0) as usize);
        v.open();
    });
    ui::close_on_outside_click(&window, &root, handle);
    let v = view.clone();
    window.connect_key_press_event(move |_, event| {
        match event.keyval() {
            key::Escape => ui::close_later(handle),
            key::Return | key::KP_Enter | key::space => v.open(),
            key::Tab | key::Right => v.step(1),
            key::ISO_Left_Tab | key::Left => v.step(-1),
            key::Down => v.row(1),
            key::Up => v.row(-1),
            _ => return glib::Propagation::Proceed,
        }
        glib::Propagation::Stop
    });
    if !stays {
        let v = view.clone();
        window.connect_key_release_event(move |_, event| {
            if matches!(event.keyval(), key::Alt_L | key::Alt_R | key::Meta_L | key::Meta_R) {
                v.open();
            }
            glib::Propagation::Proceed
        });
        // a quick Alt+Tab: Alt was already up when the keyboard came here
        let v = view.clone();
        let held = window.downgrade();
        glib::timeout_add_local(Duration::from_millis(40), move || {
            let Some(window) = held.upgrade().filter(|_| v.handle.is_open()) else { return glib::ControlFlow::Break };
            if window.is_active() && !alt_is_down() {
                v.open();
                return glib::ControlFlow::Break;
            }
            glib::ControlFlow::Continue
        });
    }

    let stop = Arc::new(AtomicBool::new(false));
    let (started, panel, mapped) = (stop.clone(), root.clone(), window.clone());
    let wanted: Vec<(usize, String)> =
        view.windows.iter().enumerate().filter(|(_, w)| !w.capture.is_empty()).map(|(at, w)| (at, w.capture.clone())).collect();
    Popup {
        window,
        show: Box::new(move || {
            motion::show_centered(&mapped, &panel);
            let rx = pictures(wanted, &started);
            let ended = Cell::new(false);
            glib::timeout_add_local(Duration::from_millis(16), move || {
                while let Ok((at, pixels)) = rx.try_recv() {
                    if let Some((area, picture)) = shown.get(at) {
                        picture.replace(pixels.surface());
                        area.queue_draw();
                    }
                }
                ended.set(started.load(Ordering::Relaxed));
                if ended.get() { glib::ControlFlow::Break } else { glib::ControlFlow::Continue }
            });
        }),
        cleanup: Box::new(move || {
            stop.store(true, Ordering::Relaxed);
            VIEW.set(None);
        }),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn lists_the_last_used_window_first_and_the_scratchpad_last() {
        let leaf = |id: i64, name: &str| json!({"id": id, "pid": 1, "name": name, "app_id": "app", "nodes": [], "floating_nodes": []});
        let tree = json!({"id": 1, "focus": [9, 2], "nodes": [
            {"id": 9, "name": "__i3", "focus": [10], "nodes": [{"id": 10, "type": "workspace", "name": "__i3_scratch", "focus": [11], "nodes": [], "floating_nodes": [leaf(11, "hidden")]}]},
            {"id": 2, "name": "eDP-1", "focus": [4, 3], "nodes": [
                {"id": 3, "type": "workspace", "name": "1", "focus": [6, 5], "nodes": [leaf(5, "a"), leaf(6, "b")], "floating_nodes": []},
                {"id": 4, "type": "workspace", "name": "2", "focus": [7], "nodes": [], "floating_nodes": [leaf(7, "")]},
                {"id": 8, "type": "workspace", "name": "3", "focus": [], "nodes": [], "floating_nodes": []}]}]});
        let found = windows(&tree);
        assert_eq!(found.iter().map(|w| w.title.as_str()).collect::<Vec<_>>(), ["app", "b", "a", "hidden"]);
        assert_eq!((found[0].workspace.as_str(), found[3].workspace.as_str()), ("Workspace 2", "Scratchpad"));
    }

    #[test]
    fn pictures_stay_off_after_a_session_that_died_with_them() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("mark");
        let guard = Guard::enter(file.clone(), "one").unwrap();
        assert!(Guard::enter(file.clone(), "two").is_none());
        drop(guard);
        assert!(Guard::enter(file, "two").is_some());
    }
}
