//! Focus mode: pick a length, choose websites to block, watch the countdown.
use crate::focus::{self, Session, Settings};
use crate::host::{Handle, Popup};
use crate::ui::{self, boxed, set_class, text};
use crate::{motion, util};
use gtk::gdk::keys::constants as key;
use gtk::gio;
use gtk::glib;
use gtk::prelude::*;
use gtk_layer_shell::KeyboardMode;
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::Duration;

const BAR_HEIGHT: i32 = 34 + 8 + 6;
const GAP: i32 = 10;
const WRAP: i32 = 38;
const LENGTHS: [u32; 4] = [15, 25, 50, 90];

struct View {
    handle: Handle,
    settings: RefCell<Settings>,
    busy: Cell<bool>,
    clock: gtk::Label,
    status: gtk::Label,
    progress: gtk::ProgressBar,
    idle: gtk::Box,
    running: gtk::Box,
    lengths: Vec<gtk::Button>,
    block: gtk::Switch,
    sites: gtk::FlowBox,
    entry: gtk::Entry,
    error: gtk::Label,
    actions: Vec<gtk::Button>,
}

impl View {
    fn fail(&self, message: &str) {
        self.error.set_text(message);
        self.error.set_visible(!message.is_empty());
    }

    fn save(self: &Rc<Self>) {
        if let Err(why) = focus::save_settings(&self.settings.borrow()) {
            self.fail(&why);
        }
    }

    fn tick(&self) {
        let now = focus::now();
        let session = focus::session().filter(|s| s.left(now) > 0);
        self.idle.set_visible(session.is_none());
        self.running.set_visible(session.is_some());
        self.progress.set_visible(session.is_some());
        match session {
            Some(session @ Session { started, until, blocked }) => {
                let left = session.left(now);
                self.clock.set_text(&focus::clock(left));
                self.progress.set_fraction(1.0 - left as f64 / until.saturating_sub(started).max(1) as f64);
                self.status.set_text(&match blocked {
                    0 => "Notifications are muted.".to_string(),
                    1 => "Notifications are muted, 1 website is blocked.".into(),
                    n => format!("Notifications are muted, {n} websites are blocked."),
                });
            }
            None => {
                self.clock.set_text(&focus::clock(u64::from(self.settings.borrow().minutes) * 60));
                self.status.set_text("Mutes notifications and stops windows from taking the focus.");
            }
        }
    }

    fn render(self: &Rc<Self>) {
        let settings = self.settings.borrow().clone();
        for (minutes, button) in LENGTHS.iter().zip(&self.lengths) {
            set_class(button, "selected", settings.minutes == *minutes);
        }
        self.block.set_active(settings.block);
        ui::empty(&self.sites);
        for site in &settings.sites {
            let button = gtk::Button::with_label(&format!("{site}  ×"));
            button.style_context().add_class("focus-site");
            button.set_tooltip_text(Some("Remove"));
            ui::accessible_name(&button, &format!("Remove {site}"));
            let (view, site) = (self.clone(), site.clone());
            button.connect_clicked(move |_| {
                view.settings.borrow_mut().sites.retain(|s| *s != site);
                view.save();
                // not from inside the button's own click
                let view = view.clone();
                glib::idle_add_local_once(move || if view.handle.is_open() { view.render() });
            });
            self.sites.add(&button);
        }
        for child in self.sites.children() {
            child.set_can_focus(false);
        }
        self.sites.show_all();
        for part in [self.sites.upcast_ref::<gtk::Widget>(), self.entry.upcast_ref()] {
            part.set_visible(settings.block);
        }
        self.tick();
    }

    fn add_site(self: &Rc<Self>) {
        let typed = self.entry.text();
        let Some(site) = focus::site(&typed) else {
            return self.fail("Type a website such as youtube.com");
        };
        self.fail("");
        self.entry.set_text("");
        if !self.settings.borrow().sites.contains(&site) {
            self.settings.borrow_mut().sites.push(site);
            self.save();
        }
        self.render();
    }

    /// `dmon-run.sh focus ...`; what it prints is a problem to show.
    fn command(self: &Rc<Self>, args: &[&str]) {
        if self.busy.replace(true) {
            return;
        }
        self.fail("");
        self.actions.iter().for_each(|b| b.set_sensitive(false));
        let script = util::config_home().join("sway/dmon-run.sh");
        let args: Vec<String> = args.iter().map(|a| a.to_string()).collect();
        let view = self.clone();
        glib::spawn_future_local(async move {
            let done = gio::spawn_blocking(move || std::process::Command::new(script).arg("focus").args(args).output()).await;
            view.busy.set(false);
            if !view.handle.is_open() {
                return;
            }
            view.actions.iter().for_each(|b| b.set_sensitive(true));
            match done {
                Ok(Ok(done)) => {
                    let said = if done.status.success() { &done.stdout } else { &done.stderr };
                    view.fail(String::from_utf8_lossy(said).trim());
                }
                _ => view.fail("Focus mode could not be changed."),
            }
            view.tick();
        });
    }
}

