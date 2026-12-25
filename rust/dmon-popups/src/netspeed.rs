//! Live traffic gauge and a real multi-stream speed test.
use crate::host::{self, Handle, Popup};
use crate::ui::{self, boxed, label, set_class};
use crate::{motion, util};
use gtk::cairo::{self, Context};
use gtk::gdk::keys::constants as key;
use gtk::gio;
use gtk::glib;
use gtk::pango;
use gtk::prelude::*;
use gtk_layer_shell::KeyboardMode;
use std::cell::{Cell, RefCell};
use std::collections::VecDeque;
use std::f64::consts::PI;
use std::io::{Read, Write};
use std::net::{TcpStream, ToSocketAddrs};
use std::path::Path;
use std::process::{Command, Stdio};
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

const SCALE_100: [u32; 9] = [0, 1, 5, 10, 20, 30, 50, 75, 100];
const SCALE_1000: [u32; 9] = [0, 10, 25, 50, 100, 250, 500, 750, 1000];
const POINTS: usize = 60;
const IDLE_STATUS: &str = "Live interface monitor · 500ms";
const TEST_HOST: &str = "speed.cloudflare.com";
const DOWNLOADS: [&str; 4] = [
    "https://speed.cloudflare.com/__down?bytes=5000000",
    "https://sin.download.datapacket.com/100mb.bin",
    "https://proof.ovh.net/files/100Mb.dat",
    "https://lon.download.datapacket.com/100mb.bin",
];
const UPLOAD: &str = "https://speed.cloudflare.com/__up";
const UPLOAD_SIZE: usize = 512_000;

type Rgb = (f64, f64, f64);
type Rgba = (f64, f64, f64, f64);
const DOWN_COLORS: [(f64, Rgb); 4] =
    [(0.00, (0.22, 0.60, 1.00)), (0.35, (0.37, 0.93, 0.94)), (0.68, (0.45, 0.96, 0.78)), (1.00, (0.55, 0.96, 0.48))];
const UP_COLORS: [(f64, Rgb); 3] = [(0.00, (0.39, 0.40, 0.95)), (0.50, (0.66, 0.33, 0.97)), (1.00, (0.93, 0.28, 0.60))];

// ---- the active interface ------------------------------------------------

fn sys(interface: &str, file: &str) -> String {
    util::read_trim(Path::new("/sys/class/net").join(interface).join(file))
}

fn counter(interface: &str, name: &str) -> u64 {
    sys(interface, &format!("statistics/{name}")).parse().unwrap_or(0)
}

/// Interfaces holding a default route, the preferred one first.
fn default_routes(table: &str) -> Vec<String> {
    let mut found: Vec<(u32, String)> = Vec::new();
    for line in table.lines().skip(1) {
        let parts: Vec<&str> = line.split_whitespace().collect();
        if parts.len() < 8 {
            continue;
        }
        let up = u32::from_str_radix(parts[3], 16).unwrap_or(0) & 1 == 1;
        if parts[1] == "00000000" && up {
            found.push((parts[6].parse().unwrap_or(9999), parts[0].to_string()));
        }
    }
    found.sort_by_key(|r| r.0);
    found.into_iter().map(|r| r.1).collect()
}

/// (interface, is Wi-Fi)
fn active_interface() -> Option<(String, bool)> {
    let wifi = |name: String| {
        let wireless = Path::new("/sys/class/net").join(&name).join("wireless").is_dir();
        Some((name, wireless))
    };
    let routes = default_routes(&std::fs::read_to_string("/proc/net/route").unwrap_or_default());
    if let Some(name) = routes.into_iter().find(|n| ["up", "unknown"].contains(&sys(n, "operstate").as_str())) {
        return wifi(name);
    }
    let ignored = ["lo", "veth", "docker", "br-", "virbr", "p2p-"];
    let mut names: Vec<String> = std::fs::read_dir("/sys/class/net")
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .filter(|n| !ignored.iter().any(|p| n.starts_with(p)) && sys(n, "operstate") == "up")
        .collect();
    names.sort();
    names.into_iter().next().and_then(wifi)
}

fn describe(interface: &str, wifi: bool) -> (String, String) {
    let run = |args: &[&str]| util::run(args, Duration::from_secs(1)).1;
    let address = run(&["ip", "-4", "-o", "addr", "show", "dev", interface]);
    let address = address.split_whitespace().skip_while(|w| *w != "inet").nth(1).and_then(|a| a.split('/').next());
    let address = address.unwrap_or("no IP");
    let (title, link) = if wifi {
        let link = run(&["iw", "dev", interface, "link"]);
        let after = |key: &str| link.lines().find_map(|l| l.trim().strip_prefix(key)).map(str::trim);
        let name = after("SSID:").filter(|s| !s.is_empty()).unwrap_or(interface);
        let rate = after("tx bitrate:").and_then(|r| r.split_whitespace().next());
        (format!("Wi-Fi · {name}"), rate.map_or("Wi-Fi".into(), |r| format!("{r} Mbps link")))
    } else {
        let speed: i64 = sys(interface, "speed").parse().unwrap_or(0);
        (format!("Wired · {interface}"), if speed > 0 { format!("{speed} Mbps link") } else { "Ethernet".into() })
    };
    (title, format!("{interface} · {address} · {link}"))
}

fn mbps(value: f64) -> String {
    if value >= 100.0 { format!("{value:.1} Mbps") } else { format!("{value:.2} Mbps") }
}

fn megabytes(value: f64) -> String {
    format!("{:.2} MB/s", value / 8.0)
}

fn bytes(count: u64) -> String {
    let mut n = count as f64;
    for unit in ["B", "KB", "MB", "GB"] {
        if n < 1024.0 {
            return if unit == "B" { format!("{count} B") } else { format!("{n:.1} {unit}") };
        }
        n /= 1024.0;
    }
    format!("{n:.1} TB")
}

