//! On-screen displays for volume, brightness and power profiles.
use crate::theme::{self, rounded_rect};
use crate::{motion, overlay, symbols, util};
use gtk::cairo::{self, Context, FontSlant, FontWeight};
use gtk::{gdk, glib};
use gtk::prelude::*;
use gtk_layer_shell::{Edge, LayerShell};
use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;
use std::f64::consts::PI;
use std::io::Read;
use std::os::unix::fs::{FileTypeExt, OpenOptionsExt};
use std::rc::Rc;
use std::time::{Duration, Instant};

type Colours = BTreeMap<String, String>;

fn set(cr: &Context, colours: &Colours, name: &str, alpha: f64) {
    let (r, g, b) = theme::rgb(colours, name);
    cr.set_source_rgba(r, g, b, alpha);
}

// ---- level indicators -------------------------------------------------------

const PILL: (f64, f64) = (300.0, 56.0);
/// Transparent margin the drawn shadow lives in.
const PILL_SHADOW: f64 = 18.0;
const PILL_BOTTOM: i32 = 72;
const PILL_SHOWN: Duration = Duration::from_millis(1300);
const PILL_FADE: f64 = 0.2;
const TRACK_X: f64 = PILL_SHADOW + 56.0;
const TRACK_WIDTH: f64 = PILL.0 - 56.0 - 64.0;

#[derive(Clone, Copy, PartialEq, Eq)]
enum LevelKind {
    Volume,
    Brightness,
}

impl LevelKind {
    fn name(self) -> &'static str {
        match self {
            Self::Volume => "volume-osd",
            Self::Brightness => "brightness-osd",
        }
    }
}

/// What is drawn: the level, the opacity and how far the pill is slid down.
#[derive(Clone, Copy, Default)]
struct Frame {
    value: f64,
    alpha: f64,
    lift: f64,
}

impl Frame {
    fn towards(self, goal: Frame, t: f64) -> Frame {
        let e = 1.0 - (1.0 - t).powi(3);
        let mix = |a: f64, b: f64| a + (b - a) * e;
        Frame { value: mix(self.value, goal.value), alpha: mix(self.alpha, goal.alpha), lift: mix(self.lift, goal.lift) }
    }
}

struct Pill {
    kind: LevelKind,
    window: gtk::Window,
    area: gtk::DrawingArea,
    colours: RefCell<Colours>,
    frame: Cell<Frame>,
    target: Cell<f64>,
    muted: Cell<bool>,
    leaving: Cell<bool>,
    /// Counts animations, so that a newer one ends an older one.
    run: Cell<u32>,
    hide: RefCell<Option<glib::SourceId>>,
    hovered: Cell<bool>,
    dragging: Cell<bool>,
    pending_brightness: Cell<Option<u8>>,
}

fn volume_symbol(level: f64, muted: bool) -> &'static str {
    match level {
        _ if muted || level == 0.0 => "audio-volume-muted-symbolic",
        l if l >= 67.0 => "audio-volume-high-symbolic",
        l if l >= 34.0 => "audio-volume-medium-symbolic",
        _ => "audio-volume-low-symbolic",
    }
}

/// "<percent> <muted 0|1>"; a plain "<percent>" works too.
fn parse_level(line: &str) -> Option<(f64, bool)> {
    let mut parts = line.split_whitespace();
    let percent: u32 = parts.next()?.parse().ok()?;
    Some((f64::from(percent.min(100)), parts.next() == Some("1")))
}

fn brightness_at(x: f64) -> u8 {
    ((x - TRACK_X) * 100.0 / TRACK_WIDTH).round().clamp(1.0, 100.0) as u8
}

fn brightness_percent(output: &str) -> Option<f64> {
    let percent = output.lines().next()?.split(',').nth(3)?.strip_suffix('%')?;
    Some(f64::from(percent.parse::<u8>().ok()?.min(100)))
}

