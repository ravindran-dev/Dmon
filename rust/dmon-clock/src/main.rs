#[allow(dead_code)]
#[path = "../../dmon-daemon/src/audio_levels.rs"]
mod audio_levels;
mod clock;
mod preferences;
mod theme;
mod ui;

use gtk::{gio, glib, prelude::*};
use std::cell::RefCell;
use std::rc::Rc;

enum CommandAction {
    Open,
    StartTimer(u64),
    ToggleTimer,
    ResetTimer,
    AddTimer(u64),
    DisableAlarm(u64),
    SnoozeAlarm(u64),
}

fn parse_action(args: &[std::ffi::OsString]) -> CommandAction {
    let mut iter = args.iter().skip(1);
    while let Some(arg) = iter.next() {
        let text = arg.to_string_lossy();
        if text == "--timer"
            && let Some(secs) = iter.next().and_then(|v| v.to_string_lossy().parse::<u64>().ok()).filter(|&s| s > 0)
        {
            return CommandAction::StartTimer(secs);
        }
        if let Some(val) = text.strip_prefix("--timer=")
            && let Ok(secs) = val.parse::<u64>()
            && secs > 0
        {
            return CommandAction::StartTimer(secs);
        }
        if text == "--timer-toggle" {
            return CommandAction::ToggleTimer;
        }
        if text == "--timer-reset" {
            return CommandAction::ResetTimer;
        }
        if let Some(val) = text.strip_prefix("--timer-add=")
            && let Ok(secs) = val.parse::<u64>()
            && secs > 0
        {
            return CommandAction::AddTimer(secs);
        }
        if let Some(val) = text.strip_prefix("--alarm-off=")
            && let Ok(id) = val.parse::<u64>()
        {
            return CommandAction::DisableAlarm(id);
        }
        if let Some(val) = text.strip_prefix("--alarm-snooze=")
            && let Ok(id) = val.parse::<u64>()
        {
            return CommandAction::SnoozeAlarm(id);
        }
    }
    CommandAction::Open
}

fn main() -> glib::ExitCode {
    glib::set_prgname(Some("org.dmon.Clock"));
    glib::set_application_name("Dmon Clock");
    let app = gtk::Application::new(
        Some("org.dmon.Clock"),
        gio::ApplicationFlags::HANDLES_COMMAND_LINE,
    );
    let window: Rc<RefCell<Option<Rc<ui::ClockApp>>>> = Rc::new(RefCell::new(None));
    let ensure_clock = {
        let window = Rc::clone(&window);
        move |app: &gtk::Application| -> Rc<ui::ClockApp> {
            let mut active = window.borrow_mut();
            Rc::clone(active.get_or_insert_with(|| {
                app.set_accels_for_action("app.quit", &["<Primary>q"]);
                ui::ClockApp::new(app)
            }))
        }
    };
    let ensure_activate = ensure_clock.clone();
    app.connect_activate(move |app| {
        ensure_activate(app).present();
    });
    let ensure_cmd = ensure_clock.clone();
    app.connect_command_line(move |app, cmd| {
        let args = cmd.arguments();
        let clock = ensure_cmd(app);
        match parse_action(&args) {
            CommandAction::StartTimer(seconds) => clock.start_timer(seconds),
            CommandAction::ToggleTimer => clock.toggle_timer(),
            CommandAction::ResetTimer => clock.reset_timer(),
            CommandAction::AddTimer(seconds) => clock.add_timer_seconds(seconds),
            CommandAction::DisableAlarm(id) => clock.disable_alarm(id),
            CommandAction::SnoozeAlarm(id) => clock.snooze_alarm(id),
            CommandAction::Open => clock.present(),
        }
        0.into()
    });
    let open = gio::SimpleAction::new("open", None);
    let weak_app = app.downgrade();
    open.connect_activate(move |_, _| {
        if let Some(app) = weak_app.upgrade() {
            app.activate();
        }
    });
    app.add_action(&open);
    let quit = gio::SimpleAction::new("quit", None);
    let weak_app = app.downgrade();
    quit.connect_activate(move |_, _| {
        if let Some(app) = weak_app.upgrade() {
            app.quit();
        }
    });
    app.add_action(&quit);
    let shutdown_window = Rc::clone(&window);
    app.connect_shutdown(move |_| {
        if let Some(clock) = shutdown_window.borrow().as_ref() {
            clock.clear_timer_status();
        }
    });
    app.run()
}
