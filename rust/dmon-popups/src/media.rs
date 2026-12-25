//! Media player card for any MPRIS player.
use crate::host::{Handle, Popup};
use crate::symbols;
use crate::theme::{rgb, tokens};
use crate::ui::{self, boxed, label};
use crate::{motion, util};
use gtk::gdk::{keys::constants as key, prelude::GdkContextExt};
use gtk::gdk_pixbuf::{prelude::PixbufLoaderExt, Colorspace, Pixbuf, PixbufLoader};
use gtk::gio;
use gtk::glib::{self, ToVariant, Variant};
use gtk::pango;
use gtk::prelude::*;
use gtk_layer_shell::KeyboardMode;
use std::cell::{Cell, RefCell};
use std::collections::{BTreeMap, HashMap};
use std::rc::Rc;
use std::io::{BufRead, BufReader, Write};
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

const BAR_HEIGHT: i32 = 34 + 8 + 6;
const GAP: i32 = 10;
const PREFIX: &str = "org.mpris.MediaPlayer2.";
const COVER_HOSTS: [&str; 3] = ["i.scdn.co", "i.ytimg.com", "image-cdn-ak.spotifycdn.com"];
const COVER_LIMIT: usize = 2_000_000;

type Props = HashMap<String, Variant>;

#[derive(Clone, Debug, PartialEq, Default)]
pub(crate) struct Player {
    pub(crate) instance: String,
    pub(crate) players: Vec<String>,
    pub(crate) status: String,
    pub(crate) title: String,
    pub(crate) artist: String,
    pub(crate) album: String,
    pub(crate) name: String,
    pub(crate) art_url: String,
    pub(crate) position: Option<f64>,
    pub(crate) length: Option<f64>,
    pub(crate) volume: Option<f64>,
    pub(crate) can_play: bool,
    pub(crate) can_next: bool,
    pub(crate) can_previous: bool,
    pub(crate) can_seek: bool,
}

impl Player {
    pub(crate) fn playing(&self) -> bool {
        self.status == "Playing"
    }
}

fn format_time(seconds: f64) -> String {
    let s = seconds.max(0.0) as u64;
    let (h, m, s) = (s / 3600, s / 60 % 60, s % 60);
    if h > 0 { format!("{h}:{m:02}:{s:02}") } else { format!("{m}:{s:02}") }
}

fn player_name(instance: &str) -> String {
    let name = instance.split('.').next().unwrap_or("");
    match name {
        "vlc" => return "VLC".into(),
        "mpv" => return "mpv".into(),
        "plasma-browser-integration" => return "Browser".into(),
        _ => {}
    }
    let mut start = true;
    name.chars()
        .map(|c| {
            let out = if start { c.to_ascii_uppercase() } else { c.to_ascii_lowercase() };
            start = !c.is_alphabetic();
            out
        })
        .collect()
}

/// Players disagree about the integer type of positions and lengths.
fn number(value: Option<&Variant>) -> Option<f64> {
    let v = value?;
    v.get::<i64>()
        .map(|n| n as f64)
        .or_else(|| v.get::<u64>().map(|n| n as f64))
        .or_else(|| v.get::<i32>().map(f64::from))
        .or_else(|| v.get::<u32>().map(f64::from))
        .or_else(|| v.get::<f64>())
}

fn select(players: &BTreeMap<String, Props>, preferred: Option<&str>) -> Option<Player> {
    let status = |p: &Props| p.get("PlaybackStatus").and_then(|v| v.str()).unwrap_or("Stopped").to_string();
    let (instance, props) = preferred
        .and_then(|p| players.get_key_value(p))
        .or_else(|| players.iter().find(|(_, p)| status(p) == "Playing"))
        .or_else(|| players.iter().next())?;
    let metadata: Props = props.get("Metadata").and_then(|m| m.get()).unwrap_or_default();
    let text = |k: &str| metadata.get(k).and_then(|v| v.str()).unwrap_or("").to_string();
    let flag = |k: &str| props.get(k).and_then(|v| v.get()).unwrap_or(false);
    let artists: Vec<String> = metadata.get("xesam:artist").and_then(|v| v.get()).unwrap_or_default();
    let (name, status, title) = (player_name(instance), status(props), text("xesam:title"));
    Some(Player {
        instance: instance.clone(),
        players: players.keys().cloned().collect(),
        title: if title.is_empty() { "Unknown track".into() } else { title },
        artist: if artists.is_empty() { name.clone() } else { artists.join(", ") },
        album: text("xesam:album"),
        name,
        art_url: text("mpris:artUrl"),
        position: number(props.get("Position")).map(|n| n / 1e6),
        length: number(metadata.get("mpris:length")).map(|n| n / 1e6),
        volume: number(props.get("Volume")),
        can_play: flag(if status == "Playing" { "CanPause" } else { "CanPlay" }),
        can_next: flag("CanGoNext"),
        can_previous: flag("CanGoPrevious"),
        can_seek: flag("CanSeek"),
        status,
    })
}

/// Runs off the UI thread: a hung player must not freeze the popup.
pub(crate) fn query(preferred: Option<String>) -> Option<Player> {
    let bus = gio::bus_get_sync(gio::BusType::Session, gio::Cancellable::NONE).ok()?;
    let call = |name: &str, path: &str, iface: &str, method: &str, args: Option<&Variant>, timeout| {
        let flags = gio::DBusCallFlags::NO_AUTO_START;
        bus.call_sync(Some(name), path, iface, method, args, None, flags, timeout, gio::Cancellable::NONE).ok()
    };
    let dbus = "org.freedesktop.DBus";
    let names: Vec<String> = call(dbus, "/org/freedesktop/DBus", dbus, "ListNames", None, 600)?.child_value(0).get()?;
    let args = ("org.mpris.MediaPlayer2.Player",).to_variant();
    let players = names
        .iter()
        .filter_map(|name| {
            let instance = name.strip_prefix(PREFIX)?;
            let path = "/org/mpris/MediaPlayer2";
            let reply = call(name, path, "org.freedesktop.DBus.Properties", "GetAll", Some(&args), 350)?;
            Some((instance.to_string(), reply.child_value(0).get()?))
        })
        .collect();
    select(&players, preferred.as_deref())
}

/// Decoded pixels: unlike a Pixbuf these may cross threads.
struct Cover {
    pixels: glib::Bytes,
    alpha: bool,
    width: i32,
    height: i32,
    stride: i32,
}

/// Local files, or https from the known cover hosts only.
fn cover_is_allowed(url: &str) -> bool {
    let Some(rest) = url.strip_prefix("https://") else { return false };
    // the whole authority must match: no user info, no other port
    let authority = rest.split(['/', '?', '#']).next().unwrap_or("");
    let host = authority.strip_suffix(":443").unwrap_or(authority);
    COVER_HOSTS.iter().any(|h| h.eq_ignore_ascii_case(host))
}

