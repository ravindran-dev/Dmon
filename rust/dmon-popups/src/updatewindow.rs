//! The update window: look through what is waiting, start it, watch it.
use crate::ui::{self, boxed, set_class, text};
use crate::update::{self, End, Progress, Waiting};
use crate::{overlay, util};
use gtk::gio;
use gtk::glib;
use gtk::prelude::*;
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::Duration;

const APP: &str = "org.dmon.Update";
const CSS: &str = include_str!("../assets/update.css");
const WRAP: i32 = 70;

struct View {
    window: gtk::Window,
    subtitle: gtk::Label,
    stack: gtk::Stack,
    notes: gtk::Box,
    search: gtk::SearchEntry,
    list: gtk::ListBox,
    empty: gtk::Label,
    stage: gtk::Label,
    detail: gtk::Label,
    bar: gtk::ProgressBar,
    log: gtk::TextView,
    log_area: gtk::Expander,
    /// A tick or a warning above the result.
    mark: gtk::Label,
    result: gtk::Label,
    result_note: gtk::Label,
    again: gtk::Button,
    terminal: gtk::Button,
    restart: gtk::Button,
    undo: gtk::Button,
    close: gtk::Button,
    start: gtk::Button,
    /// Lower-case names, in the order of the rows.
    names: RefCell<Vec<String>>,
    shown: Cell<usize>,
    watching: Cell<bool>,
}

fn button(caption: &str, primary: bool) -> gtk::Button {
    let button = gtk::Button::with_label(caption);
    button.style_context().add_class("update-button");
    set_class(&button, "primary", primary);
    button.set_no_show_all(true);
    button
}

fn row(package: &update::Package) -> gtk::ListBoxRow {
    let line = boxed(gtk::Orientation::Horizontal, 10, &[]);
    let words = boxed(gtk::Orientation::Vertical, 1, &[]);
    let head = boxed(gtk::Orientation::Horizontal, 8, &[]);
    head.pack_start(&text(&package.name, &["update-name"], 0.0, None), false, false, 0);
    if let Some(severity) = &package.fixes {
        head.pack_start(&text(&format!("security fix · {severity}"), &["update-badge", "urgent"], 0.5, None), false, false, 0);
    } else if package.exposed {
        head.pack_start(&text("important", &["update-badge"], 0.5, None), false, false, 0);
    }
    words.pack_start(&head, false, false, 0);
    let versions = text(&format!("{}  →  {}", package.old, package.new), &["update-note"], 0.0, None);
    versions.set_max_width_chars(56);
    words.pack_start(&versions, false, false, 0);
    line.pack_start(&words, true, true, 0);
    line.pack_end(&text(&update::size(package.bytes), &["update-note"], 1.0, None), false, false, 0);
    let row = gtk::ListBoxRow::new();
    row.set_selectable(false);
    row.set_activatable(false);
    row.add(&line);
    row
}

impl View {
    fn buttons(&self, shown: &[&gtk::Button]) {
        for button in [&self.again, &self.terminal, &self.undo, &self.restart, &self.close, &self.start] {
            button.set_visible(shown.contains(&button));
        }
    }

    fn page(&self, name: &str) {
        self.stack.set_visible_child_name(name);
    }

    fn note(&self, message: &str, class: &str, link: Option<&str>) {
        let line = boxed(gtk::Orientation::Horizontal, 10, &["update-notice", class]);
        line.pack_start(&text(message, &["update-notice-text"], 0.0, Some(WRAP - 12)), true, true, 0);
        if let Some(link) = link {
            let open = button("Read", false);
            open.set_valign(gtk::Align::Center);
            let link = link.to_string();
            open.connect_clicked(move |_| ui::spawn(&["xdg-open", &link]));
            open.show();
            line.pack_end(&open, false, false, 0);
        }
        self.notes.pack_start(&line, false, false, 0);
        self.notes.show_all();
        line.show_all();
    }

    fn check(self: &Rc<Self>, failed: Option<&'static str>) {
        self.page("busy");
        self.subtitle.set_text("Checking for updates…");
        self.buttons(&[]);
        let view = self.clone();
        glib::spawn_future_local(async move {
            let found = gio::spawn_blocking(update::waiting).await;
            match found.unwrap_or_else(|_| Err("Couldn't check for updates.".into())) {
                Ok(waiting) => view.fill(&waiting, failed),
                Err(why) => {
                    view.subtitle.set_text("");
                    view.finish_page(false, "Couldn't check for updates", &why);
                    view.buttons(&[&view.again, &view.close]);
                }
            }
        });
    }

