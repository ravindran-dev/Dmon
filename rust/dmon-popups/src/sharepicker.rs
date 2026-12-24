//! The screen-share picker of xdg-desktop-portal-wlr (chooser_type=dmenu).
//!
//! The portal writes one source per line on stdin ("Monitor: ... (eDP-1)" or
//! "Window: <title> (<32-hex toplevel id>)") and reads the chosen line back from
//! stdout; printing nothing cancels. The Window tab shows application icons and
//! the Entire screen tab live thumbnails of the monitors.
use crate::ui::{boxed, label, set_class};
use crate::{sway, util};
use gtk::gdk::keys::constants as key;
use gtk::gdk_pixbuf::{InterpType, Pixbuf};
use gtk::prelude::*;
use gtk::{gio, glib};
use gtk_layer_shell::{Edge, KeyboardMode, Layer, LayerShell};
use regex::Regex;
use serde_json::Value;
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::io::Read;
use std::process::Command;
use std::rc::Rc;

const CSS: &str = include_str!("../assets/share-picker.css");
const FALLBACK_COLOURS: &str = "
@define-color bg0 #090B0E; @define-color bg1 #11151A; @define-color surface #181D24;
@define-color elevated #222831; @define-color border #303740; @define-color fg #F4F6F8;
@define-color fg2 #A4ADB8; @define-color accent #B8F53D; @define-color accent_hover #C8FF5A;
@define-color on_accent #0B1003; @define-color shadow #000000;
";
const THUMB: (i32, i32) = (240, 135);
const ROW: i32 = THUMB.1 + 70;
const NO_ICON: &str = "application-x-executable-symbolic";

#[derive(Clone, Copy, PartialEq, Debug)]
enum Kind {
    Window,
    Screen,
}

#[derive(Clone, PartialEq, Debug)]
struct Source {
    line: String,
    kind: Kind,
    /// The output, or sway's identifier of the window.
    target: String,
    label: String,
    app: String,
}

/// The application of every window sway offers for capture.
fn window_apps(node: &Value, found: &mut HashMap<String, String>) {
    if let Some(id) = node["foreign_toplevel_identifier"].as_str().filter(|id| !id.is_empty()) {
        let names = [&node["app_id"], &node["window_properties"]["class"]];
        let app = names.iter().find_map(|n| n.as_str().filter(|n| !n.is_empty())).unwrap_or_default();
        found.insert(id.to_string(), app.to_string());
    }
    for child in ["nodes", "floating_nodes"].iter().flat_map(|k| node[k].as_array().into_iter().flatten()) {
        window_apps(child, found);
    }
}

fn source(line: &str, apps: &HashMap<String, String>) -> Source {
    let line_owned = line.to_string();
    if let Some(rest) = line.strip_prefix("Window: ") {
        let with_id = Regex::new(r"^(.*) \(([0-9a-f]{32})\)$").unwrap();
        let (title, target) = match with_id.captures(rest) {
            Some(m) => (m[1].to_string(), m[2].to_string()),
            None => (rest.to_string(), String::new()),
        };
        let app = apps.get(&target).cloned().unwrap_or_default();
        let label = [title.as_str(), app.as_str(), "Window"].into_iter().find(|l| !l.is_empty()).unwrap().to_string();
        return Source { line: line_owned, kind: Kind::Window, target, label, app };
    }
    let name = line.strip_prefix("Monitor:").unwrap_or(line).trim_start();
    let in_brackets = Regex::new(r"\s*\(([^()]+)\)\s*$").unwrap();
    let target = in_brackets.captures(name).map(|m| m[1].to_string()).unwrap_or_default();
    let label = in_brackets.replace(name, "").into_owned();
    let label = if label.is_empty() { target.clone() } else { label };
    Source { line: line_owned, kind: Kind::Screen, target, label, app: String::new() }
}

fn icon(source: &Source) -> String {
    if source.kind == Kind::Screen { "video-display-symbolic".into() } else { app_icon(&source.app) }
}

/// The icon of the application behind a window.
pub fn app_icon(app: &str) -> String {
    if app.is_empty() {
        return NO_ICON.into();
    }
    let lower = app.to_lowercase();
    for name in [app, &lower, lower.rsplit('.').next().unwrap_or_default()] {
        let info = gio::DesktopAppInfo::new(&format!("{name}.desktop"));
        if let Some(icon) = info.and_then(|i| i.icon()).and_then(|i| IconExt::to_string(&i)) {
            return icon.into();
        }
    }
    let theme = gtk::IconTheme::default();
    let known = [app, &lower].into_iter().find(|n| theme.as_ref().is_some_and(|t| t.has_icon(n)));
    known.unwrap_or(NO_ICON).into()
}