impl Pill {
    fn new(kind: LevelKind) -> Rc<Self> {
        let window = overlay::window(kind.name(), "");
        window.set_resizable(false);
        window.set_anchor(Edge::Bottom, true);
        window.set_layer_shell_margin(Edge::Bottom, PILL_BOTTOM - PILL_SHADOW as i32);
        if kind == LevelKind::Volume {
            overlay::click_through(&window);
        } else {
            window.connect_realize(|window| {
                if let Some(surface) = window.window() {
                    let hitbox = cairo::RectangleInt::new((TRACK_X - 8.0) as i32, 29, (TRACK_WIDTH + 16.0) as i32, 34);
                    surface.input_shape_combine_region(&cairo::Region::create_rectangle(&hitbox), 0, 0);
                    if let Some(cursor) = gdk::Cursor::from_name(&surface.display(), "pointer") {
                        surface.set_cursor(Some(&cursor));
                    }
                }
            });
        }
        let area = gtk::DrawingArea::new();
        area.set_size_request((PILL.0 + 2.0 * PILL_SHADOW) as i32, (PILL.1 + 2.0 * PILL_SHADOW) as i32);
        window.add(&area);
        let pill = Rc::new(Pill {
            kind,
            window,
            area: area.clone(),
            colours: RefCell::new(theme::tokens()),
            frame: Cell::default(),
            target: Cell::default(),
            muted: Cell::default(),
            leaving: Cell::default(),
            run: Cell::default(),
            hide: RefCell::default(),
            hovered: Cell::default(),
            dragging: Cell::default(),
            pending_brightness: Cell::default(),
        });
        let view = pill.clone();
        area.connect_draw(move |_, cr| {
            view.draw(cr);
            glib::Propagation::Proceed
        });
        if kind == LevelKind::Brightness {
            pill.connect_slider();
        }
        pill
    }

    fn show(self: &Rc<Self>, level: f64, muted: bool) {
        self.colours.replace(theme::tokens());
        self.target.set(level);
        self.muted.set(muted);
        self.leaving.set(false);
        if !self.window.is_visible() {
            self.frame.set(Frame { value: level, alpha: 0.0, lift: 8.0 });
            self.window.show_all();
        }
        self.animate();
        self.schedule_hide();
    }

    fn schedule_hide(self: &Rc<Self>) {
        if let Some(old) = self.hide.take() {
            old.remove();
        }
        if self.hovered.get() || self.dragging.get() {
            return;
        }
        let duration = match self.kind {
            LevelKind::Volume => PILL_SHOWN,
            LevelKind::Brightness => Duration::from_secs(3),
        };
        let view = self.clone();
        let hide = glib::timeout_add_local_once(duration, move || {
            view.hide.take();
            view.leaving.set(true);
            view.animate();
        });
        self.hide.replace(Some(hide));
    }

    fn connect_slider(self: &Rc<Self>) {
        use gdk::EventMask;
        self.area.add_events(EventMask::ENTER_NOTIFY_MASK | EventMask::LEAVE_NOTIFY_MASK
            | EventMask::BUTTON_PRESS_MASK | EventMask::BUTTON_RELEASE_MASK | EventMask::POINTER_MOTION_MASK);

        let view = self.clone();
        self.area.connect_enter_notify_event(move |_, _| {
            view.hovered.set(true);
            if view.leaving.replace(false) {
                view.animate();
            }
            view.schedule_hide();
            glib::Propagation::Proceed
        });
        let view = self.clone();
        self.area.connect_leave_notify_event(move |_, _| {
            view.hovered.set(false);
            view.schedule_hide();
            glib::Propagation::Proceed
        });
        let view = self.clone();
        self.area.connect_button_press_event(move |_, event| {
            if event.button() != 1 {
                return glib::Propagation::Proceed;
            }
            view.dragging.set(true);
            view.schedule_hide();
            view.queue_brightness(event.position().0);
            glib::Propagation::Stop
        });
        let view = self.clone();
        self.area.connect_motion_notify_event(move |_, event| {
            if view.dragging.get() {
                view.queue_brightness(event.position().0);
            }
            glib::Propagation::Proceed
        });
        let view = self.clone();
        self.area.connect_button_release_event(move |_, event| {
            if event.button() != 1 || !view.dragging.replace(false) {
                return glib::Propagation::Proceed;
            }
            view.queue_brightness(event.position().0);
            view.schedule_hide();
            glib::Propagation::Stop
        });
    }

