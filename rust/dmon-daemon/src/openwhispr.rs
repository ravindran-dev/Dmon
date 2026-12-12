//! Control OpenWhispr on sway through its tray dbusmenu.
use crate::util;
use glib::{ToVariant, Variant};
use std::collections::HashSet;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

const WATCHERS: [&str; 2] = ["org.kde.StatusNotifierWatcher", "org.freedesktop.StatusNotifierWatcher"];
const DBUS: &str = "org.freedesktop.DBus";
const MENU: &str = "com.canonical.dbusmenu";
const DIRECT_MENU: &str = "/com/canonical/dbusmenu";

fn wanted(action: &str) -> Option<&'static [&'static str]> {
    Some(match action {
        "dictate" => &["start listening", "stop listening"],
        "agent" => &["ask assistant", "stop assistant", "stop asking"],
        "meeting" => &["start meeting", "stop meeting"],
        "show" => &["show dictation panel", "hide dictation panel"],
        "panel" => &["open control panel"],
        "quit" => &["quit openwhispr"],
        _ => return None,
    })
}

struct Bus(gio::DBusConnection);

type Menu = (String, String);
type Items = Vec<(i32, String)>;

impl Bus {
    fn call(&self, name: &str, path: &str, iface: &str, method: &str, args: Option<&Variant>) -> Option<Variant> {
        self.0
            .call_sync(Some(name), path, iface, method, args, None, gio::DBusCallFlags::NONE, 1500, gio::Cancellable::NONE)
            .ok()
    }

    fn prop(&self, name: &str, path: &str, iface: &str, key: &str) -> Option<Variant> {
        let reply = self.call(name, path, "org.freedesktop.DBus.Properties", "Get", Some(&(iface, key).to_variant()))?;
        reply.try_child_value(0)?.as_variant()
    }

    fn string_prop(&self, name: &str, path: &str, iface: &str, key: &str) -> Option<String> {
        self.prop(name, path, iface, key)?.str().map(str::to_string)
    }

    fn menu_items(&self, (name, path): &Menu) -> Option<Items> {
        let args = (0i32, -1i32, Vec::<String>::new()).to_variant();
        let reply = self.call(name, path, MENU, "GetLayout", Some(&args))?;
        let mut out = Vec::new();
        walk_layout(&reply.try_child_value(1)?, &mut out);
        Some(out)
    }

    fn registered_menu(&self) -> Option<Menu> {
        let items: Vec<String> = WATCHERS
            .iter()
            .find_map(|w| self.prop(w, "/StatusNotifierWatcher", w, "RegisteredStatusNotifierItems"))?
            .get()?;
        for item in items {
            let (name, path) = item.split_once('/').unwrap_or((&item, ""));
            let path = if path.is_empty() { "/StatusNotifierItem".to_string() } else { format!("/{path}") };
            for iface in ["org.kde.StatusNotifierItem", "org.freedesktop.StatusNotifierItem"] {
                let ident = self.string_prop(name, &path, iface, "Id").zip(self.string_prop(name, &path, iface, "Title"));
                let Some((id, title)) = ident else { continue };
                if !format!("{id} {title}").to_lowercase().contains("whispr") {
                    break;
                }
                if let Some(menu) = self.string_prop(name, &path, iface, "Menu") {
                    return Some((name.to_string(), menu));
                }
            }
        }
        None
    }

    /// Electron unexports the icon when its watcher goes away but keeps the
    /// menu: find it straight on the bus, confirmed by its labels.
    fn direct_menu(&self) -> Option<Menu> {
        let pids = whispr_pids();
        if pids.is_empty() {
            return None;
        }
        let path = "/org/freedesktop/DBus";
        let names: Vec<String> = self.call(DBUS, path, DBUS, "ListNames", None)?.try_child_value(0)?.get()?;
        names.into_iter().filter(|n| n.starts_with(':')).find_map(|name| {
            let pid: u32 = self
                .call(DBUS, path, DBUS, "GetConnectionUnixProcessID", Some(&(name.as_str(),).to_variant()))?
                .try_child_value(0)?
                .get()?;
            if !pids.contains(&pid) {
                return None;
            }
            let menu = (name, DIRECT_MENU.to_string());
            let labels = self.menu_items(&menu)?.iter().map(|(_, l)| l.to_lowercase()).collect::<Vec<_>>().join(" ");
            (labels.contains("listening") && labels.contains("openwhispr")).then_some(menu)
        })
    }

