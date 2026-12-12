//! The screenshot toast, with working Copy and Delete buttons.
use crate::ui::{boxed, label};
use crate::{overlay, ui, util};
use gtk::gdk_pixbuf::Pixbuf;
use gtk::glib;
use gtk::prelude::*;
use gtk_layer_shell::{Edge, LayerShell};
use serde_json::Value;
use std::cell::{Cell, RefCell};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::Duration;

const CSS: &str = include_str!("../assets/screenshot-toast.css");
/// Top margin with no notifications on screen.
const TOP: i32 = 8;

/// The height mako gives a notification, estimated from its text.
fn card_height(item: &Value) -> i32 {
    let text = |key: &str| {
        let value = &item[key];
        value.as_str().or_else(|| value["data"].as_str()).unwrap_or_default().trim().to_string()
    };
    let wrapped = |line: &str| line.chars().count().div_ceil(35).max(1) as i32;
    let (summary, body) = (text("summary"), text("body"));
    let mut lines = if summary.is_empty() { 0 } else { wrapped(&summary) };
    lines += body.lines().map(wrapped).sum::<i32>();
    (32 + lines.min(4) * 18).clamp(64, 140)
}

/// Where the toast goes so that it sits below the visible notifications.
fn offset(list: &str) -> i32 {
    let parsed: Value = serde_json::from_str(list).unwrap_or_default();
    let data = if parsed.is_object() { &parsed["data"] } else { &parsed };
    let items = if data[0].is_array() { &data[0] } else { data };
    let cards = items.as_array().map_or(&[][..], Vec::as_slice);
    TOP + cards.iter().take(4).map(|c| card_height(c) + 8).sum::<i32>()
}

fn notifications_offset() -> i32 {
    offset(&util::run(&["makoctl", "list", "-j"], Duration::from_millis(600)).1)
}

/// One frame of the glide towards `target`.
fn ease(from: i32, target: i32) -> i32 {
    let left = target - from;
    if left.abs() <= 2 { target } else { from + (f64::from(left) * 0.45).round() as i32 }
}

struct Toast {
    path: PathBuf,
    timer: RefCell<Option<glib::SourceId>>,
    title: gtk::Label,
    copy: gtk::Button,
    copy_icon: gtk::Image,
    copy_caption: gtk::Label,
    delete: gtk::Button,
}

fn icon_button(icon: &str, caption: &str, name: &str, class: &str) -> (gtk::Button, gtk::Image, gtk::Label) {
    let content = boxed(gtk::Orientation::Horizontal, 6, &[]);
    content.set_halign(gtk::Align::Center);
    let image = gtk::Image::from_icon_name(Some(icon), gtk::IconSize::Button);
    image.set_pixel_size(14);
    let text = gtk::Label::new(Some(caption));
    content.pack_start(&image, false, false, 0);
    content.pack_start(&text, false, false, 0);
    let button = gtk::Button::new();
    button.add(&content);
    ui::accessible_name(&button, name);
    button.style_context().add_class("toast-btn");
    button.style_context().add_class(class);
    (button, image, text)
}

impl Toast {
    fn close_in(&self, ms: u64) {
        self.stay();
        self.timer.replace(Some(glib::timeout_add_local_once(Duration::from_millis(ms), || std::process::exit(0))));
    }

    fn stay(&self) {
        if let Some(timer) = self.timer.take() {
            timer.remove();
        }
    }

    fn copy(&self) {
        let Ok(picture) = std::fs::File::open(&self.path) else { return };
        let copied = std::process::Command::new("wl-copy").args(["--type", "image/png"]).stdin(picture).status();
        if !copied.is_ok_and(|s| s.success()) {
            return;
        }
        self.copy_icon.set_from_icon_name(Some("object-select-symbolic"), gtk::IconSize::Button);
        self.copy_caption.set_text("Copied");
        self.copy.style_context().add_class("toast-btn-copied");
        self.copy.set_sensitive(false);
        self.close_in(1200);
    }

    fn delete(&self) {
        if let Err(error) = std::fs::remove_file(&self.path) {
            if error.kind() != std::io::ErrorKind::NotFound {
                self.title.set_text("Couldn't delete the screenshot");
                return;
            }
        }
        self.title.set_text("Screenshot deleted");
        self.copy.set_sensitive(false);
        self.delete.set_sensitive(false);
        self.close_in(900);
    }
}

