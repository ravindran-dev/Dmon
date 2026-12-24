//! Screen recorder controls in Dmon Tools.
use crate::host::Handle;
use crate::pagekit::{self, button, card, switch};
use crate::record::{self, Sound};
use crate::{ui, util};
use gtk::glib;
use gtk::prelude::*;
use std::rc::Rc;
use std::time::Duration;

/// The panel must be gone before the first picture.
fn start(handle: Handle, what: &'static str) {
    glib::idle_add_local_once(move || {
        handle.close_now();
        glib::timeout_add_local_once(Duration::from_millis(250), move || {
            ui::spawn(&[&util::popups_program().to_string_lossy(), "record", "start", what]);
        });
    });
}

pub fn page(handle: Handle, back: Rc<dyn Fn()>) -> (gtk::Box, Rc<dyn Fn()>) {
    let page = Rc::new(pagekit::page("Screen recorder", back));
    let folder = button("Recordings", "Open the recordings folder", false);
    page.head.pack_end(&folder, false, false, 0);
    folder.show();
    folder.connect_clicked(move |_| {
        let folder = record::folder();
        let _ = std::fs::create_dir_all(&folder);
        ui::spawn(&["xdg-open", &folder.to_string_lossy()]);
        ui::close_later(handle);
    });
    let root = page.root.clone();
    let fill = move || {
        ui::empty(&page.list);
        let running = record::running();
        page.note.set_text(if running.is_some() { "Click the time on the bar to pause it." } else { "Super+Alt+R starts and stops a recording of the whole screen." });
        if running.is_some() {
            let stop = button("Stop", "Stop the recording", true);
            stop.connect_clicked(move |_| {
                record::stop();
                ui::close_later(handle);
            });
            page.list.pack_start(&card("\u{F044B}", "Recording", "It is saved as soon as you stop", &[stop.upcast_ref()]), false, false, 0);
        } else {
            for (glyph, title, detail, what) in [
                ("\u{F0379}", "Whole screen", "The screen you are working on", "screen"),
                ("\u{F019E}", "Area", "Draw a rectangle first", "area"),
                ("\u{F05C6}", "Window", "The window used last, even when covered", "window"),
            ] {
                let record = button("Record", &format!("Record: {title}"), what == "screen");
                record.connect_clicked(move |_| start(handle, what));
                page.list.pack_start(&card(glyph, title, detail, &[record.upcast_ref()]), false, false, 0);
            }
            let sound = record::sound();
            let system = switch(handle, "Record the computer's sound", sound.system, &page.note, |on| save(|s| s.system = on));
            let microphone = switch(handle, "Record the microphone", sound.microphone, &page.note, |on| save(|s| s.microphone = on));
            page.list.pack_start(&card("\u{F057E}", "Computer sound", "What you hear", &[system.upcast_ref()]), false, false, 0);
            page.list.pack_start(&card("\u{F036C}", "Microphone", "Your voice", &[microphone.upcast_ref()]), false, false, 0);
        }
        page.list.show_all();
    };
    (root, Rc::new(fill))
}

fn save(edit: impl FnOnce(&mut Sound)) -> Result<(), String> {
    let mut sound = record::sound();
    edit(&mut sound);
    record::set_sound(&sound).map_err(|e| format!("Not saved: {e}"))
}