// ---- the gauge -------------------------------------------------------------

fn gradient(stops: &[(f64, Rgb)], t: f64) -> Rgb {
    let t = t.clamp(0.0, 1.0);
    for pair in stops.windows(2) {
        let ((t0, a), (t1, b)) = (pair[0], pair[1]);
        if t <= t1 {
            let f = (t - t0) / (t1 - t0);
            return (a.0 + (b.0 - a.0) * f, a.1 + (b.1 - a.1) * f, a.2 + (b.2 - a.2) * f);
        }
    }
    stops[stops.len() - 1].1
}

/// Position on a dial whose ticks are evenly spaced but not evenly valued.
fn fraction(value: f64, ticks: &[u32; 9]) -> f64 {
    for (i, pair) in ticks.windows(2).enumerate() {
        let (low, high) = (pair[0] as f64, pair[1] as f64);
        if value <= high {
            return (i as f64 + (value - low).max(0.0) / (high - low)) / 8.0;
        }
    }
    1.0
}

fn text(area: &gtk::DrawingArea, cr: &Context, (x, y): (f64, f64), content: &str, font: &str, color: Rgba) {
    let layout = area.create_pango_layout(Some(content));
    layout.set_font_description(Some(&pango::FontDescription::from_string(font)));
    let attributes = pango::AttrList::new();
    attributes.insert(pango::AttrFontFeatures::new("tnum 1"));
    layout.set_attributes(Some(&attributes));
    let (w, h) = layout.pixel_size();
    cr.new_path();
    cr.set_source_rgba(color.0, color.1, color.2, color.3);
    cr.move_to(x - w as f64 / 2.0, y - h as f64 / 2.0);
    pangocairo::functions::show_layout(cr, &layout);
    cr.new_path();
}

/// Frames are requested only while the needle moves, so an idle gauge is free.
struct Gauge {
    area: gtk::DrawingArea,
    target: Cell<(f64, f64)>, // (Mbps, fraction)
    shown: Cell<(f64, f64)>,
    up: Cell<bool>,
    gigabit: Cell<bool>,
    hold_until: Cell<Option<Instant>>,
    last_frame: Cell<Option<i64>>,
    tick: RefCell<Option<gtk::TickCallbackId>>,
}

impl Gauge {
    fn new() -> Rc<Self> {
        let gauge = Rc::new(Self {
            area: gtk::DrawingArea::new(),
            target: Cell::default(),
            shown: Cell::default(),
            up: Cell::default(),
            gigabit: Cell::default(),
            hold_until: Cell::default(),
            last_frame: Cell::default(),
            tick: RefCell::default(),
        });
        gauge.area.set_size_request(430, 266);
        let weak = Rc::downgrade(&gauge);
        gauge.area.connect_draw(move |_, cr| {
            if let Some(gauge) = weak.upgrade() {
                if let Err(e) = gauge.draw(cr) {
                    eprintln!("netspeed gauge: {e}");
                }
            }
            glib::Propagation::Proceed
        });
        gauge
    }

