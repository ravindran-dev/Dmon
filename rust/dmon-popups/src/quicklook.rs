//! Quick look: Space in Files shows the selected file without opening it.
//!
//! Files (Nautilus) asks `org.gnome.NautilusPreviewer` for it over D-Bus; the
//! bus starts this program when needed and it leaves again when unused.
//! `quick-look FILE` shows one file directly.
use crate::ui::{boxed, label};
use crate::{motion, overlay, ui, update, util};
use gtk::gdk::keys::constants as key;
use gtk::gdk_pixbuf::{Colorspace, Pixbuf};
use gtk::gio::{self, prelude::*};
use gtk::glib::{self, ToVariant};
use gtk::prelude::*;
use gtk_layer_shell::{KeyboardMode, LayerShell};
use serde_json::Value;
use std::cell::{Cell, RefCell};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::rc::Rc;
use std::sync::mpsc::{Receiver, sync_channel};
use std::time::Duration;

const NAME: &str = "org.gnome.NautilusPreviewer";
const PATH: &str = "/org/gnome/NautilusPreviewer";
const INTERFACE: &str = "org.gnome.NautilusPreviewer2";
const XML: &str = r#"<node><interface name="org.gnome.NautilusPreviewer2">
<method name="ShowFile"><arg type="s" direction="in" name="uri"/><arg type="s" direction="in" name="windowHandle"/>
<arg type="b" direction="in" name="closeIfAlreadyShown"/><arg type="s" direction="in" name="activationToken"/></method>
<method name="Close"/>
<property name="ParentHandle" type="s" access="read"/><property name="Visible" type="b" access="read"/>
<signal name="SelectionEvent"><arg type="u" name="direction"/></signal>
</interface></node>"#;
/// Largest picture area.
const ROOM: (i32, i32) = (1080, 640);
const TEXT: u64 = 200 << 10;
const RATE: f64 = 30.0;
/// Without a visible preview the program ends after this.
const IDLE: Duration = Duration::from_secs(60);

/// A decoded picture that may travel between threads.
struct Image {
    bytes: glib::Bytes,
    size: (i32, i32),
    stride: i32,
    alpha: bool,
}

impl Image {
    fn from(p: &Pixbuf) -> Option<Self> {
        Some(Image { bytes: p.read_pixel_bytes(), size: (p.width(), p.height()), stride: p.rowstride(), alpha: p.has_alpha() })
    }

    fn pixbuf(&self) -> Pixbuf {
        Pixbuf::from_bytes(&self.bytes, Colorspace::Rgb, self.alpha, 8, self.size.0, self.size.1, self.stride)
    }
}

enum Content {
    Picture(Image),
    /// The first page and how many there are.
    Page(Image, u32),
    Text(String),
    Media { size: Option<(i32, i32)>, length: f64, sound: bool },
    /// The content type, for its icon.
    Other(String),
}

struct Look {
    title: String,
    detail: String,
    content: Content,
}

/// Fits `size` into the room without enlarging; video needs even numbers.
fn fit(size: (f64, f64)) -> (i32, i32) {
    let scale = (f64::from(ROOM.0) / size.0).min(f64::from(ROOM.1) / size.1).min(1.0);
    let even = |n: f64| ((n * scale / 2.0).round() as i32 * 2).max(2);
    (even(size.0), even(size.1))
}

fn output(args: &[&str], file: &Path, more: &[&str]) -> Option<Vec<u8>> {
    let mut command = Command::new("timeout");
    let out = command.arg("8").args(args).arg(file).args(more).stdin(Stdio::null()).stderr(Stdio::null()).output().ok()?;
    (out.status.success() && !out.stdout.is_empty()).then_some(out.stdout)
}

fn page(file: &Path, at: u32) -> Option<(Image, u32)> {
    let info = String::from_utf8(output(&["pdfinfo"], file, &[])?).ok()?;
    let count: u32 = info.lines().find_map(|l| l.strip_prefix("Pages:"))?.trim().parse().ok()?;
    let at = at.clamp(1, count.max(1)).to_string();
    let png = output(&["pdftoppm", "-png", "-f", &at, "-l", &at, "-scale-to-x", "-1", "-scale-to-y", "1280"], file, &[])?;
    let page = Pixbuf::from_read(std::io::Cursor::new(png)).ok()?;
    Some((Image::from(&page)?, count))
}