    fn find_menu(&self) -> Option<Menu> {
        self.registered_menu().or_else(|| self.direct_menu())
    }
}

/// Flatten a `(ia{sv}av)` dbusmenu node.
fn walk_layout(node: &Variant, out: &mut Items) {
    let (Some(id), Some(props), Some(kids)) =
        (node.try_child_value(0), node.try_child_value(1), node.try_child_value(2))
    else {
        return;
    };
    let label = glib::VariantDict::new(Some(&props)).lookup::<String>("label").ok().flatten().unwrap_or_default();
    if let (Some(id), false) = (id.get::<i32>(), label.is_empty()) {
        out.push((id, label.replace('_', "")));
    }
    for i in 0..kids.n_children() {
        if let Some(kid) = kids.child_value(i).as_variant() {
            walk_layout(&kid, out);
        }
    }
}

fn whispr_pids() -> HashSet<u32> {
    std::fs::read_dir("/proc")
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| e.file_name().to_str()?.parse::<u32>().ok())
        .filter(|pid| {
            std::fs::read(format!("/proc/{pid}/cmdline"))
                .is_ok_and(|c| c.windows(11).any(|w| w == b"open-whispr"))
        })
        .collect()
}

fn state_of(items: &Items) -> &'static str {
    let starts = |p: &str| items.iter().any(|(_, l)| l.to_lowercase().starts_with(p));
    if starts("stop listening") {
        "listening"
    } else if starts("stop meeting") {
        "meeting"
    } else {
        "idle"
    }
}

fn watch(bus: &Bus) -> i32 {
    let runtime = util::runtime_dir();
    let state_file = runtime.join("openwhispr.state");
    let Some(_lock) = util::single_instance(&runtime.join("openwhispr.state.lock")) else { return 0 };
    let mut last = "";
    while !crate::sway::session_gone() {
        let state = bus.find_menu().and_then(|m| bus.menu_items(&m)).map_or("off", |i| state_of(&i));
        if state != last {
            let tmp = runtime.join("openwhispr.state.tmp");
            if std::fs::write(&tmp, format!("{state}\n")).and_then(|_| std::fs::rename(&tmp, &state_file)).is_ok() {
                last = state;
            }
        }
        // 1 s while the app runs (listening indicator), lazy while it doesn't
        let secs = match (state, runtime.join("graphite-saver").exists()) {
            ("off", true) => 15,
            ("off", false) => 5,
            _ => 1,
        };
        std::thread::sleep(Duration::from_secs(secs));
    }
    0
}

pub fn main(args: &[String]) -> i32 {
    let action = args.first().map_or("state", String::as_str);
    let Ok(conn) = gio::bus_get_sync(gio::BusType::Session, gio::Cancellable::NONE) else { return 1 };
    let bus = Bus(conn);
    if action == "watch" {
        return watch(&bus);
    }
    let Some((menu, items)) = bus.find_menu().and_then(|m| bus.menu_items(&m).map(|i| (m, i))) else {
        println!("off");
        return 1;
    };
    if action == "state" {
        println!("{}", state_of(&items));
        return 0;
    }
    let Some(prefixes) = wanted(action) else {
        eprintln!("unknown action {action:?}");
        return 2;
    };
    for (id, label) in &items {
        if prefixes.iter().any(|p| label.to_lowercase().starts_with(p)) {
            let now = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs() as u32);
            let event = (*id, "clicked", "".to_variant(), now).to_variant();
            bus.call(&menu.0, &menu.1, MENU, "Event", Some(&event));
            return 0;
        }
    }
    let labels: Vec<String> = items.iter().map(|(_, l)| l.to_lowercase()).collect();
    eprintln!("no menu item for {action}: {labels:?}");
    3
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wire_types_match_the_dbusmenu_spec() {
        let event = (1i32, "clicked", "".to_variant(), 0u32).to_variant();
        assert_eq!(event.type_().as_str(), "(isvu)");
        assert_eq!((0i32, -1i32, Vec::<String>::new()).to_variant().type_().as_str(), "(iias)");
        assert_eq!(state_of(&vec![(1, "Stop Listening".into())]), "listening");
    }
}