    fn ticks(&self) -> &'static [u32; 9] {
        if self.gigabit.get() { &SCALE_1000 } else { &SCALE_100 }
    }

    fn set(self: &Rc<Self>, value: f64, up: bool) {
        let value = value.max(0.0);
        let turned = self.up.replace(up) != up;
        let now = Instant::now();
        if value > 102.0 {
            self.gigabit.set(true);
            self.hold_until.set(Some(now + Duration::from_secs(4)));
        } else if value < 75.0 && self.hold_until.get().is_none_or(|t| now > t) {
            self.gigabit.set(false);
        }
        let target = (value, fraction(value, self.ticks()));
        self.target.set(target);
        let shown = self.shown.get();
        if turned || (target.1 - shown.1).abs() > 0.0005 || (target.0 - shown.0).abs() > 0.005 {
            self.animate();
        }
    }

    fn reset_scale(&self) {
        self.gigabit.set(false);
        self.hold_until.set(None);
    }

    fn animate(self: &Rc<Self>) {
        self.area.queue_draw();
        if self.tick.borrow().is_some() {
            return;
        }
        self.last_frame.set(None);
        let weak = Rc::downgrade(self);
        let id = self.area.add_tick_callback(move |_, clock| {
            let Some(gauge) = weak.upgrade() else { return glib::ControlFlow::Break };
            if gauge.frame(clock.frame_time()) {
                return glib::ControlFlow::Continue;
            }
            gauge.tick.take();
            glib::ControlFlow::Break
        });
        self.tick.replace(Some(id));
    }

    /// Ease towards the target; false once it is reached.
    fn frame(&self, time: i64) -> bool {
        let step = self.last_frame.replace(Some(time)).map_or(1.0 / 60.0, |last| (time - last) as f64 / 1e6);
        let step = step.clamp(0.001, 0.08);
        let (target, shown) = (self.target.get(), self.shown.get());
        self.area.queue_draw();
        if (target.1 - shown.1).abs() <= 0.0005 && (target.0 - shown.0).abs() <= 0.005 {
            self.shown.set(target);
            return false;
        }
        let ease = |from: f64, to: f64, rate: f64| from + (to - from) * (1.0 - (-rate * step).exp());
        self.shown.set((ease(shown.0, target.0, 13.0), ease(shown.1, target.1, 10.5)));
        true
    }

    fn draw(&self, cr: &Context) -> Result<(), cairo::Error> {
        let (w, h) = (self.area.allocated_width() as f64, self.area.allocated_height() as f64);
        let (cx, cy) = (w / 2.0, h * 0.525);
        let outer = (w * 0.36).min(h * 0.48);
        let width = 20.0;
        let inner = outer - width / 2.0;
        let up = self.up.get();
        let stops: &[(f64, Rgb)] = if up { &UP_COLORS } else { &DOWN_COLORS };
        let accent = if up { (0.65, 0.55, 0.98) } else { (0.40, 0.94, 0.91) };
        let (start, end) = (140f64.to_radians(), 400f64.to_radians());
        let sweep = end - start;
        let (value, part) = self.shown.get();
        let part = part.clamp(0.0, 1.0);
        let needle = start + sweep * part;

        // 1. the dial, with a soft glow behind the active sweep
        let dial = cairo::RadialGradient::new(cx, cy, 4.0, cx, cy, inner);
        dial.add_color_stop_rgba(0.0, 0.125, 0.160, 0.235, 0.98);
        dial.add_color_stop_rgba(0.68, 0.088, 0.112, 0.168, 0.98);
        dial.add_color_stop_rgba(1.0, 0.058, 0.075, 0.115, 0.98);
        cr.new_path();
        cr.arc(cx, cy, inner + 1.0, 0.0, 2.0 * PI);
        cr.set_source(&dial)?;
        cr.fill()?;
        if part > 0.005 {
            let glow = cairo::RadialGradient::new(cx, cy, inner * 0.45, cx, cy, inner);
            glow.add_color_stop_rgba(0.0, accent.0, accent.1, accent.2, 0.0);
            glow.add_color_stop_rgba(1.0, accent.0, accent.1, accent.2, 0.11);
            cr.move_to(cx, cy);
            cr.arc(cx, cy, inner, start, needle);
            cr.close_path();
            cr.set_source(&glow)?;
            cr.fill()?;
        }

        // 2. the track and the coloured arcs
        cr.save()?;
        cr.set_line_width(width);
        cr.set_line_cap(cairo::LineCap::Butt);
        // outside the dark dial: the text colour, so it also shows on a light theme
        let ink = self.area.style_context().color(gtk::StateFlags::NORMAL);
        cr.set_source_rgba(ink.red(), ink.green(), ink.blue(), 0.08);
        cr.arc(cx, cy, outer, start, end);
        cr.stroke()?;
        cr.restore()?;
        let arc = |width: f64, to: f64, alpha: f64| -> Result<(), cairo::Error> {
            cr.save()?;
            cr.push_group();
            cr.set_line_width(width);
            cr.set_line_cap(cairo::LineCap::Butt);
            for i in 0..120 {
                let a = start + (to - start) * (i as f64 / 120.0);
                let b = (start + (to - start) * ((i + 1) as f64 / 120.0) + 0.004).min(to);
                let (red, green, blue) = gradient(stops, ((a + b) * 0.5 - start) / sweep);
                cr.new_path();
                cr.set_source_rgba(red, green, blue, 1.0);
                cr.arc(cx, cy, outer, a, b);
                cr.stroke()?;
            }
            cr.pop_group_to_source()?;
            cr.paint_with_alpha(alpha)?;
            cr.restore()
        };
        arc(width, end, 0.22)?;
        if part > 0.003 {
            arc(width + 8.0, needle, 0.13)?;
            arc(width, needle, 0.96)?;
        }

        // 3. the tapered needle, under the numbers
        cr.save()?;
        cr.new_path();
        cr.translate(cx, cy);
        cr.rotate(needle);
        let (root, tip) = (16.0, inner + 1.0);
        let shade = cairo::LinearGradient::new(root, 0.0, tip, 0.0);
        shade.add_color_stop_rgba(0.0, 0.75, 0.84, 0.96, 0.0);
        shade.add_color_stop_rgba(0.42, 0.84, 0.90, 0.98, 0.42);
        shade.add_color_stop_rgba(1.0, 0.98, 0.99, 1.00, 0.98);
        cr.move_to(root, -6.5);
        cr.line_to(tip, -1.4);
        cr.arc(tip, 0.0, 1.4, -PI / 2.0, PI / 2.0);
        cr.line_to(root, 6.5);
        cr.close_path();
        cr.set_source(&shade)?;
        cr.fill()?;
        cr.restore()?;

        // 4. numbers along the rim, then the readout
        for (i, tick) in self.ticks().iter().enumerate() {
            let t = i as f64 / 8.0;
            let angle = start + sweep * t;
            let at = (cx + angle.cos() * (inner - 20.0), cy + angle.sin() * (inner - 20.0));
            let color = if t <= part + 0.02 { (0.96, 0.98, 1.0, 0.98) } else { (0.76, 0.81, 0.91, 0.72) };
            text(&self.area, cr, at, &tick.to_string(), "Noto Sans Bold 10.5", color);
        }
        if self.gigabit.get() {
            let at = (cx + outer + 18.0, cy - outer + 10.0);
            let color = (ink.red(), ink.green(), ink.blue(), 0.80);
            text(&self.area, cr, at, "1G SCALE", "JetBrainsMono Nerd Font Bold 8.5", color);
        }
        let readout = format!("{value:.2}");
        text(&self.area, cr, (cx, cy + 56.0), &readout, "Noto Sans Light 33", (0.97, 0.98, 1.00, 0.98));

        // 5. the direction badge
        let (x, y) = (cx - 26.0, cy + 92.0);
        cr.save()?;
        cr.set_line_width(1.6);
        cr.set_source_rgba(accent.0, accent.1, accent.2, 0.95);
        cr.arc(x, y, 8.0, 0.0, 2.0 * PI);
        cr.stroke()?;
        cr.set_line_cap(cairo::LineCap::Round);
        cr.set_line_join(cairo::LineJoin::Round);
        let dir = if up { -1.0 } else { 1.0 };
        cr.move_to(x, y - 3.5 * dir);
        cr.line_to(x, y + 3.5 * dir);
        cr.move_to(x - 3.0, y + 0.5 * dir);
        cr.line_to(x, y + 3.5 * dir);
        cr.line_to(x + 3.0, y + 0.5 * dir);
        cr.stroke()?;
        cr.restore()?;
        text(&self.area, cr, (cx + 12.0, y), "Mbps", "Noto Sans SemiBold 11.5", (0.55, 0.61, 0.73, 0.92));
        Ok(())
    }
}

