//! A Dmon radial format picker for files from the file manager.
use crate::{anchor, convert, motion, theme, ui, util};
use gtk::gdk::{self, keys::constants as key};
use gtk::{gio, glib, prelude::*};
use gtk_layer_shell::{KeyboardMode, Layer, LayerShell};
use std::cell::RefCell;
use std::f64::consts::{FRAC_PI_2, TAU};
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};

const OUTER: f64 = 165.0;
const INNER: f64 = 71.0;

#[derive(Default)]
struct Wheel {
    files: Vec<PathBuf>,
    formats: Vec<convert::Format>,
    hover: Option<usize>,
    queried_drag: bool,
    pending_drop: Option<(i32, i32, u32)>,
    cancel: Option<Arc<AtomicBool>>,
    status: String,
}

impl Wheel {
    fn set_files(&mut self, files: Vec<PathBuf>) {
        self.formats = if convert::needs_office(&files) {
            Vec::new()
        } else {
            convert::choices(&files)
        };
        self.files = files;
        self.hover = None;
    }

    fn hit(&self, area: &gtk::DrawingArea, x: f64, y: f64) -> Option<usize> {
        let (cx, cy) = center(area);
        let (dx, dy) = (x - cx, y - cy);
        if self.formats.is_empty() || !(INNER..=OUTER).contains(&dx.hypot(dy)) {
            return None;
        }
        let sector = TAU / self.formats.len() as f64;
        Some(((dy.atan2(dx) + FRAC_PI_2 + sector / 2.0).rem_euclid(TAU) / sector) as usize)
    }
}

fn center(area: &gtk::DrawingArea) -> (f64, f64) {
    (
        f64::from(area.allocated_width()) / 2.0,
        f64::from(area.allocated_height()) / 2.0,
    )
}

fn centered(
    cr: &gtk::cairo::Context,
    label: &str,
    x: f64,
    y: f64,
    size: f64,
    weight: gtk::cairo::FontWeight,
) {
    cr.select_font_face("JetBrains Mono", gtk::cairo::FontSlant::Normal, weight);
    cr.set_font_size(size);
    if let Ok(metrics) = cr.text_extents(label) {
        cr.move_to(
            x - metrics.width() / 2.0 - metrics.x_bearing(),
            y - metrics.height() / 2.0 - metrics.y_bearing(),
        );
        let _ = cr.show_text(label);
    }
}

