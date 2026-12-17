//! Blank the display once, then wait for compositor input to show the lock.
use crate::{sway, util};
use std::{error::Error, io, process::Command};
use wayland_client::{
    Connection, Dispatch, Proxy, QueueHandle, delegate_noop,
    globals::{GlobalListContents, registry_queue_init},
    protocol::{wl_registry, wl_seat::WlSeat},
};
use wayland_protocols::ext::idle_notify::v1::client::{
    ext_idle_notification_v1::{Event, ExtIdleNotificationV1},
    ext_idle_notifier_v1::ExtIdleNotifierV1,
};

enum Activity {
    Waiting,
    Idle,
    Resumed,
}

delegate_noop!(Activity: ignore WlSeat);
delegate_noop!(Activity: ignore ExtIdleNotifierV1);

impl Dispatch<wl_registry::WlRegistry, GlobalListContents> for Activity {
    fn event(
        _: &mut Self,
        _: &wl_registry::WlRegistry,
        _: wl_registry::Event,
        _: &GlobalListContents,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}

impl Dispatch<ExtIdleNotificationV1, ()> for Activity {
    fn event(
        state: &mut Self,
        _: &ExtIdleNotificationV1,
        event: Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        match event {
            Event::Idled if matches!(state, Self::Waiting) => *state = Self::Idle,
            Event::Resumed => *state = Self::Resumed,
            _ => {}
        }
    }
}

// Restore the display on an error, including a lock or Wayland failure.
struct DarkDisplay(bool);

impl Drop for DarkDisplay {
    fn drop(&mut self) {
        if self.0 {
            let _ = sway::command_checked("output * power on");
        }
    }
}

fn sleep_display() -> Result<(), Box<dyn Error>> {
    let display = util::env_path("WAYLAND_DISPLAY").unwrap_or_default();
    let display = display.file_name().unwrap_or_default().to_string_lossy();
    let path = util::runtime_dir().join(format!("dmon-display-sleep-{display}.lock"));
    let Some(_sleep) = util::single_instance(&path) else {
        return Ok(());
    };

    let connection = Connection::connect_to_env()?;
    let (globals, mut queue) = registry_queue_init(&connection)?;
    let handle = queue.handle();
    let seat: WlSeat = globals.bind(&handle, 1..=1, ())?;
    let idle: ExtIdleNotifierV1 = globals.bind(&handle, 1..=2, ())?;
    let _notification = if idle.version() >= 2 {
        idle.get_input_idle_notification(0, &seat, &handle, ())
    } else {
        idle.get_idle_notification(0, &seat, &handle, ())
    };
    let mut activity = Activity::Waiting;
    queue.roundtrip(&mut activity)?;
    if matches!(activity, Activity::Waiting) {
        return Err(io::Error::other("The compositor did not arm input wake").into());
    }

    let mut display = DarkDisplay(true);
    sway::command_checked("output * power off")?;
    let status = Command::new(util::config_home().join("sway/lock.sh"))
        .arg("--lock-only")
        .status()?;
    if !status.success() {
        return Err(io::Error::other("Dmon could not confirm the session lock").into());
    }

    while !matches!(activity, Activity::Resumed) {
        queue.blocking_dispatch(&mut activity)?;
    }
    sway::command_checked("output * power on")?;
    display.0 = false;
    Ok(())
}

pub fn main() -> i32 {
    if let Err(error) = sleep_display() {
        eprintln!("Dmon Sleep: {error}");
        return 1;
    }
    0
}
