//! The widget plumbing every popup shares.
use crate::host::{self, Handle};
use crate::motion;
use gtk::gdk;
use gtk::glib;
use gtk::prelude::*;
use gtk_layer_shell::{KeyboardMode, Layer, LayerShell};
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;

pub fn label(text: &str, classes: &[&str], xalign: f32) -> gtk::Label {
    let label = gtk::Label::new(Some(text));
    label.set_xalign(xalign);
    for class in classes {
        label.style_context().add_class(class);
    }
    label
}

pub fn boxed(orientation: gtk::Orientation, spacing: i32, classes: &[&str]) -> gtk::Box {
    let b = gtk::Box::new(orientation, spacing);
    for class in classes {
        b.style_context().add_class(class);
    }
    b
}

/// A transparent full-screen overlay that uses one of the shared stylesheets.
pub fn overlay(namespace: &str, stylesheet: &'static str, keyboard: KeyboardMode) -> gtk::Window {
    let window = gtk::Window::new(gtk::WindowType::Toplevel);
    window.set_decorated(false);
    if let Some(visual) = WidgetExt::screen(&window).and_then(|s| s.rgba_visual()) {
        window.set_visual(Some(&visual));
    }
    window.set_app_paintable(true);
    window.init_layer_shell();
    window.set_namespace(namespace);
    window.set_layer(Layer::Overlay);
    window.set_keyboard_mode(keyboard);
    motion::full_screen(&window);
    window.connect_realize(move |_| host::load_stylesheet(stylesheet));
    window
}

/// Close on the release that ends a press. Destroying the window while the
/// button is still down leaves GTK's grab behind in this long-lived process,
/// and the next popup would swallow its first click.
pub fn close_on_release(widget: &impl IsA<gtk::Widget>, handle: Handle, armed: Rc<Cell<bool>>) {
    widget.add_events(gdk::EventMask::BUTTON_PRESS_MASK | gdk::EventMask::BUTTON_RELEASE_MASK);
    widget.connect_button_release_event(move |_, _| {
        if armed.replace(false) {
            close_later(handle);
        }
        glib::Propagation::Proceed
    });
}

/// Close when a click lands outside the panel.
pub fn close_on_outside_click(window: &gtk::Window, panel: &gtk::Box, handle: Handle) {
    close_on_outside_click_unless(window, panel, handle, Rc::default());
}

/// The same for a popup that can be pinned open.
pub fn close_on_outside_click_unless(window: &gtk::Window, panel: &gtk::Box, handle: Handle, pinned: Rc<Cell<bool>>) {
    let armed = Rc::new(Cell::new(false));
    close_on_release(window, handle, armed.clone());
    let panel = panel.clone();
    window.connect_button_press_event(move |window, event| {
        // windowless widgets share the toplevel's window: compare coordinates
        let mut event_copy: gdk::Event = (**event).clone();
        let point = gtk::event_widget(&mut event_copy).and_then(|target| {
            let (x, y) = event.position();
            target.translate_coordinates(window, x as i32, y as i32)
        });
        if let Some((x, y)) = point {
            let a = panel.allocation();
            armed.set(!pinned.get() && !(a.x() <= x && x < a.x() + a.width() && a.y() <= y && y < a.y() + a.height()));
        }
        glib::Propagation::Proceed
    });
}

pub struct Card {
    pub window: gtk::Window,
    pub reveal: gtk::Revealer,
}