fn draw(
    area: &gtk::DrawingArea,
    cr: &gtk::cairo::Context,
    wheel: &Wheel,
    colors: &std::collections::BTreeMap<String, String>,
) {
    use gtk::cairo::FontWeight::{Bold, Normal};
    let color = |token: &str, alpha| {
        let (r, g, b) = theme::rgb(colors, token);
        cr.set_source_rgba(r, g, b, alpha);
    };
    let (x, y) = center(area);
    color("shadow", 0.28);
    cr.paint().ok();
    let sectors = wheel.formats.len();
    let width = TAU / sectors.max(1) as f64;
    if wheel.cancel.is_none() {
        for (i, format) in wheel.formats.iter().enumerate() {
            let angle = i as f64 * width - FRAC_PI_2;
            let start = angle - width / 2.0 + 0.035;
            let end = angle + width / 2.0 - 0.035;
            cr.new_path();
            cr.arc(x, y, OUTER, start, end);
            cr.arc_negative(x, y, INNER + 5.0, end, start);
            cr.close_path();
            let selected = wheel.hover == Some(i);
            color(if selected { "accent" } else { "surface" }, 0.98);
            cr.fill_preserve().ok();
            color(if selected { "accent" } else { "border" }, 1.0);
            cr.set_line_width(1.5);
            cr.stroke().ok();
            let radius = (OUTER + INNER) / 2.0;
            color(if selected { "on_accent" } else { "fg" }, 1.0);
            centered(
                cr,
                format.1,
                x + radius * angle.cos(),
                y + radius * angle.sin(),
                14.0,
                Bold,
            );
        }
    }
    cr.new_path();
    let radius = if wheel.cancel.is_some() || sectors == 0 {
        110.0
    } else {
        INNER
    };
    cr.arc(x, y, radius, 0.0, TAU);
    color("bg1", 0.98);
    cr.fill_preserve().ok();
    color("border", 1.0);
    cr.stroke().ok();
    let (top, bottom) = if wheel.cancel.is_some() {
        (wheel.status.as_str(), "Esc to cancel")
    } else if wheel.files.is_empty() {
        ("Choose files", "Drop files or press Enter")
    } else if convert::needs_office(&wheel.files) {
        ("Word converter needed", "Install LibreOffice or OnlyOffice")
    } else if sectors == 0 {
        let problem = if wheel.files.iter().any(|file| !convert::supports(file)) {
            "Unsupported file type"
        } else {
            "No shared format"
        };
        (problem, "Choose different files")
    } else {
        (
            wheel
                .hover
                .and_then(|i| wheel.formats.get(i))
                .map_or("Convert to", |f| f.1),
            "Change files",
        )
    };
    color("fg", 1.0);
    centered(cr, top, x, y - 10.0, 15.0, Bold);
    color("fg2", 1.0);
    centered(cr, bottom, x, y + 15.0, 11.0, Normal);
    if !wheel.files.is_empty() && wheel.cancel.is_none() {
        let source = if wheel.files.len() == 1 {
            util::clip(
                &wheel.files[0]
                    .file_name()
                    .unwrap_or_default()
                    .to_string_lossy(),
                44,
            )
        } else {
            format!("{} files selected", wheel.files.len())
        };
        let extent = if sectors == 0 { radius } else { OUTER };
        color("fg", 1.0);
        centered(cr, &source, x, y + extent + 23.0, 13.0, Bold);
        color("fg2", 1.0);
        let hint = if sectors == 0 {
            "Enter · Choose files"
        } else {
            "Click a format · Arrow keys + Enter · Ctrl+O to change files"
        };
        centered(cr, hint, x, y + extent + 43.0, 11.0, Normal);
    }
}

fn choose_files(owner: &gtk::Window, area: &gtk::DrawingArea, state: &Rc<RefCell<Wheel>>) {
    let (owner, area, state) = (owner.clone(), area.clone(), state.clone());
    glib::idle_add_local_once(move || {
        let dialog = gtk::FileChooserDialog::builder()
            .title("Choose files to convert")
            .action(gtk::FileChooserAction::Open)
            .modal(true)
            .default_width(820)
            .default_height(520)
            .build();
        dialog.add_buttons(&[
            ("Cancel", gtk::ResponseType::Cancel),
            ("Choose", gtk::ResponseType::Accept),
        ]);
        dialog.set_default_response(gtk::ResponseType::Accept);
        dialog.set_select_multiple(true);
        let initial = state
            .borrow()
            .files
            .first()
            .and_then(|file| file.parent().map(PathBuf::from))
            .or_else(|| glib::user_special_dir(glib::UserDirectory::Downloads));
        if let Some(folder) = initial {
            dialog.set_current_folder(folder);
        }
        owner.hide();
        dialog.connect_response(move |dialog, response| {
            if response == gtk::ResponseType::Accept {
                state.borrow_mut().set_files(dialog.filenames());
            }
            // The chooser owns no shared widgets and is finished with this response.
            unsafe { dialog.destroy() };
            owner.show_all();
            area.grab_focus();
            area.queue_draw();
        });
        dialog.show_all();
    });
}