/// Size, length and sound of a film or song.
fn probe(json: &[u8]) -> Option<Content> {
    let data: Value = serde_json::from_slice(json).ok()?;
    let streams = data["streams"].as_array()?;
    let kind = |name: &str| streams.iter().find(|s| s["codec_type"] == name && s["disposition"]["attached_pic"] != 1);
    let size = kind("video").and_then(|v| {
        let (w, h) = (v["width"].as_f64()?, v["height"].as_f64()?);
        let turned = v["side_data_list"].as_array().into_iter().flatten().find_map(|d| d["rotation"].as_f64()).unwrap_or(0.0);
        let turned = (turned.abs() / 90.0).round() as i64 % 2 == 1;
        (w > 0.0 && h > 0.0).then(|| fit(if turned { (h, w) } else { (w, h) }))
    });
    let length = data["format"]["duration"].as_str().and_then(|d| d.parse().ok()).unwrap_or(0.0);
    let sound = kind("audio").is_some();
    (size.is_some() || sound).then_some(Content::Media { size, length, sound })
}

fn text(file: &Path) -> Option<String> {
    let mut bytes = Vec::new();
    std::fs::File::open(file).ok()?.take(TEXT).read_to_end(&mut bytes).ok()?;
    let cut = bytes.len() as u64 == TEXT;
    // GTK's text widget cannot hold a zero
    let mut text = String::from_utf8_lossy(&bytes).replace('\0', "\u{FFFD}");
    if cut {
        text += "\n…";
    }
    Some(text)
}

fn folder(path: &Path) -> String {
    let (mut folders, mut files) = (0, 0);
    for entry in std::fs::read_dir(path).into_iter().flatten().flatten().take(100_000) {
        if entry.file_type().is_ok_and(|t| t.is_dir()) { folders += 1 } else { files += 1 }
    }
    let many = |n: usize, one: &str| format!("{n} {one}{}", if n == 1 { "" } else { "s" });
    match (folders, files) {
        (0, 0) => "Empty folder".into(),
        _ => format!("{}, {}", many(folders, "folder"), many(files, "file")),
    }
}

/// Everything slow about a file. Runs on a worker thread.
fn load(uri: &str) -> Look {
    let file = gio::File::for_uri(uri);
    let wanted = "standard::display-name,standard::content-type,standard::size,standard::type,time::modified,thumbnail::path";
    let info = file.query_info(wanted, gio::FileQueryInfoFlags::NONE, gio::Cancellable::NONE);
    let Ok(info) = info else {
        let title = file.basename().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        return Look { title, detail: "This file cannot be read.".into(), content: Content::Other("application/octet-stream".into()) };
    };
    let kind = info.content_type().map(|t| t.to_string()).unwrap_or_default();
    let is = |parent: &str| gio::content_type_is_a(&kind, parent);
    let path = file.path().filter(|p| p.exists());
    let mut facts = vec![gio::content_type_get_description(&kind).to_string()];
    let content = path.as_deref().and_then(|path| {
        if info.file_type() == gio::FileType::Directory {
            facts.push(folder(path));
            return None;
        }
        // a pipe or a device would keep us waiting for ever
        if info.file_type() != gio::FileType::Regular {
            return None;
        }
        if kind.starts_with("image/") {
            let (_, w, h) = Pixbuf::file_info(path)?;
            facts.push(format!("{w} × {h}"));
            let turned = Pixbuf::from_file_at_scale(path, ROOM.0.min(w.max(1)), ROOM.1.min(h.max(1)), true).ok()?.apply_embedded_orientation()?;
            return Image::from(&turned).map(Content::Picture);
        }
        if is("application/pdf") {
            return page(path, 1).map(|(image, count)| Content::Page(image, count));
        }
        if kind.starts_with("video/") || kind.starts_with("audio/") {
            return probe(&output(&["ffprobe", "-v", "error", "-show_streams", "-show_format", "-of", "json"], path, &[])?);
        }
        if is("text/plain") || kind == "application/json" || kind == "application/x-zerosize" {
            return text(path).map(Content::Text);
        }
        if ["application/zip", "application/x-tar", "application/x-compressed-tar", "application/x-7z-compressed", "application/vnd.rar",
            "application/x-xz-compressed-tar", "application/x-zstd-compressed-tar", "application/x-bzip2-compressed-tar"].iter().any(|t| kind == *t) {
            let list = String::from_utf8_lossy(&output(&["bsdtar", "-tf"], path, &[])?).into_owned();
            facts.push(format!("{} entries", list.lines().count()));
            return Some(Content::Text(list.lines().take(2000).collect::<Vec<_>>().join("\n")));
        }
        // whatever Files has already drawn for it
        let small = info.attribute_byte_string("thumbnail::path")?;
        Image::from(&Pixbuf::from_file(small.as_str()).ok()?).map(Content::Picture)
    });
    if info.file_type() == gio::FileType::Regular {
        facts.push(update::size(info.size().max(0) as u64));
    }
    if let Some(when) = Some(info.attribute_uint64("time::modified")).filter(|t| *t > 0).and_then(|t| glib::DateTime::from_unix_local(t as i64).ok()).and_then(|t| t.format("%e %b %Y, %H:%M").ok()) {
        facts.push(when.trim().to_string());
    }
    Look { title: info.display_name().to_string(), detail: facts.join(" · "), content: content.unwrap_or(Content::Other(kind)) }
}

