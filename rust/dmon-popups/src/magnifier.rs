//! Magnifier (Super+Alt+M): holds the picture of the screen still and enlarges
//! it. The mouse moves over it, the wheel changes the size, a click ends it.
//!
//! Wayland tells no program where the pointer is outside its own windows, so a
//! lens over the live desktop is left to the compositor.
use crate::capture::{Capture, Pixels, Target};
use crate::{motion, overlay, ui, util};
use gtk::cairo::{Filter, ImageSurface};
use gtk::gdk::{self, keys::constants as key};
use gtk::glib;
use gtk::prelude::*;
use gtk_layer_shell::{KeyboardMode, LayerShell};
use std::cell::Cell;
use std::rc::Rc;
use std::time::Duration;

const STEP: f64 = 1.25;
const LIMITS: (f64, f64) = (1.0, 10.0);
const CSS: &str = "
.magnifier-hint { background-color: alpha(@bg1, 0.92); color: @fg; border: 1px solid @border; border-radius: 999px;
  padding: 7px 16px; font-family: 'JetBrainsMono Nerd Font', monospace; font-size: 13px; }";

/// Left or top edge of the shown part: the point under the pointer stays there.
fn edge(pointer: f64, zoom: f64) -> f64 {
    pointer - pointer / zoom
}

fn picture() -> Option<(ImageSurface, String)> {
    let outputs = crate::sway::outputs();
    let output = outputs.iter().find(|o| o["focused"] == true).or_else(|| outputs.first())?;
    let name = output["name"].as_str()?.to_string();
    let mut capture = Capture::connect().ok()?;
    let mut stream = capture.stream(&Target::Screen(name.clone()), false).ok()?;
    let shot = stream.next(Duration::from_secs(2)).ok()??;
    let surface = shot.scaled((0, 0, shot.size.0, shot.size.1), 1.0).and_then(Pixels::surface)?;
    Some((surface, output["transform"].as_str().unwrap_or("normal").to_string()))
}

pub fn main() -> i32 {
    if !overlay::start() {
        return 1;
    }
    // the shortcut again ends it
    let file = util::runtime_dir().join("dmon-magnifier.pid");
    let Some(_lock) = util::single_instance(&file.with_extension("lock")) else {
        if let Ok(pid) = util::read_trim(&file).parse::<i32>()
            && pid > 1
            && std::fs::read(format!("/proc/{pid}/cmdline")).is_ok_and(|c| c.windows(9).any(|w| w == b"magnifier"))
        {
            // SAFETY: a plain signal to our own magnifier checked just above.
            unsafe { libc::kill(pid, libc::SIGTERM) };
        }
        return 0;
    };
    let _ = std::fs::write(&file, std::process::id().to_string());
    let Some((surface, transform)) = picture() else {
        ui::spawn_and_wait(&["notify-send", "-a", "Dmon", "Magnifier", "The screen gave no picture."]);
        return 1;
    };
    if transform != "normal" {
        ui::spawn_and_wait(&["notify-send", "-a", "Dmon", "Magnifier", "It does not work on a turned screen yet. Use Tools, Screens, Size of everything."]);
        return 1;
    }
    let window = overlay::window("dmon-magnifier", CSS);
    window.set_keyboard_mode(KeyboardMode::Exclusive);
    motion::full_screen(&window);
    let stack = gtk::Overlay::new();
    let area = gtk::DrawingArea::new();
    stack.add(&area);
    let hint = ui::label("Wheel or + and − change the size · Click or Esc ends it", &["magnifier-hint"], 0.5);
    hint.set_halign(gtk::Align::Center);
    hint.set_valign(gtk::Align::End);
    hint.set_margin_bottom(28);
    stack.add_overlay(&hint);
    stack.set_overlay_pass_through(&hint, true);
    window.add(&stack);

    let (zoom, wanted) = (Rc::new(Cell::new(1.0f64)), Rc::new(Cell::new(2.0f64)));
    let pointer = Rc::new(Cell::new(None::<(f64, f64)>));
    let (z, p) = (zoom.clone(), pointer.clone());
    area.connect_draw(move |area, cr| {
        let (w, h) = (f64::from(area.allocated_width()), f64::from(area.allocated_height()));
        let (x, y) = p.get().unwrap_or((w / 2.0, h / 2.0));
        let zoom = z.get();
        cr.scale(zoom, zoom);
        cr.translate(-edge(x, zoom), -edge(y, zoom));
        cr.scale(w / f64::from(surface.width()), h / f64::from(surface.height()));
        if cr.set_source_surface(&surface, 0.0, 0.0).is_ok() {
            cr.source().set_filter(if zoom > 4.0 { Filter::Nearest } else { Filter::Bilinear });
            let _ = cr.paint();
        }
        glib::Propagation::Stop
    });
    // glide to the wanted size
    let (z, target) = (zoom.clone(), wanted.clone());
    area.add_tick_callback(move |area, _| {
        let left = target.get() - z.get();
        if left != 0.0 {
            z.set(if left.abs() < 0.01 || !motion::motion_enabled() { target.get() } else { z.get() + left * 0.25 });
            area.queue_draw();
        }
        glib::ControlFlow::Continue
    });
    let change = move |by: f64| wanted.set((wanted.get() * by).clamp(LIMITS.0, LIMITS.1));
    window.add_events(gdk::EventMask::POINTER_MOTION_MASK | gdk::EventMask::SCROLL_MASK | gdk::EventMask::SMOOTH_SCROLL_MASK | gdk::EventMask::BUTTON_RELEASE_MASK);
    let (p, a) = (pointer.clone(), area.clone());
    window.connect_motion_notify_event(move |_, event| {
        p.set(Some(event.position()));
        a.queue_draw();
        glib::Propagation::Stop
    });
    window.connect_enter_notify_event(move |_, event| {
        pointer.set(Some(event.position()));
        area.queue_draw();
        glib::Propagation::Proceed
    });
    let by = change.clone();
    window.connect_scroll_event(move |_, event| {
        match event.direction() {
            gdk::ScrollDirection::Up => by(STEP),
            gdk::ScrollDirection::Down => by(1.0 / STEP),
            _ => by(STEP.powf(-event.delta().1)),
        }
        glib::Propagation::Stop
    });
    window.connect_button_release_event(|_, _| {
        gtk::main_quit();
        glib::Propagation::Stop
    });
    window.connect_key_press_event(move |_, event| {
        match event.keyval() {
            key::plus | key::equal | key::KP_Add | key::Up => change(STEP),
            key::minus | key::KP_Subtract | key::Down => change(1.0 / STEP),
            key::Escape | key::q | key::Return | key::space => gtk::main_quit(),
            _ => return glib::Propagation::Proceed,
        }
        glib::Propagation::Stop
    });
    glib::unix_signal_add_local(libc::SIGTERM, || {
        gtk::main_quit();
        glib::ControlFlow::Break
    });
    glib::timeout_add_local_once(Duration::from_secs(4), move || hint.hide());
    window.show_all();
    gtk::main();
    let _ = std::fs::remove_file(file);
    0
}

#[cfg(test)]
mod tests {
    #[test]
    fn the_point_under_the_pointer_stays_there() {
        for zoom in [1.0, 2.0, 7.5] {
            for x in [0.0, 300.0, 1920.0] {
                let left = super::edge(x, zoom);
                assert!(((x - left) * zoom - x).abs() < 1e-9 && left >= 0.0 && left + 1920.0 / zoom <= 1920.0 + 1e-9);
            }
        }
    }
}