    fn queue_brightness(self: &Rc<Self>, x: f64) {
        let level = brightness_at(x);
        if self.pending_brightness.replace(Some(level)).is_some() {
            return;
        }
        let view = self.clone();
        // Coalesce pointer motion and serialize backlight writes on this loop.
        glib::timeout_add_local_once(Duration::from_millis(28), move || {
            let Some(level) = view.pending_brightness.take() else { return };
            if view.target.get() == f64::from(level) {
                return;
            }
            let value = format!("{level}%");
            let (ok, output) = util::run(&["brightnessctl", "-c", "backlight", "-m", "set", &value], Duration::from_millis(200));
            if let Some(level) = ok.then(|| brightness_percent(&output)).flatten() {
                view.show(level, false);
            }
        });
    }

    fn animate(self: &Rc<Self>) {
        let run = self.run.get() + 1;
        self.run.set(run);
        let still = !motion::motion_enabled();
        let (from, began, view) = (self.frame.get(), Instant::now(), self.clone());
        let step = move || {
            if view.run.get() != run {
                return glib::ControlFlow::Break;
            }
            let t = if still { 1.0 } else { (began.elapsed().as_secs_f64() / PILL_FADE).min(1.0) };
            let leaving = view.leaving.get();
            let goal = Frame {
                value: view.target.get(),
                alpha: if leaving { 0.0 } else { 1.0 },
                lift: if leaving { 4.0 } else { 0.0 },
            };
            view.frame.set(from.towards(goal, t));
            view.area.queue_draw();
            if t < 1.0 {
                return glib::ControlFlow::Continue;
            }
            if leaving {
                view.window.hide(); // unmapped: nothing left for the compositor to draw
            }
            glib::ControlFlow::Break
        };
        if step().is_continue() {
            // in step with the display, not with a timer
            self.area.add_tick_callback(move |_, _| step());
        }
    }

    fn draw(&self, cr: &Context) {
        overlay::clear(cr);
        let Frame { value, alpha, lift } = self.frame.get();
        if alpha <= 0.001 {
            return;
        }
        let colours = self.colours.borrow();
        let (x, y, (w, h)) = (PILL_SHADOW, PILL_SHADOW + lift, PILL);
        let r = h / 2.0;
        // a soft shadow hugging the pill, never a square box
        for i in (1..=10).rev().map(f64::from) {
            rounded_rect(cr, x - i, y - i + 3.0, w + 2.0 * i, h + 2.0 * i, r + i);
            cr.set_source_rgba(0.0, 0.0, 0.0, 0.022 * alpha);
            let _ = cr.fill();
        }
        rounded_rect(cr, x, y, w, h, r);
        set(cr, &colours, "bg1", 0.97 * alpha);
        let _ = cr.fill_preserve();
        set(cr, &colours, "fg", 0.09 * alpha);
        cr.set_line_width(1.0);
        let _ = cr.stroke();

        let muted = self.muted.get();
        let tone = if muted { "fg3" } else { "fg" };
        let scale = self.area.scale_factor().max(1);
        let icon = match self.kind {
            LevelKind::Volume => volume_symbol(self.target.get(), muted),
            LevelKind::Brightness => "display-brightness-symbolic",
        };
        if let Some(surface) = symbols::surface(icon, 20, &colours, tone, scale) {
            let _ = cr.save();
            cr.translate(x + 20.0, y + h / 2.0 - 10.0);
            let _ = cr.set_source_surface(&surface, 0.0, 0.0);
            let _ = cr.paint_with_alpha(alpha);
            let _ = cr.restore();
        }
        set(cr, &colours, tone, alpha);
        cr.select_font_face("JetBrainsMono Nerd Font", FontSlant::Normal, FontWeight::Normal);
        let text = |text: &str, size: f64, left: Option<f64>| {
            cr.set_font_size(size);
            let Ok(e) = cr.text_extents(text) else { return };
            let start = left.map_or(x + w - 22.0 - e.x_advance(), |l| l - e.x_bearing());
            cr.move_to(start, y + h / 2.0 - e.y_bearing() - e.height() / 2.0);
            let _ = cr.show_text(text);
        };
        let level = match self.kind {
            LevelKind::Brightness => format!("{value:.0}%"),
            LevelKind::Volume if muted => "mute".to_string(),
            LevelKind::Volume => format!("{value:.0}"),
        };
        text(&level, 14.0, None);

        let (tx, tw, th) = (TRACK_X, TRACK_WIDTH, 6.0);
        let ty = y + h / 2.0 - th / 2.0;
        rounded_rect(cr, tx, ty, tw, th, th / 2.0);
        set(cr, &colours, "fg", 0.10 * alpha);
        let _ = cr.fill();
        let filled = tw * (value / 100.0).clamp(0.0, 1.0);
        if filled >= th {
            rounded_rect(cr, tx, ty, filled, th, th / 2.0);
            set(cr, &colours, if muted { "faint" } else { "accent" }, alpha);
            let _ = cr.fill();
        }
        if self.kind == LevelKind::Brightness {
            cr.arc(tx + filled, ty + th / 2.0, 4.5, 0.0, 2.0 * PI);
            set(cr, &colours, "fg", alpha);
            let _ = cr.fill();
        }
    }
}