/// ffmpeg plays the sound itself and hands over the pictures at the right time.
struct Player {
    child: Child,
    frames: Option<Receiver<Vec<u8>>>,
    from: f64,
    begun: std::time::Instant,
}

impl Drop for Player {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

impl Player {
    fn start(file: &Path, size: Option<(i32, i32)>, sound: bool, from: f64) -> Option<Self> {
        let mut command = Command::new("ffmpeg");
        command.args(["-v", "error", "-nostdin", "-ss", &format!("{from:.2}"), "-re", "-i"]).arg(file);
        if let Some((w, h)) = size {
            command.args(["-map", "0:v:0", "-vf", &format!("scale={w}:{h},fps={RATE}"), "-pix_fmt", "rgb24", "-f", "rawvideo", "pipe:1"]);
        }
        if sound {
            command.args(["-map", "0:a:0", "-f", "pulse", "-name", "Quick look", "Quick look"]);
        }
        command.stdin(Stdio::null()).stdout(if size.is_some() { Stdio::piped() } else { Stdio::null() });
        let mut child = util::die_with_parent(&mut command).spawn().ok()?;
        let frames = size.zip(child.stdout.take()).map(|((w, h), mut pipe)| {
            let (tx, rx) = sync_channel(2);
            std::thread::spawn(move || {
                let mut frame = vec![0; w as usize * h as usize * 3];
                while pipe.read_exact(&mut frame).is_ok() && tx.send(frame.clone()).is_ok() {}
            });
            rx
        });
        Some(Player { child, frames, from, begun: std::time::Instant::now() })
    }
}

struct View {
    window: gtk::Window,
    title: gtk::Label,
    detail: gtk::Label,
    place: gtk::Box,
    connection: RefCell<Option<gio::DBusConnection>>,
    uri: RefCell<String>,
    visible: Cell<bool>,
    parent: RefCell<String>,
    /// Counts what was shown, so that a late answer is dropped.
    run: Cell<u32>,
    /// Page keys and Space reach the content through these.
    turn: RefCell<Option<Box<dyn Fn(i32)>>>,
    play: RefCell<Option<Box<dyn Fn()>>>,
}

thread_local!(static VIEW: RefCell<Option<Rc<View>>> = const { RefCell::new(None) });

fn current() -> Option<Rc<View>> {
    VIEW.with_borrow(Clone::clone)
}

fn button(caption: &str, name: &str) -> gtk::Button {
    let button = gtk::Button::with_label(caption);
    ui::accessible_name(&button, name);
    button
}

impl View {
    fn tell(&self) {
        let changed = glib::VariantDict::new(None);
        changed.insert("Visible", self.visible.get());
        changed.insert("ParentHandle", self.parent.borrow().as_str());
        if let Some(connection) = &*self.connection.borrow() {
            // a tuple written in Rust would wrap the dictionary once more
            let body = glib::Variant::tuple_from_iter([INTERFACE.to_variant(), changed.end(), Vec::<String>::new().to_variant()]);
            let _ = connection.emit_signal(None, PATH, "org.freedesktop.DBus.Properties", "PropertiesChanged", Some(&body));
        }
    }

    /// Files moves its selection and asks for the next file.
    fn select(&self, direction: gtk::DirectionType) {
        if let Some(connection) = &*self.connection.borrow() {
            let number = glib::translate::IntoGlib::into_glib(direction) as u32;
            let _ = connection.emit_signal(None, PATH, INTERFACE, "SelectionEvent", Some(&(number,).to_variant()));
        }
    }

