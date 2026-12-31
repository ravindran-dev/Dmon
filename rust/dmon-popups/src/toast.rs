//! The "app is opening" toast.
//!
//! It slides in with a spinner and a sweeping progress line, turns into a tick
//! when the app's window appears and fades away. Fed through stdin it shows the
//! progress of a longer operation instead.
use crate::ui::{boxed, label};
use crate::{overlay, sway, theme, util};
use gtk::cairo::{Context, LinearGradient, LineCap};
use gtk::gio;
use gtk::glib;
use gtk::prelude::*;
use gtk_layer_shell::{Edge, LayerShell};
use serde_json::Value;
use std::cell::{Cell, RefCell};
use std::collections::HashSet;
use std::f64::consts::PI;
use std::io::BufRead;
use std::fs::File;
use std::path::Path;
use std::rc::Rc;
use std::time::{Duration, Instant};

const W: i32 = 336;
const H: i32 = 84;
/// Gap to the screen edge, and between stacked toasts.
const EDGE: i32 = 20;
const GAP: i32 = 10;
const SLOTS: i32 = 6;
const CSS: &str = r#"
window, .launch-root { background-color: transparent; }
.launch-card {
  background-color: alpha(@bg1, 0.96);
  border: 1px solid alpha(@border, 0.9);
  border-radius: 12px;
}
.launch-icon { background-color: @bg0; border: 1px solid @border; border-radius: 10px; padding: 5px; }
.launch-title { color: @fg; font-family: "JetBrainsMono Nerd Font", monospace; font-size: 13px; font-weight: 700; }
.launch-sub { color: @fg2; font-family: "JetBrainsMono Nerd Font", monospace; font-size: 11px; }
"#;
const USAGE: &str = "usage: dmon-popups launch-toast NAME [--icon ICON] [--match id1,id2] [--pid PID] [--sub TEXT] \
[--done TEXT] [--delay S] [--hold S] [--timeout S] [--instant] [--progress-stdin] [--tone ok|warn|error] \
[--before-ids 1,2] [--before-focus ID] [--single-instance-id ID]";

#[derive(Debug, Clone, PartialEq)]
struct Args {
    name: String,
    icon: String,
    matching: String,
    pid: i32,
    sub: String,
    done: String,
    delay: f64,
    hold: f64,
    timeout: f64,
    instant: bool,
    progress_stdin: bool,
    warn: bool,
    error: bool,
    before_ids: Option<HashSet<i64>>,
    before_focus: Option<i64>,
    single_instance: String,
}

impl Args {
    fn parse(args: &[String]) -> Option<Self> {
        let mut a = Args {
            name: String::new(),
            icon: String::new(),
            matching: String::new(),
            pid: 0,
            sub: "Opening".into(),
            done: "Ready".into(),
            delay: 0.0,
            hold: 0.8,
            timeout: 30.0,
            instant: false,
            progress_stdin: false,
            warn: false,
            error: false,
            before_ids: None,
            before_focus: None,
            single_instance: String::new(),
        };
        let seconds = |v: &str| v.parse::<f64>().ok().filter(|s| (0.0..1e6).contains(s));
        let (mut name, mut plain) = (None, false);
        let mut args = args.iter().map(String::as_str);
        while let Some(arg) = args.next() {
            if plain || !arg.starts_with("--") {
                if name.replace(arg).is_some() {
                    return None;
                }
                continue;
            }
            // both "--icon x" and "--icon=x"
            let (flag, joined) = arg.split_once('=').map_or((arg, None), |(f, v)| (f, Some(v)));
            match flag {
                "--" => plain = true,
                "--instant" => a.instant = true,
                "--progress-stdin" => a.progress_stdin = true,
                "--upper-right" => {} // still sent by a Hub from before an update; every toast is bottom right
                _ => {
                    let value = joined.or_else(|| args.next())?;
                    match flag {
                        "--icon" => a.icon = value.into(),
                        "--match" => a.matching = value.into(),
                        "--pid" => a.pid = value.parse().ok()?,
                        "--sub" => a.sub = value.into(),
                        "--done" => a.done = value.into(),
                        "--delay" => a.delay = seconds(value)?,
                        "--hold" => a.hold = seconds(value)?,
                        "--timeout" => a.timeout = seconds(value)?,
                        "--tone" => {
                            a.warn = value == "warn";
                            a.error = value == "error";
                        }
                        "--before-ids" => a.before_ids = Some(value.split(',').filter_map(|v| v.trim().parse().ok()).collect()),
                        "--before-focus" => a.before_focus = Some(value.parse().ok()?),
                        "--single-instance-id" => a.single_instance = value.into(),
                        _ => return None,
                    }
                }
            }
        }
        a.name = name?.into();
        Some(a)
    }

