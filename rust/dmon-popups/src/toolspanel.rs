//! Dmon Tools: one bar button for everything that has no button of its own.
use crate::host::{Handle, Popup};
use crate::ui::{self, boxed, text};
use crate::{accesspage, doctorpage, exam, focus, grabs, host, motion, notespage, phonepage, privacypage, recordpage, restorepage, screenspage, shield, util};
use gtk::gdk::keys::constants as key;
use gtk::gio;
use gtk::glib;
use gtk::prelude::*;
use gtk_layer_shell::KeyboardMode;
use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;
use std::rc::Rc;

const BAR_HEIGHT: i32 = 34 + 8 + 6;
const GAP: i32 = 10;
const FIREWALL: usize = 0;
const GRAB: usize = 2;
const DOCTOR: usize = 3;

type Back = Rc<dyn Fn()>;
/// Builds a page; the second part fills it each time it is opened.
type Page = fn(Handle, Back) -> (gtk::Box, Back);
/// Tools from this one on: name for `popup.sh tools NAME`, and the page.
const PAGES: [(&str, Page); 7] = [
    ("record", recordpage::page),
    ("phone", phonepage::page),
    ("screens", screenspage::page),
    ("restore", restorepage::page),
    ("privacy", privacypage::page),
    ("access", accesspage::page),
    ("notes", notespage::page),
];
const FIRST_PAGE: usize = 4;
const NOTES: usize = FIRST_PAGE + 6;

/// glyph, title, what it does, shortcut
const TOOLS: [(&str, &str, &str, &str); 10] = [
    ("\u{F0498}", "Dmon Shield", "Firewall, updates and open ports", "Super+Alt+S"),
    ("\u{F13AB}", "Focus mode", "Timer, muted alerts, blocked sites", "Super+Alt+F"),
    ("\u{F113D}", "Text grab", "Read text on screen, and its history", "Super+Alt+T"),
    ("\u{F0003}", "Hotspot doctor", "Finds why phones are slow or offline", ""),
    ("\u{F044B}", "Screen recorder", "Screen, area or one window", "Super+Alt+R"),
    ("\u{F011C}", "Phone", "Files, clipboard, notifications", ""),
    ("\u{F037A}", "Screens", "Arranges and remembers monitors", ""),
    ("\u{F02DA}", "Restore points", "Go back to before an update", ""),
    ("\u{F0565}", "App permissions", "Camera, microphone, files", ""),
    ("\u{F05A4}", "Accessibility", "Text size, magnifier, reader", ""),
];

const TOOL_IDS: [&str; 10] = [
    "dmon:shield",
    "dmon:focus",
    "dmon:grab",
    "dmon:doctor",
    "dmon:recorder",
    "dmon:plus",
    "dmon:screens",
    "dmon:restore",
    "dmon:permissions",
    "dmon:access",
];

fn disabled_dmon_ids() -> std::collections::HashSet<String> {
    let base = std::env::var_os("XDG_DATA_HOME")
        .map(std::path::PathBuf::from)
        .filter(|p| p.is_absolute())
        .or_else(|| std::env::var_os("HOME").map(|h| std::path::PathBuf::from(h).join(".local/share")))
        .unwrap_or_else(|| std::path::PathBuf::from("/tmp"));
    let path = base.join("dmon/disabled-apps.json");
    std::fs::read_to_string(path)
        .ok()
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_default()
}

/// Text grab must not catch this panel.
fn grab(handle: Handle) {
    glib::idle_add_local_once(move || {
        handle.close_now();
        ui::spawn(&[&util::config_home().join("sway/text-grab.sh").to_string_lossy()]);
    });
}

fn open(handle: Handle, tool: usize) {
    ui::open_popup_from(handle, if tool == 0 { &["shield"] } else { &["focus"] });
}

fn icon(glyph: &str) -> gtk::Label {
    let icon = text(glyph, &["tools-icon"], 0.5, None);
    icon.set_ellipsize(gtk::pango::EllipsizeMode::None);
    icon.set_valign(gtk::Align::Center);
    icon
}

