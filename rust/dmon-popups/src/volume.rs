//! Output and playback category volume controls.
use crate::audio_levels::Category;
use crate::host::{Handle, Popup};
use crate::ui::{self, boxed, label};
use crate::{motion, symbols, theme, util};
use gtk::gdk::keys::constants as key;
use gtk::gio;
use gtk::glib;
use gtk::prelude::*;
use gtk_layer_shell::KeyboardMode;
use std::cell::{Cell, RefCell};
use std::ffi::OsStr;
use std::process::Command;
use std::rc::Rc;
use std::time::Duration;

const BAR_HEIGHT: i32 = 48;
const GAP: i32 = 10;
const MIN_WIDTH: i32 = 340;
const SINK: &str = "@DEFAULT_SINK@";
const LIMIT: Duration = Duration::from_secs(5);

pub fn open_advanced() -> Result<(), String> {
    let name = "Dmon-Audio";
    let dir = util::data_home().join("themes").join(name).join("gtk-4.0");
    let dark = gtk::Settings::default().is_none_or(|settings| settings.is_gtk_application_prefer_dark_theme());
    let variant = if dark { "dark" } else { "light" };
    let mut css = format!("@import url(\"resource:///org/gtk/libgtk/theme/Default/Default-{variant}.css\");\n");
    for (name, value) in theme::tokens() {
        css.push_str(&format!("@define-color dmon_{name} {value};\n"));
    }
    css.push_str(include_str!("../../../waybar/volume-popup/advanced.css"));
    util::write_atomic(&dir.join("gtk.css"), css.as_bytes())
        .map_err(|e| format!("Could not load the Dmon audio theme: {e}"))?;
    let mut app = Command::new("pavucontrol")
        .env("GTK_THEME", name)
        .env("GSK_RENDERER", "cairo")
        .spawn()
        .map_err(|e| format!("Could not open advanced audio controls: {e}"))?;
    std::thread::spawn(move || app.wait());
    Ok(())
}

fn symbol_name(percent: i64, muted: bool) -> &'static str {
    match percent {
        _ if muted || percent == 0 => "audio-volume-muted-symbolic",
        ..34 => "audio-volume-low-symbolic",
        34..67 => "audio-volume-medium-symbolic",
        _ => "audio-volume-high-symbolic",
    }
}

/// The first `NN%` in pactl's volume line.
fn parse_volume(out: &str) -> i64 {
    out.split('%')
        .find_map(|part| {
            let digits: String =
                part.chars().rev().take_while(char::is_ascii_digit).collect::<Vec<_>>().into_iter().rev().collect();
            digits.parse().ok()
        })
        .unwrap_or(0)
}

/// Sink or server events matter; sink-input chatter does not.
fn is_relevant(line: &str) -> bool {
    line.contains("on sink #") || line.contains("on server")
}

fn volume() -> i64 {
    let (ok, out) = util::run(&["pactl", "get-sink-volume", SINK], LIMIT);
    if ok { parse_volume(&out) } else { 0 }
}

fn muted() -> bool {
    let (ok, out) = util::run(&["pactl", "get-sink-mute", SINK], LIMIT);
    ok && out.contains("yes")
}

fn pactl(args: [&str; 2]) {
    util::run(&["pactl", args[0], SINK, args[1]], LIMIT);
}

struct View {
    percent: gtk::Label,
    mute: gtk::Button,
    scale: gtk::Scale,
    handler: RefCell<Option<glib::SignalHandlerId>>,
    wanted: Cell<f64>,
    applying: RefCell<Option<glib::SourceId>>,
    refreshing: RefCell<Option<glib::SourceId>>,
}

impl View {
    fn refresh(&self) {
        let (percent, muted) = (volume(), muted());
        self.percent.set_text(&if muted { "Muted".to_string() } else { format!("{percent}%") });
        // muting preserves the level underneath: keep showing it, dimmed
        if let Some(handler) = self.handler.borrow().as_ref() {
            self.scale.block_signal(handler);
            self.scale.set_value(percent as f64);
            self.scale.unblock_signal(handler);
        }
        let tone = if muted { "fg2" } else { "fg" };
        let scale = self.mute.scale_factor().max(1);
        let img = symbols::image(symbol_name(percent, muted), 18, &theme::tokens(), tone, scale);
        self.mute.set_image(Some(&img));
        for style in [self.mute.style_context(), self.scale.style_context()] {
            if muted {
                style.add_class("muted");
            } else {
                style.remove_class("muted");
            }
        }
    }