    /// Words that identify the app's window; short ones match too much.
    fn tokens(&self) -> Vec<String> {
        self.matching.split(',').map(|t| t.trim().to_lowercase()).filter(|t| t.chars().count() >= 3).collect()
    }
}

fn alive(pid: i32) -> bool {
    // SAFETY: signal 0 only checks that the process exists.
    unsafe { libc::kill(pid, 0) == 0 || std::io::Error::last_os_error().raw_os_error() == Some(libc::EPERM) }
}

fn is_descendant(pid: i64, ancestor: i32) -> bool {
    let (mut current, target) = (pid, i64::from(ancestor));
    let mut seen = HashSet::new();
    while target > 1 && current > 1 && seen.insert(current) {
        if current == target {
            return true;
        }
        let stat = util::read_trim(format!("/proc/{current}/stat"));
        let parent = stat.rsplit_once(") ").and_then(|(_, rest)| rest.split(' ').nth(1)?.parse().ok());
        let Some(parent) = parent else { return false };
        current = parent;
    }
    false
}

fn is_window(node: &Value) -> bool {
    node["type"] == "con" || node["type"] == "floating_con"
}

fn windows() -> Vec<Value> {
    let Some(tree) = sway::tree() else { return Vec::new() };
    let mut found = Vec::new();
    sway::walk(&tree, |node, _| {
        if is_window(node) && node["id"].is_i64() {
            found.push(node.clone());
        }
    });
    found
}

/// What the toast is waiting for.
struct Target {
    tokens: Vec<String>,
    pid: i32,
    initial_focus: Option<i64>,
    before: Option<HashSet<i64>>,
    single_instance: String,
}

impl Target {
    /// True when a window event says that the launched app has appeared.
    fn matches(&self, change: &str, window: &Value) -> bool {
        let relevant = matches!(change, "new" | "focus" | "title");
        if self.pid > 0 && relevant && window["pid"].as_i64().is_some_and(|p| is_descendant(p, self.pid)) {
            return true;
        }
        if self.tokens.is_empty() {
            return change == "new";
        }
        if !relevant || (change == "focus" && self.initial_focus.is_some() && window["id"].as_i64() == self.initial_focus) {
            return false;
        }
        let properties = &window["window_properties"];
        let identity = [&window["app_id"], &properties["class"], &properties["instance"], &window["name"]]
            .into_iter()
            .filter_map(Value::as_str)
            .collect::<Vec<_>>()
            .join(" ")
            .to_lowercase();
        self.tokens.iter().any(|t| identity.contains(t.as_str()))
    }

    /// Open windows now: did the app appear, and is there any new window at all?
    fn scan(&self, windows: &[Value]) -> (bool, bool) {
        let mut any_new = false;
        for window in windows {
            if !self.single_instance.is_empty() && window["app_id"] == self.single_instance.as_str() {
                return (true, any_new);
            }
            let new = self.is_new(window);
            let change = if new { "new" } else if window["focused"] == true { "focus" } else { "" };
            if !change.is_empty() && self.matches(change, window) {
                return (true, any_new);
            }
            any_new |= new;
        }
        (false, any_new)
    }

    fn is_new(&self, window: &Value) -> bool {
        self.before.as_ref().is_some_and(|known| window["id"].as_i64().is_some_and(|id| !known.contains(&id)))
    }
}

#[derive(Clone, Copy, PartialEq)]
enum State {
    Loading,
    Ready,
    Leaving,
}

