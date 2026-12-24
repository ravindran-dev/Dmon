//! The recording in progress, under its time on the bar: pause it or end it.
use crate::host::{Handle, Popup};
use crate::record;
use crate::ui::{self, boxed, set_class, text};
use crate::motion;
use gtk::gdk::keys::constants as key;
use gtk::glib;
use gtk::prelude::*;
use gtk_layer_shell::KeyboardMode;
use std::cell::Cell;
use std::rc::Rc;
use std::time::Duration;

const BAR_HEIGHT: i32 = 34 + 8 + 6;
const GAP: i32 = 10;
/// The red dot is on for one step and off for the next.
const BLINK: Duration = Duration::from_millis(500);

struct View {
    handle: Handle,
    dot: gtk::Label,
    state: gtk::Label,
    what: gtk::Label,
    clock: gtk::Label,
    sound: gtk::Label,
    pause: gtk::Button,
    pause_icon: gtk::Label,
    pause_text: gtk::Label,
    end: gtk::Button,
    lit: Cell<bool>,
    ending: Cell<bool>,
}

fn action(glyph: &str, caption: &str, class: &str) -> (gtk::Button, gtk::Label, gtk::Label) {
    let content = boxed(gtk::Orientation::Horizontal, 7, &[]);
    content.set_halign(gtk::Align::Center);
    let icon = text(glyph, &["recorder-glyph"], 0.5, None);
    let words = text(caption, &["recorder-caption"], 0.0, None);
    content.pack_start(&icon, false, false, 0);
    content.pack_start(&words, false, false, 0);
    let button = gtk::Button::new();
    button.add(&content);
    button.style_context().add_class("recorder-button");
    button.style_context().add_class(class);
    ui::accessible_name(&button, caption);
    (button, icon, words)
}

impl View {
    fn render(&self) {
        let Some(running) = record::running() else {
            // ended here, by the shortcut or because the window closed
            return self.handle.close();
        };
        if self.ending.get() {
            return;
        }
        let lit = running.paused || !self.lit.get();
        self.lit.set(lit);
        set_class(&self.dot, "dim", !lit);
        set_class(&self.dot, "paused", running.paused);
        set_class(&self.clock, "paused", running.paused);
        self.state.set_text(if running.paused { "Paused" } else { "Recording" });
        self.clock.set_text(&record::clock(running.elapsed()));
        self.what.set_text(match running.what.as_str() {
            "area" => "Area",
            "window" => "Window",
            _ => "Whole screen",
        });
        self.sound.set_text(match (running.sound.system, running.sound.microphone) {
            (false, false) => "Without sound",
            (true, false) => "With computer sound",
            (false, true) => "With microphone",
            (true, true) => "With computer sound and microphone",
        });
        let (glyph, caption) = if running.paused { ("\u{F040A}", "Resume") } else { ("\u{F03E4}", "Pause") };
        self.pause_icon.set_text(glyph);
        self.pause_text.set_text(caption);
        ui::accessible_name(&self.pause, &format!("{caption} the recording"));
    }

    fn toggle(self: &Rc<Self>) {
        let Some(running) = record::running() else { return self.render() };
        record::pause(!running.paused);
        // the recorder answers within a few frames
        let view = self.clone();
        glib::timeout_add_local_once(Duration::from_millis(120), move || {
            if view.handle.is_open() {
                view.render();
            }
        });
    }

    fn finish(&self) {
        self.ending.set(true);
        self.state.set_text("Saving…");
        self.pause.set_sensitive(false);
        self.end.set_sensitive(false);
        record::stop();
        ui::close_later(self.handle);
    }
}

pub fn build(handle: Handle) -> Popup {
    use gtk::Orientation::{Horizontal, Vertical};
    let window = ui::overlay("wifi-popup", "recorder", KeyboardMode::OnDemand);
    window.style_context().add_class("wifi-popup");
    let root = boxed(Vertical, 0, &["wifi-popup-panel", "recorder-panel"]);
    root.set_halign(gtk::Align::End);
    root.set_valign(gtk::Align::Start);
    root.set_margin_end(GAP);
    window.add(&root);

    let head = boxed(Horizontal, 8, &[]);
    let dot = text("●", &["recorder-dot"], 0.5, None);
    let state = text("Recording", &["recorder-state"], 0.0, None);
    let what = text("", &["recorder-note"], 1.0, None);
    head.pack_start(&dot, false, false, 0);
    head.pack_start(&state, false, false, 0);
    head.pack_end(&what, false, false, 0);
    root.pack_start(&head, false, false, 0);

    let clock = text("00:00", &["recorder-clock"], 0.5, None);
    let sound = text("", &["recorder-note"], 0.5, None);
    root.pack_start(&clock, false, false, 0);
    root.pack_start(&sound, false, false, 0);

    let actions = boxed(Horizontal, 8, &["recorder-actions"]);
    actions.set_homogeneous(true);
    let (pause, pause_icon, pause_text) = action("\u{F03E4}", "Pause", "recorder-pause");
    let (end, _, _) = action("\u{F04DB}", "End", "recorder-end");
    ui::accessible_name(&end, "End and save the recording");
    actions.pack_start(&pause, true, true, 0);
    actions.pack_start(&end, true, true, 0);
    root.pack_start(&actions, false, false, 0);

    let view = Rc::new(View { handle, dot, state, what, clock, sound, pause: pause.clone(), pause_icon, pause_text, end: end.clone(),
        lit: Cell::new(false), ending: Cell::new(false) });
    let v = view.clone();
    pause.connect_clicked(move |_| v.toggle());
    let v = view.clone();
    end.connect_clicked(move |_| v.finish());
    ui::close_on_outside_click(&window, &root, handle);
    window.connect_key_press_event(move |_, event| {
        if event.keyval() == key::Escape {
            ui::close_later(handle);
            return glib::Propagation::Stop;
        }
        glib::Propagation::Proceed
    });
    view.render();
    let v = view.clone();
    let blink = glib::timeout_add_local(BLINK, move || {
        v.render();
        glib::ControlFlow::Continue
    });
    let (shown, panel) = (window.clone(), root.clone());
    Popup {
        window,
        show: Box::new(move || {
            motion::show_at_button(&shown, &panel, "recorder", BAR_HEIGHT, GAP);
            view.pause.grab_focus();
            view.render();
        }),
        cleanup: Box::new(move || blink.remove()),
    }
}
