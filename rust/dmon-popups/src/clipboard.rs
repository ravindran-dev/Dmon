//! Dmon Clip: searchable cliphist history.
use crate::host::{Handle, Popup};
use crate::theme::{self, tokens};
use crate::ui::{self, Card, boxed};
use crate::{motion, util};
use gtk::gdk::{self, keys::constants as key};
use gtk::gdk_pixbuf::Pixbuf;
use gtk::gio;
use gtk::glib;
use gtk::pango;
use gtk::prelude::*;
use regex::Regex;
use std::cell::{Cell, RefCell};
use std::ffi::OsStr;
use std::io::Write;
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::rc::Rc;
use std::time::Duration;

const WIDTH: i32 = 640;
const HEIGHT: i32 = 520;
const SHOWN: usize = 150;
const THUMB_H: i32 = 72;
const LIMIT: Duration = Duration::from_secs(5);

#[derive(Clone, Copy, PartialEq, Debug)]
enum Kind {
    Image,
    Link,
    Text,
}

#[derive(Clone)]
struct Entry {
    line: String,
    kind: Kind,
    text: String,
    ext: String,
}

fn describe(preview: &str) -> (Kind, String, String) {
    let image = Regex::new(r"(?i)^\[\[ binary data (.+?) (png|jpe?g|webp|gif|bmp)(?: (\d+)x(\d+))? \]\]$")
        .expect("static regex");
    let text = preview.trim();
    if let Some(m) = image.captures(text) {
        let ext = m[2].to_lowercase();
        let dims = match (m.get(3), m.get(4)) {
            (Some(w), Some(h)) => format!("{}×{} · ", w.as_str(), h.as_str()),
            _ => String::new(),
        };
        return (Kind::Image, format!("Image · {dims}{} · {}", ext.to_uppercase(), &m[1]), ext);
    }
    if Regex::new(r"^(https?|file)://\S+$").expect("static regex").is_match(text) {
        return (Kind::Link, text.to_string(), String::new());
    }
    (Kind::Text, text.split_whitespace().collect::<Vec<_>>().join(" "), String::new())
}

fn history() -> Vec<Entry> {
    let (ok, out) = util::run(&["cliphist", "list"], LIMIT);
    if !ok {
        return Vec::new();
    }
    out.split('\n')
        .filter_map(|line| {
            let (_, preview) = line.split_once('\t')?;
            let (kind, text, ext) = describe(preview);
            Some(Entry { line: line.to_string(), kind, text, ext })
        })
        .collect()
}

fn matches(entry: &Entry, words: &[String]) -> bool {
    let text = entry.text.to_lowercase();
    let hay = if entry.kind == Kind::Image { format!("image picture screenshot {text}") } else { text };
    words.iter().all(|w| hay.contains(w.as_str()))
}

fn cliphist_stdin(args: &[&str], input: &str) {
    let child = Command::new("cliphist").args(args).stdin(Stdio::piped()).stdout(Stdio::null()).spawn();
    if let Ok(mut child) = child {
        if let Some(mut stdin) = child.stdin.take() {
            let _ = stdin.write_all(input.as_bytes());
        }
        let _ = child.wait();
    }
}

fn set_thumb(path: &std::path::Path, image: &gtk::Image) {
    if let Ok(pix) = Pixbuf::from_file_at_scale(path, THUMB_H * 16 / 9, THUMB_H, true) {
        image.set_from_pixbuf(Some(&pix));
    }
}

fn thumbs() -> PathBuf {
    util::runtime_dir().join("cliphist-thumbs")
}

fn thumb_file(entry: &Entry) -> Option<PathBuf> {
    let id = entry.line.split('\t').next()?;
    let known = entry.kind == Kind::Image && !id.is_empty() && id.bytes().all(|b| b.is_ascii_digit());
    known.then(|| thumbs().join(format!("{id}.{}", entry.ext)))
}

