//! Blank the display, confirm the lock, and request suspend from logind.
use crate::{sway, util};
use gio::{BusType, Cancellable, DBusCallFlags, DBusSignalFlags};
use glib::variant::ToVariant;
use std::{cell::Cell, error::Error, io, process::Command, rc::Rc, time::Duration};

const LOGIN: &str = "org.freedesktop.login1";
const PATH: &str = "/org/freedesktop/login1";
const MANAGER: &str = "org.freedesktop.login1.Manager";

// A rejected suspend or a failed lock must never leave the display dark.
struct DarkDisplay(bool);

impl Drop for DarkDisplay {
    fn drop(&mut self) {
        if self.0 {
            let _ = sway::command_checked("output * power on");
        }
    }
}

fn suspend_session() -> Result<(), Box<dyn Error>> {
    let display = util::env_path("WAYLAND_DISPLAY").unwrap_or_default();
    let display = display.file_name().unwrap_or_default().to_string_lossy();
    let path = util::runtime_dir().join(format!("dmon-display-sleep-{display}.lock"));
    let Some(_sleep) = util::single_instance(&path) else {
        return Ok(());
    };

    let bus = gio::bus_get_sync(BusType::System, Cancellable::NONE)?;
    let waiting = glib::MainLoop::new(None, false);
    let resumed = Rc::new(Cell::new(false));
    let (wake, after_sleep) = (waiting.clone(), resumed.clone());
    let watch = bus.signal_subscribe(
        Some(LOGIN),
        Some(MANAGER),
        Some("PrepareForSleep"),
        Some(PATH),
        None,
        DBusSignalFlags::NONE,
        move |_, _, _, _, _, signal| {
            if signal.get::<(bool,)>() == Some((false,)) {
                after_sleep.set(true);
                wake.quit();
            }
        },
    );

    let mut display = DarkDisplay(true);
    sway::command_checked("output * power off")?;
    let status = Command::new(util::config_home().join("sway/lock.sh"))
        .arg("--lock-only")
        .status()?;
    if !status.success() {
        return Err(io::Error::other("Dmon could not confirm the session lock").into());
    }

    // Suspend returns once queued. Continue blocking idle wake through the
    // transition and allow logind's resume signal to turn the display back on.
    bus.call_sync(
        Some(LOGIN),
        PATH,
        MANAGER,
        "Suspend",
        Some(&(false,).to_variant()),
        None,
        DBusCallFlags::NONE,
        15_000,
        Cancellable::NONE,
    )?;
    let timeout = waiting.clone();
    let deadline = glib::timeout_add_local(Duration::from_secs(45), move || {
        timeout.quit();
        glib::ControlFlow::Continue
    });
    waiting.run();
    deadline.remove();
    bus.signal_unsubscribe(watch);
    if !resumed.get() {
        return Err(io::Error::other("No suspend completion signal from logind").into());
    }

    sway::command_checked("output * power on")?;
    display.0 = false;
    Ok(())
}

pub fn main() -> i32 {
    if let Err(error) = suspend_session() {
        eprintln!("Dmon Sleep: {error}");
        return 1;
    }
    0
}