/// Decode enough pixels to fill the square after cropping, including on HiDPI.
fn cover_decode_size(width: i32, height: i32, size: i32) -> (i32, i32) {
    let short_edge = f64::from(width.min(height).max(1));
    let long_edge = f64::from(width.max(height).max(1));
    let scale = (f64::from(size) / short_edge)
        .min(4.0 * f64::from(size) / long_edge)
        .min(1.0);
    let scaled = |edge| (f64::from(edge) * scale).round().max(1.0) as i32;
    (scaled(width), scaled(height))
}

fn read_cover(url: &str, size: i32) -> Option<Cover> {
    let pixbuf = if url.starts_with("file:") {
        let (path, host) = glib::filename_from_uri(url).ok()?;
        if host.is_some_and(|h| h != "localhost") || !path.is_file() {
            return None;
        }
        let (_, width, height) = Pixbuf::file_info(&path)?;
        let (width, height) = cover_decode_size(width, height, size);
        Pixbuf::from_file_at_scale(path, width, height, false).ok()?
    } else if cover_is_allowed(url) {
        // curl follows no redirects unless asked to
        let out = std::process::Command::new("curl")
            .args(["-q", "-sf", "--max-time", "3", "--proto", "=https", "--max-filesize", &COVER_LIMIT.to_string(), "--", url])
            .stderr(std::process::Stdio::null())
            .output()
            .ok()?;
        if !out.status.success() || out.stdout.len() > COVER_LIMIT {
            return None;
        }
        let loader = PixbufLoader::new();
        loader.connect_size_prepared(move |loader, width, height| {
            let (width, height) = cover_decode_size(width, height, size);
            loader.set_size(width, height);
        });
        let written = loader.write(&out.stdout);
        let closed = loader.close();
        written.ok()?;
        closed.ok()?;
        loader.pixbuf()?
    } else {
        return None;
    };
    Some(Cover {
        pixels: pixbuf.read_pixel_bytes(),
        alpha: pixbuf.has_alpha(),
        width: pixbuf.width(),
        height: pixbuf.height(),
        stride: pixbuf.rowstride(),
    })
}

/// Rounded cover art, or a waveform in the theme's accent.
pub(crate) struct Art {
    size: i32,
    pub(crate) area: gtk::DrawingArea,
    pixbuf: RefCell<Option<Pixbuf>>,
    cover_request: RefCell<(String, i32)>,
    playing: Cell<bool>,
    phase: Cell<f64>,
    accent: Cell<(f64, f64, f64)>,
}

impl Art {
    pub(crate) fn new(size: i32) -> Rc<Self> {
        let art = Rc::new(Self {
            size,
            area: gtk::DrawingArea::new(),
            pixbuf: RefCell::default(),
            cover_request: RefCell::default(),
            playing: Cell::new(false),
            phase: Cell::new(0.0),
            accent: Cell::new(rgb(&tokens(), "accent")),
        });
        art.area.set_size_request(size, size);
        let weak = Rc::downgrade(&art);
        art.area.connect_draw(move |_, cr| {
            if let Some(art) = weak.upgrade() {
                let _ = art.draw(cr);
            }
            glib::Propagation::Proceed
        });
        art
    }

    pub(crate) fn set_state(self: &Rc<Self>, url: &str, playing: bool) {
        let playing_changed = self.playing.replace(playing) != playing;
        let size = self.size * self.area.scale_factor();
        let reload = {
            let request = self.cover_request.borrow();
            request.0 != url || request.1 != size
        };
        if reload {
            let (previous, _) = self.cover_request.replace((url.to_owned(), size));
            if previous != url {
                self.pixbuf.replace(None);
            }
            if !url.is_empty() {
                let (weak, url) = (Rc::downgrade(self), url.to_owned());
                glib::spawn_future_local(async move {
                    let wanted = url.clone();
                    let cover = gio::spawn_blocking(move || read_cover(&wanted, size)).await.ok().flatten();
                    let Some(art) = weak.upgrade() else { return };
                    if *art.cover_request.borrow() != (url, size) {
                        return;
                    }
                    if let Some(c) = cover {
                        let pixbuf = Pixbuf::from_bytes(
                            &c.pixels, Colorspace::Rgb, c.alpha, 8, c.width, c.height, c.stride,
                        );
                        art.pixbuf.replace(Some(pixbuf));
                        art.area.queue_draw();
                    }
                });
            }
        }
        if reload || playing_changed {
            self.area.queue_draw();
        }
    }

    /// The theme changed while the picture stays on screen.
    pub(crate) fn recolor(&self, colors: &BTreeMap<String, String>) {
        self.accent.set(rgb(colors, "accent"));
        self.area.queue_draw();
    }

    pub(crate) fn step(&self) {
        if self.playing.get() && self.pixbuf.borrow().is_none() {
            self.phase.set(self.phase.get() + 0.15);
            self.area.queue_draw();
        }
    }

    fn draw(&self, cr: &gtk::cairo::Context) -> Result<(), gtk::cairo::Error> {
        use std::f64::consts::PI;
        let (w, r) = (self.size as f64, if self.size == 44 { 10.0 } else { 14.0 });
        cr.new_sub_path();
        cr.arc(w - r, r, r, -PI / 2.0, 0.0);
        cr.arc(w - r, w - r, r, 0.0, PI / 2.0);
        cr.arc(r, w - r, r, PI / 2.0, PI);
        cr.arc(r, r, r, PI, 3.0 * PI / 2.0);
        cr.close_path();
        cr.clip();
        if let Some(pixbuf) = self.pixbuf.borrow().as_ref() {
            let (pw, ph) = (pixbuf.width() as f64, pixbuf.height() as f64);
            let scale = (w / pw).max(w / ph);
            cr.scale(scale, scale);
            cr.set_source_pixbuf(pixbuf, (w / scale - pw) / 2.0, (w / scale - ph) / 2.0);
            return cr.paint();
        }
        let (red, green, blue) = self.accent.get();
        let playing = self.playing.get();
        cr.set_source_rgba(red, green, blue, 0.11);
        cr.paint()?;
        let bar = w * 0.075;
        let x0 = (w - 9.0 * bar) / 2.0;
        cr.set_source_rgba(red, green, blue, if playing { 0.95 } else { 0.45 });
        for i in 0..5 {
            let i = i as f64;
            let amp = if playing { 0.35 + 0.55 * (self.phase.get() + i * 0.85).sin().abs() } else { 0.22 };
            let height = (w * 0.13).max(w * 0.55 * amp);
            cr.rectangle(x0 + i * 2.0 * bar, (w - height) / 2.0, bar, height);
            cr.fill()?;
        }
        Ok(())
    }
}

