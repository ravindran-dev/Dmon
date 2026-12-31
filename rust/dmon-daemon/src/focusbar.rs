//! The focus, clock timer, and alarm chip on the bar.
use crate::{focus, util};
use gio::prelude::*;
use std::cell::Cell;
use std::rc::Rc;
use std::time::Duration;

/// Feed the bar: every second during a countdown, asleep otherwise.
pub fn main() -> i32 {
    let main = glib::MainLoop::new(None, false);
    let ticking = Rc::new(Cell::new(false));
    let update = Rc::new(move || {
        let now = focus::now();
        let session = focus::session();
        let clock_state = focus::clock_status();
        util::emit(&focus::bar_combined(session.as_ref(), clock_state.as_ref(), now));
        let focus_active = session.as_ref().is_some_and(|s| s.left(now) > 0);
        let timer_active = clock_state
            .as_ref()
            .and_then(|c| c.timer.as_ref())
            .is_some_and(|t| t.left(now) > 0);
        if focus_active {
            // after a crash or a new login the session has nobody to end it
            focus::keep_running();
        }
        if !(focus_active || timer_active) || ticking.replace(true) {
            return;
        }
        let ticking = ticking.clone();
        glib::timeout_add_local(Duration::from_secs(1), move || {
            let now = focus::now();
            let session = focus::session();
            let clock_state = focus::clock_status();
            util::emit(&focus::bar_combined(session.as_ref(), clock_state.as_ref(), now));
            let active = session.as_ref().is_some_and(|s| s.left(now) > 0)
                || clock_state
                    .as_ref()
                    .and_then(|c| c.timer.as_ref())
                    .is_some_and(|t| t.left(now) > 0);
            ticking.set(active);
            if active { glib::ControlFlow::Continue } else { glib::ControlFlow::Break }
        });
    });
    let focus_file = gio::File::for_path(focus::session_file());
    let clock_file = gio::File::for_path(focus::clock_status_file());
    let focus_monitor = focus_file.monitor_file(gio::FileMonitorFlags::WATCH_MOVES, gio::Cancellable::NONE);
    let clock_monitor = clock_file.monitor_file(gio::FileMonitorFlags::WATCH_MOVES, gio::Cancellable::NONE);
    update();
    let Ok(focus_monitor) = focus_monitor else { return 1 };
    let u = update.clone();
    focus_monitor.connect_changed(move |_, _, _, _| u());
    let _clock_monitor = clock_monitor.ok().inspect(|monitor| {
        let u = update.clone();
        monitor.connect_changed(move |_, _, _, _| u());
    });
    main.run();
    0
}