pub fn volume() -> i32 {
    level_osd(LevelKind::Volume)
}

pub fn brightness() -> i32 {
    level_osd(LevelKind::Brightness)
}

/// Read levels reported by the keybinding helper; one process per indicator.
fn level_osd(kind: LevelKind) -> i32 {
    let Some(_lock) = util::single_instance(&util::runtime_dir().join(format!("{}-daemon.lock", kind.name()))) else { return 0 };
    let path = util::runtime_dir().join(format!("{}.sock", kind.name()));
    if !std::fs::metadata(&path).is_ok_and(|m| m.file_type().is_fifo()) {
        let _ = std::fs::remove_file(&path);
        let Ok(name) = std::ffi::CString::new(path.as_os_str().as_encoded_bytes()) else { return 1 };
        // SAFETY: a valid NUL-terminated path.
        unsafe { libc::mkfifo(name.as_ptr(), 0o600) };
    }
    if !overlay::start() {
        return 0;
    }
    // opened for writing too, so the end of one key press is not the end of the file
    let Ok(mut fifo) =
        std::fs::OpenOptions::new().read(true).write(true).custom_flags(libc::O_NONBLOCK).open(&path)
    else {
        eprintln!("cannot read {}", path.display());
        return 1;
    };
    let pill = Pill::new(kind);
    use std::os::fd::AsRawFd;
    let mut pending = String::new();
    glib::source::unix_fd_add_local(fifo.as_raw_fd(), glib::IOCondition::IN, move |_, _| {
        let mut chunk = [0u8; 512];
        while let Ok(n @ 1..) = fifo.read(&mut chunk) {
            pending.push_str(&String::from_utf8_lossy(&chunk[..n]));
        }
        // only the newest complete line matters
        if let Some((lines, rest)) = pending.rsplit_once('\n') {
            if let Some((level, muted)) = lines.lines().rev().find_map(parse_level) {
                pill.show(level, muted);
            }
            pending = rest.to_string();
        }
        if pending.len() > 4096 {
            pending.clear();
        }
        glib::ControlFlow::Continue
    });
    gtk::main();
    0
}

// ---- power profile ----------------------------------------------------------

struct Profile {
    id: &'static str,
    title: &'static str,
    subtitle: &'static str,
    /// More blades and a faster spin mean more power.
    blades: u32,
    turns_per_second: f64,
}