const VIS_BARS: usize = 42;

/// Live `cava` feed for the music popup visualizer (runs only while the popup is open).
struct CavaFeed {
    bars: Arc<Mutex<[f64; VIS_BARS]>>,
    child: RefCell<Option<Child>>,
    active: Arc<std::sync::atomic::AtomicBool>,
}

impl CavaFeed {
    fn new() -> Self {
        Self {
            bars: Arc::new(Mutex::new([0.0; VIS_BARS])),
            child: RefCell::new(None),
            active: Arc::new(std::sync::atomic::AtomicBool::new(false)),
        }
    }

    fn start(&self) {
        if self.child.borrow().is_some() {
            return;
        }
        let cfg = format!(
            "[general]\nbars = {VIS_BARS}\nframerate = 30\nautosens = 1\n\
             [input]\nmethod = pulse\nsource = auto\n\
             [output]\nmethod = raw\nraw_target = /dev/stdout\ndata_format = ascii\n\
             ascii_max_range = 100\nbar_delimiter = 59\n\
             [smoothing]\nintegral = 65\nmonstercat = 1\ngravity = 110\n"
        );
        let cfg_path = util::runtime_dir().join("dmon-media-cava.conf");
        if let Ok(mut f) = std::fs::File::create(&cfg_path) {
            let _ = f.write_all(cfg.as_bytes());
        } else {
            return;
        }
        let mut child = match Command::new("cava")
            .args(["-p", &cfg_path.to_string_lossy()])
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
        {
            Ok(c) => c,
            Err(_) => return,
        };
        let Some(stdout) = child.stdout.take() else {
            let _ = child.kill();
            return;
        };
        self.active.store(true, std::sync::atomic::Ordering::Relaxed);
        let bars = self.bars.clone();
        let active = self.active.clone();
        thread::spawn(move || {
            let reader = BufReader::new(stdout);
            for line in reader.lines().map_while(Result::ok) {
                if !active.load(std::sync::atomic::Ordering::Relaxed) {
                    break;
                }
                let mut next = [0.0f64; VIS_BARS];
                for (i, part) in line.split(';').take(VIS_BARS).enumerate() {
                    if let Ok(v) = part.trim().parse::<f64>() {
                        next[i] = (v / 100.0).clamp(0.0, 1.0);
                    }
                }
                if let Ok(mut guard) = bars.lock() {
                    *guard = next;
                }
            }
        });
        self.child.replace(Some(child));
    }

    fn stop(&self) {
        self.active.store(false, std::sync::atomic::Ordering::Relaxed);
        if let Some(mut child) = self.child.take() {
            let _ = child.kill();
            let _ = child.wait();
        }
    }

    fn snapshot(&self) -> Option<[f64; VIS_BARS]> {
        if self.child.borrow().is_none() {
            return None;
        }
        self.bars.lock().ok().map(|g| *g)
    }
}

impl Drop for CavaFeed {
    fn drop(&mut self) {
        self.stop();
    }
}

/// Bar-style equalizer visualizer drawn directly on top of the playback progress line.
struct WaveProgress {
    area: gtk::DrawingArea,
    fraction: Cell<f64>,
    playing: Cell<bool>,
    phase: Cell<f64>,
    bars: RefCell<[f64; VIS_BARS]>,
    peaks: RefCell<[f64; VIS_BARS]>,
    cava: CavaFeed,
    accent: (f64, f64, f64),
    fg: (f64, f64, f64),
    overlay: (f64, f64, f64),
}

impl WaveProgress {
    fn new() -> Rc<Self> {
        let colors = tokens();
        let wave = Rc::new(Self {
            area: gtk::DrawingArea::new(),
            fraction: Cell::new(0.0),
            playing: Cell::new(false),
            phase: Cell::new(0.0),
            bars: RefCell::new([0.0; VIS_BARS]),
            peaks: RefCell::new([0.0; VIS_BARS]),
            cava: CavaFeed::new(),
            accent: rgb(&colors, "accent"),
            fg: rgb(&colors, "fg"),
            overlay: rgb(&colors, "overlay"),
        });
        wave.area.set_size_request(-1, 46);
        wave.area.set_hexpand(true);
        let weak = Rc::downgrade(&wave);
        wave.area.connect_draw(move |_, cr| {
            if let Some(wave) = weak.upgrade() {
                let _ = wave.draw(cr);
            }
            glib::Propagation::Proceed
        });
        wave
    }

    fn start_audio(&self) {
        self.cava.start();
    }

    fn stop_audio(&self) {
        self.cava.stop();
    }

    fn set_state(&self, fraction: f64, playing: bool) {
        let f = fraction.clamp(0.0, 1.0);
        let changed = (self.fraction.get() - f).abs() > 0.0005 || self.playing.get() != playing;
        self.fraction.set(f);
        self.playing.set(playing);
        if playing {
            self.cava.start();
        }
        if changed {
            self.area.queue_draw();
        }
    }

    fn step(&self) {
        let playing = self.playing.get();
        let mut bars = self.bars.borrow_mut();
        let mut peaks = self.peaks.borrow_mut();
        let mut moving = false;

        if playing {
            let phase = (self.phase.get() + 0.18) % (std::f64::consts::TAU * 100.0);
            self.phase.set(phase);
            let live = self.cava.snapshot();
            let has_signal = live.as_ref().is_some_and(|arr| arr.iter().any(|&v| v > 0.01));
            for i in 0..VIS_BARS {
                let target = if has_signal {
                    live.unwrap()[i]
                } else {
                    // Subtle idle wave fallback before cava emits audio energy.
                    let x = i as f64;
                    (0.22 + 0.20 * (x * 0.42 - phase).sin().abs() + 0.10 * (x * 0.9 + phase * 0.7).cos().abs()).clamp(0.05, 0.75)
                };
                bars[i] += (target - bars[i]) * if target > bars[i] { 0.55 } else { 0.24 };
                if bars[i] > peaks[i] {
                    peaks[i] = bars[i];
                } else {
                    peaks[i] = (peaks[i] - 0.018).max(bars[i]);
                }
            }
            moving = true;
        } else {
            for i in 0..VIS_BARS {
                bars[i] *= 0.80;
                peaks[i] *= 0.82;
                if bars[i] > 0.01 || peaks[i] > 0.01 {
                    moving = true;
                } else {
                    bars[i] = 0.0;
                    peaks[i] = 0.0;
                }
            }
        }
        if moving {
            self.area.queue_draw();
        }
    }