fn show(path: &Path) {
    let window = overlay::window("dmon-capture-toast", CSS);
    window.set_exclusive_zone(0); // below the bar
    window.set_anchor(Edge::Top, true);
    window.set_anchor(Edge::Right, true);
    window.set_layer_shell_margin(Edge::Right, 10);
    let top = Rc::new(Cell::new(notifications_offset()));
    window.set_layer_shell_margin(Edge::Top, top.get());

    let card = boxed(gtk::Orientation::Horizontal, 14, &["toast-card"]);
    if let Ok(picture) = Pixbuf::from_file_at_scale(path, 64, 64, true) {
        let image = gtk::Image::from_pixbuf(Some(&picture));
        image.style_context().add_class("toast-thumb");
        let frame = boxed(gtk::Orientation::Horizontal, 0, &["toast-thumb-wrap"]);
        frame.set_valign(gtk::Align::Center);
        frame.add(&image);
        card.pack_start(&frame, false, false, 0);
    }
    let right = boxed(gtk::Orientation::Vertical, 4, &[]);
    let head = boxed(gtk::Orientation::Horizontal, 6, &[]);
    head.pack_start(&label("●", &["toast-kicker-dot"], 0.5), false, false, 0);
    head.pack_start(&label("Capture", &["toast-kicker"], 0.0), true, true, 0);
    let close = gtk::Button::new();
    close.set_image(Some(&gtk::Image::from_icon_name(Some("window-close-symbolic"), gtk::IconSize::Button)));
    ui::accessible_name(&close, "Dismiss screenshot notification");
    close.style_context().add_class("toast-close");
    close.connect_clicked(|_| std::process::exit(0));
    head.pack_end(&close, false, false, 0);
    right.pack_start(&head, false, false, 0);

    let title = label("Screenshot saved", &["toast-title"], 0.0);
    right.pack_start(&title, false, false, 0);
    let file = label(&path.file_name().unwrap_or_default().to_string_lossy(), &["toast-sub"], 0.0);
    file.set_max_width_chars(30);
    file.set_ellipsize(gtk::pango::EllipsizeMode::End);
    right.pack_start(&file, false, false, 0);

    let actions = boxed(gtk::Orientation::Horizontal, 8, &[]);
    actions.set_margin_top(4);
    let (copy, copy_icon, copy_caption) = icon_button("edit-copy-symbolic", "Copy", "Copy screenshot", "toast-btn-primary");
    let (delete, _, _) = icon_button("user-trash-symbolic", "Delete", "Delete screenshot", "toast-btn-danger");
    actions.pack_start(&copy, false, false, 0);
    actions.pack_start(&delete, false, false, 0);
    right.pack_start(&actions, false, false, 0);
    card.pack_start(&right, true, true, 0);
    window.add(&card);

    let toast = Rc::new(Toast {
        path: path.to_path_buf(),
        timer: RefCell::default(),
        title,
        copy: copy.clone(),
        copy_icon,
        copy_caption,
        delete: delete.clone(),
    });
    let view = toast.clone();
    copy.connect_clicked(move |_| view.copy());
    let view = toast.clone();
    delete.connect_clicked(move |_| view.delete());

    // it stays while the pointer is on it
    window.add_events(gtk::gdk::EventMask::ENTER_NOTIFY_MASK | gtk::gdk::EventMask::LEAVE_NOTIFY_MASK);
    let view = toast.clone();
    window.connect_enter_notify_event(move |_, _| {
        view.stay();
        glib::Propagation::Proceed
    });
    let view = toast.clone();
    window.connect_leave_notify_event(move |_, _| {
        view.close_in(6000);
        glib::Propagation::Proceed
    });
    toast.close_in(9000);

    // follow the notifications above as they come and go
    let sliding = window.clone();
    glib::spawn_future_local(async move {
        loop {
            let Ok(target) = gtk::gio::spawn_blocking(notifications_offset).await else { return };
            while top.get() != target {
                top.set(ease(top.get(), target));
                sliding.set_layer_shell_margin(Edge::Top, top.get());
                glib::timeout_future(Duration::from_millis(50)).await;
            }
            glib::timeout_future(Duration::from_millis(150)).await;
        }
    });
    window.show_all();
}

pub fn main(args: &[String]) -> i32 {
    let Some(path) = args.first().map(Path::new).filter(|p| p.is_file()) else {
        eprintln!("usage: dmon-popups screenshot-toast FILE");
        return 2;
    };
    if !overlay::start() {
        return 0;
    }
    let _lock = overlay::replace_previous("graphite-shot-toast.pid", "screenshot-toast");
    show(path);
    gtk::main();
    0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sits_below_the_notifications() {
        assert_eq!(offset(""), 8);
        assert_eq!(offset("[]"), 8);
        assert_eq!(offset(r#"[{"summary":"Hi","body":""}]"#), 8 + 64 + 8);
        let long = "x".repeat(80);
        // three wrapped lines: 32 + 3 * 18
        assert_eq!(offset(&format!(r#"{{"data":[[{{"summary":{{"data":"{long}"}}}}]]}}"#)), 8 + 86 + 8);
        let many = format!("[{}]", vec![r#"{"summary":"a","body":"b\nc"}"#; 9].join(","));
        assert_eq!(offset(&many), 8 + 4 * (86 + 8));
    }

    #[test]
    fn glides_and_arrives() {
        let mut at = 8;
        let steps = std::iter::from_fn(|| {
            (at != 300).then(|| at = ease(at, 300))
        });
        assert!(steps.count() < 14);
        assert_eq!(ease(300, 8), 169);
    }
}