// ---- the sparkline -----------------------------------------------------------

struct Sparkline {
    area: gtk::DrawingArea,
    down: RefCell<VecDeque<f64>>,
    up: RefCell<VecDeque<f64>>,
}

impl Sparkline {
    fn new() -> Rc<Self> {
        let zeros = || RefCell::new(VecDeque::from(vec![0.0; POINTS]));
        let line = Rc::new(Self { area: gtk::DrawingArea::new(), down: zeros(), up: zeros() });
        line.area.set_size_request(440, 54);
        let weak = Rc::downgrade(&line);
        line.area.connect_draw(move |_, cr| {
            if let Some(line) = weak.upgrade() {
                if let Err(e) = line.draw(cr) {
                    eprintln!("netspeed chart: {e}");
                }
            }
            glib::Propagation::Proceed
        });
        line
    }

    fn push(&self, down: f64, up: f64) {
        for (series, value) in [(&self.down, down), (&self.up, up)] {
            let mut series = series.borrow_mut();
            series.pop_front();
            series.push_back(value);
        }
        self.area.queue_draw();
    }

    fn clear(&self) {
        for series in [&self.down, &self.up] {
            series.borrow_mut().iter_mut().for_each(|v| *v = 0.0);
        }
        self.area.queue_draw();
    }

    fn draw(&self, cr: &Context) -> Result<(), cairo::Error> {
        let (w, h) = (self.area.allocated_width() as f64, self.area.allocated_height() as f64);
        let ink = self.area.style_context().color(gtk::StateFlags::NORMAL);
        cr.save()?;
        cr.set_line_width(1.0);
        cr.set_dash(&[3.0, 4.0], 0.0);
        // the text colour, so it also shows on a light theme
        let light = ink.red() + ink.green() + ink.blue() < 1.5;
        cr.set_source_rgba(ink.red(), ink.green(), ink.blue(), 0.14);
        cr.move_to(0.0, h * 0.5);
        cr.line_to(w, h * 0.5);
        cr.stroke()?;
        cr.restore()?;
        let (down, up) = (self.down.borrow(), self.up.borrow());
        let peak = down.iter().chain(up.iter()).fold(1.0f64, |a, b| a.max(*b));
        Self::series(cr, &up, (w, h), peak, if light { (0.31, 0.32, 0.80, 0.90) } else { (0.65, 0.71, 0.99, 0.78) }, 0.16)?;
        Self::series(cr, &down, (w, h), peak, if light { (0.0, 0.46, 0.50, 0.95) } else { (0.40, 0.94, 0.91, 0.95) }, 0.24)
    }

    fn series(
        cr: &Context, data: &VecDeque<f64>, (w, h): (f64, f64), peak: f64, line: Rgba, fill: f64,
    ) -> Result<(), cairo::Error> {
        let (top, bottom) = (4.0, 3.0);
        let usable = (h - top - bottom).max(4.0);
        let step = w / (data.len() - 1) as f64;
        let points: Vec<(f64, f64)> = data
            .iter()
            .enumerate()
            .map(|(i, v)| (i as f64 * step, h - bottom - v.min(peak) / peak * usable))
            .collect();
        let curve = || {
            for pair in points.windows(2) {
                let middle = (pair[0].0 + pair[1].0) * 0.5;
                cr.curve_to(middle, pair[0].1, middle, pair[1].1, pair[1].0, pair[1].1);
            }
        };
        cr.save()?;
        let shade = cairo::LinearGradient::new(0.0, top, 0.0, h);
        shade.add_color_stop_rgba(0.0, line.0, line.1, line.2, fill);
        shade.add_color_stop_rgba(1.0, line.0, line.1, line.2, 0.0);
        cr.move_to(0.0, h);
        cr.line_to(points[0].0, points[0].1);
        curve();
        cr.line_to(w, h);
        cr.close_path();
        cr.set_source(&shade)?;
        cr.fill()?;
        cr.set_line_width(1.7);
        cr.set_line_cap(cairo::LineCap::Round);
        cr.set_line_join(cairo::LineJoin::Round);
        cr.set_source_rgba(line.0, line.1, line.2, line.3);
        cr.move_to(points[0].0, points[0].1);
        curve();
        cr.stroke()?;
        cr.restore()
    }
}

// ---- the speed test ------------------------------------------------------------

/// One running test. Dropping the popup or pressing Stop ends its transfers.
#[derive(Default)]
struct Test {
    stop: AtomicBool,
    moved: AtomicU64,
    transfers: Mutex<Vec<libc::pid_t>>,
    error: Mutex<String>,
}

impl Test {
    fn stopped(&self) -> bool {
        self.stop.load(Ordering::Relaxed)
    }

    fn pids(&self) -> std::sync::MutexGuard<'_, Vec<libc::pid_t>> {
        self.transfers.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn end(&self) {
        self.stop.store(true, Ordering::Relaxed);
        self.end_transfers();
    }

    fn end_transfers(&self) {
        for pid in self.pids().iter() {
            // SAFETY: a pid leaves this list before its process is reaped, so it is still ours.
            unsafe { libc::kill(*pid, libc::SIGTERM) };
        }
    }