    fn fill(&self, waiting: &Waiting, failed: Option<&str>) {
        ui::empty(&self.list);
        ui::empty(&self.notes);
        let count = waiting.packages.len();
        if count == 0 {
            self.subtitle.set_text("");
            self.finish_page(true, "Everything is up to date", "There is nothing to install.");
            return self.buttons(&[&self.again, &self.close]);
        }
        let plural = if count == 1 { "update" } else { "updates" };
        let download = if waiting.bytes > 0 { format!(" · {} to download", update::size(waiting.bytes)) } else { String::new() };
        self.subtitle.set_text(&format!("{count} {plural}{download}"));
        if let Some(why) = failed {
            self.note(why, "urgent", None);
        }
        if let Some(warning) = update::battery_warning() {
            self.note(&warning, "urgent", None);
        }
        for (title, link) in &waiting.news {
            self.note(&format!("Arch news: {title}"), "news", Some(link));
        }
        self.names.replace(waiting.packages.iter().map(|p| p.name.to_lowercase()).collect());
        waiting.packages.iter().for_each(|p| self.list.add(&row(p)));
        self.list.show_all();
        self.filter();
        self.start.set_label(&if count == 1 { "Install 1 update".into() } else { format!("Install all {count}") });
        self.page("list");
        self.buttons(&[&self.again, &self.start]);
        self.start.grab_focus();
    }

    fn filter(&self) {
        self.shown.set(0);
        self.list.invalidate_filter();
        self.empty.set_visible(self.shown.get() == 0);
    }

    fn begin(self: &Rc<Self>) {
        match update::start() {
            Ok(()) => self.watch(),
            Err(why) => self.note(&why, "urgent", None),
        }
    }

    /// Follow an update, also one that an earlier window started.
    fn watch(self: &Rc<Self>) {
        self.page("progress");
        self.subtitle.set_text("");
        self.buttons(&[&self.close]);
        self.close.set_label("Hide window");
        self.watching.set(true);
        let (view, seen) = (self.clone(), Cell::new(0));
        glib::timeout_add_local(Duration::from_millis(300), move || {
            let ended = update::ended(); // before the log, so the log is complete
            let log = update::log();
            let progress = update::progress(&log);
            if seen.replace(log.len()) != log.len() || log.is_empty() {
                view.show_progress(&progress, &log);
            }
            if update::asked_to_show() || ended.is_some() {
                view.window.present();
            }
            let Some(end) = ended else { return glib::ControlFlow::Continue };
            view.watching.set(false);
            view.close.set_label("Close");
            view.end(end, &progress);
            glib::ControlFlow::Break
        });
    }

    /// A running update keeps this process, to report how it ended.
    fn leave(&self) {
        if self.watching.get() { self.window.hide() } else { gtk::main_quit() }
    }

    fn show_progress(&self, progress: &Progress, log: &str) {
        self.stage.set_text(&progress.stage);
        self.detail.set_text(&progress.detail);
        self.bar.set_fraction(progress.fraction);
        if let Some(buffer) = self.log.buffer() {
            buffer.set_text(log);
            if let Some(mark) = buffer.create_mark(None, &buffer.end_iter(), false) {
                self.log.scroll_to_mark(&mark, 0.0, false, 0.0, 1.0);
                buffer.delete_mark(&mark);
            }
        }
    }

    fn finish_page(&self, good: bool, title: &str, detail: &str) {
        self.mark.set_text(if good { "\u{F012C}" } else { "\u{F0026}" });
        set_class(&self.mark, "bad", !good);
        self.result_note.set_visible(!detail.is_empty());
        self.result.set_text(title);
        self.result_note.set_text(detail);
        self.page("result");
    }