    fn draw(&self, cr: &gtk::cairo::Context) -> Result<(), gtk::cairo::Error> {
        use std::f64::consts::{PI, TAU};
        let w = self.area.allocated_width() as f64;
        let h = self.area.allocated_height() as f64;
        if w <= 12.0 || h <= 0.0 {
            return Ok(());
        }
        let knob_r = 5.5;
        let pad = 6.0;
        let span = (w - 2.0 * pad).max(1.0);
        let track_y = h - 8.0;
        let knob_x = pad + self.fraction.get().clamp(0.0, 1.0) * span;

        // Equalizer bars sitting right on top of the progress line.
        let bars_bottom = track_y - 6.0;
        let bars_max_h = (bars_bottom - 2.0).max(8.0);
        let step = span / VIS_BARS as f64;
        let bar_w = (step * 0.52).clamp(2.0, 4.2);
        let bars = self.bars.borrow();
        let peaks = self.peaks.borrow();
        let (ar, ag, ab) = self.accent;
        let (or, og, ob) = self.overlay;

        for i in 0..VIS_BARS {
            let cx = pad + (i as f64 + 0.5) * step;
            let x = cx - bar_w / 2.0;
            let played = cx <= knob_x;
            let val = bars[i].clamp(0.0, 1.0);
            let peak = peaks[i].clamp(0.0, 1.0);
            let bh = (2.5 + val * (bars_max_h - 2.5)).min(bars_max_h);
            let y = bars_bottom - bh;
            let r = (bar_w / 2.0).min(1.4);

            // Subtle peak/tail bar (matches Hertix's visualizer look).
            if peak > val + 0.03 {
                let ph = (2.5 + peak * (bars_max_h - 2.5)).min(bars_max_h);
                let py = bars_bottom - ph;
                let tail_h = (y - py).max(0.0);
                if tail_h > 0.5 {
                    if played {
                        cr.set_source_rgba(ar, ag, ab, 0.28);
                    } else {
                        cr.set_source_rgba(or, og, ob, 0.10);
                    }
                    cr.rectangle(x, py, bar_w, tail_h);
                    cr.fill()?;
                }
            }

            // Main solid bar with rounded top.
            if played {
                cr.set_source_rgba(ar, ag, ab, 0.92);
            } else {
                cr.set_source_rgba(or, og, ob, 0.22);
            }
            cr.new_sub_path();
            cr.arc(x + r, y + r, r, PI, 1.5 * PI);
            cr.arc(x + bar_w - r, y + r, r, 1.5 * PI, TAU);
            cr.line_to(x + bar_w, bars_bottom);
            cr.line_to(x, bars_bottom);
            cr.close_path();
            cr.fill()?;
        }

        // Progress baseline track.
        cr.set_line_width(3.4);
        cr.set_line_cap(gtk::cairo::LineCap::Round);
        if knob_x < w - pad {
            cr.set_source_rgba(or, og, ob, 0.16);
            cr.move_to(knob_x, track_y);
            cr.line_to(w - pad, track_y);
            cr.stroke()?;
        }
        if knob_x > pad {
            cr.set_source_rgba(ar, ag, ab, 1.0);
            cr.move_to(pad, track_y);
            cr.line_to(knob_x, track_y);
            cr.stroke()?;
        }

        // Thumb knob.
        let (fr, fg, fb) = self.fg;
        cr.set_source_rgba(fr, fg, fb, 1.0);
        cr.arc(knob_x, track_y, knob_r, 0.0, TAU);
        cr.fill()?;
        Ok(())
    }
}

/// The player card, the same in its own popup and docked in the notification
/// centre, where it has its own frame and disappears while nothing plays.
pub struct Island {
    handle: Handle,
    pub widget: gtk::Box,
    docked: bool,
    on_visibility: Box<dyn Fn(bool)>,
    timers: RefCell<Vec<glib::SourceId>>,
    state: RefCell<Option<Player>>,
    observed: Cell<Instant>,
    seeking: Cell<bool>,
    querying: Cell<bool>,
    preferred: RefCell<Option<String>>,
    sources: RefCell<Vec<String>>,
    art: Rc<Art>,
    wave: Rc<WaveProgress>,
    kicker: gtk::Box,
    dot: gtk::Label,
    player: gtk::Label,
    title: gtk::Label,
    artist: gtk::Label,
    previous: gtk::Button,
    play: gtk::Button,
    next: gtk::Button,
    focus: gtk::Button,
    progress: gtk::Box,
    scale: gtk::Scale,
    elapsed: gtk::Label,
    total: gtk::Label,
    source: gtk::MenuButton,
    volume: gtk::VolumeButton,
    volume_handler: RefCell<Option<glib::SignalHandlerId>>,
    volume_pending: RefCell<Option<glib::SourceId>>,
    colors: BTreeMap<String, String>,
}

fn name_widget(widget: &impl IsA<gtk::Widget>, name: &str) {
    widget.set_tooltip_text(Some(name));
    if let Some(accessible) = widget.accessible() {
        accessible.set_property("accessible-name", name);
    }
}

fn hex_color(colors: &BTreeMap<String, String>, key: &str, fallback: &str) -> String {
    colors.get(key).cloned().unwrap_or_else(|| fallback.to_owned())
}

fn svg_image(body: &str, size: i32, scale: i32) -> gtk::Image {
    let svg = format!(
        "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"24\" height=\"24\" viewBox=\"0 0 24 24\">{body}</svg>"
    );
    gtk::Image::from_surface(symbols::svg_surface(&svg, size, scale).as_ref())
}

fn icon_image(kind: &str, size: i32, colors: &BTreeMap<String, String>, scale: i32) -> gtk::Image {
    let fg = hex_color(colors, "fg2", "#A4ADB8");
    let on = hex_color(colors, "on_accent", "#0B1003");
    let body = match kind {
        "prev" => format!(
            "<path d=\"M18 6v12l-9-6 9-6Z\" fill=\"{fg}\" stroke=\"{fg}\" stroke-width=\"1.6\" stroke-linejoin=\"round\"/>\
             <path d=\"M6 6v12\" fill=\"none\" stroke=\"{fg}\" stroke-width=\"2\" stroke-linecap=\"round\"/>"
        ),
        "next" => format!(
            "<path d=\"M6 6v12l9-6-9-6Z\" fill=\"{fg}\" stroke=\"{fg}\" stroke-width=\"1.6\" stroke-linejoin=\"round\"/>\
             <path d=\"M18 6v12\" fill=\"none\" stroke=\"{fg}\" stroke-width=\"2\" stroke-linecap=\"round\"/>"
        ),
        "play" => format!(
            "<path d=\"M8 5.5v13l10.5-6.5L8 5.5Z\" fill=\"{on}\" stroke=\"{on}\" stroke-width=\"1.8\" stroke-linejoin=\"round\"/>"
        ),
        "pause" => format!(
            "<rect x=\"6.5\" y=\"5\" width=\"4\" height=\"14\" rx=\"1.6\" fill=\"{on}\"/>\
             <rect x=\"13.5\" y=\"5\" width=\"4\" height=\"14\" rx=\"1.6\" fill=\"{on}\"/>"
        ),
        "focus" => format!(
            "<path d=\"M14 4h6v6M10 14L20 4M19 13v5a2 2 0 0 1-2 2H6a2 2 0 0 1-2-2V7a2 2 0 0 1 2-2h5\" \
             fill=\"none\" stroke=\"{fg}\" stroke-width=\"1.8\" stroke-linecap=\"round\" stroke-linejoin=\"round\"/>"
        ),
        "sources" => format!(
            "<path d=\"M4 7h12M4 12h12M4 17h8M17 15l3 2-3 2\" \
             fill=\"none\" stroke=\"{fg}\" stroke-width=\"1.8\" stroke-linecap=\"round\" stroke-linejoin=\"round\"/>"
        ),
        _ => return gtk::Image::new(),
    };
    svg_image(&body, size, scale)
}