    /// Run one curl transfer until it ends or `until` passes. `handle` gets its pipes.
    fn transfer(
        &self, args: &[&str], until: Instant, handle: impl FnOnce(&mut std::process::Child),
    ) -> Option<String> {
        let left = until.saturating_duration_since(Instant::now()).as_secs_f64().max(0.1);
        let mut command = Command::new("curl");
        command
            .args(["-q", "-sf", "--proto", "=https", "--http1.1", "--connect-timeout", "5"])
            .args(["-A", "Mozilla/5.0 (X11; Linux x86_64)", "--max-time", &format!("{left:.2}")])
            .args(["-w", "%{stderr}%{http_code}"])
            .args(args)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        let mut child = command.spawn().ok()?;
        let pid = child.id() as libc::pid_t;
        self.pids().push(pid);
        if self.stopped() {
            self.end_transfers(); // stopped while it was starting
        }
        handle(&mut child);
        let mut code = String::new();
        if let Some(mut pipe) = child.stderr.take() {
            let _ = pipe.read_to_string(&mut code);
        }
        self.pids().retain(|p| *p != pid);
        let _ = child.wait();
        Some(code)
    }

    fn download(&self, until: Instant) {
        let (mut index, mut failures) = (0, 0);
        while !self.stopped() && Instant::now() < until && failures < DOWNLOADS.len() * 2 {
            let mut received = false;
            let code = self.transfer(&[DOWNLOADS[index % DOWNLOADS.len()]], until, |child| {
                let Some(mut pipe) = child.stdout.take() else { return };
                let mut buffer = vec![0; 65536];
                while !self.stopped() && Instant::now() < until {
                    match pipe.read(&mut buffer) {
                        Ok(0) | Err(_) => break,
                        Ok(count) => {
                            received = true;
                            self.moved.fetch_add(count as u64, Ordering::Relaxed);
                        }
                    }
                }
            });
            if received {
                failures = 0;
                continue;
            }
            let code = code.filter(|c| c.len() == 3 && c != "000").unwrap_or_else(|| "no response".into());
            *self.error.lock().unwrap_or_else(|e| e.into_inner()) = code;
            failures += 1;
            index += 1;
            std::thread::sleep(Duration::from_millis(150));
        }
    }

    fn upload(&self, until: Instant) {
        let payload = vec![0x55; UPLOAD_SIZE];
        let args = ["-H", "Content-Type: application/octet-stream", "-H", "Expect:", "--data-binary", "@-", UPLOAD];
        while !self.stopped() && Instant::now() < until {
            let code = self.transfer(&args, until, |child| {
                if let Some(mut pipe) = child.stdin.take() {
                    let _ = pipe.write_all(&payload);
                }
            });
            if code.is_some_and(|c| c.starts_with('2')) {
                self.moved.fetch_add(UPLOAD_SIZE as u64, Ordering::Relaxed);
            } else {
                std::thread::sleep(Duration::from_millis(200));
            }
        }
    }
}

/// Time to open a TCP connection, in milliseconds.
fn latency(host: &str, timeout: Duration) -> Option<f64> {
    let started = Instant::now();
    let address = (host, 443).to_socket_addrs().ok()?.next()?;
    TcpStream::connect_timeout(&address, timeout).ok()?;
    Some(started.elapsed().as_secs_f64() * 1000.0)
}

/// Mean of the samples without the slowest fifth, which is the ramp-up.
fn settled_average(mut samples: Vec<f64>) -> Option<f64> {
    samples.sort_by(f64::total_cmp);
    let kept = &samples[samples.len() / 5..];
    (!kept.is_empty()).then(|| kept.iter().sum::<f64>() / kept.len() as f64)
}

// ---- the panel -------------------------------------------------------------------

struct Session {
    interface: Option<(String, bool)>,
    last: (u64, u64, Instant),
    first: (u64, u64),
    peak: (f64, f64),
    ping: Option<f64>,
    ticks: u32,
}

struct Card {
    value: gtk::Label,
    detail: gtk::Label,
}

impl Card {
    fn set(&self, value: &str, detail: &str) {
        self.value.set_text(value);
        self.detail.set_text(detail);
    }
}

struct View {
    handle: Handle,
    icon: gtk::Label,
    title: gtk::Label,
    subtitle: gtk::Label,
    live: gtk::Button,
    test: gtk::Button,
    gauge: Rc<Gauge>,
    chart: Rc<Sparkline>,
    chart_peak: gtk::Label,
    down: Card,
    up: Card,
    peak: Card,
    ping: Card,
    status: gtk::Label,
    action: gtk::Button,
    testing: Cell<bool>, // the Speed Test tab is selected
    running: RefCell<Option<Arc<Test>>>,
    session: RefCell<Session>,
    pinging: Cell<bool>,
}

impl View {
    fn is_running(&self) -> bool {
        self.running.borrow().is_some()
    }

    fn set_status(&self, text: &str, class: &str) {
        self.status.set_text(text);
        for state in ["running", "error"] {
            set_class(&self.status, state, state == class);
        }
    }

    fn sync_buttons(&self) {
        set_class(&self.live, "active", !self.testing.get());
        set_class(&self.test, "active", self.testing.get());
        let running = self.is_running();
        self.action.set_label(if running { "\u{F04DB}  Stop Test" } else { "\u{F140B}  Run Speed Test" });
        set_class(&self.action, "testing", running);
    }

    fn set_mode(self: &Rc<Self>, testing: bool) {
        self.testing.set(testing);
        if testing {
            if !self.is_running() {
                self.start();
            }
        } else {
            self.stop();
            self.gauge.reset_scale();
            self.set_status(IDLE_STATUS, "");
        }
        self.sync_buttons();
    }

    fn toggle(self: &Rc<Self>) {
        if self.is_running() {
            self.stop();
            self.set_status("Speed test stopped", "");
            self.sync_buttons();
        } else {
            self.start();
        }
    }