    fn end(self: &Rc<Self>, end: End, progress: &Progress) {
        match end {
            End::Refused => return self.check(Some("Nothing was changed: the password was not confirmed.")),
            End::Failed => {
                let why = if progress.error.is_empty() { "pacman stopped before it was done." } else { &progress.error };
                let next = if progress.changing {
                    "Some packages may already be installed. Continue in the terminal, and don't restart before it is fixed."
                } else {
                    "Nothing was installed. The terminal lets you answer pacman's questions."
                };
                self.finish_page(false, "The update didn't finish", &format!("{why}\n\n{next}"));
                self.buttons(&[&self.again, &self.terminal, &self.close]);
                self.undo.set_visible(progress.changing && crate::restorepage::installed());
            }
            End::Done => {
                let mut lines = Vec::new();
                if progress.restart {
                    lines.push("Restart to use the new system parts. Save your work first.".to_string());
                }
                if !progress.pacnew.is_empty() {
                    lines.push(format!("New default settings to look at (pacdiff helps):\n{}", progress.pacnew.join("\n")));
                }
                let title = match progress.upgraded {
                    0 => "Everything is up to date".to_string(),
                    1 => "1 package updated".into(),
                    n => format!("{n} packages updated"),
                };
                self.finish_page(true, &title, &lines.join("\n\n"));
                self.buttons(&[&self.close]);
                self.restart.set_visible(progress.restart);
                self.undo.set_visible(progress.upgraded > 0 && crate::restorepage::installed());
                glib::spawn_future_local(async { drop(gio::spawn_blocking(update::finish).await) });
            }
        }
        let title = self.result.text();
        ui::spawn(&["notify-send", "-a", "System update", "-i", "system-software-update-symbolic", &title]);
    }

    fn open_terminal(&self) {
        let Some(terminal) = ["kitty", "foot"].into_iter().find(|t| glib::find_program_in_path(t).is_some()) else { return };
        let script = "PATH=\"$HOME/.local/bin:$PATH\"; dmon update --run; printf '\\nPress Enter to close '; read -r _";
        ui::spawn(&[terminal, "--title", "Dmon update", "sh", "-c", script]);
        gtk::main_quit();
    }
}

fn scrolled(child: &impl IsA<gtk::Widget>) -> gtk::ScrolledWindow {
    let area = gtk::ScrolledWindow::new(gtk::Adjustment::NONE, gtk::Adjustment::NONE);
    area.set_policy(gtk::PolicyType::Never, gtk::PolicyType::Automatic);
    area.add(child);
    area
}