struct Toast {
    args: Args,
    target: Target,
    window: gtk::Window,
    title_sub: gtk::Label,
    areas: [gtk::DrawingArea; 3],
    /// Place in the stack (0 is the corner) and the lock that keeps it ours.
    slot: Cell<i32>,
    slot_lock: RefCell<Option<File>>,
    bottom: Cell<f64>,
    started: Cell<Instant>,
    ready_at: Cell<Instant>,
    leave_at: Cell<Option<Instant>>,
    state: Cell<State>,
    shown: Cell<bool>,
    timed_out: Cell<bool>,
    warn: Cell<bool>,
    error: Cell<bool>,
    fallback: Cell<bool>,
    fraction: Cell<Option<f64>>,
    progress: RefCell<String>,
}

fn ease_out(t: f64) -> f64 {
    1.0 - (1.0 - t).powi(3)
}

fn slot_dir() -> std::path::PathBuf {
    util::runtime_dir().join("dmon-launch")
}

/// The lowest free place under `limit`, held for as long as the lock is. The
/// kernel drops the lock of a toast that dies, so no place is ever lost.
fn claim_slot(dir: &Path, limit: i32) -> Option<(i32, File)> {
    (0..limit).find_map(|slot| Some((slot, util::single_instance(&dir.join(slot.to_string()))?)))
}

/// Distance from the bottom edge of the screen.
fn offset(slot: i32) -> i32 {
    EDGE + slot * (H + GAP)
}

fn load_icon(name: &str) -> gtk::Image {
    let path = Path::new(name);
    if path.is_absolute() && path.exists() {
        return match gtk::gdk_pixbuf::Pixbuf::from_file_at_size(path, 36, 36) {
            Ok(picture) => gtk::Image::from_pixbuf(Some(&picture)),
            Err(_) => load_icon("application-x-executable"),
        };
    }
    let size = gtk::IconSize::Dnd;
    let themed = gtk::IconTheme::default();
    let has = |n: &str| themed.as_ref().is_some_and(|t| t.has_icon(n));
    let symbolic = format!("{name}-symbolic");
    let image = if name.is_empty() {
        gtk::Image::from_icon_name(Some("application-x-executable"), size)
    } else if has(name) {
        gtk::Image::from_icon_name(Some(name), size)
    } else if !name.ends_with("-symbolic") && has(&symbolic) {
        gtk::Image::from_icon_name(Some(&symbolic), size)
    } else if let Ok(icon) = gio::Icon::for_string(name) {
        gtk::Image::from_gicon(&icon, size)
    } else {
        gtk::Image::from_icon_name(Some("application-x-executable"), size)
    };
    image.set_pixel_size(36);
    image
}

fn area(width: i32, height: i32) -> gtk::DrawingArea {
    let area = gtk::DrawingArea::new();
    area.set_size_request(width, height);
    area
}

type Rgb = (f64, f64, f64);

pub fn colour(widget: &gtk::DrawingArea, name: &str, fallback: Rgb) -> Rgb {
    widget.style_context().lookup_color(name).map_or(fallback, |c| (c.red(), c.green(), c.blue()))
}

const LIME: Rgb = (0.72, 0.96, 0.24);
const RED: Rgb = (0.95, 0.34, 0.34);
const GREY: Rgb = (0.3, 0.3, 0.3);

fn set(cr: &Context, (r, g, b): Rgb, alpha: f64) {
    cr.set_source_rgba(r, g, b, alpha);
}

fn pill(cr: &Context, x: f64, w: f64, h: f64) {
    let r = h / 2.0;
    cr.new_sub_path();
    cr.arc(x + r, r, r, PI / 2.0, 1.5 * PI);
    cr.arc(x + w.max(2.0 * r) - r, r, r, 1.5 * PI, 2.5 * PI);
    cr.close_path();
}