/// Decode an image entry without blocking the list.
fn load_thumb(entry: &Entry, image: gtk::Image) {
    let Some(path) = thumb_file(entry) else { return };
    if path.exists() {
        return set_thumb(&path, &image);
    }
    let _ = std::fs::create_dir_all(thumbs());
    let flags = gio::SubprocessFlags::STDIN_PIPE | gio::SubprocessFlags::STDOUT_PIPE;
    let Ok(process) = gio::Subprocess::newv(&[OsStr::new("cliphist"), OsStr::new("decode")], flags) else { return };
    let input = glib::Bytes::from_owned(entry.line.clone().into_bytes());
    let held = process.clone();
    process.communicate_async(Some(&input), None::<&gio::Cancellable>, move |result| {
        let _ = &held;
        if let Ok((Some(data), _)) = result {
            if !data.is_empty() && std::fs::write(&path, &data).is_ok() {
                set_thumb(&path, &image);
            }
        }
    });
}

struct View {
    handle: Handle,
    entries: RefCell<Vec<Entry>>,
    shown: RefCell<Vec<Entry>>,
    search: gtk::Entry,
    count: gtk::Label,
    clear: gtk::Button,
    list: gtk::ListBox,
    scroller: gtk::ScrolledWindow,
    stack: gtk::Stack,
    empty: gtk::Label,
    armed: RefCell<Option<glib::SourceId>>,
    disarmed: Cell<bool>,
}

fn row(entry: &Entry) -> gtk::ListBoxRow {
    let row = gtk::ListBoxRow::new();
    let content = boxed(gtk::Orientation::Horizontal, 12, &["clip-row"]);
    if entry.kind == Kind::Image {
        let frame = boxed(gtk::Orientation::Horizontal, 0, &["clip-thumb"]);
        frame.set_size_request(THUMB_H * 16 / 9, THUMB_H);
        let image = gtk::Image::from_icon_name(Some("image-x-generic-symbolic"), gtk::IconSize::Dnd);
        frame.set_center_widget(Some(&image));
        content.pack_start(&frame, false, false, 0);
        load_thumb(entry, image);
    } else {
        let badge = gtk::Label::new(Some(if entry.kind == Kind::Link { "\u{F0339}" } else { "\u{F014D}" }));
        badge.style_context().add_class("clip-badge");
        content.pack_start(&badge, false, false, 0);
    }
    let text = gtk::Label::new(Some(&entry.text));
    text.set_xalign(0.0);
    text.set_ellipsize(pango::EllipsizeMode::End);
    text.set_lines(if entry.kind == Kind::Text { 2 } else { 1 });
    text.set_line_wrap(entry.kind == Kind::Text);
    text.set_line_wrap_mode(pango::WrapMode::WordChar);
    text.set_max_width_chars(60);
    text.style_context().add_class(if entry.kind == Kind::Image { "clip-meta" } else { "clip-text" });
    content.pack_start(&text, true, true, 0);
    row.add(&content);
    row
}

impl View {
    fn refill(&self) {
        for child in self.list.children() {
            // SAFETY: rows are owned by the list only.
            unsafe { child.destroy() };
        }
        let query = self.search.text().trim().to_string();
        let words: Vec<String> = query.to_lowercase().split_whitespace().map(String::from).collect();
        let entries = self.entries.borrow();
        let found: Vec<&Entry> = entries.iter().filter(|e| matches(e, &words)).collect();
        for entry in found.iter().take(SHOWN) {
            self.list.add(&row(entry));
        }
        self.shown.replace(found.iter().take(SHOWN).map(|e| (*e).clone()).collect());
        let total = entries.len();
        self.count.set_text(&if query.is_empty() {
            format!("{total} item{}", if total == 1 { "" } else { "s" })
        } else {
            format!("{} of {total}", found.len())
        });
        self.clear.set_sensitive(total > 0);
        if !found.is_empty() {
            self.stack.set_visible_child_name("list");
            self.list.show_all();
            self.list.select_row(self.list.row_at_index(0).as_ref());
        } else {
            self.empty.set_text(&if total == 0 {
                "Nothing copied yet. Copy text or an image and it shows up here.".to_string()
            } else {
                format!("No clipboard items match “{query}”.")
            });
            self.stack.set_visible_child_name("empty");
        }
    }

    fn entry_of(&self, row: &gtk::ListBoxRow) -> Option<Entry> {
        self.shown.borrow().get(usize::try_from(row.index()).ok()?).cloned()
    }

