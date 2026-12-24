//! Screens in Dmon Tools: arrange monitors; each set of them is remembered.
use crate::displays::{self, Screen};
use crate::host::Handle;
use crate::pagekit::{self, Page, button, card, stepper, work};
use crate::{sway, ui};
use gtk::glib;
use gtk::prelude::*;
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::Duration;

const SCALES: [f64; 7] = [1.0, 1.25, 1.5, 1.75, 2.0, 2.5, 3.0];
const TURNS: [(&str, &str); 4] = [("normal", "Upright"), ("90", "Right"), ("180", "Upside down"), ("270", "Left")];
/// A picture nobody can see goes back by itself.
const PATIENCE: u32 = 12;

struct View {
    handle: Handle,
    page: Page,
    answer: gtk::Box,
    count: gtk::Label,
    /// How it was before the change that is being tried.
    before: RefCell<Option<Vec<Screen>>>,
    left: Cell<u32>,
}

/// Sizes a screen offers, largest first.
fn sizes(output: &serde_json::Value) -> Vec<(i64, i64)> {
    let modes = output["modes"].as_array().into_iter().flatten();
    let mut all: Vec<(i64, i64)> = modes.filter_map(|m| Some((m["width"].as_i64()?, m["height"].as_i64()?))).collect();
    all.sort_by_key(|(w, h)| std::cmp::Reverse((w * h, *w)));
    all.dedup();
    all
}

/// The best rate of a size, for a screen that may choose its own.
fn rate(output: &serde_json::Value, size: (i64, i64)) -> Option<i64> {
    let modes = output["modes"].as_array().into_iter().flatten();
    modes.filter(|m| (m["width"].as_i64(), m["height"].as_i64()) == (Some(size.0), Some(size.1))).filter_map(|m| m["refresh"].as_i64()).max()
}

impl View {
    /// Try an arrangement and ask whether to keep it.
    fn attempt(self: &Rc<Self>, wanted: Vec<Screen>) {
        let before = displays::screens(&sway::outputs());
        self.left.set(PATIENCE); // before the clock can look at it
        // keep the oldest one: several changes go back together
        self.before.borrow_mut().get_or_insert(before);
        let _ = std::fs::write(displays::question_file(), "");
        let view = self.clone();
        work(self.handle, move || displays::apply(&wanted), move |done| {
            if let Err(error) = done {
                view.page.note.set_text(&format!("That did not work: {error}"));
            }
            view.left.set(PATIENCE);
            view.ask();
            view.fill();
        });
    }

    fn ask(&self) {
        self.count.set_text(&format!("Keep this? Back in {} s", self.left.get()));
        self.answer.show();
    }

    fn settle(self: &Rc<Self>, keep: bool) {
        let before = self.before.take();
        let _ = std::fs::remove_file(displays::question_file());
        self.answer.hide();
        let view = self.clone();
        work(
            self.handle,
            move || match before {
                Some(old) if !keep => displays::apply(&old),
                _ => displays::save(&displays::screens(&sway::outputs())),
            },
            move |done| {
                view.page.note.set_text(match (&done, keep) {
                    (Err(_), _) => "That could not be saved.",
                    (_, true) => "Saved for this set of screens.",
                    (_, false) => "Everything is as before.",
                });
                view.fill();
            },
        );
    }