    fn clear(&self) {
        self.turn.take();
        self.play.take();
        ui::empty(&self.place); // stops a film with its widgets
    }

    fn hide(&self) {
        self.run.set(self.run.get() + 1);
        self.visible.set(false);
        self.window.hide();
        self.clear();
        self.tell();
        if self.connection.borrow().is_none() {
            return gtk::main_quit();
        }
        self.leave_unless_used();
    }

    fn leave_unless_used(&self) {
        let run = self.run.get();
        glib::timeout_add_local_once(IDLE, move || {
            if current().is_some_and(|v| v.run.get() == run) {
                gtk::main_quit();
            }
        });
    }

    fn show(self: &Rc<Self>, uri: &str, close_if_shown: bool) {
        if self.visible.get() && close_if_shown && *self.uri.borrow() == uri {
            return self.hide();
        }
        self.uri.replace(uri.into());
        let run = self.run.get() + 1;
        self.run.set(run);
        let (view, uri) = (self.clone(), uri.to_string());
        glib::spawn_future_local(async move {
            let Ok(look) = gio::spawn_blocking(move || load(&uri)).await else { return };
            if view.run.get() == run {
                view.fill(look);
            }
        });
    }

    fn fill(self: &Rc<Self>, look: Look) {
        self.clear();
        self.title.set_text(&look.title);
        self.detail.set_text(&look.detail);
        let path = gio::File::for_uri(&self.uri.borrow()).path().unwrap_or_default();
        match look.content {
            Content::Picture(image) => self.picture(&image),
            Content::Page(image, count) => self.pages(path, &image, count),
            Content::Text(text) => self.text(&text),
            Content::Media { size, length, sound } => self.media(path, size, length, sound),
            Content::Other(kind) => {
                let icon = gtk::Image::from_gicon(&gio::content_type_get_icon(&kind), gtk::IconSize::Dialog);
                icon.set_pixel_size(128);
                icon.set_margin(36);
                self.place.pack_start(&icon, true, true, 0);
            }
        }
        self.place.show_all();
        if !self.visible.replace(true) {
            self.window.show_all();
            motion::enter_page(&self.place);
        }
        self.tell();
    }

    fn picture(&self, image: &Image) {
        self.place.pack_start(&gtk::Image::from_pixbuf(Some(&image.pixbuf())), true, true, 0);
    }

    fn text(&self, text: &str) {
        let area = gtk::TextView::new();
        area.set_editable(false);
        area.set_cursor_visible(false);
        area.set_monospace(true);
        area.set_wrap_mode(gtk::WrapMode::WordChar);
        area.set_left_margin(12);
        area.set_right_margin(12);
        area.set_top_margin(10);
        area.set_bottom_margin(10);
        if let Some(buffer) = area.buffer() {
            buffer.set_text(text);
        }
        self.place.pack_start(&scrolled(&area, (820, 560)), true, true, 0);
    }

    fn pages(self: &Rc<Self>, path: PathBuf, first: &Image, count: u32) {
        let picture = gtk::Image::from_pixbuf(Some(&first.pixbuf()));
        let scroller = scrolled(&picture, ((first.size.0 + 24).min(ROOM.0), 640));
        self.place.pack_start(&scroller, true, true, 0);
        let row = boxed(gtk::Orientation::Horizontal, 10, &[]);
        row.set_halign(gtk::Align::Center);
        let (back, next) = (button("‹", "Previous page"), button("›", "Next page"));
        let caption = label("", &["look-detail"], 0.5);
        row.pack_start(&back, false, false, 0);
        row.pack_start(&caption, false, false, 0);
        row.pack_start(&next, false, false, 0);
        self.place.pack_start(&row, false, false, 0);
        let at = Rc::new(Cell::new(1u32));
        let run = self.run.get();
        let turn = {
            let (back, next, caption) = (back.clone(), next.clone(), caption.clone());
            let weak = Rc::downgrade(self);
            move |by: i32| {
                let to = at.get().saturating_add_signed(by).clamp(1, count.max(1));
                let moved = to != at.replace(to);
                back.set_sensitive(to > 1);
                next.set_sensitive(to < count);
                caption.set_text(&format!("Page {to} of {count}"));
                if !moved {
                    return;
                }
                let (path, picture, scroller, at, weak) = (path.clone(), picture.clone(), scroller.clone(), at.clone(), weak.clone());
                glib::spawn_future_local(async move {
                    let found = gio::spawn_blocking(move || page(&path, to)).await;
                    let here = weak.upgrade().is_some_and(|v| v.run.get() == run) && at.get() == to;
                    if let (Ok(Some((image, _))), true) = (found, here) {
                        picture.set_from_pixbuf(Some(&image.pixbuf()));
                        scroller.vadjustment().set_value(0.0);
                    }
                });
            }
        };
        turn(0);
        let turn = Rc::new(turn);
        for (button, by) in [(back, -1), (next, 1)] {
            let turn = turn.clone();
            button.connect_clicked(move |_| turn(by));
        }
        self.turn.replace(Some(Box::new(move |by| turn(by))));
    }