    fn copy(&self, row: Option<gtk::ListBoxRow>) {
        let Some(entry) = row.and_then(|r| self.entry_of(&r)) else { return };
        // decode and hand to wl-copy, detached so it outlives this popup
        ui::spawn(&["sh", "-c", "printf \"%s\" \"$1\" | cliphist decode | wl-copy", "dmon-clip", &entry.line]);
        let what = if entry.kind == Kind::Image { "Image" } else { "Text" };
        let body = format!("{what} is on the clipboard. Paste it with Ctrl+V.");
        ui::spawn(&["notify-send", "-a", "Clipboard", "-t", "1500", "Copied", &body]);
        ui::close_later(self.handle);
    }

    fn delete_selected(&self) {
        let Some(row) = self.list.selected_row() else { return };
        let Some(entry) = self.entry_of(&row) else { return };
        let index = row.index();
        cliphist_stdin(&["delete"], &entry.line);
        if let Some(thumb) = thumb_file(&entry) {
            let _ = std::fs::remove_file(thumb);
        }
        self.entries.borrow_mut().retain(|e| e.line != entry.line);
        self.refill();
        let last = self.shown.borrow().len() as i32 - 1;
        if let Some(next) = self.list.row_at_index(index.min(last)) {
            self.list.select_row(Some(&next));
        }
    }

    fn disarm(&self) {
        if let Some(id) = self.armed.take() {
            if !self.disarmed.replace(false) {
                id.remove();
            }
        }
        self.clear.set_label("Clear all");
        self.clear.style_context().remove_class("armed");
    }

    /// Pressed twice within three seconds empties the history.
    fn clear_all(self: &Rc<Self>) {
        if self.armed.borrow().is_none() {
            self.clear.set_label("Click again to clear");
            self.clear.style_context().add_class("armed");
            let view = self.clone();
            let id = glib::timeout_add_local_once(Duration::from_secs(3), move || {
                view.disarmed.set(true); // the source is finishing: do not remove it
                view.disarm();
            });
            self.armed.replace(Some(id));
            return;
        }
        util::run(&["cliphist", "wipe"], LIMIT);
        let _ = std::fs::remove_dir_all(thumbs()); // the pictures are history too
        self.entries.borrow_mut().clear();
        self.disarm();
        self.refill();
    }

    fn step(&self, by: i32) {
        let count = self.shown.borrow().len() as i32;
        if count == 0 {
            return;
        }
        let index = self.list.selected_row().map_or(0, |r| (r.index() + by).clamp(0, count - 1));
        let Some(target) = self.list.row_at_index(index) else { return };
        self.list.select_row(Some(&target));
        let adjustment = self.scroller.vadjustment();
        let a = target.allocation();
        let (y, h) = (a.y() as f64, a.height() as f64);
        if y < adjustment.value() {
            adjustment.set_value(y);
        } else if y + h > adjustment.value() + adjustment.page_size() {
            adjustment.set_value(y + h - adjustment.page_size());
        }
    }
}