    fn set(&self) {
        pactl(["set-sink-volume", &format!("{}%", (self.wanted.get() as i64).clamp(0, 100))]);
    }

    /// At most one pactl round per 40 ms while dragging.
    fn dragged(self: &Rc<Self>, value: f64) {
        self.wanted.set(value);
        self.percent.set_text(&format!("{}%", value as i64));
        if self.applying.borrow().is_none() {
            let view = self.clone();
            let id = glib::timeout_add_local_once(Duration::from_millis(40), move || {
                view.applying.take();
                // dragging means "I want sound at this level": unmute
                if muted() {
                    pactl(["set-sink-mute", "0"]);
                }
                view.set();
                view.refresh();
            });
            self.applying.replace(Some(id));
        }
    }

    fn queue_refresh(self: &Rc<Self>) {
        if self.refreshing.borrow().is_some() {
            return;
        }
        let view = self.clone();
        let id = glib::timeout_add_local_once(Duration::from_millis(80), move || {
            view.refreshing.take();
            // mid-drag: do not yank the slider back
            if view.applying.borrow().is_none() { view.refresh() } else { view.queue_refresh() }
        });
        self.refreshing.replace(Some(id));
    }

    fn finish(&self) {
        if let Some(id) = self.refreshing.take() {
            id.remove();
        }
        if let Some(id) = self.applying.take() {
            id.remove();
            self.set(); // do not lose the last drag position
        }
    }
}

fn watch(view: Rc<View>, stream: gio::DataInputStream, cancel: gio::Cancellable) {
    let next = stream.clone();
    let again = cancel.clone();
    stream.read_line_utf8_async(glib::Priority::DEFAULT, Some(&cancel), move |line| {
        if let Ok(Some(line)) = line {
            if is_relevant(&line) {
                view.queue_refresh();
            }
            watch(view, next, again);
        }
    });
}

struct CategoryControl {
    kind: Category,
    percent: gtk::Label,
    wanted: Cell<u8>,
    pending: RefCell<Option<glib::SourceId>>,
}

impl CategoryControl {
    fn save(&self) {
        let level = self.wanted.get();
        match util::write_atomic(&self.kind.path(), level.to_string().as_bytes()) {
            Ok(()) => self.percent.set_tooltip_text(None),
            Err(error) => {
                self.percent.set_text("—");
                self.percent.set_tooltip_text(Some("Volume level could not be saved"));
                eprintln!("save {} volume: {error}", self.kind.key());
            }
        }
    }

    fn changed(self: &Rc<Self>, level: u8) {
        self.wanted.set(level);
        self.percent.set_text(&format!("{level}%"));
        if self.pending.borrow().is_none() {
            let control = self.clone();
            let id = glib::timeout_add_local_once(Duration::from_millis(45), move || {
                control.pending.take();
                control.save();
            });
            self.pending.replace(Some(id));
        }
    }

    fn finish(&self) {
        if let Some(id) = self.pending.take() {
            id.remove();
            self.save();
        }
    }
}

fn scale() -> gtk::Scale {
    let scale = gtk::Scale::with_range(gtk::Orientation::Horizontal, 0.0, 100.0, 1.0);
    scale.set_draw_value(false);
    scale.set_hexpand(true);
    scale.style_context().add_class("volume-scale");
    scale
}

fn category_controls(root: &gtk::Box) -> Vec<Rc<CategoryControl>> {
    let grid = gtk::Grid::new();
    grid.style_context().add_class("volume-categories");
    grid.set_column_spacing(12);
    grid.set_row_spacing(5);
    root.pack_start(&grid, false, false, 0);

    Category::ALL.iter().enumerate().map(|(row, &kind)| {
        let row = row as i32;
        let name = match kind {
            Category::Notifications => "Notifications",
            Category::Alarms => "Alarms",
            Category::Media => "Media",
            Category::Calls => "Calls",
            Category::Other => "Other apps",
        };
        let level = kind.level();
        let caption = label(name, &["volume-category-label"], 0.0);
        let slider = scale();
        if let Some(accessible) = slider.accessible() {
            accessible.set_property("accessible-name", name);
        }
        slider.set_value(f64::from(level));
        let percent = label(&format!("{level}%"), &["secondary"], 1.0);
        percent.set_width_chars(4);
        grid.attach(&caption, 0, row, 1, 1);
        grid.attach(&slider, 1, row, 1, 1);
        grid.attach(&percent, 2, row, 1, 1);

        let control = Rc::new(CategoryControl { kind, percent, wanted: Cell::new(level), pending: RefCell::default() });
        let changed = control.clone();
        slider.connect_value_changed(move |scale| changed.changed(scale.value().round() as u8));
        control
    }).collect()
}