impl Toast {
    fn new(args: Args) -> Rc<Self> {
        let window = overlay::window("dmon-launch", CSS);
        window.style_context().add_class("launch-root");
        overlay::click_through(&window);
        window.set_anchor(Edge::Bottom, true);
        window.set_anchor(Edge::Right, true);
        window.set_layer_shell_margin(Edge::Right, EDGE);

        let card = boxed(gtk::Orientation::Horizontal, 0, &["launch-card"]);
        card.set_size_request(W, H);
        window.add(&card);
        let bar = area(6, H);
        card.pack_start(&bar, false, false, 0);
        let body = boxed(gtk::Orientation::Vertical, 0, &[]);
        body.set_border_width(12);
        card.pack_start(&body, true, true, 0);

        let row = boxed(gtk::Orientation::Horizontal, 12, &[]);
        body.pack_start(&row, true, true, 0);
        let icon = load_icon(&args.icon);
        icon.style_context().add_class("launch-icon");
        row.pack_start(&icon, false, false, 0);
        let column = boxed(gtk::Orientation::Vertical, 0, &[]);
        column.set_valign(gtk::Align::Center);
        let title = label(&args.name, &["launch-title"], 0.0);
        let sub = label(&args.sub, &["launch-sub"], 0.0);
        for (text, width) in [(&title, 20), (&sub, 27)] {
            text.set_ellipsize(gtk::pango::EllipsizeMode::End);
            text.set_max_width_chars(width);
            column.pack_start(text, false, false, 0);
        }
        row.pack_start(&column, true, true, 0);
        let spinner = area(28, 28);
        spinner.set_valign(gtk::Align::Center);
        row.pack_end(&spinner, false, false, 0);
        let line = area(-1, 4);
        line.set_margin_top(8);
        body.pack_start(&line, false, false, 0);

        let tokens = args.tokens();
        let initial_focus = args.before_focus.or_else(|| {
            (!args.progress_stdin && (!tokens.is_empty() || args.pid <= 0))
                .then(|| windows().iter().find(|w| w["focused"] == true).and_then(|w| w["id"].as_i64()))
                .flatten()
        });
        let toast = Rc::new(Toast {
            target: Target {
                tokens,
                pid: args.pid,
                initial_focus,
                before: args.before_ids.clone(),
                single_instance: args.single_instance.clone(),
            },
            window,
            title_sub: sub,
            areas: [bar.clone(), spinner.clone(), line.clone()],
            slot: Cell::new(0),
            slot_lock: RefCell::default(),
            bottom: Cell::new(0.0),
            started: Cell::new(Instant::now()),
            ready_at: Cell::new(Instant::now()),
            leave_at: Cell::new(None),
            state: Cell::new(State::Loading),
            shown: Cell::new(false),
            timed_out: Cell::new(false),
            warn: Cell::new(args.warn),
            error: Cell::new(args.error),
            fallback: Cell::new(false),
            fraction: Cell::new(None),
            progress: RefCell::new(args.sub.clone()),
            args,
        });
        for (area, draw) in [(bar, Self::draw_bar as fn(&Self, &gtk::DrawingArea, &Context)), (spinner, Self::draw_spinner), (line, Self::draw_line)] {
            let view = toast.clone();
            area.connect_draw(move |area, cr| {
                draw(&view, area, cr);
                glib::Propagation::Proceed
            });
        }
        toast
    }

    fn start(self: &Rc<Self>) {
        let args = &self.args;
        if args.error {
            self.reveal();
            let message = args.sub.clone();
            self.fail(&message);
            return;
        }
        if args.progress_stdin {
            self.watch_stdin();
        } else {
            if args.instant {
                let view = self.clone();
                glib::timeout_add_local_once(Duration::from_millis(220), move || view.finish(None));
            } else {
                // without words to look for, the process ending is the signal
                let pid_only = args.pid > 0 && self.target.tokens.is_empty();
                if args.pid > 0 {
                    self.watch_pid(pid_only);
                }
                if !pid_only {
                    self.watch_windows();
                }
            }
            let view = self.clone();
            glib::timeout_add_local_once(Duration::from_secs_f64(args.timeout), move || view.time_out());
        }
        if args.delay > 0.0 {
            let view = self.clone();
            glib::timeout_add_local_once(Duration::from_secs_f64(args.delay), move || view.reveal());
        } else {
            self.reveal();
        }
    }

    fn loading(&self) -> bool {
        self.state.get() == State::Loading
    }

    fn reveal(self: &Rc<Self>) {
        if !self.loading() || self.shown.replace(true) {
            return;
        }
        // only a toast that is on screen takes a place
        if let Some((slot, lock)) = claim_slot(&slot_dir(), SLOTS) {
            self.slot.set(slot);
            self.slot_lock.replace(Some(lock));
        }
        self.place(f64::from(offset(self.slot.get())));
        self.started.set(Instant::now());
        WidgetExt::set_opacity(&self.window, 0.0);
        self.window.show_all();
        let view = self.clone();
        let frame = if self.args.progress_stdin { 33 } else { 16 };
        glib::timeout_add_local(Duration::from_millis(frame), move || view.tick());
    }

