//! The focus timer on the bar.
use crate::{focus, util};
use gio::prelude::*;
use std::cell::Cell;
use std::rc::Rc;
use std::time::Duration;

/// Feed the bar: every second during a session, asleep until the next one.
pub fn main() -> i32 {
    let main = glib::MainLoop::new(None, false);
    let ticking = Rc::new(Cell::new(false));
    let update = move || {
        let session = focus::session();
        util::emit(&focus::bar(session.as_ref(), focus::now()));
        if session.is_none() || ticking.replace(true) {
            return;
        }
        // after a crash or a new login the session has nobody to end it
        focus::keep_running();
        let ticking = ticking.clone();
        glib::timeout_add_local(Duration::from_secs(1), move || {
            let session = focus::session();
            util::emit(&focus::bar(session.as_ref(), focus::now()));
            ticking.set(session.is_some());
            if session.is_some() { glib::ControlFlow::Continue } else { glib::ControlFlow::Break }
        });
    };
    let file = gio::File::for_path(focus::session_file());
    let monitor = file.monitor_file(gio::FileMonitorFlags::WATCH_MOVES, gio::Cancellable::NONE);
    update();
    let Ok(monitor) = monitor else { return 1 };
    monitor.connect_changed(move |_, _, _, _| update());
    main.run();
    0
}