fn begin(state: &Rc<RefCell<Wheel>>, area: &gtk::DrawingArea, index: usize) {
    let (files, format, cancel) = {
        let mut wheel = state.borrow_mut();
        if wheel.cancel.is_some() {
            return;
        }
        let Some(format) = wheel.formats.get(index).copied() else {
            return;
        };
        let cancel = Arc::new(AtomicBool::new(false));
        wheel.cancel = Some(cancel.clone());
        wheel.status = format!("Making {}", format.1);
        (wheel.files.clone(), format, cancel)
    };
    area.queue_draw();
    glib::spawn_future_local(async move {
        let result = gio::spawn_blocking(move || {
            let mut total = 0;
            let mut failures = Vec::new();
            for file in &files {
                if cancel.load(Ordering::Relaxed) {
                    break;
                }
                match convert::one(file, format, &cancel) {
                    Ok(count) => total += count,
                    Err(error) => failures.push(format!(
                        "{}: {error}",
                        file.file_name().unwrap_or_default().to_string_lossy()
                    )),
                }
            }
            let heading = if cancel.load(Ordering::Relaxed) {
                "Conversion cancelled"
            } else if failures.is_empty() {
                "Conversion complete"
            } else {
                "Some files could not be converted"
            };
            let mut detail = format!(
                "{total} {} {}.",
                format.1,
                if total == 1 {
                    "copy saved"
                } else {
                    "copies saved"
                }
            );
            if let Some(error) = failures.first() {
                detail.push_str(&format!("\n{}", util::clip(error, 160)));
            }
            (heading, detail)
        })
        .await;
        match result {
            Ok((heading, detail)) => {
                ui::spawn(&["notify-send", "-a", "Dmon Format Wheel", heading, &detail])
            }
            Err(_) => ui::spawn(&[
                "notify-send",
                "-a",
                "Dmon Format Wheel",
                "Conversion failed",
            ]),
        }
        gtk::main_quit();
    });
}