    fn watch_pid(self: &Rc<Self>, finish: bool) {
        let view = self.clone();
        glib::timeout_add_local(Duration::from_millis(80), move || {
            if view.loading() && alive(view.args.pid) {
                return glib::ControlFlow::Continue;
            }
            if !view.loading() {
                return glib::ControlFlow::Break;
            }
            if finish {
                view.finish(None);
            } else {
                // Allow a short grace period for wrapper/DBus apps that spawn a window right before exiting.
                let view = view.clone();
                glib::timeout_add_local_once(Duration::from_millis(1200), move || {
                    if !view.loading() {
                        return;
                    }
                    let (found, _) = view.target.scan(&windows());
                    if found {
                        view.finish(None);
                    } else {
                        view.fail("Failed to open");
                    }
                });
            }
            glib::ControlFlow::Break
        });
    }

    fn watch_windows(self: &Rc<Self>) {
        let view = self.clone();
        glib::spawn_future_local(async move {
            let Ok(mut events) = sway::Events::subscribe("[\"window\"]") else { return };
            while view.loading() {
                let read = gio::spawn_blocking(move || {
                    let event = events.next_event();
                    (events, event)
                });
                let Ok((back, Ok(event))) = read.await else { return };
                events = back;
                let (change, window) = (event["change"].as_str().unwrap_or_default(), &event["container"]);
                if view.target.matches(change, window) {
                    view.finish(None);
                } else if change == "new" && view.target.is_new(window) {
                    view.expect_any_window();
                }
            }
        });
        if self.target.before.is_some() || !self.target.single_instance.is_empty() {
            let view = self.clone();
            glib::idle_add_local_once(move || {
                view.check_windows();
            });
            let view = self.clone();
            glib::timeout_add_local(Duration::from_millis(300), move || view.check_windows());
        }
    }

    /// Catches a window that appeared before the event subscription was up.
    fn check_windows(self: &Rc<Self>) -> glib::ControlFlow {
        if !self.loading() {
            return glib::ControlFlow::Break;
        }
        let (found, any_new) = self.target.scan(&windows());
        if found {
            self.finish(None);
            return glib::ControlFlow::Break;
        }
        if any_new {
            self.expect_any_window();
        }
        glib::ControlFlow::Continue
    }

    /// A new window that matches nothing is most likely the app all the same.
    fn expect_any_window(self: &Rc<Self>) {
        if self.loading() && !self.fallback.replace(true) {
            let view = self.clone();
            glib::timeout_add_local_once(Duration::from_millis(600), move || {
                view.fallback.set(false);
                view.finish(None);
            });
        }
    }

    fn watch_stdin(self: &Rc<Self>) {
        let view = self.clone();
        glib::spawn_future_local(async move {
            loop {
                let read = gio::spawn_blocking(|| {
                    let mut line = String::new();
                    std::io::stdin().lock().read_line(&mut line).ok().filter(|n| *n > 0).map(|_| line)
                });
                let Ok(Some(line)) = read.await else { return view.time_out() };
                if view.progress_event(&serde_json::from_str(&line).unwrap_or_default()) {
                    return;
                }
            }
        });
        // a theme change while a long copy is running
        overlay::follow_theme();
    }

    /// Returns true when the operation is over.
    fn progress_event(self: &Rc<Self>, event: &Value) -> bool {
        if !event.is_object() {
            return false;
        }
        let message = event["message"].as_str().map(|m| m.chars().take(160).collect::<String>());
        let ended = match event["result"].as_str() {
            Some("complete") => Some("Complete"),
            Some("failed") => Some("Failed"),
            Some("cancelled") => Some("Cancelled"),
            _ => None,
        };
        if let Some(ended) = ended {
            if ended == "Failed" {
                self.error.set(true);
            } else {
                self.warn.set(ended != "Complete");
            }
            self.finish(Some(&message.filter(|m| !m.is_empty()).unwrap_or_else(|| ended.into())));
            return true;
        }
        self.fraction.set(event["fraction"].as_f64().filter(|f| (0.0..=1.0).contains(f)));
        if let Some(message) = message {
            self.progress.replace(message);
        }
        false
    }

