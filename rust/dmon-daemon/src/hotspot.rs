//! Publish hotspot state to Waybar, event driven.
use crate::util::{self, run};
use gio::prelude::*;
use serde_json::{Value, json};
use std::cell::{Cell, RefCell};
use std::path::Path;
use std::rc::Rc;
use std::time::Duration;

const PROFILE: &str = "Waybar-Hotspot";
const RUN_DIR: &str = "/run/graphite-hotspot";
const NM: &str = "org.freedesktop.NetworkManager";

fn snapshot() -> Value {
    let concurrent = Path::new(RUN_DIR).join("active").exists();
    let on = concurrent || {
        let (_, out) = run(&["nmcli", "-t", "-e", "no", "-f", "NAME", "connection", "show", "--active"], Duration::from_secs(5));
        out.lines().any(|l| l == PROFILE)
    };
    let mut tip = match (on, concurrent) {
        (true, true) => "Hotspot on · Wi-Fi stays connected".to_string(),
        (true, false) => "Hotspot on · Uses the Wi-Fi adapter".to_string(),
        _ => "Hotspot off".to_string(),
    };
    tip.push_str("\nLeft click: settings\nRight click: toggle");
    let class = if on { "active" } else { "inactive" };
    json!({"text": if on { "on" } else { "off" }, "alt": class, "class": class, "tooltip": tip})
}

/// Coalesce a burst of change notifications into one refresh.
#[derive(Clone, Default)]
struct Refresher(Rc<(Cell<bool>, RefCell<Value>)>);

impl Refresher {
    fn refresh(&self) {
        self.0.0.set(false);
        let current = snapshot();
        if *self.0.1.borrow() != current {
            util::emit(&current);
            *self.0.1.borrow_mut() = current;
        }
    }

    fn changed(&self) {
        if !self.0.0.replace(true) {
            let this = self.clone();
            glib::idle_add_local_once(move || this.refresh());
        }
    }
}

fn monitor_run_dir(slot: &Rc<RefCell<Option<gio::FileMonitor>>>, refresher: &Refresher) {
    if let Some(old) = slot.borrow_mut().take() {
        old.cancel();
    }
    let dir = gio::File::for_path(RUN_DIR);
    if !Path::new(RUN_DIR).is_dir() {
        return;
    }
    if let Ok(monitor) = dir.monitor_directory(gio::FileMonitorFlags::WATCH_MOVES, gio::Cancellable::NONE) {
        let refresher = refresher.clone();
        monitor.connect_changed(move |_, file, other, _| {
            let is_flag = |f: &gio::File| f.basename().is_some_and(|b| b.as_os_str() == "active");
            if is_flag(file) || other.is_some_and(is_flag) {
                refresher.changed();
            }
        });
        *slot.borrow_mut() = Some(monitor);
    }
}

pub fn main(args: &[String]) -> i32 {
    if !args.iter().any(|a| a == "--watch") {
        util::emit(&snapshot());
        return 0;
    }
    let refresher = Refresher::default();
    let inner: Rc<RefCell<Option<gio::FileMonitor>>> = Default::default();
    monitor_run_dir(&inner, &refresher);

    // the helper creates its runtime directory on the first start after boot
    let dir = gio::File::for_path(RUN_DIR);
    let parent = dir
        .parent()
        .and_then(|p| p.monitor_directory(gio::FileMonitorFlags::WATCH_MOVES, gio::Cancellable::NONE).ok());
    if let Some(parent) = &parent {
        let (refresher, inner) = (refresher.clone(), inner.clone());
        parent.connect_changed(move |_, file, other, _| {
            if file.equal(&dir) || other.is_some_and(|o| o.equal(&dir)) {
                monitor_run_dir(&inner, &refresher);
                refresher.changed();
            }
        });
    }

    let Ok(bus) = gio::bus_get_sync(gio::BusType::System, gio::Cancellable::NONE) else { return 1 };
    let network = refresher.clone();
    let _props = bus.signal_subscribe(
        Some(NM), Some("org.freedesktop.DBus.Properties"), Some("PropertiesChanged"), None, None,
        gio::DBusSignalFlags::NONE,
        move |_, _, _, _, _, params| {
            if params.n_children() < 3 {
                return;
            }
            let interface: String = params.child_value(0).get().unwrap_or_default();
            let changed = glib::VariantDict::new(Some(&params.child_value(1)));
            let invalidated: Vec<String> = params.child_value(2).get().unwrap_or_default();
            let has = |k: &str| changed.contains(k) || invalidated.iter().any(|i| i == k);
            let relevant = match interface.strip_prefix(NM) {
                Some("") => has("ActiveConnections"),
                Some(".Connection.Active") => has("State") || has("Id"),
                Some(".Device.Wireless") => has("ActiveAccessPoint"),
                _ => false,
            };
            if relevant {
                network.changed();
            }
        },
    );
    let settings = refresher.clone();
    let _settings = bus.signal_subscribe(
        Some(NM), Some("org.freedesktop.NetworkManager.Settings.Connection"), None, None, None,
        gio::DBusSignalFlags::NONE,
        move |_, _, _, _, signal, _| {
            if signal == "Updated" || signal == "Removed" {
                settings.changed();
            }
        },
    );
    refresher.refresh();
    glib::MainLoop::new(None, false).run();
    0
}