const PROFILES: [Profile; 3] = [
    Profile { id: "performance", title: "Performance mode", subtitle: "Full speed", blades: 9, turns_per_second: 1.5 },
    Profile { id: "balanced", title: "Balanced mode", subtitle: "Everyday use", blades: 6, turns_per_second: 0.8 },
    Profile { id: "power-saver", title: "Power saver mode", subtitle: "Longer battery life", blades: 3, turns_per_second: 0.35 },
];
const CARD: f64 = 260.0;
const SHADOW: f64 = 24.0;
const SIZE: f64 = CARD + 2.0 * SHADOW;
const VISIBLE: f64 = 1.8;
const FADE_IN: f64 = 0.14;
const FADE_OUT: f64 = 0.28;

/// A swept fan blade pointing up from the hub.
fn blade(cr: &Context, r: f64) {
    cr.move_to(0.0, -r * 0.20);
    cr.curve_to(-r * 0.04, -r * 0.48, -r * 0.05, -r * 0.76, 0.0, -r);
    cr.curve_to(r * 0.36, -r * 0.86, r * 0.46, -r * 0.46, r * 0.07, -r * 0.19);
    cr.close_path();
}

fn centred_text(cr: &Context, text: &str, size: f64, y: f64, weight: FontWeight) -> Result<(), cairo::Error> {
    cr.select_font_face("sans-serif", FontSlant::Normal, weight);
    cr.set_font_size(size);
    let extents = cr.text_extents(text)?;
    cr.move_to((SIZE - extents.width()) / 2.0 - extents.x_bearing(), y);
    cr.show_text(text)
}

fn draw_card(cr: &Context, colours: &Colours, profile: &Profile, angle: f64, alpha: f64) -> Result<(), cairo::Error> {
    cr.push_group();
    cr.save()?;
    cr.rectangle(0.0, 0.0, SIZE, SIZE);
    rounded_rect(cr, SHADOW, SHADOW, CARD, CARD, 26.0);
    cr.set_fill_rule(cairo::FillRule::EvenOdd);
    cr.clip();
    let mut spread = SHADOW;
    while spread > 0.0 {
        rounded_rect(cr, SHADOW - spread, SHADOW - spread + 6.0, CARD + 2.0 * spread, CARD + 2.0 * spread, 26.0 + spread);
        cr.set_source_rgba(0.0, 0.0, 0.0, 0.035);
        cr.fill()?;
        spread -= 3.0;
    }
    cr.restore()?;
    rounded_rect(cr, SHADOW, SHADOW, CARD, CARD, 26.0);
    set(cr, colours, "bg1", 0.82);
    cr.fill_preserve()?;
    set(cr, colours, "accent", 1.0);
    cr.set_line_width(2.0);
    cr.stroke()?;

    let (cx, cy, ring) = (SIZE / 2.0, SHADOW + 102.0, 66.0);
    cr.set_line_width(7.0);
    set(cr, colours, "fg", 1.0);
    cr.arc(cx, cy, ring, 0.0, 2.0 * PI);
    cr.stroke()?;
    for number in 0..profile.blades {
        cr.save()?;
        cr.translate(cx, cy);
        cr.rotate(angle + f64::from(number) * 2.0 * PI / f64::from(profile.blades));
        blade(cr, ring - 15.0);
        set(cr, colours, "fg", 0.62);
        cr.fill()?;
        cr.restore()?;
    }
    set(cr, colours, "fg", 1.0);
    cr.arc(cx, cy, 6.0, 0.0, 2.0 * PI);
    cr.fill()?;
    centred_text(cr, profile.title, 21.0, SHADOW + 210.0, FontWeight::Bold)?;
    set(cr, colours, "fg2", 1.0);
    centred_text(cr, profile.subtitle, 13.0, SHADOW + 234.0, FontWeight::Normal)?;
    cr.pop_group_to_source()?;
    cr.paint_with_alpha(alpha)
}

/// The card without a window, as a PNG.
fn picture(profile: &Profile) -> Result<cairo::ImageSurface, cairo::Error> {
    let surface = cairo::ImageSurface::create(cairo::Format::ARgb32, SIZE as i32, SIZE as i32)?;
    draw_card(&Context::new(&surface)?, &theme::tokens(), profile, 0.0, 1.0)?;
    Ok(surface)
}

