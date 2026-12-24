//! What Text grab has read: a small history with times, kept only on this computer.
use crate::account::{date_of, format, now};
use crate::texttoast::copy;
use crate::ui::{self, boxed, text};
use crate::util;
use gtk::glib::{self, DateTime};
use gtk::pango::EllipsizeMode;
use gtk::prelude::*;
use serde::{Deserialize, Serialize};
use std::cell::{Cell, RefCell};
use std::path::PathBuf;
use std::rc::Rc;
use std::time::Duration;

const KEPT: usize = 200;
const LIST_HEIGHT: i32 = 430;
const PREVIEW_LINES: i32 = 3;
/// Fits beside the copy button: wider, and the list is measured a line too short.
const CHARS: i32 = 41;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Grab {
    /// Milliseconds since 1970: also what identifies it.
    pub at: i64,
    pub text: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub translations: Vec<(String, String)>,
}

fn path() -> PathBuf {
    util::env_path("XDG_STATE_HOME").unwrap_or_else(|| util::home().join(".local/state")).join("dmon/text-grabs.json")
}

/// Newest first.
pub fn read() -> Vec<Grab> {
    std::fs::read(path()).ok().and_then(|data| serde_json::from_slice(&data).ok()).unwrap_or_default()
}

fn change(edit: impl FnOnce(&mut Vec<Grab>)) {
    // the toast and the Tools page are two processes: one change at a time
    let _lock = util::lock_within(&path().with_extension("lock"), std::time::Duration::from_secs(2));
    let mut all = read();
    edit(&mut all);
    all.truncate(KEPT);
    // readable by this user only
    if let Err(why) = serde_json::to_vec(&all).map_err(Into::into).and_then(|data| util::write_atomic(&path(), &data)) {
        eprintln!("text grab history: {why}");
    }
}

pub fn add(content: &str) -> i64 {
    let at = (util::now() * 1000.0) as i64;
    change(|all| all.insert(0, Grab { at, text: content.into(), translations: Vec::new() }));
    at
}

fn put_translation(all: &mut [Grab], at: i64, language: &str, translation: &str) {
    if let Some(grab) = all.iter_mut().find(|g| g.at == at) {
        grab.translations.retain(|(l, _)| l != language);
        grab.translations.push((language.into(), translation.into()));
    }
}

pub fn translated(at: i64, language: &str, translation: &str) {
    change(|all| put_translation(all, at, language, translation));
}

fn when(at: &DateTime, today: &DateTime) -> String {
    let clock = format(at, "%H:%M");
    if date_of(at) == date_of(today) {
        return format!("Today · {clock}");
    }
    if today.add_days(-1).is_ok_and(|y| date_of(at) == date_of(&y)) {
        return format!("Yesterday · {clock}");
    }
    format!("{} · {clock}", format(at, if at.year() == today.year() { "%a %-d %b" } else { "%-d %b %Y" }))
}

fn matches(grab: &Grab, query: &str) -> bool {
    let has = |s: &str| s.to_lowercase().contains(query);
    query.is_empty() || has(&grab.text) || grab.translations.iter().any(|(l, t)| has(l) || has(t))
}

fn copy_button(content: &str) -> gtk::Button {
    let button = gtk::Button::with_label("Copy");
    button.style_context().add_class("grab-copy");
    button.set_valign(gtk::Align::Start);
    let content = content.to_string();
    button.connect_clicked(move |button| {
        let done = copy(&content);
        button.set_label(if done { "Copied" } else { "Failed" });
        ui::set_class(button, "copied", done);
        let button = button.clone();
        glib::timeout_add_local_once(Duration::from_millis(1500), move || {
            button.set_label("Copy");
            ui::set_class(&button, "copied", false);
        });
    });
    button
}

/// The text, cut to a few lines until it is clicked, and its copy button.
fn passage(content: &str, class: &str, name: &str) -> gtk::Box {
    let line = boxed(gtk::Orientation::Horizontal, 8, &[]);
    let words = text(content, &["grab-text", class], 0.0, Some(CHARS));
    words.set_line_wrap_mode(gtk::pango::WrapMode::WordChar);
    let fold = |words: &gtk::Label, folded: bool| {
        words.set_lines(if folded { PREVIEW_LINES } else { -1 });
        words.set_ellipsize(if folded { EllipsizeMode::End } else { EllipsizeMode::None });
    };
    fold(&words, true);
    let open = gtk::Button::new();
    open.style_context().add_class("grab-open");
    open.set_tooltip_text(Some("Show all or less"));
    open.add(&words);
    let folded = Cell::new(true);
    open.connect_clicked(move |_| {
        folded.set(!folded.get());
        fold(&words, folded.get());
    });
    line.pack_start(&open, true, true, 0);
    let button = copy_button(content);
    ui::accessible_name(&button, name);
    line.pack_end(&button, false, false, 0);
    line
}

struct Page {
    list: gtk::Box,
    search: gtk::Entry,
    clear: gtk::Button,
    sure: Cell<bool>,
    grabs: RefCell<Vec<Grab>>,
}

impl Page {
    fn fill(self: &Rc<Self>) {
        ui::empty(&self.list);
        self.ask(false);
        let query = self.search.text().trim().to_lowercase();
        let (grabs, today) = (self.grabs.borrow(), now());
        self.clear.set_visible(!grabs.is_empty());
        self.search.set_visible(!grabs.is_empty());
        for grab in grabs.iter().filter(|g| matches(g, &query)) {
            self.list.pack_start(&self.card(grab, &today), false, false, 0);
        }
        if self.list.children().is_empty() {
            let note = if grabs.is_empty() { "Nothing yet. Text you grab is kept here with its time." } else { "No match." };
            self.list.pack_start(&text(note, &["tools-detail", "grab-empty"], 0.5, Some(CHARS)), false, false, 0);
        }
        self.list.show_all();
    }