    // ---- live traffic ----

    fn sample(self: &Rc<Self>) {
        let Some((name, wifi)) = active_interface() else { return self.show_offline() };
        let (received, sent, now) = (counter(&name, "rx_bytes"), counter(&name, "tx_bytes"), Instant::now());
        let mut session = self.session.borrow_mut();
        let s = &mut *session;
        let same = s.interface.as_ref() == Some(&(name.clone(), wifi));
        let (mut down, mut up) = (0.0, 0.0);
        if same {
            let elapsed = now.duration_since(s.last.2).as_secs_f64().max(0.05);
            let rate = |now: u64, then: u64| now.saturating_sub(then) as f64 * 8.0 / elapsed / 1e6;
            (down, up) = (rate(received, s.last.0), rate(sent, s.last.1));
            s.ticks += 1;
        } else {
            s.interface = Some((name.clone(), wifi));
            s.first = (received, sent);
            s.ticks = 0;
        }
        s.last = (received, sent, now);
        if s.ticks % 12 == 0 {
            self.show_interface(name, wifi); // every 6 s
        }
        if s.ticks % 10 == 0 && !self.is_running() {
            self.measure_ping(); // every 5 s
        }
        s.peak = (s.peak.0.max(down), s.peak.1.max(up));
        self.chart.push(down, up);
        self.chart_peak.set_text(&format!("peak {}", mbps(s.peak.0.max(s.peak.1))));
        if self.is_running() {
            return;
        }
        let ping = s.ping.map_or("— ms".into(), |p| format!("{p:.0} ms"));
        let (total_down, total_up) = (received.saturating_sub(s.first.0), sent.saturating_sub(s.first.1));
        self.ping.set(&ping, &format!("↓{} ↑{}", bytes(total_down), bytes(total_up)));
        if self.testing.get() {
            return; // keep the last result on screen
        }
        if up > down * 1.35 && up > 0.5 { self.gauge.set(up, true) } else { self.gauge.set(down, false) }
        self.down.set(&mbps(down), &megabytes(down));
        self.up.set(&mbps(up), &megabytes(up));
        self.show_peak(s.peak);
    }

    fn show_peak(&self, (down, up): (f64, f64)) {
        self.peak.set(&mbps(down), &format!("↑ {}", mbps(up)));
    }

    fn show_offline(self: &Rc<Self>) {
        self.session.borrow_mut().interface = None;
        self.icon.set_text("\u{F092E}");
        set_class(&self.icon, "offline", true);
        self.title.set_text("No Active Network");
        self.subtitle.set_text("Connect Wi-Fi or wired Ethernet");
        if !self.testing.get() {
            self.gauge.set(0.0, false);
            self.down.set("0.00 Mbps", "0.00 MB/s");
            self.up.set("0.00 Mbps", "0.00 MB/s");
        }
    }

    fn show_interface(self: &Rc<Self>, name: String, wifi: bool) {
        set_class(&self.icon, "offline", false);
        self.icon.set_text(if wifi { "\u{F0928}" } else { "\u{F0200}" });
        let view = self.clone();
        glib::spawn_future_local(async move {
            let found = gio::spawn_blocking(move || describe(&name, wifi)).await;
            if let (Ok((title, subtitle)), true) = (found, view.handle.is_open()) {
                if view.session.borrow().interface.is_some() {
                    view.title.set_text(&title);
                    view.subtitle.set_text(&subtitle);
                }
            }
        });
    }

    fn measure_ping(self: &Rc<Self>) {
        if self.pinging.replace(true) {
            return;
        }
        let view = self.clone();
        glib::spawn_future_local(async move {
            let measured = gio::spawn_blocking(|| latency("1.1.1.1", Duration::from_millis(1200))).await;
            view.pinging.set(false);
            if let Ok(Some(ping)) = measured {
                view.session.borrow_mut().ping = Some(ping);
            }
        });
    }

    fn reset(&self) {
        let mut s = self.session.borrow_mut();
        s.peak = (0.0, 0.0);
        s.first = (s.last.0, s.last.1);
        self.chart.clear();
        self.show_peak(s.peak);
        self.set_status("Session stats reset", "");
    }

    // ---- speed test ----

    fn stop(&self) {
        if let Some(test) = self.running.take() {
            test.end();
        }
    }

    fn start(self: &Rc<Self>) {
        if self.session.borrow().interface.is_none() {
            return self.set_status("Cannot run speed test while offline", "error");
        }
        self.stop();
        let test = Arc::new(Test::default());
        self.running.replace(Some(test.clone()));
        self.testing.set(true);
        self.gauge.reset_scale();
        self.gauge.set(0.0, false);
        self.down.set("…", "testing");
        self.up.set("—", "queued");
        self.sync_buttons();
        self.set_status("Measuring latency…", "running");
        let view = self.clone();
        glib::spawn_future_local(async move {
            let outcome = view.run(&test).await;
            if test.stopped() || !view.handle.is_open() {
                return;
            }
            view.running.take();
            view.sync_buttons();
            match outcome {
                Ok(summary) => view.set_status(&summary, ""),
                Err(message) => view.set_status(&message, "error"),
            }
        });
    }