    fn media(self: &Rc<Self>, path: PathBuf, size: Option<(i32, i32)>, length: f64, sound: bool) {
        let picture = gtk::Image::new();
        match size {
            Some((w, h)) => picture.set_size_request(w, h),
            None => {
                picture.set_from_icon_name(Some("audio-x-generic-symbolic"), gtk::IconSize::Dialog);
                picture.set_pixel_size(112);
                picture.set_margin(30);
            }
        }
        self.place.pack_start(&picture, true, true, 0);
        let row = boxed(gtk::Orientation::Horizontal, 10, &[]);
        let toggle = button("Pause", "Play or pause");
        let bar = gtk::Scale::with_range(gtk::Orientation::Horizontal, 0.0, length.max(0.1), 1.0);
        bar.set_draw_value(false);
        bar.set_can_focus(false);
        bar.set_size_request(320, -1);
        ui::accessible_name(&bar, "Position");
        let time = label("", &["look-detail"], 1.0);
        row.pack_start(&toggle, false, false, 0);
        row.pack_start(&bar, true, true, 0);
        row.pack_start(&time, false, false, 0);
        self.place.pack_start(&row, false, false, 0);

        let position = Rc::new(Cell::new(0.0f64));
        let sound = Rc::new(Cell::new(sound));
        let player: Rc<RefCell<Option<Player>>> = Rc::new(RefCell::new(Player::start(&path, size, sound.get(), 0.0)));
        let play = {
            let (player, position, toggle, path, sound) = (player.clone(), position.clone(), toggle.clone(), path.clone(), sound.clone());
            move || {
                if player.take().is_some() {
                    toggle.set_label("Play");
                } else {
                    if position.get() >= length - 0.3 {
                        position.set(0.0);
                    }
                    player.replace(Player::start(&path, size, sound.get(), position.get()));
                    toggle.set_label("Pause");
                }
            }
        };
        let play = Rc::new(play);
        let p = play.clone();
        toggle.connect_clicked(move |_| p());
        self.play.replace(Some(Box::new(move || play())));
        {
            let (player, position, toggle, path, sound) = (player.clone(), position.clone(), toggle.clone(), path.clone(), sound.clone());
            // seek when the hand rests: every step starts ffmpeg again
            let waiting: Rc<RefCell<Option<glib::SourceId>>> = Rc::default();
            bar.connect_change_value(move |bar, _, to| {
                let to = to.clamp(0.0, length);
                bar.set_value(to);
                position.set(to);
                player.take();
                if let Some(old) = waiting.take() {
                    old.remove();
                }
                let (player, toggle, path, slot, sound) = (player.clone(), toggle.clone(), path.clone(), waiting.clone(), sound.clone());
                let alive = bar.downgrade();
                waiting.replace(Some(glib::timeout_add_local_once(Duration::from_millis(180), move || {
                    slot.take();
                    if alive.upgrade().is_some_and(|b| b.parent().is_some()) {
                        player.replace(Player::start(&path, size, sound.get(), to));
                        toggle.set_label("Pause");
                    }
                })));
                glib::Propagation::Stop
            });
        }
        let alive = bar.downgrade();
        glib::timeout_add_local(Duration::from_millis(16), move || {
            let Some(bar) = alive.upgrade().filter(|b| b.parent().is_some_and(|p| p.parent().is_some())) else {
                player.take(); // closed or another file
                return glib::ControlFlow::Break;
            };
            let mut ended = false;
            let mut silent = false;
            if let Some(p) = &mut *player.borrow_mut() {
                let frame = p.frames.as_ref().and_then(|frames| frames.try_iter().last());
                if let (Some(frame), Some((w, h))) = (frame, size) {
                    let bytes = glib::Bytes::from_owned(frame);
                    picture.set_from_pixbuf(Some(&Pixbuf::from_bytes(&bytes, Colorspace::Rgb, false, 8, w, h, w * 3)));
                }
                position.set((p.from + p.begun.elapsed().as_secs_f64()).min(length));
                let status = p.child.try_wait().ok().flatten();
                ended = status.is_some();
                silent = status.is_some_and(|s| !s.success()) && size.is_some() && sound.get();
            }
            // no sound device must not cost the picture
            if silent {
                sound.set(false);
                player.replace(Player::start(&path, size, false, position.get()));
                return glib::ControlFlow::Continue;
            }
            if ended {
                player.take();
                position.set(length);
                toggle.set_label("Play");
            }
            bar.set_value(position.get());
            let clock = |s: f64| crate::record::clock(s as u64);
            time.set_text(&format!("{} / {}", clock(position.get()), clock(length)));
            glib::ControlFlow::Continue
        });
    }

