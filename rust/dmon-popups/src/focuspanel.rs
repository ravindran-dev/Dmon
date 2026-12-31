//! Focus mode and active Clock timer/alarm in one popup.
use crate::focus::{self, AlarmStatus, Session, Settings, TimerStatus};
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
    clock_section: gtk::Box,
    clock_header: gtk::Box,
    timer_row: gtk::Box,
    timer_value: gtk::Label,
    timer_progress: gtk::ProgressBar,
    alarm_row: gtk::Box,
    alarm_id: Cell<Option<u64>>,
    alarm_title: gtk::Label,
    alarm_detail: gtk::Label,
    divider: gtk::Separator,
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

fn format_until(seconds: u64) -> String {
    let hours = seconds / 3600;
    let minutes = (seconds % 3600) / 60;
    if hours > 0 {
        format!("in {hours}h {minutes}m")
    } else if minutes > 0 {
        format!("in {minutes}m")
    } else {
        "in <1m".into()
    }
}

fn symbolic_icon(glyph: &str) -> gtk::Label {
    let label = text(glyph, &["focus-item-icon"], 0.5, None);
    label.set_valign(gtk::Align::Center);
    label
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
        let clock_state = focus::clock_status();
        let timer = clock_state
            .as_ref()
            .and_then(|c| c.timer.as_ref())
            .filter(|t| t.left(now) > 0);
        let alarm = clock_state
            .as_ref()
            .and_then(|c| c.alarm.as_ref())
            .filter(|a| a.active(now));
        let has_clock = timer.is_some() || alarm.is_some();

        self.clock_section.set_visible(has_clock);
        if has_clock {
            self.clock_header.show_all();
            self.divider.show();
        } else {
            self.divider.hide();
        }

        if let Some(TimerStatus { total, .. }) = timer {
            let left = timer.unwrap().left(now);
            self.timer_value.set_text(&focus::clock(left));
            self.timer_progress
                .set_fraction(1.0 - left as f64 / (*total).max(1) as f64);
            self.timer_row.set_no_show_all(false);
            self.timer_row.show_all();
        } else {
            self.timer_row.hide();
        }

        self.alarm_id.set(alarm.map(|a| a.id));
        if let Some(AlarmStatus { at, label, time_text, snoozed, count, .. }) = alarm {
            let name = if label.is_empty() { "Alarm" } else { label.as_str() };
            let display = if time_text.is_empty() {
                focus::clock(at.saturating_sub(now))
            } else {
                time_text.clone()
            };
            self.alarm_title.set_text(&format!("{name} · {display}"));
            let mut detail = format_until(at.saturating_sub(now));
            if *snoozed {
                detail.push_str(" · snoozed");
            }
            if *count > 1 {
                detail.push_str(&format!(" · +{} more", count - 1));
            }
            self.alarm_detail.set_text(&detail);
            self.alarm_row.set_no_show_all(false);
            self.alarm_row.show_all();
        } else {
            self.alarm_row.hide();
        }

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
            let button = gtk::Button::with_label(&format!("{site}  ✕"));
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

fn clock_command(args: &[String]) {
    let _ = std::process::Command::new("dmon-clock")
        .args(args)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn();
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
    let root = boxed(Vertical, 10, &["wifi-popup-panel", "focus-panel"]);
    root.set_halign(gtk::Align::End);
    root.set_valign(gtk::Align::Start);
    root.set_margin_end(GAP);
    window.add(&root);

    let clock_section = boxed(Vertical, 8, &["focus-clock-section"]);
    clock_section.set_no_show_all(true);
    let clock_header = boxed(Horizontal, 8, &[]);
    clock_header.pack_start(&text("Clock", &["title"], 0.0, None), true, true, 0);
    let open_clock = button("Open Clock", &["focus-open-clock"]);
    clock_header.pack_end(&open_clock, false, false, 0);
    clock_section.pack_start(&clock_header, false, false, 0);

    let timer_row = boxed(Vertical, 6, &["focus-item-card"]);
    timer_row.set_no_show_all(true);
    let timer_top = boxed(Horizontal, 8, &[]);
    timer_top.pack_start(&symbolic_icon("\u{F252}"), false, false, 0);
    timer_top.pack_start(&text("Timer", &["focus-label"], 0.0, None), true, true, 0);
    let timer_value = text("", &["focus-item-time"], 1.0, None);
    timer_top.pack_end(&timer_value, false, false, 0);
    let timer_progress = gtk::ProgressBar::new();
    let timer_actions = boxed(Horizontal, 6, &[]);
    timer_actions.set_homogeneous(true);
    let timer_add = button("+1m", &["focus-mini-btn"]);
    let timer_pause = button("Pause", &["focus-mini-btn"]);
    let timer_reset = button("Reset", &["focus-mini-btn"]);
    timer_actions.pack_start(&timer_add, true, true, 0);
    timer_actions.pack_start(&timer_pause, true, true, 0);
    timer_actions.pack_start(&timer_reset, true, true, 0);
    timer_row.pack_start(&timer_top, false, false, 0);
    timer_row.pack_start(&timer_progress, false, false, 0);
    timer_row.pack_start(&timer_actions, false, false, 0);
    clock_section.pack_start(&timer_row, false, false, 0);

    let alarm_row = boxed(Vertical, 6, &["focus-item-card"]);
    alarm_row.set_no_show_all(true);
    let alarm_top = boxed(Horizontal, 8, &[]);
    alarm_top.pack_start(&symbolic_icon("\u{F0020}"), false, false, 0);
    let alarm_text = boxed(Vertical, 2, &[]);
    let alarm_title = text("", &["focus-label"], 0.0, None);
    let alarm_detail = text("", &["focus-note"], 0.0, None);
    alarm_text.pack_start(&alarm_title, false, false, 0);
    alarm_text.pack_start(&alarm_detail, false, false, 0);
    alarm_top.pack_start(&alarm_text, true, true, 0);
    let alarm_actions = boxed(Horizontal, 6, &[]);
    alarm_actions.set_homogeneous(true);
    let alarm_snooze = button("Snooze 5m", &["focus-mini-btn"]);
    let alarm_off = button("Turn off", &["focus-mini-btn"]);
    alarm_actions.pack_start(&alarm_snooze, true, true, 0);
    alarm_actions.pack_start(&alarm_off, true, true, 0);
    alarm_row.pack_start(&alarm_top, false, false, 0);
    alarm_row.pack_start(&alarm_actions, false, false, 0);
    clock_section.pack_start(&alarm_row, false, false, 0);
    root.pack_start(&clock_section, false, false, 0);

    let divider = gtk::Separator::new(Horizontal);
    divider.style_context().add_class("focus-divider");
    divider.set_no_show_all(true);
    root.pack_start(&divider, false, false, 0);

    let focus_header = boxed(Horizontal, 8, &[]);
    focus_header.pack_start(&symbolic_icon("\u{F04FE}"), false, false, 0);
    focus_header.pack_start(&text("Focus mode", &["title"], 0.0, None), false, false, 0);
    root.pack_start(&focus_header, false, false, 0);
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
        handle,
        settings: RefCell::new(focus::settings()),
        busy: Cell::new(false),
        clock_section,
        clock_header,
        timer_row,
        timer_value,
        timer_progress,
        alarm_row,
        alarm_id: Cell::new(None),
        alarm_title,
        alarm_detail,
        divider,
        clock,
        status,
        progress,
        idle,
        running,
        lengths,
        block: block.clone(),
        sites,
        entry: entry.clone(),
        error,
        actions: vec![start.clone(), more.clone(), stop.clone()],
    });
    open_clock.connect_clicked(move |_| {
        clock_command(&[]);
        ui::close_later(handle);
    });
    timer_add.connect_clicked(|_| clock_command(&["--timer-add=60".into()]));
    timer_pause.connect_clicked(|_| clock_command(&["--timer-toggle".into()]));
    timer_reset.connect_clicked(|_| clock_command(&["--timer-reset".into()]));
    let v = view.clone();
    alarm_snooze.connect_clicked(move |_| {
        if let Some(id) = v.alarm_id.get() {
            clock_command(&[format!("--alarm-snooze={id}")]);
        }
    });
    let v = view.clone();
    alarm_off.connect_clicked(move |_| {
        if let Some(id) = v.alarm_id.get() {
            clock_command(&[format!("--alarm-off={id}")]);
        }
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