pub fn run(files: Vec<PathBuf>) -> i32 {
    if gtk::init().is_err() {
        return 1;
    }
    let window = gtk::Window::new(gtk::WindowType::Toplevel);
    window.set_app_paintable(true);
    if let Some(visual) = WidgetExt::screen(&window).and_then(|screen| screen.rgba_visual()) {
        window.set_visual(Some(&visual));
    }
    window.init_layer_shell();
    window.set_namespace("dmon-format-wheel");
    window.set_layer(Layer::Overlay);
    window.set_exclusive_zone(-1);
    window.set_keyboard_mode(KeyboardMode::Exclusive);
    if let Some(monitor) = anchor::active_monitor(&window) {
        window.set_monitor(&monitor);
    }
    motion::full_screen(&window);
    let area = gtk::DrawingArea::new();
    area.set_can_focus(true);
    area.add_events(
        gdk::EventMask::POINTER_MOTION_MASK
            | gdk::EventMask::BUTTON_PRESS_MASK
            | gdk::EventMask::BUTTON_RELEASE_MASK,
    );
    window.add(&area);
    let state = Rc::new(RefCell::new(Wheel::default()));
    state.borrow_mut().set_files(files);
    let colors = theme::tokens();
    let view = state.clone();
    area.connect_draw(move |area, cr| {
        draw(area, cr, &view.borrow(), &colors);
        glib::Propagation::Stop
    });
    let view = state.clone();
    area.connect_motion_notify_event(move |area, event| {
        let (x, y) = event.position();
        let mut wheel = view.borrow_mut();
        wheel.hover = wheel.hit(area, x, y);
        area.queue_draw();
        glib::Propagation::Proceed
    });
    let view = state.clone();
    let owner = window.downgrade();
    area.connect_button_release_event(move |area, event| {
        if event.button() != 1 {
            return glib::Propagation::Proceed;
        }
        if view.borrow().cancel.is_some() {
            return glib::Propagation::Stop;
        }
        let (x, y) = event.position();
        let (selected, chooser) = {
            let wheel = view.borrow();
            let (cx, cy) = center(area);
            (
                wheel.hit(area, x, y),
                (x - cx).hypot(y - cy)
                    < if wheel.formats.is_empty() {
                        110.0
                    } else {
                        INNER
                    },
            )
        };
        if let Some(index) = selected {
            begin(&view, area, index);
        } else if chooser && let Some(owner) = owner.upgrade() {
            choose_files(&owner, area, &view);
        } else {
            gtk::main_quit();
        }
        glib::Propagation::Stop
    });
    area.drag_dest_set(
        gtk::DestDefaults::empty(),
        &[gtk::TargetEntry::new(
            "text/uri-list",
            gtk::TargetFlags::empty(),
            0,
        )],
        gdk::DragAction::COPY,
    );
    let view = state.clone();
    area.connect_drag_motion(move |area, context, x, y, time| {
        let mut wheel = view.borrow_mut();
        if wheel.cancel.is_some() {
            return false;
        }
        wheel.hover = wheel.hit(area, x.into(), y.into());
        let query = !std::mem::replace(&mut wheel.queried_drag, true);
        drop(wheel);
        if query {
            area.drag_get_data(context, &gdk::Atom::intern("text/uri-list"), time);
        }
        context.drag_status(gdk::DragAction::COPY, time);
        area.queue_draw();
        true
    });
    let view = state.clone();
    area.connect_drag_data_received(move |area, context, x, y, data, _, _| {
        let mut wheel = view.borrow_mut();
        if wheel.cancel.is_some() {
            return;
        }
        let files: Vec<_> = data
            .uris()
            .into_iter()
            .filter_map(|uri| gio::File::for_uri(&uri).path())
            .collect();
        let dropped = wheel.pending_drop.take();
        let accepted = !files.is_empty();
        if accepted {
            wheel.set_files(files);
            let (x, y) = dropped.map_or((x, y), |(x, y, _)| (x, y));
            wheel.hover = wheel.hit(area, x.into(), y.into());
        }
        let selected = wheel.hover;
        drop(wheel);
        if let Some((_, _, time)) = dropped {
            context.drag_finish(accepted, false, time);
            if accepted && let Some(index) = selected {
                begin(&view, area, index);
            }
        }
        area.queue_draw();
    });
    let view = state.clone();
    area.connect_drag_leave(move |_, _, _| view.borrow_mut().queried_drag = false);
    let view = state.clone();
    area.connect_drag_drop(move |area, context, x, y, time| {
        if view.borrow().cancel.is_some() {
            return false;
        }
        view.borrow_mut().pending_drop = Some((x, y, time));
        area.drag_get_data(context, &gdk::Atom::intern("text/uri-list"), time);
        true
    });
    let view = state.clone();
    let key_area = area.clone();
    window.connect_key_press_event(move |owner, event| {
        let pressed = event.keyval();
        let mut wheel = view.borrow_mut();
        if pressed == key::Escape {
            if let Some(cancel) = &wheel.cancel {
                cancel.store(true, Ordering::Relaxed);
                wheel.status = "Cancelling…".into();
                key_area.queue_draw();
            } else {
                gtk::main_quit();
            }
        } else if wheel.cancel.is_none() {
            let enter = matches!(pressed, key::Return | key::KP_Enter);
            if (enter && wheel.formats.is_empty())
                || (matches!(pressed, key::o | key::O)
                    && event.state().contains(gdk::ModifierType::CONTROL_MASK))
            {
                drop(wheel);
                choose_files(owner, &key_area, &view);
                return glib::Propagation::Stop;
            }
            let count = wheel.formats.len();
            if count == 0 {
                return glib::Propagation::Proceed;
            }
            match pressed {
                key::Right | key::Down | key::Tab => {
                    wheel.hover = Some(wheel.hover.map_or(0, |i| (i + 1) % count))
                }
                key::Left | key::Up | key::ISO_Left_Tab => {
                    wheel.hover = Some(wheel.hover.map_or(count - 1, |i| (i + count - 1) % count))
                }
                key::Return | key::KP_Enter => {
                    let index = wheel.hover.unwrap_or(0);
                    drop(wheel);
                    begin(&view, &key_area, index);
                    return glib::Propagation::Stop;
                }
                _ => return glib::Propagation::Proceed,
            }
            key_area.queue_draw();
        }
        glib::Propagation::Stop
    });
    window.connect_delete_event(move |_, _| {
        let wheel = state.borrow();
        if let Some(cancel) = &wheel.cancel {
            cancel.store(true, Ordering::Relaxed);
        } else {
            gtk::main_quit();
        }
        glib::Propagation::Stop
    });
    window.show_all();
    area.grab_focus();
    gtk::main();
    0
}
