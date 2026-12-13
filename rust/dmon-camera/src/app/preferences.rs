//! The settings page.
use super::*;
use crate::widgets::{Choice, button, class, column, label, named, row};

const LABELS: [&str; 9] = ["Capture", "Record or stop", "Photo mode", "Video mode", "Document scan", "Gallery", "Mute microphone", "Fullscreen", "Settings"];
pub const DEFAULT_KEYS: [&str; 9] = ["Space", "R", "P", "V", "S", "G", "M", "F11", "Ctrl+,"];

struct Group {
    grid: gtk::Grid,
    rows: std::cell::Cell<i32>,
}

impl Group {
    fn new(stack: &gtk::Box, title: &str) -> Group {
        let panel = column(12);
        class(&panel, "settings-group");
        panel.pack_start(&label(title, "section-title"), false, false, 0);
        let grid = gtk::Grid::new();
        grid.set_row_spacing(15);
        grid.set_column_spacing(18);
        panel.pack_start(&grid, false, false, 0);
        stack.pack_start(&panel, false, false, 0);
        Group { grid, rows: Default::default() }
    }

    fn add(&self, title: &str, control: &impl IsA<gtk::Widget>, stretch: bool) -> gtk::Label {
        let name = label(title, "");
        name.set_line_wrap(true);
        let at = self.rows.replace(self.rows.get() + 1);
        self.grid.attach(&name, 0, at, 1, 1);
        control.set_hexpand(true);
        control.set_halign(if stretch { gtk::Align::Fill } else { gtk::Align::End });
        control.set_valign(gtk::Align::Center);
        // dropdowns keep their own width, as Qt's form does
        if control.is::<gtk::ComboBoxText>() {
            control.set_halign(gtk::Align::Start);
            control.set_size_request(143, -1);
        }
        self.grid.attach(control, 1, at, 1, 1);
        name
    }
}

fn tab(notebook: &gtk::Notebook, title: &str) -> gtk::Box {
    let scroll = gtk::ScrolledWindow::new(None::<&gtk::Adjustment>, None::<&gtk::Adjustment>);
    scroll.set_policy(gtk::PolicyType::Never, gtk::PolicyType::Automatic);
    let stack = column(12);
    stack.set_margin_top(14);
    stack.set_margin_bottom(12);
    stack.set_margin_start(12);
    stack.set_margin_end(12);
    scroll.add(&stack);
    // keep the groups a readable width on wide windows
    let content = stack.clone();
    scroll.connect_size_allocate(move |_, allocation| {
        let side = ((allocation.width() - 760) / 2).max(12);
        if content.margin_start() != side {
            let content = content.clone();
            glib::idle_add_local_once(move || {
                content.set_margin_start(side);
                content.set_margin_end(side);
            });
        }
    });
    notebook.append_page(&scroll, Some(&gtk::Label::new(Some(title))));
    stack
}

