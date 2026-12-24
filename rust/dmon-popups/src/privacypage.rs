//! App permissions in Dmon Tools.
use crate::host::Handle;
use crate::pagekit::{self, Page, button, card, section, switch, work};
use crate::privacy::{self, LIMITS, Privacy};
use crate::ui;
use gtk::prelude::*;
use std::rc::Rc;

fn fill(handle: Handle, page: &Rc<Page>, found: Privacy) {
    ui::empty(&page.list);
    let add = |widget: &gtk::Widget| page.list.pack_start(widget, false, false, 0);
    add(section("In use right now").upcast_ref());
    if found.using.is_empty() {
        add(card("\u{F0498}", "Nothing", "No app uses the camera or microphone", &[]).upcast_ref());
    }
    for (app, what) in &found.using {
        let glyph = match *what {
            "Camera" => "\u{F0100}",
            "Microphone" => "\u{F036C}",
            _ => "\u{F0379}",
        };
        add(card(glyph, app, what, &[]).upcast_ref());
    }
    if let Some(muted) = found.muted {
        let toggle = switch(handle, "Microphone for all apps", !muted, &page.note, |on| privacy::mute(!on));
        add(card("\u{F036C}", "Microphone", "For every app on this computer", &[toggle.upcast_ref()]).upcast_ref());
    }
    if !found.answers.is_empty() {
        add(section("What you have answered").upcast_ref());
    }
    for answer in found.answers {
        let what = if answer.table == "devices" { answer.item.clone() } else { answer.table.to_string() };
        let app = if answer.app.is_empty() { "Apps from the system".to_string() } else { answer.app.clone() };
        let detail = format!("{what}: {}", if answer.allowed { "allowed" } else { "refused" });
        let ask = button("Ask again", &format!("Ask again: {app}, {what}"), false);
        let view = page.clone();
        ask.connect_clicked(move |_| {
            let (table, item, app, view) = (answer.table, answer.item.clone(), answer.app.clone(), view.clone());
            work(handle, move || privacy::forget(table, &item, &app).map(|()| privacy::look()), move |done| match done {
                Ok(found) => fill(handle, &view, found),
                Err(why) => view.note.set_text(&why),
            });
        });
        add(card("\u{F05E0}", &app, &detail, &[ask.upcast_ref()]).upcast_ref());
    }
    for app in found.apps {
        add(section(&app.name).upcast_ref());
        let any = app.allowed.iter().any(Option::is_some);
        if !any {
            add(card("\u{F05E0}", "Asks for nothing", "", &[]).upcast_ref());
        }
        for (at, open) in app.allowed.iter().enumerate() {
            let Some(open) = *open else { continue };
            let id = app.id.clone();
            let toggle = switch(handle, &format!("{}: {}", app.name, LIMITS[at].0), open, &page.note, move |on| privacy::limit(&id, at, on));
            let glyph = ["\u{F059F}", "\u{F0100}", "\u{F057E}", "\u{F024B}"][at];
            add(card(glyph, LIMITS[at].0, "", &[toggle.upcast_ref()]).upcast_ref());
        }
    }
    page.list.show_all();
}

pub fn page(handle: Handle, back: Rc<dyn Fn()>) -> (gtk::Box, Rc<dyn Fn()>) {
    let page = Rc::new(pagekit::page("App permissions", back));
    let root = page.root.clone();
    let start = move || {
        page.note.set_text("Flatpak apps can be limited here and follow after a restart of the app. Programs installed with pacman run without limits.");
        let view = page.clone();
        work(handle, privacy::look, move |found| fill(handle, &view, found));
    };
    (root, Rc::new(start))
}