    fn finish(self: &Rc<Self>, message: Option<&str>) {
        if !self.loading() {
            return;
        }
        self.state.set(State::Ready);
        self.ready_at.set(Instant::now());
        if !self.shown.get() {
            return self.quit();
        }
        self.title_sub.set_text(message.unwrap_or(&self.args.done));
    }

    /// Show an error symbol and message instead of leaving silently.
    fn fail(self: &Rc<Self>, message: &str) {
        if !self.loading() {
            return;
        }
        self.error.set(true);
        self.state.set(State::Ready);
        self.ready_at.set(Instant::now());
        if !self.shown.get() {
            self.reveal();
        }
        self.title_sub.set_text(message);
    }

    /// Turn into an error state when the app never appeared or the stream closed early.
    fn time_out(self: &Rc<Self>) {
        let message = if self.args.progress_stdin {
            "Failed"
        } else {
            "Could not open"
        };
        self.fail(message);
    }

    fn quit(&self) {
        // the lock on our place ends with the process
        // a blocked event reader must not keep the process alive
        std::process::exit(0);
    }

    fn place(&self, bottom: f64) {
        self.bottom.set(bottom);
        self.window.set_layer_shell_margin(Edge::Bottom, bottom.round() as i32);
    }

    /// Glide down to the corner as the toasts below leave.
    fn settle(&self) {
        if self.slot.get() > 0
            && let Some((slot, lock)) = claim_slot(&slot_dir(), self.slot.get())
        {
            self.slot.set(slot);
            self.slot_lock.replace(Some(lock));
        }
        let (now, target) = (self.bottom.get(), f64::from(offset(self.slot.get())));
        if now != target {
            let next = now + (target - now) * 0.25;
            self.place(if (next - target).abs() < 0.5 { target } else { next });
        }
    }

    fn tick(self: &Rc<Self>) -> glib::ControlFlow {
        self.settle();
        let t = self.started.get().elapsed().as_secs_f64();
        if self.loading() {
            let suffix = match self.fraction.get() {
                Some(fraction) => format!(" · {:.0}%", fraction * 100.0),
                None => ".".repeat((t * 2.5) as usize % 4),
            };
            self.title_sub.set_text(&format!("{}{suffix}", self.progress.borrow()));
        }
        let hold = if self.error.get() { self.args.hold.max(2.2) } else { self.args.hold };
        if self.state.get() == State::Ready && self.ready_at.get().elapsed().as_secs_f64() > hold && t > 1.1 {
            self.leave_at.set(Some(Instant::now()));
            self.state.set(State::Leaving);
        }
        match self.leave_at.get() {
            None => WidgetExt::set_opacity(&self.window, ease_out((t / 0.22).min(1.0))),
            Some(at) => {
                let k = (at.elapsed().as_secs_f64() / 0.28).min(1.0);
                WidgetExt::set_opacity(&self.window, 1.0 - k.powi(3));
                if k >= 1.0 {
                    self.quit();
                }
            }
        }
        self.areas.iter().for_each(|a| a.queue_draw());
        glib::ControlFlow::Continue
    }

    fn since_ready(&self) -> f64 {
        (self.ready_at.get().elapsed().as_secs_f64() / 0.25).min(1.0)
    }

    /// The strip on the left edge, inside the card's rounded border.
    fn draw_bar(&self, area: &gtk::DrawingArea, cr: &Context) {
        let accent = if self.error.get() {
            colour(area, "error", RED)
        } else {
            colour(area, "accent", LIME)
        };
        let bright = if self.error.get() { accent } else { colour(area, "accent_hover", accent) };
        let h = area.allocated_height() as f64;
        let t = self.started.get().elapsed().as_secs_f64();
        let _ = cr.save();
        cr.rectangle(1.0, 1.0, 5.0, h - 2.0);
        cr.clip();
        cr.new_path();
        theme::rounded_rect(cr, 1.0, 1.0, 40.0, h - 2.0, 11.0);
        cr.clip();
        set(cr, accent, 0.38);
        let _ = cr.paint();
        if self.loading() {
            // a bright segment travels up the bar
            let segment = h * 0.45;
            let y = h - ((t * 0.9) % 1.35) * (h + segment);
            let glow = LinearGradient::new(0.0, y, 0.0, y + segment);
            glow.add_color_stop_rgba(0.0, bright.0, bright.1, bright.2, 0.0);
            glow.add_color_stop_rgba(0.5, bright.0, bright.1, bright.2, 1.0);
            glow.add_color_stop_rgba(1.0, accent.0, accent.1, accent.2, 0.0);
            cr.rectangle(1.0, y, 5.0, segment);
            let _ = cr.set_source(&glow);
            let _ = cr.fill();
        } else {
            set(cr, accent, 1.0);
            let _ = cr.paint();
        }
        let _ = cr.restore();
    }