    fn open(&self) {
        let uri = self.uri.borrow().clone();
        self.hide();
        util::spawn_detached(Command::new("xdg-open").arg(uri));
    }
}

fn scrolled(child: &impl IsA<gtk::Widget>, size: (i32, i32)) -> gtk::ScrolledWindow {
    let scroller = gtk::ScrolledWindow::new(None::<&gtk::Adjustment>, None::<&gtk::Adjustment>);
    scroller.set_policy(gtk::PolicyType::Automatic, gtk::PolicyType::Automatic);
    scroller.set_size_request(size.0, size.1);
    scroller.add(child);
    scroller
}

fn build() -> Rc<View> {
    let window = overlay::window("dmon-quick-look", include_str!("../assets/quick-look.css"));
    window.set_title("Quick look");
    window.set_keyboard_mode(KeyboardMode::Exclusive);
    motion::full_screen(&window);
    let outside = gtk::EventBox::new();
    outside.set_visible_window(false);
    window.add(&outside);
    let panel = boxed(gtk::Orientation::Vertical, 10, &["look-panel"]);
    panel.set_halign(gtk::Align::Center);
    panel.set_valign(gtk::Align::Center);
    outside.add(&panel);
    let head = boxed(gtk::Orientation::Horizontal, 10, &[]);
    let words = boxed(gtk::Orientation::Vertical, 2, &[]);
    let (title, detail) = (label("", &["look-title"], 0.0), label("", &["look-detail"], 0.0));
    for line in [&title, &detail] {
        line.set_ellipsize(gtk::pango::EllipsizeMode::Middle);
        line.set_max_width_chars(70);
        words.pack_start(line, false, false, 0);
    }
    head.pack_start(&words, true, true, 0);
    let (open, close) = (button("Open", "Open the file"), button("✕", "Close"));
    for button in [&close, &open] {
        button.set_valign(gtk::Align::Center);
        head.pack_end(button, false, false, 0);
    }
    panel.pack_start(&head, false, false, 0);
    let place = boxed(gtk::Orientation::Vertical, 8, &[]);
    panel.pack_start(&place, true, true, 0);
    let view = Rc::new(View {
        window: window.clone(), title, detail, place,
        connection: RefCell::default(), uri: RefCell::default(), visible: Cell::default(), parent: RefCell::default(),
        run: Cell::default(), turn: RefCell::default(), play: RefCell::default(),
    });
    let v = view.clone();
    open.connect_clicked(move |_| v.open());
    let v = view.clone();
    close.connect_clicked(move |_| v.hide());
    let v = view.clone();
    outside.connect_button_release_event(move |outside, event| {
        let a = panel.allocation();
        let (x, y) = event.position();
        let mut copy: gtk::gdk::Event = (**event).clone();
        let own = gtk::event_widget(&mut copy).is_some_and(|w| w == *outside.upcast_ref::<gtk::Widget>());
        let inside = f64::from(a.x()) <= x && x <= f64::from(a.x() + a.width()) && f64::from(a.y()) <= y && y <= f64::from(a.y() + a.height());
        if own && !inside {
            v.hide();
        }
        glib::Propagation::Proceed
    });
    let v = view.clone();
    window.connect_key_press_event(move |_, event| {
        let plain = |f: &RefCell<Option<Box<dyn Fn(i32)>>>, by| if let Some(f) = &*f.borrow() { f(by) };
        match event.keyval() {
            key::Escape | key::space | key::q => v.hide(),
            key::Return | key::KP_Enter => v.open(),
            key::p => if let Some(play) = &*v.play.borrow() { play() },
            key::Page_Down => plain(&v.turn, 1),
            key::Page_Up => plain(&v.turn, -1),
            key::Up => v.select(gtk::DirectionType::Up),
            key::Down => v.select(gtk::DirectionType::Down),
            key::Left => v.select(gtk::DirectionType::Left),
            key::Right => v.select(gtk::DirectionType::Right),
            _ => return glib::Propagation::Proceed,
        }
        glib::Propagation::Stop
    });
    view
}

fn serve(view: &Rc<View>) -> Result<(), glib::Error> {
    let connection = gio::bus_get_sync(gio::BusType::Session, gio::Cancellable::NONE)?;
    let node = gio::DBusNodeInfo::for_xml(XML)?;
    let interface = node.lookup_interface(INTERFACE).ok_or_else(|| glib::Error::new(gio::IOErrorEnum::Failed, "no interface"))?;
    connection.register_object(
        PATH,
        &interface,
        |_, _, _, _, method, arguments, call| {
            if let Some(view) = current() {
                match method {
                    "ShowFile" => {
                        let text = |at: usize| arguments.try_child_value(at).and_then(|v| v.get::<String>()).unwrap_or_default();
                        let close = arguments.try_child_value(2).and_then(|v| v.get::<bool>()).unwrap_or(false);
                        view.parent.replace(text(1));
                        view.show(&text(0), close);
                    }
                    _ => view.hide(),
                }
            }
            call.return_value(None);
        },
        |_, _, _, _, name| match name {
            "Visible" => current().is_some_and(|v| v.visible.get()).to_variant(),
            _ => current().map(|v| v.parent.borrow().clone()).unwrap_or_default().to_variant(),
        },
        |_, _, _, _, _, _| false,
    )?;
    view.connection.replace(Some(connection.clone()));
    gio::bus_own_name_on_connection(&connection, NAME, gio::BusNameOwnerFlags::DO_NOT_QUEUE, |_, _| {}, |_, _| std::process::exit(0));
    Ok(())
}

pub fn main(args: &[String]) -> i32 {
    if !overlay::start() {
        return 1;
    }
    overlay::follow_theme();
    let view = build();
    VIEW.set(Some(view.clone()));
    if let Some(file) = args.first() {
        view.show(&gio::File::for_commandline_arg(file).uri(), false);
    } else if let Err(error) = serve(&view) {
        eprintln!("quick look: {error}");
        return 1;
    } else {
        view.leave_unless_used(); // started by a question, not by a file
    }
    gtk::main();
    0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn films_fit_even_when_filmed_upright() {
        let json = br#"{"streams":[{"codec_type":"video","width":3840,"height":2160,"side_data_list":[{"rotation":-90}]},{"codec_type":"audio"}],"format":{"duration":"12.5"}}"#;
        let Some(Content::Media { size, length, sound }) = probe(json) else { panic!() };
        assert_eq!((size, length, sound), (Some((360, 640)), 12.5, true));
        // the cover of a song is not a film
        let song = br#"{"streams":[{"codec_type":"audio"},{"codec_type":"video","width":9,"height":9,"disposition":{"attached_pic":1}}],"format":{}}"#;
        assert!(matches!(probe(song), Some(Content::Media { size: None, sound: true, .. })));
        assert!(probe(b"{}").is_none());
        assert_eq!(fit((100.0, 51.0)), (100, 52));
    }

    #[test]
    fn describes_files_that_cannot_be_shown() {
        let dir = tempfile::tempdir().unwrap();
        let uri = |name: &str| gio::File::for_path(dir.path().join(name)).uri().to_string();
        assert_eq!(load(&uri("gone")).detail, "This file cannot be read.");
        std::fs::write(dir.path().join("a.txt"), b"one\0two\xff").unwrap();
        assert!(matches!(load(&uri("a.txt")).content, Content::Text(_) | Content::Other(_)));
        std::fs::create_dir(dir.path().join("d")).unwrap();
        std::fs::write(dir.path().join("broken.png"), b"no picture").unwrap();
        assert!(matches!(load(&uri("broken.png")).content, Content::Other(_) | Content::Text(_)));
        assert!(load(&uri("d")).detail.contains("Empty folder"));
        assert_eq!(folder(dir.path()), "1 folder, 2 files");
    }
}