    async fn run(self: &Rc<Self>, test: &Arc<Test>) -> Result<String, String> {
        let probe = test.clone();
        let times = gio::spawn_blocking(move || {
            let mut times = Vec::new();
            for _ in 0..6 {
                if probe.stopped() {
                    break;
                }
                times.extend(latency(TEST_HOST, Duration::from_secs(2)));
                std::thread::sleep(Duration::from_millis(60));
            }
            times
        });
        let times = times.await.unwrap_or_default();
        if test.stopped() {
            return Err(String::new());
        }
        let best = times.iter().copied().reduce(f64::min);
        let ping = best.ok_or_else(|| format!("Network unreachable ({TEST_HOST})"))?;
        let jitter = times.iter().copied().fold(ping, f64::max) - ping;
        self.session.borrow_mut().ping = Some(ping);
        self.ping.set(&format!("{ping:.0} ms"), &format!("jitter {jitter:.1} ms"));

        self.set_status("Testing download speed…", "running");
        let down = self.measure(test, false, 6.5, 3).await;
        if test.stopped() {
            return Err(String::new());
        }
        let Some(down) = down else {
            let reason = test.error.lock().unwrap_or_else(|e| e.into_inner()).clone();
            return Err(format!("Download test failed ({})", if reason.is_empty() { "no response" } else { &reason }));
        };
        self.down.set(&mbps(down), &megabytes(down));
        self.up.set("…", "testing");

        self.set_status("Testing upload speed…", "running");
        let up = self.measure(test, true, 5.0, 2).await.unwrap_or(0.0);
        if !test.stopped() {
            self.up.set(&mbps(up), &megabytes(up));
            self.gauge.set(down, false);
        }
        Ok(format!("Complete · ↓ {} · ↑ {} · {ping:.0} ms", mbps(down), mbps(up)))
    }

    /// Transfer on several connections and report the settled speed in Mbps.
    async fn measure(self: &Rc<Self>, test: &Arc<Test>, up: bool, seconds: f64, workers: usize) -> Option<f64> {
        let started = Instant::now();
        let until = started + Duration::from_secs_f64(seconds);
        test.moved.store(0, Ordering::Relaxed);
        for _ in 0..workers {
            let test = test.clone();
            std::thread::spawn(move || if up { test.upload(until) } else { test.download(until) });
        }
        let (mut last, mut last_at, mut smooth, mut samples) = (0, started, 0.0, Vec::new());
        while Instant::now() < until {
            glib::timeout_future(Duration::from_millis(140)).await;
            if test.stopped() || !self.handle.is_open() {
                return None;
            }
            let (moved, now) = (test.moved.load(Ordering::Relaxed), Instant::now());
            let elapsed = now.duration_since(last_at).as_secs_f64().max(0.02);
            let speed = moved.saturating_sub(last) as f64 * 8.0 / elapsed / 1e6;
            (last, last_at) = (moved, now);
            smooth = if smooth == 0.0 { speed } else { smooth * 0.65 + speed * 0.35 };
            let ramp = if up { 0.5 } else { 0.6 };
            if now.duration_since(started).as_secs_f64() > ramp && speed > 0.0 {
                samples.push(speed);
            }
            self.show_progress(smooth, up);
        }
        test.end_transfers();
        let moved = test.moved.load(Ordering::Relaxed);
        if moved == 0 {
            return None;
        }
        settled_average(samples).or(Some(moved as f64 * 8.0 / seconds / 1e6))
    }

    fn show_progress(self: &Rc<Self>, speed: f64, up: bool) {
        self.gauge.set(speed, up);
        let mut s = self.session.borrow_mut();
        if up {
            self.up.set(&mbps(speed), &megabytes(speed));
            s.peak.1 = s.peak.1.max(speed);
        } else {
            self.down.set(&mbps(speed), &megabytes(speed));
            s.peak.0 = s.peak.0.max(speed);
        }
        self.show_peak(s.peak);
    }
}

fn card(grid: &gtk::Grid, column: i32, title: &str, value: &str, detail: &str, class: &str) -> Card {
    let frame = boxed(gtk::Orientation::Vertical, 1, &["ns-stat-card"]);
    let card = Card { value: label(value, &["ns-stat-value"], 0.0), detail: label(detail, &["ns-stat-sub"], 0.0) };
    if !class.is_empty() {
        set_class(&card.value, class, true);
    }
    for l in [&label(title, &["ns-stat-label"], 0.0), &card.value, &card.detail] {
        frame.pack_start(l, false, false, 0);
    }
    grid.attach(&frame, column, 0, 1, 1);
    card
}

fn button(text: &str, class: &str) -> gtk::Button {
    let button = gtk::Button::with_label(text);
    button.style_context().add_class(class);
    button
}