pub fn build(ui: &Ui, prefs: &Rc<Settings>) -> Preferences {
    let page = column(14);
    page.set_margin_start(20);
    page.set_margin_end(20);
    page.set_margin_top(16);
    page.pack_start(&label("Settings", "page-title"), false, false, 0);
    let notebook = gtk::Notebook::new();
    notebook.set_show_border(false);
    // switching tabs must not select the first field, matching Qt
    notebook.connect_switch_page(|notebook, _, _| {
        let notebook = notebook.clone();
        glib::idle_add_local_once(move || {
            if let Some(window) = notebook.toplevel().and_then(|w| w.downcast::<gtk::Window>().ok()) {
                gtk::prelude::GtkWindowExt::set_focus(&window, None::<&gtk::Widget>);
            }
        });
    });
    page.pack_start(&notebook, true, true, 0);

    let general = tab(&notebook, "General");
    let startup = Group::new(&general, "Startup and privacy");
    let default_mode = Choice::new("Startup mode", &["Photo", "Video", "Portrait", "Document Scan", "QR Scanner"]);
    default_mode.set_index(prefs.int("defaultMode", 0).clamp(0, 4) as usize);
    startup.add("Startup mode", &default_mode.widget, true);
    let mut flags = Vec::new();
    let mut flag = |group: &Group, title: &str, key: &'static str, fallback: bool| {
        let control = gtk::Switch::new();
        control.set_active(prefs.flag(key, fallback));
        named(&control, title);
        let name = group.add(title, &control, false);
        flags.push((control, key));
        name
    };
    flag(&startup, "Start the camera when the app opens", "startup", false);
    flag(&startup, "Suspend preview when minimized", "suspend", true);
    let captures = Group::new(&general, "Captures");
    flag(&captures, "Notify when a capture is saved", "notifications", true);
    flag(&captures, "Mirror saved photos", "saveMirror", false);
    flag(&captures, "Use hardware video encoding", "hardwareEncoding", true).set_tooltip_text(Some("Applies on next launch"));

    let appearance = Group::new(&tab(&notebook, "Appearance"), "Desktop appearance");
    let density = Choice::new("Interface density", &["Comfortable", "Compact"]);
    density.set_index(usize::from(prefs.flag("compactDensity", false)));
    appearance.add("Interface density", &density.widget, true);
    let theme_name = label(&crate::theme::current(|t| t.name.clone()), "");
    appearance.add("Dmon desktop theme", &theme_name, true);

    let storage = Group::new(&tab(&notebook, "Storage"), "Save locations");
    let mut folders = Vec::new();
    for (title, key) in [("Photo folder", "photoDir"), ("Video folder", "videoDir"), ("Document folder", "documentDir")] {
        let (folder, face) = button(&crate::gallery::folder(prefs, key).display().to_string(), Some("folder"), "");
        face.label.set_ellipsize(gtk::pango::EllipsizeMode::Middle);
        named(&folder, title);
        storage.add(title, &folder, true);
        folders.push((folder, title, key));
    }
    let pattern = gtk::Entry::new();
    pattern.set_max_length(64);
    pattern.set_text(&prefs.text("datePattern", "yyyyMMdd-HHmmss"));
    named(&pattern, "Filename date pattern");
    storage.add("Filename date pattern", &pattern, true);

    let keys = Group::new(&tab(&notebook, "Shortcuts"), "Keyboard shortcuts");
    let shortcuts = (0..LABELS.len())
        .map(|i| {
            let entry = gtk::Entry::new();
            entry.set_text(&prefs.text(&format!("key/{i}"), DEFAULT_KEYS[i]));
            named(&entry, LABELS[i]);
            keys.add(LABELS[i], &entry, true);
            entry
        })
        .collect();

    ui.pages.add_named(&page, "settings");
    let _ = row(0);
    Preferences { default_mode, flags, density, theme_name, folders, pattern, shortcuts }
}

pub fn connect(app: &Rc<App>) {
    let p = &app.prefs_ui;
    let a = app.clone();
    p.default_mode.connect(move |i| a.prefs.set("defaultMode", i));
    for (control, key) in &p.flags {
        let (a, key) = (app.clone(), *key);
        control.connect_active_notify(move |s| a.prefs.set(key, s.is_active()));
    }
    let a = app.clone();
    p.density.connect(move |i| {
        a.prefs.set("compactDensity", i == 1);
        a.apply_layout();
    });
    for (button, title, key) in &p.folders {
        let (a, title, key) = (app.clone(), *title, *key);
        button.connect_clicked(move |button| {
            let start = crate::gallery::folder(&a.prefs, key);
            let Some(chosen) = crate::widgets::choose(&a.ui.window, title, gtk::FileChooserAction::SelectFolder, &start, None) else {
                return;
            };
            let text = chosen.display().to_string();
            a.prefs.set(key, &text);
            if let Some(label) = button.child().and_then(|c| c.downcast::<gtk::Box>().ok())
                && let Some(label) = label.children().last().and_then(|c| c.clone().downcast::<gtk::Label>().ok())
            {
                label.set_text(&text);
            }
            a.gallery.refresh();
        });
    }
    let a = app.clone();
    let save = move |entry: &gtk::Entry| a.prefs.set("datePattern", entry.text());
    let s = save.clone();
    p.pattern.connect_activate(move |e| s(e));
    p.pattern.connect_focus_out_event(move |e, _| {
        save(e);
        glib::Propagation::Proceed
    });
    for (index, entry) in p.shortcuts.iter().enumerate() {
        let a = app.clone();
        entry.connect_activate(move |_| a.assign_shortcut(index));
        let a = app.clone();
        entry.connect_focus_out_event(move |_, _| {
            a.assign_shortcut(index);
            glib::Propagation::Proceed
        });
    }
}