/// A full-screen layer window whose middle rises into place; a click anywhere else closes it.
pub fn card(handle: Handle, title: &str, class: &str, namespace: &str) -> Card {
    let window = gtk::Window::new(gtk::WindowType::Toplevel);
    window.set_title(title);
    window.set_decorated(false);
    window.set_app_paintable(true);
    if let Some(visual) = WidgetExt::screen(&window).and_then(|s| s.rgba_visual()) {
        window.set_visual(Some(&visual));
    }
    window.style_context().add_class(class);
    window.init_layer_shell();
    window.set_namespace(namespace);
    window.set_layer(Layer::Overlay);
    window.set_keyboard_mode(KeyboardMode::Exclusive);
    window.set_exclusive_zone(-1);
    motion::full_screen(&window);

    let overlay = gtk::Overlay::new();
    let outside = gtk::EventBox::new();
    outside.set_visible_window(false);
    let armed = Rc::new(Cell::new(false));
    close_on_release(&outside, handle, armed.clone());
    outside.connect_button_press_event(move |_, _| {
        armed.set(true);
        glib::Propagation::Stop
    });
    overlay.add(&outside);
    let reveal = gtk::Revealer::new();
    reveal.set_halign(gtk::Align::Center);
    reveal.set_valign(gtk::Align::Center);
    reveal.set_transition_type(gtk::RevealerTransitionType::None);
    reveal.set_transition_duration(0); // motion::show_card moves and fades it
    overlay.add_overlay(&reveal);
    window.add(&overlay);
    Card { window, reveal }
}

/// Ellipsized text, or wrapped when `wrap` gives a width in characters.
pub fn text(content: &str, classes: &[&str], xalign: f32, wrap: Option<i32>) -> gtk::Label {
    let l = label(content, classes, xalign);
    match wrap {
        Some(width) => {
            l.set_line_wrap(true);
            l.set_max_width_chars(width);
        }
        None => l.set_ellipsize(gtk::pango::EllipsizeMode::End),
    }
    l
}

pub fn set_class(widget: &impl IsA<gtk::Widget>, class: &str, on: bool) {
    let context = widget.style_context();
    if on { context.add_class(class) } else { context.remove_class(class) }
}

/// Rows and tiles are owned by their container only, so this frees them.
pub fn empty(container: &impl IsA<gtk::Container>) {
    for child in container.children() {
        // SAFETY: nothing else uses a child once it is replaced.
        unsafe { child.destroy() };
    }
}

pub fn close_later(handle: Handle) {
    glib::idle_add_local_once(move || handle.close());
}

pub fn open_popup_from(handle: Handle, args: &'static [&'static str]) {
    glib::idle_add_local_once(move || {
        if !handle.is_open() {
            return;
        }
        handle.close();
        let script = crate::util::config_home().join("sway/waybar/scripts/popup.sh");
        let script = script.to_string_lossy();
        let mut command = vec![script.as_ref()];
        command.extend(args);
        spawn(&command);
    });
}

/// Run a command without waiting for it (it is reaped in the background).
pub fn spawn(args: &[&str]) {
    let mut command = std::process::Command::new(args[0]);
    command.args(&args[1..]);
    crate::util::spawn_detached(&mut command);
}

/// Like `spawn`, for one-shot commands that exit right afterwards.
pub fn spawn_and_wait(args: &[&str]) {
    let _ = std::process::Command::new(args[0]).args(&args[1..]).status();
}

/// A wofi prompt (Wi-Fi password, ...) must not stay behind a new popup.
pub fn close_wofi_prompt() {
    let uid = crate::util::uid().to_string();
    spawn(&["pkill", "-u", &uid, "-f", "wofi.*--prompt"]);
}

pub fn accessible_name(widget: &impl IsA<gtk::Widget>, name: &str) {
    if let Some(accessible) = widget.accessible() {
        accessible.set_property("accessible-name", name);
    }
}

/// A scroller asks for the height of unwrapped lines, which cuts the last card off.
/// Follow the real height instead, up to the scroller's maximum.
pub fn fit_height(scroller: &gtk::ScrolledWindow, list: &gtk::Box) {
    let tall = scroller.downgrade();
    list.connect_size_allocate(move |list, room| {
        let Some(scroller) = tall.upgrade() else { return };
        let height = list.preferred_height_for_width(room.width()).1.min(scroller.max_content_height());
        if scroller.min_content_height() != height {
            glib::idle_add_local_once(move || scroller.set_min_content_height(height));
        }
    });
}