    fn draw_spinner(&self, area: &gtk::DrawingArea, cr: &Context) {
        let accent = colour(area, "accent", LIME);
        let (centre, radius) = (14.0, 10.0);
        cr.set_line_width(3.0);
        cr.set_line_cap(LineCap::Round);
        if self.loading() {
            let t = self.started.get().elapsed().as_secs_f64();
            set(cr, colour(area, "border", GREY), 1.0);
            cr.arc(centre, centre, radius, 0.0, 2.0 * PI);
            let _ = cr.stroke();
            let sweep = PI * (0.55 + 0.35 * (t * 3.0).sin());
            set(cr, accent, 1.0);
            cr.arc(centre, centre, radius, t * 5.0, t * 5.0 + sweep);
            let _ = cr.stroke();
            return;
        }
        let k = self.since_ready();
        let error = self.error.get();
        let warn = self.warn.get();
        let ring = if error {
            colour(area, "error", RED)
        } else {
            colour(area, if warn { "warning" } else { "success" }, accent)
        };
        set(cr, ring, 1.0);
        cr.arc(centre, centre, radius, 0.0, 2.0 * PI * ease_out(k));
        let _ = cr.stroke();
        if self.timed_out.get() && !error {
            return;
        }
        if error {
            cr.move_to(10.0, 10.0);
            cr.line_to(18.0, 18.0);
            cr.move_to(18.0, 10.0);
            cr.line_to(10.0, 18.0);
        } else if warn {
            cr.move_to(9.5, 14.0);
            cr.line_to(18.5, 14.0);
        } else {
            cr.move_to(8.0, 14.5);
            cr.line_to(12.5, 19.0);
            cr.line_to(20.5, 9.5);
        }
        set(cr, ring, k);
        let _ = cr.stroke();
    }

    fn draw_line(&self, area: &gtk::DrawingArea, cr: &Context) {
        let accent = if self.error.get() {
            colour(area, "error", RED)
        } else {
            colour(area, "accent", LIME)
        };
        let cyan = colour(area, "cyan", accent);
        let (width, h) = (area.allocated_width() as f64, area.allocated_height() as f64);
        cr.new_path();
        pill(cr, 0.0, width, h);
        set(cr, colour(area, "border", GREY), 0.8);
        let _ = cr.fill();
        if !self.loading() {
            pill(cr, 0.0, width * ease_out(self.since_ready()), h);
            set(cr, accent, 1.0);
            let _ = cr.fill();
            return;
        }
        let _ = cr.save();
        pill(cr, 0.0, width, h);
        cr.clip();
        if let Some(fraction) = self.fraction.get() {
            cr.rectangle(0.0, 0.0, width * fraction, h);
            set(cr, accent, 1.0);
        } else {
            let segment = width * 0.34;
            let t = self.started.get().elapsed().as_secs_f64();
            let x = -segment + ((t * 0.85) % 1.0) * (width + segment);
            let sweep = LinearGradient::new(x, 0.0, x + segment, 0.0);
            sweep.add_color_stop_rgba(0.0, accent.0, accent.1, accent.2, 0.0);
            sweep.add_color_stop_rgba(0.6, accent.0, accent.1, accent.2, 1.0);
            sweep.add_color_stop_rgba(1.0, cyan.0, cyan.1, cyan.2, 1.0);
            pill(cr, x, segment, h);
            let _ = cr.set_source(&sweep);
        }
        let _ = cr.fill();
        let _ = cr.restore();
    }
}