fn volume_icon_image(level: f64, colors: &BTreeMap<String, String>, scale: i32) -> gtk::Image {
    let name = if level <= 0.001 {
        "audio-volume-muted-symbolic"
    } else if level < 0.34 {
        "audio-volume-low-symbolic"
    } else if level < 0.67 {
        "audio-volume-medium-symbolic"
    } else {
        "audio-volume-high-symbolic"
    };
    let fg = hex_color(colors, "fg2", "#A4ADB8");
    let surface = symbols::volume_svg(name, &fg).and_then(|svg| symbols::svg_surface(&svg, 18, scale));
    gtk::Image::from_surface(surface.as_ref())
}

fn set_button_icon(button: &gtk::Button, kind: &str, size: i32, colors: &BTreeMap<String, String>) {
    let img = icon_image(kind, size, colors, button.scale_factor());
    img.show();
    button.set_image(Some(&img));
    button.set_always_show_image(true);
}

fn control_icon(kind: &str, size: i32, tip: &str, classes: &[&str], colors: &BTreeMap<String, String>) -> gtk::Button {
    let button = gtk::Button::new();
    button.set_relief(gtk::ReliefStyle::None);
    button.set_halign(gtk::Align::Center);
    button.set_valign(gtk::Align::Center);
    let dim = if classes.contains(&"media-play-btn") { 48 } else { 36 };
    button.set_size_request(dim, dim);
    set_button_icon(&button, kind, size, colors);
    name_widget(&button, tip);
    for class in classes {
        button.style_context().add_class(class);
    }
    button
}

pub(crate) fn run_playerctl(instance: &str, args: &[&str]) {
    let mut command = vec!["playerctl", "-p", instance];
    command.extend_from_slice(args);
    ui::spawn(&command);
}

impl Island {
    fn instance(&self) -> Option<String> {
        self.state.borrow().as_ref().map(|s| s.instance.clone())
    }

    fn playerctl(&self, args: &[&str]) {
        if let Some(instance) = self.instance() {
            run_playerctl(&instance, args);
        }
    }

    fn refresh_in(self: &Rc<Self>, ms: u64) {
        let view = self.clone();
        glib::timeout_add_local_once(Duration::from_millis(ms), move || view.refresh());
    }

    pub fn act(self: &Rc<Self>, command: &str) {
        let allowed = self.state.borrow().as_ref().is_some_and(|s| command != "play-pause" || s.can_play);
        if allowed {
            self.playerctl(&[command]);
            self.refresh_in(160);
        }
    }

    /// Hertix's TUI runs one mpv per song: its queue is driven by signals.
    fn hertix_pid(&self) -> Option<i32> {
        if self.instance()?.split('.').next() != Some("mpv") {
            return None;
        }
        let pid: i32 = util::read_trim(util::runtime_dir().join("hertix-tui.pid")).parse().ok().filter(|p| *p > 1)?;
        let cmdline = std::fs::read(format!("/proc/{pid}/cmdline")).ok()?;
        String::from_utf8_lossy(&cmdline).to_lowercase().contains("hertix").then_some(pid)
    }

    fn navigate(self: &Rc<Self>, forward: bool) {
        if let Some(pid) = self.hertix_pid() {
            let signal = if forward { libc::SIGUSR1 } else { libc::SIGUSR2 };
            // SAFETY: signalling a process verified to be Hertix.
            if unsafe { libc::kill(pid, signal) } == 0 {
                self.refresh_in(250);
                return;
            }
        }
        self.act(if forward { "next" } else { "previous" });
    }

    fn commit_seek(&self, seconds: f64) {
        let target = {
            let mut state = self.state.borrow_mut();
            let Some(s) = state.as_mut().filter(|s| s.can_seek) else { return };
            let Some(length) = s.length.filter(|l| *l > 0.0) else { return };
            let target = seconds.clamp(0.0, length);
            s.position = Some(target);
            target
        };
        self.observed.set(Instant::now());
        self.playerctl(&["position", &format!("{target:.2}")]);
    }

    pub fn seek_by(&self, delta: f64) {
        if self.progress.is_visible() {
            self.commit_seek(self.scale.value() + delta);
        }
    }

    pub fn tick(&self) {
        self.art.step();
        self.wave.step();
        if self.seeking.get() || !self.progress.is_visible() {
            return;
        }
        if let Some(Player { status, position: Some(position), length: Some(length), .. }) = self.state.borrow().as_ref() {
            if status == "Playing" {
                let now = length.min(position + self.observed.get().elapsed().as_secs_f64());
                self.scale.set_value(now);
                self.elapsed.set_text(&format_time(now));
                self.wave.set_state(now / length, true);
            }
        }
    }

    pub fn refresh(self: &Rc<Self>) {
        if !self.handle.is_open() || self.querying.replace(true) {
            return;
        }
        let view = self.clone();
        glib::spawn_future_local(async move {
            let preferred = view.preferred.borrow().clone();
            let asked = preferred.clone();
            let state = gio::spawn_blocking(move || query(asked)).await.ok().flatten();
            view.querying.set(false);
            if !view.handle.is_open() {
                return;
            }
            if *view.preferred.borrow() == preferred {
                view.show(state);
            } else {
                view.refresh();
            }
        });
    }

    fn change_volume(self: &Rc<Self>, volume: f64) {
        if let Some(id) = self.volume_pending.take() {
            id.remove();
        }
        let (view, instance) = (self.clone(), self.instance());
        let id = glib::timeout_add_local_once(Duration::from_millis(100), move || {
            view.volume_pending.take();
            if instance.is_some() && instance == view.instance() {
                view.playerctl(&["volume", &format!("{volume:.2}")]);
            }
        });
        self.volume_pending.replace(Some(id));
    }

