//! The screenshot toast, with working Copy and Delete buttons.
use crate::ui::{boxed, label};
use crate::{overlay, ui};
use gtk::gdk_pixbuf::Pixbuf;
use gtk::glib;
use gtk::prelude::*;
use gtk_layer_shell::{Edge, LayerShell};
use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::Duration;

const CSS: &str = include_str!("../assets/screenshot-toast.css");
/// Largest preview, in logical pixels.
const PREVIEW: (i32, i32) = (208, 124);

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

/// Read actual layer rectangles, including wrapped text, thumbnails and grouping.
fn stack_bottom() -> Option<i32> {
    let (_, json) = crate::util::run(&["swaymsg", "-r", "-t", "get_outputs"], Duration::from_millis(500));
    let outputs: Vec<serde_json::Value> = serde_json::from_str(&json).ok()?;
    let output = outputs.iter().find(|o| o["layer_shell_surfaces"].as_array().is_some_and(|layers|
        layers.iter().any(|s| s["namespace"] == "dmon-capture-toast")))
        .or_else(|| outputs.iter().find(|o| o["focused"] == true)).or_else(|| outputs.first())?;
    let height=output["rect"]["height"].as_i64()?;
    let layers=output["layer_shell_surfaces"].as_array()?;
    let bottom=layers.iter().filter(|layer| layer["namespace"]=="notifications" ||
        (layer["namespace"]=="waybar" && layer["extent"]["y"].as_i64().unwrap_or(height)<height/2))
        .filter_map(|layer| Some(layer["extent"]["y"].as_i64()?+layer["extent"]["height"].as_i64()?)).max().unwrap_or(0);
    Some((bottom+8) as i32)
}

/// Fits a picture into the preview without enlarging a small one.
fn fit((w, h): (i32, i32)) -> (i32, i32) {
    let (w, h) = (f64::from(w.max(1)), f64::from(h.max(1)));
    let by = (f64::from(PREVIEW.0) / w).min(f64::from(PREVIEW.1) / h).min(1.0);
    ((w * by).round().max(1.0) as i32, (h * by).round().max(1.0) as i32)
}

/// The picture at the left; a click opens it.
fn preview(path: &Path) -> Option<gtk::Button> {
    let (_, w, h) = Pixbuf::file_info(path)?;
    let (w, h) = fit((w, h));
    let picture = Pixbuf::from_file_at_scale(path, w, h, true).ok()?;
    let image = gtk::Image::from_pixbuf(Some(&picture));
    image.style_context().add_class("toast-thumb");
    let button = gtk::Button::new();
    button.add(&image);
    button.set_valign(gtk::Align::Center);
    button.style_context().add_class("toast-thumb-wrap");
    button.set_tooltip_text(Some("Open the screenshot"));
    ui::accessible_name(&button, "Open the screenshot");
    let path = path.to_path_buf();
    button.connect_clicked(move |_| {
        ui::spawn(&["xdg-open", &path.to_string_lossy()]);
        std::process::exit(0);
    });
    Some(button)
}

fn show(path: &Path) {
    let window = overlay::window("dmon-capture-toast", CSS);
    window.set_exclusive_zone(-1); // margins below use output-local compositor coordinates
    window.set_anchor(Edge::Top, true);
    window.set_anchor(Edge::Right, true);
    window.set_layer_shell_margin(Edge::Right, 10);
    window.set_layer_shell_margin(Edge::Top, stack_bottom().unwrap_or(50));

    let card = boxed(gtk::Orientation::Vertical, 4, &["toast-card"]);
    let right = boxed(gtk::Orientation::Vertical, 4, &[]);
    right.set_valign(gtk::Align::Center);
    let head = boxed(gtk::Orientation::Horizontal, 6, &[]);
    head.pack_start(&label("●", &["toast-kicker-dot"], 0.5), false, false, 0);
    head.pack_start(&label("Capture", &["toast-kicker"], 0.0), true, true, 0);
    let close = gtk::Button::new();
    close.set_image(Some(&gtk::Image::from_icon_name(Some("window-close-symbolic"), gtk::IconSize::Button)));
    ui::accessible_name(&close, "Dismiss screenshot notification");
    close.style_context().add_class("toast-close");
    close.connect_clicked(|_| std::process::exit(0));
    head.pack_end(&close, false, false, 0);
    card.pack_start(&head, false, false, 0);
    let body = boxed(gtk::Orientation::Horizontal, 16, &[]);
    if let Some(preview) = preview(path) {
        body.pack_start(&preview, false, false, 0);
    }
    body.pack_start(&right, true, true, 0);
    card.pack_start(&body, false, false, 0);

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

    let positioned = window.clone();
    glib::spawn_future_local(async move {
        loop {
            if let Ok(Some(top)) = gtk::gio::spawn_blocking(stack_bottom).await {
                positioned.set_layer_shell_margin(Edge::Top, top);
            }
            glib::timeout_future(Duration::from_millis(120)).await;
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
    #[test]
    fn previews_fit_and_small_pictures_stay_small() {
        assert_eq!(super::fit((1920, 1080)), (208, 117));
        assert_eq!(super::fit((400, 1600)), (31, 124));
        assert_eq!(super::fit((60, 20)), (60, 20));
        assert_eq!(super::fit((4000, 3)), (208, 1));
    }
}