pub fn build(handle: Handle) -> Popup {
    use gtk::Orientation::Vertical;
    ui::close_wofi_prompt();
    let window = ui::overlay("wifi-popup", "volume", KeyboardMode::OnDemand);
    window.style_context().add_class("wifi-popup");
    window.set_resizable(false);

    let root = boxed(Vertical, 0, &["wifi-popup-panel"]);
    root.set_halign(gtk::Align::End);
    root.set_valign(gtk::Align::Start);
    root.set_margin_end(GAP);
    root.set_size_request(MIN_WIDTH, -1);
    window.add(&root);
    let cleanup = populate(&root);
    let settings = gtk::Button::with_label("Sound Settings  ›");
    settings.style_context().add_class("wifi-flat");
    settings.set_margin_bottom(8);
    settings.connect_clicked(move |_| ui::open_popup_from(handle, &["hub", "--settings", "sound"]));
    root.pack_start(&settings, false, false, 0);
    ui::close_on_outside_click(&window, &root, handle);
    window.connect_key_press_event(move |_, event| {
        if event.keyval() == key::Escape {
            ui::close_later(handle);
        }
        glib::Propagation::Proceed
    });

    let (shown, panel) = (window.clone(), root.clone());
    Popup {
        window,
        show: Box::new(move || motion::show_at_button(&shown, &panel, "volume", BAR_HEIGHT, GAP)),
        cleanup,
    }
}

pub fn populate(root: &gtk::Box) -> Box<dyn FnOnce()> {
    use gtk::Orientation::Horizontal;
    let header = boxed(Horizontal, 0, &["wifi-header"]);
    let title = label("Output volume", &["title"], 0.0);
    title.set_hexpand(true);
    let percent = label("", &["secondary"], 0.0);
    header.pack_start(&title, true, true, 0);
    header.pack_end(&percent, false, false, 0);
    root.pack_start(&header, false, false, 0);

    let row = boxed(Horizontal, 10, &[]);
    row.set_margin_start(16);
    row.set_margin_end(16);
    row.set_margin_bottom(16);
    row.set_margin_top(2);
    let mute = gtk::Button::new();
    mute.set_always_show_image(true);
    ui::accessible_name(&mute, "Mute");
    mute.style_context().add_class("wifi-flat");
    mute.style_context().add_class("volume-mute-btn");
    row.pack_start(&mute, false, false, 0);
    let scale = scale();
    row.pack_start(&scale, true, true, 0);
    root.pack_start(&row, false, false, 0);
    let categories = category_controls(root);

    let view = Rc::new(View {
        percent,
        mute: mute.clone(),
        scale: scale.clone(),
        handler: RefCell::default(),
        wanted: Cell::new(0.0),
        applying: RefCell::default(),
        refreshing: RefCell::default(),
    });
    let dragged = view.clone();
    let id = scale.connect_value_changed(move |s| dragged.dragged(s.value()));
    view.handler.replace(Some(id));
    let toggled = view.clone();
    mute.connect_clicked(move |_| {
        pactl(["set-sink-mute", "toggle"]);
        toggled.refresh();
    });

    let cancel = gio::Cancellable::new();
    let subscribe = gio::Subprocess::newv(
        &[OsStr::new("pactl"), OsStr::new("subscribe")],
        gio::SubprocessFlags::STDOUT_PIPE | gio::SubprocessFlags::STDERR_SILENCE,
    )
    .ok();
    if let Some(pipe) = subscribe.as_ref().and_then(|p| p.stdout_pipe()) {
        watch(view.clone(), gio::DataInputStream::new(&pipe), cancel.clone());
    }
    view.refresh();

    Box::new(move || {
        view.finish();
        for control in &categories {
            control.finish();
        }
        cancel.cancel();
        if let Some(process) = subscribe {
            process.force_exit();
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_pactl_output_and_events() {
        assert_eq!(parse_volume("Volume: front-left: 27525 /  42% / -22.60 dB"), 42);
        assert_eq!(parse_volume("nothing"), 0);
        assert!(is_relevant("Event 'change' on sink #67"));
        assert!(!is_relevant("Event 'change' on sink-input #99"));
        assert_eq!(symbol_name(50, false), "audio-volume-medium-symbolic");
        assert_eq!(symbol_name(90, true), "audio-volume-muted-symbolic");
    }
}