pub fn build(handle: Handle) -> Popup {
    use gtk::Orientation::{Horizontal, Vertical};
    let colors = tokens();
    theme::install_sheet("clipboard", "", &colors);
    let Card { window, reveal } = ui::card(handle, "Dmon Clip", "dmon-clip-window", "dmon-clip");

    let panel = boxed(Vertical, 14, &["clip"]);
    let painter = colors.clone();
    panel.connect_draw(move |w, cr| {
        theme::draw_card(&painter, 0.95, w, cr);
        glib::Propagation::Proceed
    });

    let head = boxed(Horizontal, 10, &[]);
    let title = ui::label("Clipboard", &["clip-title"], 0.0);
    let count = ui::label("", &["clip-count"], 0.0);
    let clear = gtk::Button::with_label("Clear all");
    clear.style_context().add_class("clip-clear");
    clear.set_can_focus(false);
    head.pack_start(&title, false, false, 0);
    head.pack_start(&count, false, false, 0);
    head.pack_end(&clear, false, false, 0);
    panel.pack_start(&head, false, false, 0);

    let bar = boxed(Horizontal, 10, &["searchbar"]);
    let glass = gtk::Image::from_icon_name(Some("edit-find-symbolic"), gtk::IconSize::Menu);
    bar.pack_start(&glass, false, false, 0);
    let search = gtk::Entry::new();
    search.set_placeholder_text(Some("Search clipboard…"));
    search.set_has_frame(false);
    if let Some(a11y) = search.accessible() {
        a11y.set_property("accessible-name", "Search clipboard history");
    }
    bar.pack_start(&search, true, true, 0);
    let chip = gtk::Label::new(Some("Super V"));
    chip.set_valign(gtk::Align::Center);
    chip.style_context().add_class("chip");
    bar.pack_end(&chip, false, false, 0);
    panel.pack_start(&bar, false, false, 0);

    let stack = gtk::Stack::new();
    let scroller = gtk::ScrolledWindow::new(None::<&gtk::Adjustment>, None::<&gtk::Adjustment>);
    scroller.set_policy(gtk::PolicyType::Never, gtk::PolicyType::Automatic);
    let list = gtk::ListBox::new();
    list.set_selection_mode(gtk::SelectionMode::Browse);
    list.style_context().add_class("clip-list");
    list.set_activate_on_single_click(true);
    scroller.add(&list);
    let empty = gtk::Label::new(None);
    empty.style_context().add_class("clip-empty");
    stack.add_named(&scroller, "list");
    stack.add_named(&empty, "empty");
    panel.pack_start(&stack, true, true, 0);
    let hint = ui::label("↵ copy    ↑↓ move    Del remove    Esc close", &["clip-hint"], 0.0);
    panel.pack_start(&hint, false, false, 0);
    reveal.add(&panel);

    let view = Rc::new(View {
        handle,
        entries: RefCell::new(history()),
        shown: RefCell::default(),
        search: search.clone(),
        count,
        clear: clear.clone(),
        list: list.clone(),
        scroller,
        stack,
        empty,
        armed: RefCell::default(),
        disarmed: Cell::new(false),
    });

    let v = view.clone();
    clear.connect_clicked(move |_| v.clear_all());
    let v = view.clone();
    search.connect_changed(move |_| v.refill());
    let v = view.clone();
    search.connect_activate(move |_| v.copy(v.list.selected_row()));
    let v = view.clone();
    list.connect_row_activated(move |_, row| v.copy(Some(row.clone())));
    let v = view.clone();
    window.connect_key_press_event(move |_, event| {
        match event.keyval() {
            key::Escape => ui::close_later(handle),
            key::Down => v.step(1),
            key::Up => v.step(-1),
            key::Page_Down => v.step(6),
            key::Page_Up => v.step(-6),
            key::Delete
                if v.search.text().is_empty() || event.state().contains(gdk::ModifierType::SHIFT_MASK) =>
            {
                v.delete_selected()
            }
            _ => return glib::Propagation::Proceed,
        }
        glib::Propagation::Stop
    });

    let shown = window.clone();
    let cleanup_view = view.clone();
    Popup {
        window,
        show: Box::new(move || {
            let display = WidgetExt::display(&shown);
            let monitor = display.primary_monitor().or_else(|| display.monitor(0));
            let bounds = monitor.map(|m| m.geometry());
            let (w, h) = bounds.map_or((WIDTH, HEIGHT), |b| (WIDTH.min(b.width() - 32), HEIGHT.min(b.height() - 96)));
            panel.set_size_request(w, h);
            view.refill();
            motion::ensure_transparent(&shown, &reveal);
            shown.show_all();
            view.search.grab_focus();
            motion::show_card(&shown, &reveal);
        }),
        cleanup: Box::new(move || cleanup_view.disarm()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn entries_are_classified_and_searchable() {
        let (kind, text, ext) = describe("[[ binary data 12 KiB png 40x30 ]]");
        assert_eq!((kind, text.as_str(), ext.as_str()), (Kind::Image, "Image · 40×30 · PNG · 12 KiB", "png"));
        assert_eq!(describe(" https://example.com/a ").0, Kind::Link);
        assert_eq!(describe("two\t words ").1, "two words");
        let entry = Entry { line: String::new(), kind, text, ext };
        assert!(matches(&entry, &["screenshot".into(), "png".into()]));
        assert!(thumb_file(&entry).is_none());
        let saved = Entry { line: "42\t[[ binary data 12 KiB png 40x30 ]]".into(), ..entry.clone() };
        assert!(thumb_file(&saved).is_some_and(|p| p.ends_with("cliphist-thumbs/42.png")));
        assert!(thumb_file(&Entry { line: "../x\t".into(), ..entry.clone() }).is_none());
        assert!(!matches(&entry, &["jpeg".into()]));
    }
}