fn notes_row(turn: Rc<dyn Fn(Option<usize>)>) -> (gtk::Button, gtk::Label) {
    let button = gtk::Button::new();
    button.style_context().add_class("tools-row");
    button.set_tooltip_text(Some("Sticky notes by date & heading, synced with phone"));
    ui::accessible_name(&button, "Sticky Notes");
    let line = boxed(gtk::Orientation::Horizontal, 12, &[]);
    line.pack_start(&icon("\u{F046E}"), false, false, 0);
    let words = boxed(gtk::Orientation::Vertical, 1, &[]);
    words.pack_start(&text("Sticky Notes", &["tools-title"], 0.0, None), false, false, 0);
    let detail = text("Dates, headings & phone sync", &["tools-detail"], 0.0, Some(38));
    words.pack_start(&detail, false, false, 0);
    line.pack_start(&words, true, true, 0);
    let arrow = text("›", &["tools-detail"], 0.5, None);
    arrow.set_valign(gtk::Align::Center);
    line.pack_end(&arrow, false, false, 0);
    button.add(&line);
    button.connect_clicked(move |_| turn(Some(NOTES)));
    (button, detail)
}

fn exam_row(handle: Handle) -> gtk::Box {
    let row = boxed(gtk::Orientation::Horizontal, 12, &["tools-exam"]);
    row.pack_start(&icon("\u{F0474}"), false, false, 0);
    let words = boxed(gtk::Orientation::Vertical, 1, &[]);
    words.pack_start(&text("Exam mode", &["tools-title"], 0.0, None), false, false, 0);
    let note = text("No interruptions, auto-lock off", &["tools-detail"], 0.0, Some(34));
    words.pack_start(&note, false, false, 0);
    row.pack_start(&words, true, true, 0);
    let toggle = gtk::Switch::new();
    toggle.set_valign(gtk::Align::Center);
    toggle.set_active(exam::active());
    ui::accessible_name(&toggle, "Exam mode");
    row.pack_end(&toggle, false, false, 0);
    toggle.connect_state_set(move |toggle, on| {
        if toggle.state() == on {
            return glib::Propagation::Proceed;
        }
        toggle.set_sensitive(false);
        let (toggle, note) = (toggle.clone(), note.clone());
        glib::spawn_future_local(async move {
            let result = gio::spawn_blocking(move || exam::set(on)).await;
            if !handle.is_open() {
                return;
            }
            match result.unwrap_or_else(|_| Err("Exam mode could not be changed.".into())) {
                Ok(()) => toggle.set_state(on),
                Err(why) => {
                    note.set_text(&why);
                    toggle.set_active(toggle.state());
                }
            }
            toggle.set_sensitive(true);
        });
        glib::Propagation::Stop
    });
    row
}