pub fn power(args: &[String]) -> i32 {
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    let profile = args.first().and_then(|id| PROFILES.iter().find(|p| p.id == *id));
    let (profile, png) = match (profile, &args[..]) {
        (Some(p), [_]) => (p, None),
        (Some(p), [_, "--png", file]) => (p, Some(*file)),
        _ => {
            eprintln!("usage: dmon-popups power-osd performance|balanced|power-saver [--png FILE]");
            return 2;
        }
    };
    if let Some(file) = png {
        let saved = picture(profile).ok().zip(std::fs::File::create(file).ok());
        return i32::from(!saved.is_some_and(|(surface, mut out)| surface.write_to_png(&mut out).is_ok()));
    }
    let Some(_lock) = overlay::replace_previous("dmon-power-osd.pid", "power-osd") else { return 1 };
    if !overlay::start() {
        return 0;
    }
    let window = overlay::window("dmon-power-osd", ""); // no anchors: centred on the focused screen
    window.set_size_request(SIZE as i32, SIZE as i32);
    overlay::click_through(&window);
    let (began, colours) = (Instant::now(), theme::tokens());
    // Not motion_enabled(): this card opens before a change of power mode is through,
    // so the old mode would still hold the fan. Two seconds cost no battery either.
    let moving = motion::full_motion();
    window.connect_draw(move |_, cr| {
        let elapsed = if moving { began.elapsed().as_secs_f64() } else { FADE_IN };
        let alpha = (elapsed / FADE_IN).min((VISIBLE + FADE_OUT - elapsed) / FADE_OUT).clamp(0.0, 1.0);
        overlay::clear(cr);
        let _ = draw_card(cr, &colours, profile, elapsed * profile.turns_per_second * 2.0 * PI, alpha);
        glib::Propagation::Stop
    });
    let view = window.clone();
    glib::timeout_add_local(Duration::from_millis(if moving { 16 } else { 100 }), move || {
        if began.elapsed().as_secs_f64() >= VISIBLE + FADE_OUT {
            gtk::main_quit();
            return glib::ControlFlow::Break;
        }
        if moving {
            view.queue_draw();
        }
        glib::ControlFlow::Continue
    });
    window.show_all();
    gtk::main();
    0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn volume_lines() {
        assert_eq!(parse_level("65 0"), Some((65.0, false)));
        assert_eq!(parse_level("150 1"), Some((100.0, true)));
        assert_eq!(parse_level("7"), Some((7.0, false)));
        assert_eq!(parse_level("loud"), None);
        assert_eq!(
            [0.0, 10.0, 34.0, 67.0].map(|l| volume_symbol(l, false)),
            [
                "audio-volume-muted-symbolic",
                "audio-volume-low-symbolic",
                "audio-volume-medium-symbolic",
                "audio-volume-high-symbolic",
            ]
        );
        assert_eq!(volume_symbol(80.0, true), "audio-volume-muted-symbolic");
    }

    #[test]
    fn brightness_track_and_device_output() {
        assert_eq!(brightness_at(TRACK_X - 5.0), 1);
        assert_eq!(brightness_at(TRACK_X + TRACK_WIDTH / 2.0), 50);
        assert_eq!(brightness_at(TRACK_X + TRACK_WIDTH + 5.0), 100);
        assert_eq!(brightness_percent("intel_backlight,backlight,40320,42%,96000\n"), Some(42.0));
        assert_eq!(brightness_percent("no backlight device"), None);
    }

    #[test]
    fn every_profile_draws_its_own_card() {
        assert_eq!(PROFILES.each_ref().map(|p| p.blades), [9, 6, 3]);
        let cards = PROFILES.each_ref().map(|p| {
            let mut png = Vec::new();
            picture(p).unwrap().write_to_png(&mut png).unwrap();
            png
        });
        assert!(cards[0] != cards[1] && cards[1] != cards[2] && cards[0] != cards[2]);
        assert_eq!(power(&["turbo".to_string()]), 2);
    }
}