/// An icon from the theme at an exact size, sharp on scaled displays.
pub fn gicon_image(icon: Option<&gtk::gio::Icon>, size: i32, scale: i32) -> Option<gtk::Image> {
    use gtk::gio::prelude::IconExt;
    let icon = icon?;
    let theme = gtk::IconTheme::default()?;
    thread_local! {
        static CACHE: RefCell<HashMap<(String, i32, i32), gtk::cairo::Surface>> = RefCell::default();
        static WATCHED: Cell<bool> = const { Cell::new(false) };
    }
    if !WATCHED.get() {
        WATCHED.set(true);
        theme.connect_changed(|_| {
            CACHE.with(|c| c.borrow_mut().clear());
        });
    }
    let key = IconExt::to_string(icon).map(|s| (s.to_string(), size, scale));
    if let Some(key) = &key {
        if let Some(surface) = CACHE.with(|c| c.borrow().get(key).cloned()) {
            return Some(gtk::Image::from_surface(Some(&surface)));
        }
    }
    let info = theme.lookup_by_gicon_for_scale(icon, size, scale, gtk::IconLookupFlags::FORCE_SIZE)?;
    let surface = info.load_surface(None::<&gdk::Window>).ok()?;
    if let Some(key) = key {
        CACHE.with(|c| {
            let mut c = c.borrow_mut();
            if c.len() >= 256 {
                c.clear();
            }
            c.insert(key, surface.clone());
        });
    }
    Some(gtk::Image::from_surface(Some(&surface)))
}

pub fn app_item(id: &str, app: &gtk::gio::AppInfo) -> crate::search::Item {
    use gtk::gio::prelude::*;
    let words = app.downcast_ref::<gtk::gio::DesktopAppInfo>().map(|d| d.keywords()).unwrap_or_default();
    let words = words.iter().map(|w| w.as_str()).collect::<Vec<_>>().join(" ");
    crate::search::Item::new(id, &app.display_name(), &app.description().unwrap_or_default(), "", "", &words)
}

// ---- rows of the Wi-Fi, Bluetooth and hotspot lists

/// A row of labels; the one that expands pushes the rest to the right.
pub fn row(children: &[&gtk::Label], class: &str) -> gtk::ListBoxRow {
    let row = gtk::ListBoxRow::new();
    row.style_context().add_class(class);
    let content = boxed(gtk::Orientation::Horizontal, 8, &[]);
    content.set_margin_top(6);
    content.set_margin_bottom(6);
    for child in children {
        let expand = child.hexpands();
        content.pack_start(*child, expand, expand, 0);
    }
    row.add(&content);
    row
}

pub fn inert_row(child: &impl IsA<gtk::Widget>) -> gtk::ListBoxRow {
    let row = gtk::ListBoxRow::new();
    row.set_selectable(false);
    row.set_activatable(false);
    row.add(child);
    row
}

pub fn separator() -> gtk::ListBoxRow {
    inert_row(&boxed(gtk::Orientation::Horizontal, 0, &["wifi-separator"]))
}

pub fn message_row(text: &str) -> gtk::ListBoxRow {
    row(&[&label(text, &["secondary"], 0.0)], "wifi-row")
}

/// GTK CSS has no text-transform, so the capitals are made here.
pub fn section(text: &str) -> gtk::ListBoxRow {
    inert_row(&label(&text.to_uppercase(), &["wifi-section-label"], 0.0))
}

/// The content type a file name suggests. gio-rs always passes file contents
/// as well, and with none of them GIO calls pictures unknown.
pub fn content_type(path: &std::path::Path) -> glib::GString {
    use gtk::gio::ffi::g_content_type_guess;
    use gtk::glib::translate::*;
    // SAFETY: a valid path, no data, and an owned string back.
    unsafe { from_glib_full(g_content_type_guess(path.to_glib_none().0, std::ptr::null(), 0, std::ptr::null_mut())) }
}