    fn update_sources(self: &Rc<Self>, sources: &[String]) {
        if *self.sources.borrow() == sources {
            return;
        }
        self.sources.replace(sources.to_vec());
        self.source.set_visible(sources.len() > 1);
        if sources.len() < 2 {
            return;
        }
        let popover = gtk::Popover::new(Some(&self.source));
        popover.style_context().add_class("media-sources");
        let items = boxed(gtk::Orientation::Vertical, 2, &[]);
        items.set_margin(6);
        for instance in sources {
            let mut name = player_name(instance);
            if sources.iter().filter(|other| player_name(other) == name).count() > 1 {
                name = instance.clone();
            }
            let item = gtk::Button::with_label(&name);
            item.set_relief(gtk::ReliefStyle::None);
            item.set_halign(gtk::Align::Fill);
            let (view, popover, instance) = (Rc::downgrade(self), popover.downgrade(), instance.clone());
            item.connect_clicked(move |_| {
                if let Some(popover) = popover.upgrade() {
                    popover.popdown();
                }
                if let Some(view) = view.upgrade() {
                    view.preferred.replace(Some(instance.clone()));
                    view.refresh();
                }
            });
            items.pack_start(&item, false, false, 0);
        }
        popover.add(&items);
        items.show_all();
        self.source.set_popover(Some(&popover));
    }

    fn show(self: &Rc<Self>, state: Option<Player>) {
        if state.as_ref().map(|s| &s.instance) != self.state.borrow().as_ref().map(|s| &s.instance) {
            self.seeking.set(false);
        }
        self.state.replace(state.clone());
        self.observed.set(Instant::now());
        self.update_sources(state.as_ref().map_or(&[], |s| &s.players));
        self.kicker.set_visible(state.is_some());
        let volume = state.as_ref().and_then(|s| s.volume);
        self.volume.set_visible(volume.is_some());
        if let (Some(volume), true, Some(handler)) =
            (volume, self.volume_pending.borrow().is_none(), self.volume_handler.borrow().as_ref())
        {
            self.volume.block_signal(handler);
            self.volume.set_value(volume);
            self.volume.unblock_signal(handler);
            let img = volume_icon_image(volume, &self.colors, self.volume.scale_factor());
            img.show();
            self.volume.set_image(Some(&img));
        }
        if self.docked {
            self.widget.set_visible(state.is_some());
            (self.on_visibility)(state.is_some());
        }
        let dot = self.dot.style_context();
        dot.remove_class("is-playing");
        dot.remove_class("is-paused");
        let Some(s) = state else {
            self.title.set_text("Nothing playing");
            self.artist.set_text("Play audio or video in any app.");
            self.title.set_tooltip_text(None);
            self.artist.set_tooltip_text(None);
            set_button_icon(&self.play, "play", 20, &self.colors);
            self.art.set_state("", false);
            self.progress.set_visible(false);
            for button in [&self.previous, &self.play, &self.next, &self.focus] {
                button.set_sensitive(false);
            }
            return;
        };
        let playing = s.playing();
        dot.add_class(if playing { "is-playing" } else { "is-paused" });
        self.player.set_text(&format!("{}  ·  {}", s.name, s.status));
        self.title.set_text(&s.title);
        self.title.set_tooltip_text(Some(&s.title));
        let byline = [s.artist.as_str(), s.album.as_str()].into_iter().filter(|t| !t.is_empty()).collect::<Vec<_>>().join(" · ");
        self.artist.set_text(&byline);
        self.artist.set_tooltip_text(Some(&byline));
        set_button_icon(&self.play, if playing { "pause" } else { "play" }, 20, &self.colors);
        name_widget(&self.play, if playing { "Pause" } else { "Play" });
        self.art.set_state(&s.art_url, playing);
        let hertix = self.hertix_pid().is_some();
        self.previous.set_sensitive(s.can_previous || hertix);
        self.play.set_sensitive(s.can_play);
        self.next.set_sensitive(s.can_next || hertix);
        self.focus.set_sensitive(true);
        match (s.length.filter(|l| *l > 0.0), s.position) {
            (Some(length), Some(position)) => {
                self.progress.set_visible(true);
                self.scale.set_sensitive(s.can_seek);
                if !self.seeking.get() {
                    self.scale.set_range(0.0, length);
                    self.scale.set_value(position);
                    self.elapsed.set_text(&format_time(position));
                    self.wave.set_state(position / length, playing);
                } else {
                    self.wave.set_state(self.scale.value() / length, playing);
                }
                self.total.set_text(&format_time(length));
            }
            _ => {
                self.progress.set_visible(false);
                self.wave.set_state(0.0, false);
            }
        }
    }
}

/// The round buttons, above the user's own GTK theme. One sheet for every card:
/// it is filled again when a card opens, so it follows the theme.
fn style_buttons(colors: &BTreeMap<String, String>) {
    thread_local!(static SHEET: gtk::CssProvider = {
        let sheet = gtk::CssProvider::new();
        if let Some(screen) = gtk::gdk::Screen::default() {
            gtk::StyleContext::add_provider_for_screen(&screen, &sheet, gtk::STYLE_PROVIDER_PRIORITY_USER);
        }
        sheet
    });
    if let Err(e) = SHEET.with(|sheet| sheet.load_from_data(button_css(colors).as_bytes())) {
        eprintln!("media button styles failed to load: {e}");
    }
}

fn button_css(colors: &BTreeMap<String, String>) -> String {
    let accent = hex_color(colors, "accent", "#B8F53D");
    let accent_hover = hex_color(colors, "accent_hover", &accent);
    let (overlay, shadow) = (hex_color(colors, "overlay", "#FFFFFF"), hex_color(colors, "shadow", "#000000"));
    format!(
        ".wifi-popup .media-expanded button.media-ctrl-btn,
         .media-expanded button.media-ctrl-btn {{
            min-width: 36px;
            min-height: 36px;
            padding: 0;
            margin: 0;
            border-radius: 9999px;
            border: none;
            outline: none;
            background-image: none;
            background-color: transparent;
            box-shadow: none;
            transition: background-color 140ms ease;
          }}
          .wifi-popup .media-expanded button.media-ctrl-btn:hover,
          .media-expanded button.media-ctrl-btn:hover {{
            background-color: alpha({overlay}, 0.14);
            border: none;
            border-radius: 9999px;
          }}
          .wifi-popup .media-expanded button.media-ctrl-btn:active,
          .media-expanded button.media-ctrl-btn:active {{
            background-color: alpha({overlay}, 0.22);
            border-radius: 9999px;
          }}
          .wifi-popup .media-expanded button.media-play-btn,
          .media-expanded button.media-play-btn {{
            min-width: 48px;
            min-height: 48px;
            border-radius: 9999px;
            background-color: {accent};
            box-shadow: 0 4px 14px alpha({shadow}, 0.30);
          }}
          .wifi-popup .media-expanded button.media-play-btn:hover,
          .media-expanded button.media-play-btn:hover {{
            background-color: {accent_hover};
            border-radius: 9999px;
            box-shadow: 0 0 0 4px alpha({overlay}, 0.10), 0 6px 16px alpha({shadow}, 0.35);
          }}
          .wifi-popup .media-expanded button.media-play-btn:active,
          .media-expanded button.media-play-btn:active {{
            background-color: {accent};
            border-radius: 9999px;
          }}"
    )
}