/// A picture of a monitor. Windows keep their icon: grim's window capture can crash SwayFX.
fn thumbnail(output: &str) -> Option<Vec<u8>> {
    let mut command = Command::new("timeout");
    let shot = command.args(["4", "grim", "-s", "0.3", "-l", "1", "-o", output, "-"]).output().ok()?;
    (shot.status.success() && !shot.stdout.is_empty()).then_some(shot.stdout)
}

fn fitted(png: Vec<u8>) -> Option<Pixbuf> {
    let picture = Pixbuf::from_read(std::io::Cursor::new(png)).ok()?;
    let (w, h) = (f64::from(picture.width()), f64::from(picture.height()));
    let scale = (f64::from(THUMB.0) / w).min(f64::from(THUMB.1) / h);
    picture.scale_simple(((w * scale) as i32).max(1), ((h * scale) as i32).max(1), InterpType::Bilinear)
}

struct Tab {
    kind: Kind,
    name: &'static str,
    button: gtk::Button,
    grid: Option<gtk::FlowBox>,
    sources: Vec<Source>,
}

impl Tab {
    fn chosen(&self) -> Option<&Source> {
        self.sources.get(self.grid.as_ref()?.selected_children().first()?.index() as usize)
    }
}

struct Picker {
    tabs: RefCell<Vec<Tab>>,
    current: Cell<Kind>,
    stack: gtk::Stack,
    share: gtk::Button,
    result: RefCell<Option<String>>,
}

impl Picker {
    fn chosen(&self) -> Option<String> {
        let tabs = self.tabs.borrow();
        tabs.iter().find(|t| t.kind == self.current.get())?.chosen().map(|s| s.line.clone())
    }

    fn finish(&self, line: Option<String>) {
        self.result.replace(line);
        gtk::main_quit();
    }

    fn update_share(&self) {
        self.share.set_sensitive(self.chosen().is_some());
    }

    fn show(&self, kind: Kind) {
        self.current.set(kind);
        let mut focus = None;
        for tab in self.tabs.borrow().iter() {
            set_class(&tab.button, "active", tab.kind == kind);
            if tab.kind == kind {
                self.stack.set_visible_child_name(tab.name);
                focus = tab.grid.as_ref().and_then(|g| g.selected_children().into_iter().next().or_else(|| g.child_at_index(0)));
            }
        }
        // may select a card, which calls back into this picker
        if let Some(card) = focus {
            card.grab_focus();
        }
        self.update_share();
    }
}

/// One card; returns the picture a monitor's thumbnail replaces.
fn add_card(grid: &gtk::FlowBox, source: &Source) -> gtk::Image {
    let icon_name = icon(source);
    let card = boxed(gtk::Orientation::Vertical, 8, &["share-card"]);
    let frame = boxed(gtk::Orientation::Horizontal, 0, &["share-thumb"]);
    frame.set_size_request(THUMB.0, THUMB.1);
    let picture = gtk::Image::from_icon_name(Some(&icon_name), gtk::IconSize::Dialog);
    picture.set_pixel_size(48);
    frame.set_center_widget(Some(&picture));
    card.pack_start(&frame, false, false, 0);

    let row = boxed(gtk::Orientation::Horizontal, 8, &[]);
    let small = gtk::Image::from_icon_name(Some(&icon_name), gtk::IconSize::Menu);
    small.set_pixel_size(16);
    let name = label(&source.label, &["share-name"], 0.0);
    name.set_ellipsize(gtk::pango::EllipsizeMode::End);
    name.set_max_width_chars(26);
    name.set_tooltip_text(Some(&source.label));
    row.pack_start(&small, false, false, 0);
    row.pack_start(&name, true, true, 0);
    card.pack_start(&row, false, false, 0);
    let child = gtk::FlowBoxChild::new();
    child.add(&card);
    grid.add(&child);
    picture
}

fn build_grid(sources: &[Source]) -> (gtk::ScrolledWindow, gtk::FlowBox, Vec<gtk::Image>) {
    let grid = gtk::FlowBox::new();
    grid.set_selection_mode(gtk::SelectionMode::Single);
    grid.set_homogeneous(true);
    grid.set_min_children_per_line(3);
    grid.set_max_children_per_line(3);
    grid.set_column_spacing(12);
    grid.set_row_spacing(12);
    grid.set_activate_on_single_click(false);
    grid.style_context().add_class("share-grid");
    let pictures = sources.iter().map(|s| add_card(&grid, s)).collect();
    if let Some(first) = grid.child_at_index(0) {
        grid.select_child(&first);
    }
    let scroll = gtk::ScrolledWindow::new(gtk::Adjustment::NONE, gtk::Adjustment::NONE);
    scroll.set_policy(gtk::PolicyType::Never, gtk::PolicyType::Automatic);
    scroll.set_max_content_height(2 * ROW);
    scroll.set_min_content_height((sources.len().div_ceil(3) as i32).min(2) * ROW);
    scroll.set_propagate_natural_height(true);
    scroll.add(&grid);
    (scroll, grid, pictures)
}