fn build() -> gtk::Window {
    use gtk::Orientation::{Horizontal, Vertical};
    let window = gtk::Window::new(gtk::WindowType::Toplevel);
    window.set_title("System update");
    window.set_default_size(680, 640);
    window.style_context().add_class("update-window");
    overlay::style(&window, CSS);
    overlay::follow_theme();
    let root = boxed(Vertical, 12, &["update-root"]);
    window.add(&root);

    let head = boxed(Horizontal, 10, &[]);
    head.pack_start(&text("System update", &["update-title"], 0.0, None), false, false, 0);
    let subtitle = text("", &["update-note"], 1.0, None);
    head.pack_end(&subtitle, true, true, 0);
    root.pack_start(&head, false, false, 0);

    let stack = gtk::Stack::new();
    stack.set_transition_type(gtk::StackTransitionType::Crossfade);
    stack.set_transition_duration(140);
    root.pack_start(&stack, true, true, 0);

    let spinner = gtk::Spinner::new();
    spinner.start();
    spinner.set_size_request(32, 32);
    spinner.set_valign(gtk::Align::Center);
    spinner.set_halign(gtk::Align::Center);
    stack.add_named(&spinner, "busy");

    let page = boxed(Vertical, 10, &[]);
    let notes = boxed(Vertical, 6, &[]);
    page.pack_start(&notes, false, false, 0);
    let search = gtk::SearchEntry::new();
    search.set_placeholder_text(Some("Search packages"));
    page.pack_start(&search, false, false, 0);
    let list = gtk::ListBox::new();
    list.set_selection_mode(gtk::SelectionMode::None);
    page.pack_start(&scrolled(&list), true, true, 0);
    let empty = text("No package with that name.", &["update-note"], 0.5, None);
    empty.set_no_show_all(true);
    page.pack_start(&empty, false, false, 0);
    let whole = "Arch installs updates all together: picking single ones can break programs.";
    page.pack_start(&text(whole, &["update-note"], 0.0, Some(WRAP)), false, false, 0);
    stack.add_named(&page, "list");

    let page = boxed(Vertical, 10, &[]);
    let stage = text("", &["update-stage"], 0.0, None);
    page.pack_start(&stage, false, false, 0);
    let bar = gtk::ProgressBar::new();
    page.pack_start(&bar, false, false, 0);
    let detail = text("", &["update-note"], 0.0, None);
    page.pack_start(&detail, false, false, 0);
    let keep = "Keep the computer on. You can hide this window: the update goes on, and sleep is held back until it is done.";
    page.pack_start(&text(keep, &["update-note"], 0.0, Some(WRAP)), false, false, 0);
    let log = gtk::TextView::new();
    log.set_editable(false);
    log.set_cursor_visible(false);
    log.set_monospace(true);
    log.set_wrap_mode(gtk::WrapMode::WordChar);
    let log_area = gtk::Expander::new(Some("Details"));
    let log_view = scrolled(&log);
    log_view.set_min_content_height(320);
    log_area.add(&log_view);
    page.pack_start(&log_area, true, true, 0);
    stack.add_named(&page, "progress");

    let page = boxed(Vertical, 14, &[]);
    page.set_valign(gtk::Align::Center);
    let mark = text("", &["update-mark"], 0.5, None);
    mark.set_ellipsize(gtk::pango::EllipsizeMode::None);
    mark.set_halign(gtk::Align::Center);
    page.pack_start(&mark, false, false, 0);
    let result = text("", &["update-result"], 0.5, Some(WRAP - 20));
    page.pack_start(&result, false, false, 0);
    let result_note = text("", &["update-result-note"], 0.5, Some(WRAP - 24));
    result_note.set_halign(gtk::Align::Center);
    result_note.set_justify(gtk::Justification::Center);
    result_note.set_selectable(true);
    // with the keyboard focus GTK would select all of it at once
    result_note.set_can_focus(false);
    page.pack_start(&result_note, false, false, 0);
    stack.add_named(&page, "result");

    let foot = boxed(Horizontal, 8, &[]);
    let again = button("Check again", false);
    let terminal = button("Open in terminal", false);
    let close = button("Close", false);
    let restart = button("Restart now", true);
    let undo = button("Restore points", false);
    undo.connect_clicked(|_| {
        ui::spawn(&[&util::config_home().join("sway/waybar/scripts/popup.sh").to_string_lossy(), "tools", "restore"]);
    });
    let start = button("", true);
    foot.pack_start(&again, false, false, 0);
    foot.pack_start(&terminal, false, false, 0);
    foot.pack_start(&undo, false, false, 0);
    foot.pack_end(&start, false, false, 0);
    foot.pack_end(&restart, false, false, 0);
    foot.pack_end(&close, false, false, 0);
    root.pack_start(&foot, false, false, 0);

    let view = Rc::new(View {
        window: window.clone(),
        subtitle, stack, notes, search: search.clone(), list: list.clone(), empty, stage, detail, bar, log, log_area, mark, result,
        result_note, again: again.clone(), terminal: terminal.clone(), restart: restart.clone(), undo, close: close.clone(),
        start: start.clone(), names: RefCell::default(), shown: Cell::new(0), watching: Cell::new(false),
    });
    let v = Rc::downgrade(&view);
    list.set_filter_func(Some(Box::new(move |row| {
        let Some(view) = v.upgrade() else { return true };
        let wanted = view.search.text().trim().to_lowercase();
        let hit = view.names.borrow().get(row.index() as usize).is_none_or(|name| name.contains(&wanted));
        view.shown.set(view.shown.get() + usize::from(hit));
        hit
    })));
    let v = view.clone();
    search.connect_search_changed(move |_| v.filter());
    let v = view.clone();
    start.connect_clicked(move |_| v.begin());
    let v = view.clone();
    again.connect_clicked(move |_| v.check(None));
    let v = view.clone();
    terminal.connect_clicked(move |_| v.open_terminal());
    restart.connect_clicked(|_| ui::spawn(&["systemctl", "reboot"]));
    let v = view.clone();
    close.connect_clicked(move |_| v.leave());
    let v = view.clone();
    window.connect_delete_event(move |_, _| {
        v.leave();
        glib::Propagation::Stop
    });
    let v = view.clone();
    window.connect_key_press_event(move |_, event| {
        if event.keyval() == gtk::gdk::keys::constants::Escape {
            v.leave();
            return glib::Propagation::Stop;
        }
        glib::Propagation::Proceed
    });

    window.show_all();
    if std::env::var_os("DMON_UPDATE_TEST").is_some() {
        view.log_area.set_expanded(true);
        let start = start.clone();
        glib::timeout_add_local_once(Duration::from_secs(12), move || start.emit_clicked());
    }
    if update::running() { view.watch() } else { view.check(None) }
    window
}

pub fn main() -> i32 {
    // the name sway's window rule looks for
    glib::set_prgname(Some(APP));
    let Some(_lock) = util::single_instance(&util::runtime_dir().join("dmon-update-window.lock")) else {
        update::ask_to_show();
        ui::spawn_and_wait(&["swaymsg", &format!("[app_id=\"{APP}\"] focus")]);
        return 0;
    };
    if !overlay::start() {
        return 1;
    }
    let _window = build();
    gtk::main();
    0
}