pub fn build(handle: Handle) -> Popup {
    use gtk::Orientation::{Horizontal, Vertical};
    let window = ui::overlay("wifi-popup", "tools", KeyboardMode::OnDemand);
    window.style_context().add_class("wifi-popup");
    let root = boxed(Vertical, 6, &["wifi-popup-panel", "tools-panel"]);
    root.set_halign(gtk::Align::End);
    root.set_valign(gtk::Align::Start);
    root.set_margin_end(GAP);
    window.add(&root);
    let menu = boxed(Vertical, 6, &[]);
    root.pack_start(&menu, true, true, 0);
    menu.pack_start(&text("Dmon Tools", &["title"], 0.0, None), false, false, 2);
    // Text grab and Hotspot doctor open a page in place of the menu
    let paged = Rc::new(Cell::new(false));
    let slot = boxed(Vertical, 0, &[]);
    root.pack_start(&slot, true, true, 0);
    let pages: Rc<RefCell<Vec<(usize, gtk::Box)>>> = Rc::default();
    let turn: Rc<dyn Fn(Option<usize>)> = Rc::new({
        let (menu, slot, paged, pages) = (menu.clone(), slot.clone(), paged.clone(), pages.clone());
        move |to| {
            paged.set(to.is_some());
            for (tool, page) in pages.borrow().iter() {
                page.set_visible(to == Some(*tool));
            }
            // show_all() on the panel must not bring the menu back
            menu.set_no_show_all(to.is_some());
            menu.set_visible(to.is_none());
            slot.set_visible(to.is_some());
            match to {
                Some(_) => motion::enter_page(&slot),
                None => motion::enter_page(&menu),
            }
        }
    });
    let back = turn.clone();
    let history = grabs::page(move || back(None), move || grab(handle));
    let back = turn.clone();
    let (doctor, examine) = doctorpage::page(handle, move || back(None));
    for (tool, page) in [(GRAB, history), (DOCTOR, doctor)] {
        slot.add(&page);
        pages.borrow_mut().push((tool, page));
    }
    slot.set_no_show_all(true);
    let starts: RefCell<BTreeMap<usize, Back>> = RefCell::default();
    let turn: Rc<dyn Fn(Option<usize>)> = Rc::new(move |to| {
        // built when it is needed: the panel itself opens at once
        if let Some((tool, (_, page))) = to.and_then(|tool| Some((tool, PAGES.get(tool.checked_sub(FIRST_PAGE)?)?)))
            && !starts.borrow().contains_key(&tool)
        {
            let back = turn.clone();
            let (page, start) = page(handle, Rc::new(move || back(None)));
            slot.add(&page);
            pages.borrow_mut().push((tool, page));
            starts.borrow_mut().insert(tool, start);
        }
        turn(to);
        if to == Some(DOCTOR) {
            examine();
        }
        if let Some(start) = to.and_then(|tool| starts.borrow().get(&tool).cloned()) {
            start();
        }
    });

    let grid = gtk::Grid::new();
    grid.set_row_spacing(6);
    grid.set_column_spacing(6);
    grid.set_column_homogeneous(true);
    menu.pack_start(&grid, false, false, 0);
    let left = focus::session().map_or(0, |s| s.left(focus::now())).div_ceil(60);
    let mut details = Vec::new();
    let mut tool_buttons = Vec::new();
    for (at, (glyph, title, detail, keys)) in TOOLS.iter().enumerate() {
        let button = gtk::Button::new();
        button.style_context().add_class("tools-row");
        button.set_tooltip_text(Some(*keys).filter(|k| !k.is_empty()));
        ui::accessible_name(&button, title);
        let line = boxed(Horizontal, 12, &[]);
        line.pack_start(&icon(glyph), false, false, 0);
        let words = boxed(Vertical, 1, &[]);
        words.pack_start(&text(title, &["tools-title"], 0.0, None), false, false, 0);
        let detail = if at == 1 && left > 0 { format!("Running, {left} min left") } else { detail.to_string() };
        let detail = text(&detail, &["tools-detail"], 0.0, Some(22));
        words.pack_start(&detail, false, false, 0);
        line.pack_start(&words, true, true, 0);
        button.add(&line);
        let turn = turn.clone();
        button.connect_clicked(move |_| if at >= GRAB { turn(Some(at)) } else { open(handle, at) });
        grid.attach(&button, (at % 2) as i32, (at / 2) as i32, 1, 1);
        details.push(detail);
        tool_buttons.push(button);
    }
    let (notes_btn, notes_detail) = notes_row(turn.clone());
    menu.pack_start(&notes_btn, false, false, 0);
    menu.pack_start(&exam_row(handle), false, false, 0);
    let named = PAGES.iter().enumerate().map(|(at, (name, _))| (*name, at + FIRST_PAGE));
    let direct = [("grabs", GRAB), ("doctor", DOCTOR)].into_iter().chain(named).find(|(name, _)| host::has_arg(name)).map(|d| d.1);
    if direct.is_some() {
        turn(direct);
    }

    ui::close_on_outside_click(&window, &root, handle);
    window.connect_key_press_event(move |_, event| {
        match event.keyval() {
            key::Escape if paged.get() && direct.is_none() => turn(None),
            key::Escape => ui::close_later(handle),
            _ if paged.get() => return glib::Propagation::Proceed, // typing in the search
            key::_1 => open(handle, 0),
            key::_2 => open(handle, 1),
            key::_3 => turn(Some(GRAB)),
            key::_4 => turn(Some(DOCTOR)),
            _ => return glib::Propagation::Proceed,
        }
        glib::Propagation::Stop
    });

    let details = Rc::new(details);
    let tool_buttons = Rc::new(tool_buttons);
    let notes_btn_ref = notes_btn.clone();
    let notes_detail = Rc::new(notes_detail);
    let (shown, panel) = (window.clone(), root.clone());
    Popup {
        window,
        show: Box::new(move || {
            let disabled = disabled_dmon_ids();
            for (idx, b) in tool_buttons.iter().enumerate() {
                let off = disabled.contains(TOOL_IDS[idx]);
                b.set_no_show_all(off);
                b.set_visible(!off);
            }
            let notes_off = disabled.contains("dmon:notes");
            notes_btn_ref.set_no_show_all(notes_off);
            notes_btn_ref.set_visible(!notes_off);
            motion::show_at_button(&shown, &panel, "tools", BAR_HEIGHT, GAP);
            let (_, summary_text) = notespage::summary();
            notes_detail.set_text(&summary_text);
            glib::spawn_future_local(async move {
                let Ok(firewall) = gio::spawn_blocking(shield::firewall).await else { return };
                if handle.is_open() {
                    let on = firewall.on || firewall.other.is_some();
                    details[FIREWALL].set_text(if on { "Firewall on · updates and ports" } else { "Firewall off · updates and ports" });
                }
            });
        }),
        cleanup: Box::new(|| {}),
    }
}