fn button(title: &str, classes: &[&str]) -> gtk::Button {
    let button = gtk::Button::with_label(title);
    button.style_context().add_class("focus-button");
    classes.iter().for_each(|c| button.style_context().add_class(c));
    button
}

pub fn build(handle: Handle) -> Popup {
    use gtk::Orientation::{Horizontal, Vertical};
    let window = ui::overlay("wifi-popup", "focus", KeyboardMode::OnDemand);
    window.style_context().add_class("wifi-popup");
    let root = boxed(Vertical, 10, &["wifi-popup-panel", "focus-panel", motion::SLIDE_IN_RIGHT]);
    root.set_halign(gtk::Align::End);
    root.set_valign(gtk::Align::Start);
    root.set_margin_end(GAP);
    window.add(&root);

    root.pack_start(&text("Focus mode", &["title"], 0.0, None), false, false, 0);
    let clock = text("", &["focus-clock"], 0.5, None);
    root.pack_start(&clock, false, false, 0);
    let progress = gtk::ProgressBar::new();
    progress.set_no_show_all(true);
    root.pack_start(&progress, false, false, 0);
    let status = text("", &["focus-note"], 0.5, Some(WRAP));
    status.set_justify(gtk::Justification::Center);
    root.pack_start(&status, false, false, 0);

    let idle = boxed(Vertical, 10, &[]);
    let row = boxed(Horizontal, 6, &[]);
    row.set_homogeneous(true);
    let lengths: Vec<_> = LENGTHS.iter().map(|m| button(&format!("{m} min"), &["focus-length"])).collect();
    lengths.iter().for_each(|b| row.pack_start(b, true, true, 0));
    idle.pack_start(&row, false, false, 0);
    let line = boxed(Horizontal, 12, &[]);
    line.pack_start(&text("Block websites", &["focus-label"], 0.0, None), true, true, 0);
    let block = gtk::Switch::new();
    block.set_valign(gtk::Align::Center);
    ui::accessible_name(&block, "Block websites");
    line.pack_end(&block, false, false, 0);
    idle.pack_start(&line, false, false, 0);
    let sites = gtk::FlowBox::new();
    sites.set_selection_mode(gtk::SelectionMode::None);
    sites.set_max_children_per_line(3);
    sites.set_column_spacing(4);
    sites.set_row_spacing(4);
    idle.pack_start(&sites, false, false, 0);
    let entry = gtk::Entry::new();
    entry.set_placeholder_text(Some("Add a website"));
    ui::accessible_name(&entry, "Add a website");
    idle.pack_start(&entry, false, false, 0);
    let start = button("Start focusing", &["focus-primary"]);
    idle.pack_start(&start, false, false, 0);
    root.pack_start(&idle, false, false, 0);

    let running = boxed(Horizontal, 8, &[]);
    running.set_homogeneous(true);
    let more = button("5 more minutes", &[]);
    let stop = button("Stop", &[]);
    running.pack_start(&more, true, true, 0);
    running.pack_start(&stop, true, true, 0);
    root.pack_start(&running, false, false, 0);
    let error = text("", &["focus-error"], 0.0, Some(WRAP));
    error.set_no_show_all(true);
    root.pack_start(&error, false, false, 0);

    let view = Rc::new(View {
        handle, settings: RefCell::new(focus::settings()), busy: Cell::new(false), clock, status, progress, idle, running,
        lengths, block: block.clone(), sites, entry: entry.clone(), error,
        actions: vec![start.clone(), more.clone(), stop.clone()],
    });
    for (minutes, button) in LENGTHS.iter().zip(&view.lengths) {
        let v = view.clone();
        button.connect_clicked(move |_| {
            v.settings.borrow_mut().minutes = *minutes;
            v.save();
            v.render();
        });
    }
    let v = view.clone();
    block.connect_active_notify(move |switch| {
        if v.settings.borrow().block != switch.is_active() {
            v.settings.borrow_mut().block = switch.is_active();
            v.save();
            v.render();
        }
    });
    let v = view.clone();
    entry.connect_activate(move |_| v.add_site());
    let v = view.clone();
    start.connect_clicked(move |_| {
        let minutes = v.settings.borrow().minutes.to_string();
        v.command(&["start", &minutes]);
    });
    let v = view.clone();
    more.connect_clicked(move |_| v.command(&["add", "5"]));
    let v = view.clone();
    stop.connect_clicked(move |_| v.command(&["stop"]));
    ui::close_on_outside_click(&window, &root, handle);
    window.connect_key_press_event(move |_, event| {
        if event.keyval() == key::Escape {
            ui::close_later(handle);
            return glib::Propagation::Stop;
        }
        glib::Propagation::Proceed
    });
    let v = view.clone();
    let poll = glib::timeout_add_local(Duration::from_millis(500), move || {
        v.tick();
        glib::ControlFlow::Continue
    });

    let (shown, panel) = (window.clone(), root.clone());
    Popup {
        window,
        show: Box::new(move || {
            motion::show_at_button(&shown, &panel, "focus", BAR_HEIGHT, GAP);
            view.render(); // after show_all: hides what does not apply
        }),
        cleanup: Box::new(move || poll.remove()),
    }
}