    fn fill(self: &Rc<Self>) {
        ui::empty(&self.page.list);
        let outputs = sway::outputs();
        let mut screens = displays::screens(&outputs);
        screens.sort_by_key(|s| (!s.on, s.x, s.y));
        let lit = screens.iter().filter(|s| s.on).count();
        for (at, screen) in screens.iter().enumerate() {
            let Some(output) = outputs.iter().find(|o| o["name"] == screen.name.as_str()) else { continue };
            let all = screens.clone();
            // change one screen, line them up again and try it
            let view = self.clone();
            let change: Rc<dyn Fn(&dyn Fn(&mut Screen))> = Rc::new(move |edit| {
                let mut wanted = all.clone();
                edit(&mut wanted[at]);
                displays::line_up(&mut wanted);
                view.attempt(wanted);
            });
            let detail = if screen.on { format!("{} · {}×{}", screen.name, screen.width, screen.height) } else { format!("{} · off", screen.name) };
            let mut controls: Vec<gtk::Widget> = Vec::new();
            if lit > 1 && screen.on {
                for (caption, name, to) in [("←", "Move left", at.checked_sub(1)), ("→", "Move right", Some(at + 1).filter(|n| *n < lit))] {
                    let arrow = button(caption, &format!("{name}: {}", screen.label), false);
                    arrow.set_sensitive(to.is_some());
                    let (view, all) = (self.clone(), screens.clone());
                    arrow.connect_clicked(move |_| {
                        let mut wanted = all.clone();
                        wanted.swap(at, to.unwrap_or(at));
                        displays::line_up(&mut wanted);
                        view.attempt(wanted);
                    });
                    controls.push(arrow.upcast());
                }
            }
            if screens.len() > 1 {
                let toggle = button(if screen.on { "Turn off" } else { "Turn on" }, &format!("Switch {}", screen.label), !screen.on);
                toggle.set_sensitive(!screen.on || lit > 1);
                let change = change.clone();
                toggle.connect_clicked(move |_| change(&|s| s.on = !s.on));
                controls.push(toggle.upcast());
            }
            let refs: Vec<&gtk::Widget> = controls.iter().collect();
            self.page.list.pack_start(&card("\u{F0379}", &screen.label, &detail, &refs), false, false, 0);
            if !screen.on {
                continue;
            }
            let row = |title: &str, control: &gtk::Box| {
                let line = ui::boxed(gtk::Orientation::Horizontal, 8, &["screen-line"]);
                line.pack_start(&ui::text(title, &["tools-detail"], 0.0, None), true, true, 0);
                line.pack_end(control, false, false, 0);
                self.page.list.pack_start(&line, false, false, 0);
            };
            let mut scales = SCALES.to_vec();
            if !scales.iter().any(|s| (s - screen.scale).abs() < 0.01) {
                scales.push(screen.scale);
                scales.sort_by(f64::total_cmp);
            }
            let now = scales.iter().position(|s| (s - screen.scale).abs() < 0.01).unwrap_or(0);
            let names = scales.iter().map(|s| format!("{:.0}%", s * 100.0)).collect();
            let edit = change.clone();
            row("Size of everything", &stepper("Size of everything", names, now, move |n| edit(&|s| s.scale = scales[n])));
            let sizes = sizes(output);
            if sizes.len() > 1 {
                let now = sizes.iter().position(|s| *s == (screen.width, screen.height)).unwrap_or(0);
                let names = sizes.iter().map(|(w, h)| format!("{w}×{h}")).collect();
                let (edit, output) = (change.clone(), output.clone());
                row("Resolution", &stepper("Resolution", names, now, move |n| {
                    edit(&|s| {
                        (s.width, s.height) = sizes[n];
                        s.refresh = s.refresh.and(rate(&output, sizes[n]));
                    });
                }));
            }
            let now = TURNS.iter().position(|t| t.0 == screen.transform).unwrap_or(0);
            let edit = change.clone();
            let names = TURNS.iter().map(|t| t.1.to_string()).collect();
            row("Turned", &stepper("Turned", names, now, move |n| edit(&|s| s.transform = TURNS[n].0.into())));
        }
        self.page.list.show_all();
    }
}

pub fn page(handle: Handle, back: Rc<dyn Fn()>) -> (gtk::Box, Rc<dyn Fn()>) {
    let page = pagekit::page("Screens", back);
    let answer = ui::boxed(gtk::Orientation::Horizontal, 8, &["grab-card"]);
    let count = ui::text("", &["check-title"], 0.0, None);
    let (keep, undo) = (button("Keep", "Keep this arrangement", true), button("Go back", "Back to the arrangement before", false));
    answer.pack_start(&count, true, true, 0);
    answer.pack_end(&keep, false, false, 0);
    answer.pack_end(&undo, false, false, 0);
    answer.show_all();
    answer.hide();
    answer.set_no_show_all(true);
    page.root.pack_start(&answer, false, false, 0);
    page.root.reorder_child(&answer, 1);
    let root = page.root.clone();
    let view = Rc::new(View { handle, page, answer, count, before: RefCell::default(), left: Cell::default() });
    let v = view.clone();
    keep.connect_clicked(move |_| v.settle(true));
    let v = view.clone();
    undo.connect_clicked(move |_| v.settle(false));
    let v = view.clone();
    glib::timeout_add_local(Duration::from_secs(1), move || {
        if !handle.is_open() {
            // closed without an answer: nobody said that it can be seen
            if let Some(old) = v.before.take() {
                let _ = std::fs::remove_file(displays::question_file());
                std::thread::spawn(move || displays::apply(&old));
            }
            return glib::ControlFlow::Break;
        }
        if v.before.borrow().is_some() {
            v.left.set(v.left.get().saturating_sub(1));
            if v.left.get() == 0 { v.settle(false) } else { v.ask() }
        }
        glib::ControlFlow::Continue
    });
    let start = move || {
        view.page.note.set_text("Each set of screens keeps its own arrangement and gets it back when you plug it in.");
        view.fill();
    };
    (root, Rc::new(start))
}