fn window() -> gtk::Window {
    let window = gtk::Window::new(gtk::WindowType::Toplevel);
    window.set_title("Share your screen");
    window.style_context().add_class("dmon-share");
    window.set_app_paintable(true);
    if let Some(screen) = WidgetExt::screen(&window) {
        window.set_visual(screen.rgba_visual().as_ref());
        let files = ["dmon/theme/colors.css", "sway/waybar/dmon-colors.css"];
        let colours = files.iter().find_map(|f| std::fs::read_to_string(util::config_home().join(f)).ok());
        let provider = gtk::CssProvider::new();
        if let Err(error) = provider.load_from_data((colours.unwrap_or_else(|| FALLBACK_COLOURS.into()) + CSS).as_bytes()) {
            eprintln!("styles failed to load: {error}");
        }
        gtk::StyleContext::add_provider_for_screen(&screen, &provider, gtk::STYLE_PROVIDER_PRIORITY_USER);
    }
    if gtk_layer_shell::is_supported() {
        window.init_layer_shell();
        window.set_layer(Layer::Overlay);
        window.set_namespace("dmon-share-picker");
        window.set_keyboard_mode(KeyboardMode::Exclusive);
        for edge in [Edge::Top, Edge::Bottom, Edge::Left, Edge::Right] {
            window.set_anchor(edge, true);
        }
    } else {
        window.set_default_size(860, 600);
    }
    window
}

fn build(sources: Vec<Source>) -> Rc<Picker> {
    let window = window();
    let catcher = gtk::EventBox::new();
    window.add(&catcher);
    let panel = boxed(gtk::Orientation::Vertical, 12, &["share-panel"]);
    panel.set_halign(gtk::Align::Center);
    panel.set_valign(gtk::Align::Center);
    panel.set_size_request(820, -1);
    catcher.add(&panel);
    panel.pack_start(&label("Choose what to share", &["share-title"], 0.0), false, false, 0);
    let about = "The app will be able to see the contents of what you pick.";
    panel.pack_start(&label(about, &["share-sub"], 0.0), false, false, 0);

    let bar = boxed(gtk::Orientation::Horizontal, 0, &["share-tabs"]);
    panel.pack_start(&bar, false, false, 0);
    let stack = gtk::Stack::new();
    stack.set_transition_type(gtk::StackTransitionType::Crossfade);
    stack.set_transition_duration(120);
    panel.pack_start(&stack, true, true, 0);
    let share = gtk::Button::with_label("Share");
    let picker = Rc::new(Picker {
        tabs: RefCell::default(),
        current: Cell::new(Kind::Window),
        stack: stack.clone(),
        share: share.clone(),
        result: RefCell::default(),
    });

    let (windows, screens): (Vec<_>, Vec<_>) = sources.into_iter().partition(|s| s.kind == Kind::Window);
    let first = if windows.is_empty() { Kind::Screen } else { Kind::Window };
    let mut thumbnails = Vec::new();
    for (kind, name, caption, empty, sources) in [
        (Kind::Window, "window", "Window", "No windows can be shared right now.", windows),
        (Kind::Screen, "screen", "Entire screen", "Nothing to share here.", screens),
    ] {
        let button = gtk::Button::with_label(caption);
        button.style_context().add_class("share-tab");
        let view = picker.clone();
        button.connect_clicked(move |_| view.show(kind));
        bar.pack_start(&button, true, true, 0);
        let grid = if sources.is_empty() {
            stack.add_named(&label(empty, &["share-empty"], 0.5), name);
            None
        } else {
            let (scroll, grid, pictures) = build_grid(&sources);
            stack.add_named(&scroll, name);
            if kind == Kind::Screen {
                thumbnails.extend(sources.iter().map(|s| s.target.clone()).zip(pictures).filter(|(o, _)| !o.is_empty()));
            }
            let view = picker.clone();
            grid.connect_child_activated(move |_, _| view.finish(view.chosen()));
            let view = picker.clone();
            grid.connect_selected_children_changed(move |_| view.update_share());
            Some(grid)
        };
        picker.tabs.borrow_mut().push(Tab { kind, name, button, grid, sources });
    }

    let actions = boxed(gtk::Orientation::Horizontal, 10, &[]);
    actions.pack_start(&label("↵ share   Tab switch   Esc cancel", &["share-hint"], 0.0), true, true, 0);
    share.style_context().add_class("share-btn");
    share.style_context().add_class("share-primary");
    let view = picker.clone();
    share.connect_clicked(move |_| view.finish(view.chosen()));
    let cancel = gtk::Button::with_label("Cancel");
    cancel.style_context().add_class("share-btn");
    let view = picker.clone();
    cancel.connect_clicked(move |_| view.finish(None));
    actions.pack_end(&share, false, false, 0);
    actions.pack_end(&cancel, false, false, 0);
    panel.pack_start(&actions, false, false, 0);

    // a click beside the panel cancels
    let view = picker.clone();
    catcher.connect_button_press_event(move |_, event| {
        let (a, (x, y)) = (panel.allocation(), event.position());
        let inside = |at: f64, from: i32, size: i32| f64::from(from) <= at && at <= f64::from(from + size);
        if !(inside(x, a.x(), a.width()) && inside(y, a.y(), a.height())) {
            view.finish(None);
        }
        glib::Propagation::Proceed
    });
    let view = picker.clone();
    window.connect_key_press_event(move |_, event| {
        match event.keyval() {
            key::Escape => view.finish(None),
            key::Return | key::KP_Enter => view.finish(view.chosen()),
            key::Tab | key::ISO_Left_Tab => {
                view.show(if view.current.get() == Kind::Window { Kind::Screen } else { Kind::Window });
            }
            _ => return glib::Propagation::Proceed,
        }
        glib::Propagation::Stop
    });
    let view = picker.clone();
    window.connect_delete_event(move |_, _| {
        view.finish(None);
        glib::Propagation::Stop
    });
    window.show_all();
    picker.show(first);

    glib::spawn_future_local(async move {
        for (output, picture) in thumbnails {
            let shot = gio::spawn_blocking(move || thumbnail(&output)).await;
            if let Some(shot) = shot.ok().flatten().and_then(fitted) {
                picture.set_from_pixbuf(Some(&shot));
            }
        }
    });
    picker
}

