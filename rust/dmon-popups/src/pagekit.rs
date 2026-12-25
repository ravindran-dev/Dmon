//! What the pages in Dmon Tools are built from.
use crate::host::Handle;
use crate::ui::{self, boxed, text};
use gtk::prelude::*;
use gtk::{gio, glib};
use std::cell::{Cell, RefCell};
use std::rc::Rc;

pub const CHARS: i32 = 44;
type Back = Rc<dyn Fn()>;

pub struct Page {
    pub root: gtk::Box,
    pub head: gtk::Box,
    /// What is going on, or what went wrong.
    pub note: gtk::Label,
    pub list: gtk::Box,
}

pub fn page(title: &str, back: Back) -> Page {
    let root = boxed(gtk::Orientation::Vertical, 8, &["grabs-page"]);
    let head = boxed(gtk::Orientation::Horizontal, 8, &[]);
    let menu = button("‹", "Back to Dmon Tools", false);
    menu.connect_clicked(move |_| back());
    head.pack_start(&menu, false, false, 0);
    head.pack_start(&text(title, &["title"], 0.0, None), true, true, 0);
    root.pack_start(&head, false, false, 0);
    let note = text("", &["tools-detail"], 0.0, Some(CHARS + 8));
    note.set_no_show_all(true);
    note.connect_label_notify(|note| note.set_visible(!note.text().is_empty()));
    root.pack_start(&note, false, false, 0);
    let scroller = gtk::ScrolledWindow::new(None::<&gtk::Adjustment>, None::<&gtk::Adjustment>);
    scroller.set_policy(gtk::PolicyType::Never, gtk::PolicyType::Automatic);
    scroller.set_max_content_height(520);
    scroller.set_propagate_natural_height(true);
    let list = boxed(gtk::Orientation::Vertical, 8, &["grab-list"]);
    scroller.add(&list);
    ui::fit_height(&scroller, &list);
    root.pack_start(&scroller, true, true, 0);
    root.show_all();
    Page { root, head, note, list }
}

pub fn button(caption: &str, name: &str, primary: bool) -> gtk::Button {
    let button = gtk::Button::with_label(caption);
    button.style_context().add_class("grab-copy");
    ui::set_class(&button, "grab-new", primary);
    button.set_valign(gtk::Align::Center);
    ui::accessible_name(&button, name);
    button
}

/// Icon, title and detail, with controls on the right.
pub fn card(glyph: &str, title: &str, detail: &str, controls: &[&gtk::Widget]) -> gtk::Box {
    let card = boxed(gtk::Orientation::Horizontal, 10, &["grab-card"]);
    let icon = text(glyph, &["check-mark", "page-icon"], 0.5, None);
    icon.set_ellipsize(gtk::pango::EllipsizeMode::None);
    card.pack_start(&icon, false, false, 0);
    let words = boxed(gtk::Orientation::Vertical, 2, &[]);
    words.set_valign(gtk::Align::Center);
    words.pack_start(&text(title, &["check-title"], 0.0, Some(28)), false, false, 0);
    if !detail.is_empty() {
        words.pack_start(&text(detail, &["tools-detail"], 0.0, Some(34)), false, false, 0);
    }
    card.pack_start(&words, true, true, 0);
    for control in controls.iter().rev() {
        card.pack_end(*control, false, false, 0);
    }
    card
}

pub fn section(title: &str) -> gtk::Label {
    text(title, &["grab-time"], 0.0, None)
}

/// Run something slow on a worker thread; `then` only runs while the popup is open.
pub fn work<T: Send + 'static>(handle: Handle, job: impl FnOnce() -> T + Send + 'static, then: impl FnOnce(T) + 'static) {
    glib::spawn_future_local(async move {
        if let Ok(result) = gio::spawn_blocking(job).await
            && handle.is_open()
        {
            then(result);
        }
    });
}

