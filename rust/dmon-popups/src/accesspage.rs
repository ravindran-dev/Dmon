//! Accessibility in Dmon Tools: larger text and pointer, magnifier, screen reader.
use crate::host::Handle;
use crate::pagekit::{self, button, card, stepper, switch, work};
use crate::{hub, ui, util};
use gtk::glib;
use gtk::prelude::*;
use std::rc::Rc;
use std::time::Duration;

const INTERFACE: &str = "org.gnome.desktop.interface";
const TEXT: [f64; 7] = [0.9, 1.0, 1.15, 1.3, 1.5, 1.75, 2.0];
/// The sizes the Dmon pointer is drawn in.
const POINTER: [i32; 5] = [24, 32, 48, 64, 96];

fn gsettings(args: &[&str]) -> Result<String, String> {
    let mut command = vec!["gsettings"];
    command.extend(args);
    match util::run(&command, Duration::from_secs(4)) {
        (true, out) => Ok(out.trim().trim_matches('\'').to_string()),
        (false, _) => Err("The setting could not be changed.".into()),
    }
}

fn set_pointer(size: i32) -> Result<(), String> {
    gsettings(&["set", INTERFACE, "cursor-size", &size.to_string()])?;
    crate::sway::command_checked(&format!("seat * xcursor_theme Dmon {size}")).map_err(|e| e.to_string())
}

/// Orca of this user, started from here or elsewhere.
fn reading() -> bool {
    util::run(&["pgrep", "-u", &util::uid().to_string(), "-x", "orca"], Duration::from_secs(2)).0
}

fn read_aloud(on: bool) -> Result<(), String> {
    gsettings(&["set", INTERFACE, "toolkit-accessibility", if on { "true" } else { "false" }])?;
    gsettings(&["set", "org.gnome.desktop.a11y.applications", "screen-reader-enabled", if on { "true" } else { "false" }])?;
    if on {
        util::spawn_detached(std::process::Command::new("orca").arg("--replace"));
    } else {
        util::run(&["pkill", "-u", &util::uid().to_string(), "-x", "orca"], Duration::from_secs(2));
    }
    Ok(())
}

fn animations(on: bool) -> Result<(), String> {
    match util::run(&[&hub::dmon(), "motion", if on { "full" } else { "off" }], Duration::from_secs(10)) {
        (true, _) => Ok(()),
        _ => Err("The animations could not be changed.".into()),
    }
}

fn nearest(choices: impl Iterator<Item = f64>, value: f64) -> usize {
    choices.enumerate().min_by(|a, b| (a.1 - value).abs().total_cmp(&(b.1 - value).abs())).map_or(0, |c| c.0)
}

pub fn page(handle: Handle, back: Rc<dyn Fn()>) -> (gtk::Box, Rc<dyn Fn()>) {
    let page = Rc::new(pagekit::page("Accessibility", back));
    let root = page.root.clone();
    let start = move || {
        let page = page.clone();
        let state = || {
            let number = |key: &str, other: f64| gsettings(&["get", INTERFACE, key]).ok().and_then(|v| v.parse().ok()).unwrap_or(other);
            (number("text-scaling-factor", 1.0), number("cursor-size", 24.0), reading(), glib::find_program_in_path("orca").is_some())
        };
        work(handle, state, move |(size, pointer, reading, orca)| {
            ui::empty(&page.list);
            let add = |glyph: &str, title: &str, detail: &str, control: &gtk::Widget| {
                page.list.pack_start(&card(glyph, title, detail, &[control]), false, false, 0);
            };
            let failed = |page: &Rc<pagekit::Page>| {
                let note = page.note.clone();
                move |done: Result<(), String>| note.set_text(&done.err().unwrap_or_default())
            };
            let names = TEXT.iter().map(|s| format!("{:.0}%", s * 100.0)).collect();
            let view = page.clone();
            let text = stepper("Text size", names, nearest(TEXT.into_iter(), size), move |n| {
                let to = TEXT[n].to_string();
                work(handle, move || gsettings(&["set", INTERFACE, "text-scaling-factor", &to]).map(drop), failed(&view));
            });
            add("\u{F027F}", "Text size", "In Files, Firefox and other apps", text.upcast_ref());
            let names = POINTER.iter().map(|s| format!("{s}")).collect();
            let view = page.clone();
            let arrow = stepper("Pointer size", names, nearest(POINTER.into_iter().map(f64::from), pointer), move |n| {
                work(handle, move || set_pointer(POINTER[n]), failed(&view));
            });
            add("\u{F01C0}", "Pointer size", "Open apps follow when they restart", arrow.upcast_ref());
            let open = button("Open", "Open the magnifier", true);
            open.connect_clicked(move |_| {
                glib::idle_add_local_once(move || {
                    handle.close_now();
                    glib::timeout_add_local_once(Duration::from_millis(200), || {
                        ui::spawn(&[&util::popups_program().to_string_lossy(), "magnifier"]);
                    });
                });
            });
            add("\u{F034B}", "Magnifier", "Super+Alt+M, on a still picture of the screen", open.upcast_ref());
            let moving = switch(handle, "Animations", crate::motion::full_motion(), &page.note, animations);
            add("\u{F05D8}", "Animations", "Off for a calmer screen", moving.upcast_ref());
            if orca {
                let speak = switch(handle, "Screen reader", reading, &page.note, read_aloud);
                add("\u{F050A}", "Screen reader", "Orca reads apps aloud", speak.upcast_ref());
            } else {
                page.list.pack_start(
                    &card("\u{F050A}", "Screen reader", "Needs Orca. In a terminal, run:\nsudo pacman -Syu orca", &[]), false, false, 0);
            }
            page.list.show_all();
        });
    };
    (root, Rc::new(start))
}

#[cfg(test)]
mod tests {
    #[test]
    fn unknown_sizes_show_the_nearest_step() {
        let at = |v| super::nearest(super::TEXT.into_iter(), v);
        assert_eq!((at(1.0), at(1.26), at(9.0), at(0.1)), (1, 3, 6, 0));
    }
}