fn line(text: &str, class: &str, width: i32) -> gtk::Label {
    let l = label(text, &[class], 0.0);
    l.set_ellipsize(pango::EllipsizeMode::End);
    l.set_max_width_chars(width);
    l
}

impl Island {
    pub fn new(handle: Handle, docked: bool, on_visibility: impl Fn(bool) + 'static) -> Rc<Self> {
        use gtk::Orientation::{Horizontal, Vertical};
        let island = boxed(Vertical, 12, &["media-island", "media-expanded"]);
        ui::set_class(&island, "media-card", docked);
        let top = boxed(Horizontal, 14, &[]);
        let art = Art::new(88);
        art.area.set_valign(gtk::Align::Center);
        top.pack_start(&art.area, false, false, 0);

        let info = boxed(Vertical, 4, &[]);
        info.set_valign(gtk::Align::Center);
        let kicker = boxed(Horizontal, 5, &[]);
        let dot = label("●", &["media-dot"], 0.5);
        let player = label("", &["media-kicker"], 0.0);
        kicker.pack_start(&dot, false, false, 0);
        kicker.pack_start(&player, true, true, 0);
        kicker.show_all();
        kicker.set_no_show_all(true);
        let title = line("Nothing playing", "media-title", if docked { 12 } else { 26 });
        let artist = line("Play audio or video in any app.", "media-artist", if docked { 14 } else { 28 });
        info.pack_start(&kicker, false, false, 0);
        info.pack_start(&title, false, false, 0);
        info.pack_start(&artist, false, false, 0);
        top.pack_start(&info, true, true, 0);

        let colors = tokens();
        let controls = boxed(Horizontal, 10, &[]);
        controls.set_valign(gtk::Align::Center);
        let previous = control_icon("prev", 18, "Previous song", &["media-ctrl-btn"], &colors);
        let play = control_icon("play", 20, "Play / Pause", &["media-ctrl-btn", "media-play-btn"], &colors);
        let next = control_icon("next", 18, "Next song", &["media-ctrl-btn"], &colors);
        let focus = control_icon("focus", 16, "Focus player window", &["media-ctrl-btn"], &colors);
        for button in [&previous, &play, &next] {
            controls.pack_start(button, false, false, 0);
        }
        island.pack_start(&top, false, false, 0);

        let progress = boxed(Vertical, 0, &[]);
        let (elapsed, total) = (label("0:00", &["media-time"], 0.5), label("0:00", &["media-time"], 0.5));
        let wave = WaveProgress::new();
        let scale = gtk::Scale::with_range(Horizontal, 0.0, 100.0, 1.0);
        scale.set_draw_value(false);
        scale.set_hexpand(true);
        if let Some(accessible) = scale.accessible() {
            accessible.set_property("accessible-name", "Playback position");
        }
        scale.set_valign(gtk::Align::End);
        scale.style_context().add_class("media-scale");
        let transparent_scale = gtk::CssProvider::new();
        let _ = transparent_scale.load_from_data(
            b"scale.media-scale { padding: 0; min-height: 18px; margin-bottom: 0; }
              scale.media-scale trough,
              scale.media-scale highlight,
              scale.media-scale slider {
                background-color: transparent;
                background-image: none;
                border: none;
                box-shadow: none;
                min-height: 4px;
              }
              scale.media-scale slider { min-width: 12px; min-height: 12px; margin: -4px 0; }",
        );
        scale.style_context().add_provider(&transparent_scale, gtk::STYLE_PROVIDER_PRIORITY_USER);
        style_buttons(&colors);
        let track_overlay = gtk::Overlay::new();
        track_overlay.add(&wave.area);
        track_overlay.add_overlay(&scale);
        let times = boxed(Horizontal, 0, &[]);
        times.pack_start(&elapsed, false, false, 0);
        times.pack_end(&total, false, false, 0);
        progress.pack_start(&track_overlay, false, false, 0);
        progress.pack_start(&times, false, false, 0);
        progress.set_no_show_all(true);
        progress.children().iter().for_each(|c| c.show_all());
        island.pack_start(&progress, false, false, 0);

        let volume = gtk::VolumeButton::new();
        if let Some(popup) = volume.popup() {
            popup.style_context().add_class("media-player-volume");
        }
        let source = gtk::MenuButton::new();
        let footer = boxed(Horizontal, 6, &["media-footer"]);
        footer.set_center_widget(Some(&controls));
        let extras = boxed(Horizontal, 4, &[]);
        extras.set_valign(gtk::Align::Center);
        name_widget(&volume, "Player volume");
        volume.set_relief(gtk::ReliefStyle::None);
        volume.set_halign(gtk::Align::Center);
        volume.set_valign(gtk::Align::Center);
        volume.set_size_request(36, 36);
        volume.style_context().add_class("media-ctrl-btn");
        let vol_img = volume_icon_image(1.0, &colors, volume.scale_factor());
        vol_img.show();
        volume.set_image(Some(&vol_img));
        volume.set_no_show_all(true);
        extras.pack_start(&volume, false, false, 0);
        extras.pack_start(&focus, false, false, 0);
        footer.pack_end(&extras, false, false, 0);
        let glyph = icon_image("sources", 16, &colors, source.scale_factor());
        source.set_relief(gtk::ReliefStyle::None);
        source.set_halign(gtk::Align::Center);
        source.set_valign(gtk::Align::Center);
        source.set_size_request(36, 36);
        source.set_image(Some(&glyph));
        glyph.show();
        name_widget(&source, "Choose playback source");
        source.style_context().add_class("media-ctrl-btn");
        source.set_no_show_all(true);
        footer.pack_start(&source, false, false, 0);
        island.pack_start(&footer, false, false, 0);
        if docked {
            // hidden while idle: the parent's show_all must not force it visible
            island.set_no_show_all(true);
            island.children().iter().for_each(|c| c.show_all());
        }

        let view = Rc::new(Island {
            handle,
            widget: island,
            docked,
            on_visibility: Box::new(on_visibility),
            timers: RefCell::default(),
            state: RefCell::default(),
            observed: Cell::new(Instant::now()),
            seeking: Cell::new(false),
            querying: Cell::new(false),
            preferred: RefCell::default(),
            sources: RefCell::default(),
            art,
            wave,
            kicker,
            dot,
            player,
            title,
            artist,
            previous: previous.clone(),
            play: play.clone(),
            next: next.clone(),
            focus: focus.clone(),
            progress,
            scale: scale.clone(),
            elapsed,
            total,
            source,
            volume: volume.clone(),
            volume_handler: RefCell::default(),
            volume_pending: RefCell::default(),
            colors,
        });

        let v = view.clone();
        previous.connect_clicked(move |_| v.navigate(false));
        let v = view.clone();
        play.connect_clicked(move |_| v.act("play-pause"));
        let v = view.clone();
        next.connect_clicked(move |_| v.navigate(true));
        let v = view.clone();
        focus.connect_clicked(move |_| {
            if let Some(instance) = v.instance() {
                let script = util::config_home().join("sway/waybar/scripts/media-focus-window.sh");
                ui::spawn(&["sh", &script.to_string_lossy(), &instance]);
                ui::close_later(handle);
            }
        });
        let v = view.clone();
        scale.connect_button_press_event(move |_, _| {
            v.seeking.set(true);
            glib::Propagation::Proceed
        });
        let v = view.clone();
        scale.connect_button_release_event(move |scale, _| {
            v.seeking.set(false);
            v.commit_seek(scale.value());
            glib::Propagation::Proceed
        });
        let v = view.clone();
        scale.connect_change_value(move |_, _, value| {
            let info = v.state.borrow().as_ref().and_then(|s| s.length.filter(|l| *l > 0.0).map(|l| (l, s.playing())));
            if let Some((length, playing)) = info {
                let value = value.clamp(0.0, length);
                v.elapsed.set_text(&format_time(value));
                v.wave.set_state(value / length, playing);
                if !v.seeking.get() {
                    v.commit_seek(value);
                }
            }
            glib::Propagation::Proceed
        });
        let v = view.clone();
        let id = volume.connect_value_changed(move |btn, value| {
            let img = volume_icon_image(value, &v.colors, btn.scale_factor());
            img.show();
            btn.set_image(Some(&img));
            v.change_volume(value);
        });
        view.volume_handler.replace(Some(id));
        view.show(None);

        let v = view.clone();
        let animate = glib::timeout_add_local(Duration::from_millis(50), move || {
            v.tick();
            glib::ControlFlow::Continue
        });
        let v = view.clone();
        let poll = glib::timeout_add_local(Duration::from_secs(1), move || {
            v.refresh();
            glib::ControlFlow::Continue
        });
        view.timers.replace(vec![animate, poll]);
        view
    }