pub fn main(args: &[String]) -> i32 {
    let Some(args) = Args::parse(args) else {
        eprintln!("{USAGE}");
        return 2;
    };
    if !overlay::start() {
        return 0;
    }
    Toast::new(args).start();
    gtk::main();
    0
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn parse(args: &[&str]) -> Option<Args> {
        Args::parse(&args.iter().map(|s| s.to_string()).collect::<Vec<_>>())
    }

    fn target(tokens: &[&str], focus: Option<i64>) -> Target {
        Target {
            tokens: tokens.iter().map(|s| s.to_string()).collect(),
            pid: 0,
            initial_focus: focus,
            before: None,
            single_instance: String::new(),
        }
    }

    #[test]
    fn arguments() {
        let a = parse(&["Brave", "--icon", "brave", "--match", "ab, Brave", "--before-ids", "10,x,20", "--tone=warn"]).unwrap();
        assert_eq!((a.name.as_str(), a.icon.as_str(), a.warn, a.error, a.hold), ("Brave", "brave", true, false, 0.8));
        let err = parse(&["Clock", "--tone=error"]).unwrap();
        assert!(err.error && !err.warn);
        assert_eq!(a.before_ids, Some(HashSet::from([10, 20])));
        assert_eq!(a.tokens(), ["brave"]);
        assert_eq!(parse(&["--upper-right", "Hub action"]), parse(&["Hub action"]));
        assert_eq!(parse(&["--progress-stdin", "--", "--odd name"]).unwrap().name, "--odd name");
        assert_eq!(parse(&["A", "--before-ids", ""]).unwrap().before_ids, Some(HashSet::new()));
        for bad in [&[][..], &["A", "B"], &["A", "--pid"], &["A", "--pid", "x"], &["A", "--nope", "1"], &["A", "--delay", "-1"]] {
            assert_eq!(parse(bad), None);
        }
    }

    #[test]
    fn toasts_fill_the_corner_first_and_free_it_again() {
        let dir = tempfile::tempdir().unwrap();
        let (first, corner) = claim_slot(dir.path(), SLOTS).unwrap();
        let (second, _above) = claim_slot(dir.path(), SLOTS).unwrap();
        assert_eq!((first, offset(first), second), (0, EDGE, 1));
        assert!(claim_slot(dir.path(), second).is_none());
        drop(corner);
        assert_eq!(claim_slot(dir.path(), second).unwrap().0, 0);
    }

    #[test]
    fn recognises_the_launched_window() {
        let tokens = ["brave", "brave-browser"];
        let unrelated = json!({"id": 10, "app_id": "kitty", "window_properties": {}});
        let brave = json!({"id": 22, "app_id": null, "window_properties": {"class": "Brave-browser", "instance": "brave-browser"}});
        assert!(!target(&tokens, None).matches("new", &unrelated));
        assert!(!target(&tokens, Some(22)).matches("focus", &brave));
        assert!(target(&tokens, Some(99)).matches("focus", &brave));
        assert!(target(&[], None).matches("new", &unrelated));
        let chat = json!({"id": 33, "app_id": "org.chromium.Chromium", "name": "ChatGPT"});
        assert!(target(&["chatgpt"], Some(33)).matches("title", &chat));
        let mut own = target(&["zzz"], None);
        own.pid = std::process::id() as i32;
        assert!(own.matches("new", &json!({"pid": std::process::id()})));
    }

    #[test]
    fn scan_finds_what_the_events_missed() {
        let gaming = json!({"id": 41, "app_id": "org.dmon.Gaming", "focused": false});
        let other = json!({"id": 20, "app_id": "gaming-browser", "focused": true});
        let mut single = target(&["gaming"], Some(20));
        single.before = Some(HashSet::from([20, 41]));
        single.single_instance = "org.dmon.Gaming".into();
        assert_eq!(single.scan(std::slice::from_ref(&other)), (false, false));
        assert_eq!(single.scan(&[other, gaming]), (true, false));
        let mut focus = target(&["brave"], Some(10));
        focus.before = Some(HashSet::from([10, 20]));
        assert!(focus.scan(&[json!({"id": 20, "app_id": "brave-browser", "focused": true})]).0);
        assert_eq!(focus.scan(&[json!({"id": 30, "app_id": "kitty"})]), (false, true));
    }
}
