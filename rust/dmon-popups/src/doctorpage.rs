//! The Hotspot doctor page in Dmon Tools: every check with its result and what helps.
use crate::host::Handle;
use crate::hotspotdoctor::{Check, Mark, checks};
use crate::ui::{self, boxed, text};
use crate::hotspotctl;
use gtk::prelude::*;
use gtk::{gio, glib};
use std::rc::Rc;

const CHARS: i32 = 42;

fn card(check: &Check) -> gtk::Box {
    let (glyph, class) = match check.mark {
        Mark::Good => ("\u{F05E0}", "good"),
        Mark::Tip => ("\u{F02FD}", "tip"),
        Mark::Bad => ("\u{F0028}", "bad"),
    };
    let card = boxed(gtk::Orientation::Horizontal, 10, &["grab-card", "check-card", class]);
    let icon = text(glyph, &["check-mark"], 0.5, None);
    icon.set_ellipsize(gtk::pango::EllipsizeMode::None);
    icon.set_valign(gtk::Align::Start);
    card.pack_start(&icon, false, false, 0);
    let words = boxed(gtk::Orientation::Vertical, 2, &[]);
    words.pack_start(&text(&check.title, &["check-title"], 0.0, Some(CHARS)), false, false, 0);
    if !check.detail.is_empty() {
        words.pack_start(&text(&check.detail, &["tools-detail"], 0.0, Some(CHARS)), false, false, 0);
    }
    card.pack_start(&words, true, true, 0);
    card
}

fn verdict(found: &[Check]) -> String {
    let count = |mark| found.iter().filter(|c| c.mark == mark).count();
    match (count(Mark::Bad), count(Mark::Tip)) {
        (0, 0) => "Everything looks fine".into(),
        (0, 1) => "Works, with 1 tip".into(),
        (0, tips) => format!("Works, with {tips} tips"),
        (1, _) => "1 thing to fix".into(),
        (bad, _) => format!("{bad} things to fix"),
    }
}

/// Returns the page and what starts the checks.
pub fn page(handle: Handle, back: impl Fn() + 'static) -> (gtk::Box, Rc<dyn Fn()>) {
    let root = boxed(gtk::Orientation::Vertical, 8, &["grabs-page"]);
    let head = boxed(gtk::Orientation::Horizontal, 8, &[]);
    let button = |caption: &str, name: &str| {
        let button = gtk::Button::with_label(caption);
        button.style_context().add_class("grab-copy");
        ui::accessible_name(&button, name);
        button
    };
    let menu = button("‹", "Back to Dmon Tools");
    menu.connect_clicked(move |_| back());
    head.pack_start(&menu, false, false, 0);
    head.pack_start(&text("Hotspot doctor", &["title"], 0.0, None), true, true, 0);
    let again = button("Check again", "Check again");
    again.style_context().add_class("grab-new");
    let hotspot = button("Hotspot", "Open the hotspot panel");
    hotspot.connect_clicked(move |_| ui::open_popup_from(handle, &["hotspot"]));
    head.pack_end(&again, false, false, 0);
    head.pack_end(&hotspot, false, false, 0);
    root.pack_start(&head, false, false, 0);
    let summary = text("", &["check-summary"], 0.0, None);
    root.pack_start(&summary, false, false, 0);
    let list = boxed(gtk::Orientation::Vertical, 8, &[]);
    root.pack_start(&list, false, false, 0);
    root.show_all();

    let button = again.clone();
    let run: Rc<dyn Fn()> = Rc::new(move || {
        button.set_sensitive(false);
        summary.set_text("Checking your connection and phones…");
        let (button, summary, list) = (button.clone(), summary.clone(), list.clone());
        glib::spawn_future_local(async move {
            let found = gio::spawn_blocking(|| checks(&hotspotctl::examine())).await;
            if !handle.is_open() {
                return;
            }
            button.set_sensitive(true);
            let Ok(found) = found else { return summary.set_text("The check failed. Try again.") };
            summary.set_text(&verdict(&found));
            ui::empty(&list);
            for check in &found {
                list.pack_start(&card(check), false, false, 0);
            }
            list.show_all();
        });
    });
    let start = run.clone();
    again.connect_clicked(move |_| start());
    (root, run)
}