    /// Stop the timers; call from the popup's cleanup.
    pub fn stop(&self) {
        self.wave.stop_audio();
        self.timers.take().into_iter().for_each(glib::SourceId::remove);
        if let Some(id) = self.volume_pending.take() {
            id.remove();
        }
    }
}

pub fn build(handle: Handle) -> Popup {
    let window = ui::overlay("wifi-popup", "media", KeyboardMode::OnDemand);
    window.style_context().add_class("wifi-popup");
    window.style_context().add_class("dmon-media-popup");
    let root = boxed(gtk::Orientation::Vertical, 0, &["wifi-popup-panel", "media-panel"]);
    root.set_halign(gtk::Align::End);
    root.set_valign(gtk::Align::Start);
    window.add(&root);
    let view = Island::new(handle, false, |_| {});
    root.pack_start(&view.widget, false, false, 0);

    ui::close_on_outside_click(&window, &root, handle);
    let v = view.clone();
    window.connect_key_press_event(move |window, event| {
        let focused = window.focused_widget();
        match event.keyval() {
            key::Escape => ui::close_later(handle),
            key::space if !focused.as_ref().is_some_and(|f| f.is::<gtk::Button>()) => v.act("play-pause"),
            k @ (key::Left | key::Right) if !focused.as_ref().is_some_and(|f| f.is::<gtk::Scale>()) => {
                v.seek_by(if k == key::Left { -5.0 } else { 5.0 })
            }
            _ => return glib::Propagation::Proceed,
        }
        glib::Propagation::Stop
    });

    let (shown, panel, v) = (window.clone(), root.clone(), view.clone());
    Popup {
        window,
        show: Box::new(move || {
            motion::show_at_button(&shown, &panel, "media", BAR_HEIGHT, GAP);
            v.wave.start_audio();
            v.refresh();
        }),
        cleanup: Box::new(move || view.stop()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn buttons_take_every_colour_from_the_theme() {
        let colors = ["accent", "accent_hover", "overlay", "shadow"].map(|name| (name.to_string(), format!("<{name}>"))).into();
        let css = button_css(&colors);
        assert!(!css.contains('#') && !css.contains("rgb"), "{css}");
        assert!(css.contains("alpha(<overlay>, 0.14)") && css.contains("background-color: <accent_hover>;"));
    }

    #[test]
    fn times_names_and_cover_rules() {
        assert_eq!(format_time(65.9), "1:05");
        assert_eq!(format_time(3725.0), "1:02:05");
        assert_eq!(player_name("vlc.instance7"), "VLC");
        assert_eq!(player_name("google-chrome.x"), "Google-Chrome");
        assert!(cover_is_allowed("https://i.scdn.co/image/ab"));
        for bad in ["http://i.scdn.co/a", "https://evil.test/a", "https://i.scdn.co@evil.test/a", "https://i.scdn.co:8443/a",
            "https://i.scdn.co\\@evil.test/a", "https://i.scdn.co.evil.test/a"] {
            assert!(!cover_is_allowed(bad), "{bad}");
        }
    }

    #[test]
    fn cover_decode_keeps_the_short_edge_sharp_after_cropping() {
        assert_eq!(cover_decode_size(960, 540, 88), (156, 88));
        assert_eq!(cover_decode_size(540, 960, 176), (176, 313));
        assert_eq!(cover_decode_size(44, 44, 88), (44, 44));
        assert_eq!(cover_decode_size(16_000, 200, 88), (352, 4));
    }

    #[test]
    fn prefers_the_chosen_then_the_playing_player() {
        let props = |status: &str| -> Props {
            [("PlaybackStatus", status.to_variant()), ("Position", 5_000_000i64.to_variant()), ("CanPause", true.to_variant())]
                .map(|(k, v)| (k.to_string(), v))
                .into()
        };
        let players: BTreeMap<String, Props> =
            [("a".to_string(), props("Paused")), ("b".to_string(), props("Playing"))].into();
        let s = select(&players, None).unwrap();
        assert_eq!((s.instance.as_str(), s.can_play, s.position), ("b", true, Some(5.0)));
        assert_eq!((s.title.as_str(), s.artist.as_str()), ("Unknown track", "B"));
        assert_eq!(select(&players, Some("a")).unwrap().instance, "a");
        assert_eq!(select(&BTreeMap::new(), None), None);
    }
}
