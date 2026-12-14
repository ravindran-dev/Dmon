//! Media player card for any MPRIS player.
use crate::host::{Handle, Popup};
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
use std::time::{Duration, Instant};

const BAR_HEIGHT: i32 = 34 + 8 + 6;
const GAP: i32 = 10;
const PREFIX: &str = "org.mpris.MediaPlayer2.";
const COVER_HOSTS: [&str; 3] = ["i.scdn.co", "i.ytimg.com", "image-cdn-ak.spotifycdn.com"];
const COVER_LIMIT: usize = 2_000_000;

type Props = HashMap<String, Variant>;

#[derive(Clone, Debug, PartialEq, Default)]
struct Player {
    instance: String,
    players: Vec<String>,
    status: String,
    title: String,
    artist: String,
    album: String,
    name: String,
    art_url: String,
    position: Option<f64>,
    length: Option<f64>,
    volume: Option<f64>,
    can_play: bool,
    can_next: bool,
    can_previous: bool,
    can_seek: bool,
}

impl Player {
    fn playing(&self) -> bool {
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
fn query(preferred: Option<String>) -> Option<Player> {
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
struct Art {
    size: i32,
    area: gtk::DrawingArea,
    pixbuf: RefCell<Option<Pixbuf>>,
    cover_request: RefCell<(String, i32)>,
    playing: Cell<bool>,
    phase: Cell<f64>,
    accent: (f64, f64, f64),
}

impl Art {
    fn new(size: i32) -> Rc<Self> {
        let art = Rc::new(Self {
            size,
            area: gtk::DrawingArea::new(),
            pixbuf: RefCell::default(),
            cover_request: RefCell::default(),
            playing: Cell::new(false),
            phase: Cell::new(0.0),
            accent: rgb(&tokens(), "accent"),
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

    fn set_state(self: &Rc<Self>, url: &str, playing: bool) {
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

    fn step(&self) {
        if self.playing.get() && self.pixbuf.borrow().is_none() {
            self.phase.set(self.phase.get() + 0.35);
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
        let (red, green, blue) = self.accent;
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
}

fn name_widget(widget: &impl IsA<gtk::Widget>, name: &str) {
    widget.set_tooltip_text(Some(name));
    if let Some(accessible) = widget.accessible() {
        accessible.set_property("accessible-name", name);
    }
}

fn control(glyph: &str, tip: &str, classes: &[&str]) -> gtk::Button {
    let button = gtk::Button::with_label(glyph);
    name_widget(&button, tip);
    for class in classes {
        button.style_context().add_class(class);
    }
    button
}

impl Island {
    fn instance(&self) -> Option<String> {
        self.state.borrow().as_ref().map(|s| s.instance.clone())
    }

    fn playerctl(&self, args: &[&str]) {
        if let Some(instance) = self.instance() {
            let mut command = vec!["playerctl", "-p", &instance];
            command.extend_from_slice(args);
            ui::spawn(&command);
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
        if self.seeking.get() || !self.progress.is_visible() {
            return;
        }
        if let Some(Player { status, position: Some(position), length: Some(length), .. }) = self.state.borrow().as_ref() {
            if status == "Playing" {
                let now = length.min(position + self.observed.get().elapsed().as_secs_f64());
                self.scale.set_value(now);
                self.elapsed.set_text(&format_time(now));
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
            self.play.set_label("\u{F040A}");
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
        self.play.set_label(if playing { "\u{F03E4}" } else { "\u{F040A}" });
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
                }
                self.total.set_text(&format_time(length));
            }
            _ => self.progress.set_visible(false),
        }
    }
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

        let controls = boxed(Horizontal, 10, &[]);
        controls.set_valign(gtk::Align::Center);
        let previous = control("\u{F04AE}", "Previous song", &["media-ctrl-btn"]);
        let play = control("\u{F040A}", "Play / Pause", &["media-ctrl-btn", "media-play-btn"]);
        let next = control("\u{F04AD}", "Next song", &["media-ctrl-btn"]);
        let focus = control("\u{F05AF}", "Focus player window", &["media-ctrl-btn"]);
        for button in [&previous, &play, &next] {
            controls.pack_start(button, false, false, 0);
        }
        island.pack_start(&top, false, false, 0);

        let progress = boxed(Vertical, 0, &[]);
        let (elapsed, total) = (label("0:00", &["media-time"], 0.5), label("0:00", &["media-time"], 0.5));
        let scale = gtk::Scale::with_range(Horizontal, 0.0, 100.0, 1.0);
        scale.set_draw_value(false);
        scale.set_hexpand(true);
        if let Some(accessible) = scale.accessible() {
            accessible.set_property("accessible-name", "Playback position");
        }
        scale.set_valign(gtk::Align::Center);
        scale.style_context().add_class("media-scale");
        let times = boxed(Horizontal, 0, &[]);
        times.pack_start(&elapsed, false, false, 0);
        times.pack_end(&total, false, false, 0);
        progress.pack_start(&scale, false, false, 0);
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
        let extras = boxed(Horizontal, 2, &[]);
        name_widget(&volume, "Player volume");
        volume.style_context().add_class("media-ctrl-btn");
        volume.set_no_show_all(true);
        extras.pack_start(&volume, false, false, 0);
        extras.pack_start(&focus, false, false, 0);
        footer.pack_end(&extras, false, false, 0);
        let glyph = gtk::Image::from_icon_name(Some("media-playlist-consecutive-symbolic"), gtk::IconSize::Button);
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
            let length = v.state.borrow().as_ref().and_then(|s| s.length).filter(|l| *l > 0.0);
            if let Some(length) = length {
                let value = value.clamp(0.0, length);
                v.elapsed.set_text(&format_time(value));
                if !v.seeking.get() {
                    v.commit_seek(value);
                }
            }
            glib::Propagation::Proceed
        });
        let v = view.clone();
        let id = volume.connect_value_changed(move |_, value| v.change_volume(value));
        view.volume_handler.replace(Some(id));
        view.show(None);

        let v = view.clone();
        let animate = glib::timeout_add_local(Duration::from_millis(120), move || {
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
            v.refresh();
        }),
        cleanup: Box::new(move || view.stop()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