pub fn build(handle: Handle) -> Popup {
    use gtk::Orientation::{Horizontal, Vertical};
    use gtk_layer_shell::LayerShell;
    let window = ui::overlay("wifi-popup", "netspeed", KeyboardMode::Exclusive);
    window.style_context().add_class("wifi-popup");
    window.set_resizable(false);
    window.set_exclusive_zone(-1);
    let root = boxed(Vertical, 0, &["wifi-popup-panel", "netspeed-panel"]);
    root.set_halign(gtk::Align::End);
    root.set_valign(gtk::Align::Start);
    window.add(&root);

    let head = boxed(Horizontal, 8, &["ns-header"]);
    let icon = label("\u{F0525}", &["ns-conn-icon"], 0.0);
    head.pack_start(&icon, false, false, 0);
    let titles = boxed(Vertical, 1, &[]);
    let title = label("Detecting network…", &["ns-title"], 0.0);
    let subtitle = label("—", &["ns-subtitle"], 0.0);
    titles.pack_start(&title, false, false, 0);
    titles.pack_start(&subtitle, false, false, 0);
    head.pack_start(&titles, true, true, 0);
    let close = button("\u{F0156}", "ns-icon-btn");
    close.connect_clicked(move |_| ui::close_later(handle));
    head.pack_end(&close, false, false, 0);
    let pill = boxed(Horizontal, 2, &["ns-mode-pill"]);
    let (live, test) = (button("Live", "ns-mode-btn"), button("Speed Test", "ns-mode-btn"));
    pill.pack_start(&live, false, false, 0);
    pill.pack_start(&test, false, false, 0);
    head.pack_end(&pill, false, false, 4);
    root.pack_start(&head, false, false, 0);
    root.pack_start(&boxed(Horizontal, 0, &["ns-separator"]), false, false, 0);

    let gauge = Gauge::new();
    root.pack_start(&gauge.area, false, false, 0);
    let chart_card = boxed(Vertical, 4, &["ns-spark-card"]);
    let top = boxed(Horizontal, 0, &[]);
    top.pack_start(&label("LIVE TRAFFIC (↓ CYAN  ↑ INDIGO)", &["ns-spark-title"], 0.0), true, true, 0);
    let chart_peak = label("peak 0.00 Mbps", &["ns-spark-peak"], 1.0);
    top.pack_end(&chart_peak, false, false, 0);
    chart_card.pack_start(&top, false, false, 0);
    let chart = Sparkline::new();
    chart_card.pack_start(&chart.area, false, false, 0);
    root.pack_start(&chart_card, false, false, 0);

    let grid = gtk::Grid::new();
    grid.set_column_spacing(8);
    grid.set_column_homogeneous(true);
    let down = card(&grid, 0, "↓ DOWNLOAD", "0.00 Mbps", "0.00 MB/s", "dl");
    let up = card(&grid, 1, "↑ UPLOAD", "0.00 Mbps", "0.00 MB/s", "ul");
    let peak = card(&grid, 2, "\u{F04C5} PEAK", "0.00 Mbps", "↑ 0.00 Mbps", "");
    let ping = card(&grid, 3, "\u{F01DA} PING / DATA", "— ms", "↓ 0 B · ↑ 0 B", "ping");
    root.pack_start(&grid, false, false, 0);

    let foot = boxed(Horizontal, 8, &["ns-footer"]);
    let status = label(IDLE_STATUS, &["ns-status"], 0.0);
    foot.pack_start(&status, true, true, 0);
    let action = button("\u{F140B}  Run Speed Test", "ns-action-btn");
    foot.pack_end(&action, false, false, 0);
    root.pack_start(&foot, false, false, 0);
    let hint = "Space speed test   M live/test   R reset stats   Esc close";
    root.pack_start(&label(hint, &["ns-hint"], 0.5), false, false, 0);

    let auto = host::has_arg("--test");
    let view = Rc::new(View {
        handle,
        icon,
        title,
        subtitle,
        live: live.clone(),
        test: test.clone(),
        gauge,
        chart,
        chart_peak,
        down,
        up,
        peak,
        ping,
        status,
        action: action.clone(),
        testing: Cell::new(auto),
        running: RefCell::default(),
        session: RefCell::new(Session {
            interface: None,
            last: (0, 0, Instant::now()),
            first: (0, 0),
            peak: (0.0, 0.0),
            ping: None,
            ticks: 0,
        }),
        pinging: Cell::new(false),
    });
    let v = view.clone();
    live.connect_clicked(move |_| v.set_mode(false));
    let v = view.clone();
    test.connect_clicked(move |_| v.set_mode(true));
    let v = view.clone();
    action.connect_clicked(move |_| v.toggle());
    ui::close_on_outside_click(&window, &root, handle);
    let v = view.clone();
    window.connect_key_press_event(move |_, event| {
        match event.keyval().to_lower() {
            key::Escape => ui::close_later(handle),
            key::space | key::t => v.toggle(),
            key::m => v.set_mode(!v.testing.get()),
            key::r => v.reset(),
            _ => return glib::Propagation::Proceed,
        }
        glib::Propagation::Stop
    });
    view.sync_buttons();
    view.sample();
    let v = view.clone();
    let poll = glib::timeout_add_local(Duration::from_millis(500), move || {
        v.sample();
        glib::ControlFlow::Continue
    });
    if auto {
        let v = view.clone();
        glib::timeout_add_local_once(Duration::from_millis(80), move || {
            if v.handle.is_open() && !v.is_running() {
                v.start();
            }
        });
    }

    let (shown, panel) = (window.clone(), root.clone());
    Popup {
        window,
        show: Box::new(move || motion::show_at_button(&shown, &panel, "netspeed", 48, 10)),
        cleanup: Box::new(move || {
            poll.remove();
            view.stop();
            if let Some(tick) = view.gauge.tick.take() {
                tick.remove();
            }
        }),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dial_positions() {
        assert_eq!(fraction(0.0, &SCALE_100), 0.0);
        assert_eq!(fraction(1.0, &SCALE_100), 0.125);
        assert!((fraction(3.0, &SCALE_100) - 0.1875).abs() < 1e-9);
        assert_eq!(fraction(5000.0, &SCALE_1000), 1.0);
        assert_eq!(gradient(&DOWN_COLORS, 2.0), DOWN_COLORS[3].1);
    }

    #[test]
    fn picks_the_preferred_default_route() {
        let table = "Iface\tDestination\tGateway\tFlags\tRefCnt\tUse\tMetric\tMask\n\
                     wlo1\t00000000\t0101A8C0\t0003\t0\t0\t600\t0\neth0\t00000000\t0101A8C0\t0003\t0\t0\t100\t0\n\
                     eth0\t0000A8C0\t00000000\t0001\t0\t0\t100\t0\n";
        assert_eq!(default_routes(table), ["eth0", "wlo1"]);
    }

    #[test]
    fn figures() {
        assert_eq!([mbps(99.994), mbps(100.0)], ["99.99 Mbps", "100.0 Mbps"]);
        assert_eq!([bytes(12), bytes(1536), bytes(3 << 40)], ["12 B", "1.5 KB", "3.0 TB"]);
        assert_eq!(settled_average(vec![1.0, 10.0, 10.0, 10.0, 10.0]), Some(10.0));
        assert_eq!(settled_average(vec![]), None);
    }
}