/// Do something that asks for the password. Its window would open behind this
/// full-screen layer: step aside, and tell how it went in a notification.
pub fn ask_and_tell(handle: Handle, title: &'static str, good: &'static str, job: impl FnOnce() -> Result<(), String> + Send + 'static) {
    handle.close();
    glib::spawn_future_local(async move {
        let done = gio::spawn_blocking(job).await.unwrap_or_else(|_| Err("It did not work.".into()));
        let detail = done.as_ref().map_or_else(String::as_str, |()| good);
        ui::spawn(&["notify-send", "-a", "Dmon", "-i", "security-high-symbolic", title, detail]);
    });
}

/// A switch that goes back when the change fails, with the reason in `note`.
pub fn switch(handle: Handle, name: &str, on: bool, note: &gtk::Label, change: impl Fn(bool) -> Result<(), String> + Send + Sync + 'static) -> gtk::Switch {
    let toggle = gtk::Switch::new();
    toggle.set_valign(gtk::Align::Center);
    toggle.set_active(on);
    ui::accessible_name(&toggle, name);
    let (note, change) = (note.clone(), std::sync::Arc::new(change));
    toggle.connect_state_set(move |toggle, on| {
        if toggle.state() == on {
            return glib::Propagation::Proceed;
        }
        toggle.set_sensitive(false);
        let (toggle, note, change) = (toggle.clone(), note.clone(), change.clone());
        work(handle, move || change(on), move |result| {
            match result {
                Ok(()) => {
                    note.set_text("");
                    toggle.set_state(on);
                }
                Err(why) => {
                    note.set_text(&why);
                    toggle.set_active(toggle.state());
                }
            }
            toggle.set_sensitive(true);
        });
        glib::Propagation::Stop
    });
    toggle
}

/// `‹ value ›` over fixed choices. A menu would need a grab of its own on a layer.
pub fn stepper(name: &str, choices: Vec<String>, at: usize, changed: impl Fn(usize) + 'static) -> gtk::Box {
    let row = boxed(gtk::Orientation::Horizontal, 4, &["stepper"]);
    row.set_valign(gtk::Align::Center);
    let (less, more) = (button("‹", &format!("{name}: less"), false), button("›", &format!("{name}: more"), false));
    let value = text("", &["check-title"], 0.5, None);
    let widest = choices.iter().map(|c| c.chars().count()).max().unwrap_or(4) as i32;
    value.set_width_chars(widest);
    row.pack_start(&less, false, false, 0);
    row.pack_start(&value, false, false, 0);
    row.pack_start(&more, false, false, 0);
    let now = Rc::new(Cell::new(at.min(choices.len().saturating_sub(1))));
    let show = {
        let (now, less, more) = (now.clone(), less.clone(), more.clone());
        Rc::new(move || {
            value.set_text(choices.get(now.get()).map_or("", String::as_str));
            less.set_sensitive(now.get() > 0);
            more.set_sensitive(now.get() + 1 < choices.len());
        })
    };
    show();
    let changed = Rc::new(changed);
    for (button, by) in [(less, -1isize), (more, 1)] {
        let (now, show, changed) = (now.clone(), show.clone(), changed.clone());
        button.connect_clicked(move |_| {
            now.set(now.get().saturating_add_signed(by));
            show();
            changed(now.get());
        });
    }
    row
}

/// The first click asks, the second one within four seconds does it.
pub fn sure(button: &gtk::Button, question: &'static str, act: impl Fn() + 'static) {
    let caption = button.label().unwrap_or_default();
    let armed: Rc<RefCell<Option<glib::SourceId>>> = Rc::default();
    button.connect_clicked(move |button| {
        if let Some(timer) = armed.take() {
            timer.remove();
            button.set_label(&caption);
            button.style_context().remove_class("sure");
            return act();
        }
        button.set_label(question);
        button.style_context().add_class("sure");
        let (weak, caption, slot) = (button.downgrade(), caption.clone(), armed.clone());
        armed.replace(Some(glib::timeout_add_local_once(std::time::Duration::from_secs(4), move || {
            slot.take();
            if let Some(button) = weak.upgrade() {
                button.set_label(&caption);
                button.style_context().remove_class("sure");
            }
        })));
    });
}