/// The portal may start without sway's address in its environment.
fn find_sway() {
    if std::env::var_os("SWAYSOCK").is_some() {
        return;
    }
    let sockets = std::fs::read_dir(format!("/run/user/{}", util::uid())).into_iter().flatten().flatten();
    let sockets = sockets.map(|e| e.path()).filter(|p| {
        let name = p.file_name().unwrap_or_default().to_string_lossy();
        name.starts_with("sway-ipc.") && name.ends_with(".sock")
    });
    if let Some(socket) = sockets.max() {
        // SAFETY: called before any other thread exists.
        unsafe { std::env::set_var("SWAYSOCK", socket) };
    }
}

pub fn main() -> i32 {
    let mut input = Vec::new();
    let _ = std::io::stdin().read_to_end(&mut input);
    let input = String::from_utf8_lossy(&input);
    let lines: Vec<&str> = input.split('\n').filter(|l| !l.is_empty()).collect();
    if lines.is_empty() {
        return 0;
    }
    find_sway();
    if gtk::init().is_err() {
        eprintln!("dmon-share-picker: there is no display to draw on");
        return 1;
    }
    let mut apps = HashMap::new();
    window_apps(&sway::tree().unwrap_or_default(), &mut apps);
    let picker = build(lines.iter().map(|l| source(l, &apps)).collect());
    for signal in [libc::SIGTERM, libc::SIGINT, libc::SIGHUP] {
        let view = picker.clone();
        glib::unix_signal_add_local(signal, move || {
            view.finish(None);
            glib::ControlFlow::Break
        });
    }
    gtk::main();
    if let Some(line) = picker.result.take() {
        println!("{line}");
    }
    0
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn reads_the_portals_lines() {
        let id = "0123456789abcdef0123456789abcdef";
        let tree = json!({"nodes": [{"nodes": [{"foreign_toplevel_identifier": id, "app_id": "kitty"}]}],
                          "floating_nodes": [{"foreign_toplevel_identifier": "x", "app_id": null,
                                              "window_properties": {"class": "Steam"}}]});
        let mut apps = HashMap::new();
        window_apps(&tree, &mut apps);
        assert_eq!((apps[id].as_str(), apps["x"].as_str()), ("kitty", "Steam"));

        let line = format!("Window: notes (draft) ({id})");
        let window = source(&line, &apps);
        assert_eq!((window.kind, window.label.as_str(), window.app.as_str()), (Kind::Window, "notes (draft)", "kitty"));
        assert_eq!((window.line.as_str(), window.target.as_str()), (line.as_str(), id));
        assert_eq!(source(&format!("Window:  ({id})"), &apps).label, "kitty");
        assert_eq!(source("Window: no id", &apps).label, "no id");

        let screen = source("Monitor: AU Optronics 0x1234 (eDP-1)", &apps);
        assert_eq!((screen.kind, screen.label.as_str(), screen.target.as_str()), (Kind::Screen, "AU Optronics 0x1234", "eDP-1"));
        assert_eq!(source("Monitor: (HDMI-A-1)", &apps).label, "HDMI-A-1");
        assert_eq!(source("Monitor: plain", &apps).target, "");
    }
}