    fn card(self: &Rc<Self>, grab: &Grab, today: &DateTime) -> gtk::Box {
        let card = boxed(gtk::Orientation::Vertical, 5, &["grab-card"]);
        let head = boxed(gtk::Orientation::Horizontal, 6, &[]);
        let time = DateTime::from_unix_local(grab.at / 1000).map(|t| when(&t, today)).unwrap_or_default();
        head.pack_start(&text(&time, &["grab-time"], 0.0, None), true, true, 0);
        let remove = gtk::Button::with_label("✕");
        remove.style_context().add_class("grab-remove");
        remove.set_tooltip_text(Some("Remove from the history"));
        ui::accessible_name(&remove, "Remove from the history");
        let (page, at) = (self.clone(), grab.at);
        remove.connect_clicked(move |_| {
            let page = page.clone();
            // not while the button that goes away is still being clicked
            glib::idle_add_local_once(move || page.edit(|all| all.retain(|g| g.at != at)));
        });
        head.pack_end(&remove, false, false, 0);
        card.pack_start(&head, false, false, 0);
        card.pack_start(&passage(&grab.text, "original", "Copy text"), false, false, 0);
        for (language, translation) in &grab.translations {
            card.pack_start(&text(language, &["grab-language"], 0.0, None), false, false, 0);
            card.pack_start(&passage(translation, "translation", "Copy translation"), false, false, 0);
        }
        card
    }

    fn edit(self: &Rc<Self>, edit: impl FnOnce(&mut Vec<Grab>)) {
        change(edit);
        self.grabs.replace(read());
        self.fill();
    }

    fn ask(&self, sure: bool) {
        self.sure.set(sure);
        self.clear.set_label(if sure { "Remove all?" } else { "Clear" });
        ui::set_class(&self.clear, "sure", sure);
    }
}

/// The page inside Dmon Tools. `back` returns to the menu, `grab` starts a new one.
pub fn page(back: impl Fn() + 'static, grab: impl Fn() + 'static) -> gtk::Box {
    use gtk::Orientation::{Horizontal, Vertical};
    let root = boxed(Vertical, 8, &["grabs-page"]);
    let head = boxed(Horizontal, 8, &[]);
    let button = |caption: &str, name: &str| {
        let button = gtk::Button::with_label(caption);
        button.style_context().add_class("grab-copy");
        ui::accessible_name(&button, name);
        button
    };
    let menu = button("‹", "Back to Dmon Tools");
    menu.connect_clicked(move |_| back());
    head.pack_start(&menu, false, false, 0);
    head.pack_start(&text("Text grab", &["title"], 0.0, None), true, true, 0);
    let new = button("Grab text", "Grab text from the screen");
    new.style_context().add_class("grab-new");
    new.set_tooltip_text(Some("Super+Alt+T"));
    new.connect_clicked(move |_| grab());
    let clear = button("Clear", "Clear the history");
    head.pack_end(&new, false, false, 0);
    head.pack_end(&clear, false, false, 0);
    root.pack_start(&head, false, false, 0);

    let search = gtk::Entry::new();
    search.set_placeholder_text(Some("Search the history"));
    search.style_context().add_class("grab-search");
    root.pack_start(&search, false, false, 0);
    let scroller = gtk::ScrolledWindow::new(None::<&gtk::Adjustment>, None::<&gtk::Adjustment>);
    scroller.set_policy(gtk::PolicyType::Never, gtk::PolicyType::Automatic);
    scroller.set_max_content_height(LIST_HEIGHT);
    scroller.set_propagate_natural_height(true);
    let list = boxed(Vertical, 8, &["grab-list"]);
    scroller.add(&list);
    root.pack_start(&scroller, true, true, 0);
    root.show_all();

    let page = Rc::new(Page { list, search, clear, sure: Cell::new(false), grabs: RefCell::new(read()) });
    page.fill();
    let view = page.clone();
    page.search.connect_changed(move |_| view.fill());
    let view = page.clone();
    page.clear.connect_clicked(move |_| if view.sure.get() { view.edit(Vec::clear) } else { view.ask(true) });
    root
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn times_read_naturally() {
        let at = |y, m, d, h| DateTime::from_local(y, m, d, h, 5, 0.0).unwrap();
        let today = at(2026, 1, 1, 9);
        assert_eq!(when(&at(2026, 1, 1, 8), &today), "Today · 08:05");
        assert_eq!(when(&at(2025, 12, 31, 23), &today), "Yesterday · 23:05");
        assert!(when(&at(2025, 12, 24, 14), &today).ends_with("2025 · 14:05"));
    }

    #[test]
    fn a_translation_joins_its_text_and_can_be_searched() {
        let mut all = vec![Grab { at: 2, text: "Hello".into(), translations: vec![] }, Grab { at: 1, text: "Old".into(), translations: vec![] }];
        put_translation(&mut all, 2, "Spanish", "Buenas");
        put_translation(&mut all, 2, "Spanish", "Hola");
        put_translation(&mut all, 9, "Spanish", "gone");
        assert_eq!(all[0].translations, [("Spanish".to_string(), "Hola".to_string())]);
        assert!(all[1].translations.is_empty());
        assert!(matches(&all[0], "hol") && matches(&all[0], "hello") && !matches(&all[1], "hol"));
        let saved = serde_json::to_vec(&all).unwrap();
        assert_eq!(serde_json::from_slice::<Vec<Grab>>(&saved).unwrap(), all);
    }
}
