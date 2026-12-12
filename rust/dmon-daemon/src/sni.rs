//! Persistent StatusNotifierWatcher (the tray registry), so bar restarts do not
//! drop tray icons and their menus.
use glib::{ToVariant, Variant};
use std::collections::{BTreeSet, HashMap};
use std::sync::{Arc, Mutex};

const NAME: &str = "org.kde.StatusNotifierWatcher";
const PATH: &str = "/StatusNotifierWatcher";
const XML: &str = r#"<node>
  <interface name="org.kde.StatusNotifierWatcher">
    <method name="RegisterStatusNotifierItem"><arg name="service" type="s" direction="in"/></method>
    <method name="RegisterStatusNotifierHost"><arg name="service" type="s" direction="in"/></method>
    <property name="RegisteredStatusNotifierItems" type="as" access="read"/>
    <property name="IsStatusNotifierHostRegistered" type="b" access="read"/>
    <property name="ProtocolVersion" type="i" access="read"/>
    <signal name="StatusNotifierItemRegistered"><arg type="s"/></signal>
    <signal name="StatusNotifierItemUnregistered"><arg type="s"/></signal>
    <signal name="StatusNotifierHostRegistered"/>
    <signal name="StatusNotifierHostUnregistered"/>
  </interface>
</node>"#;

#[derive(Default)]
struct Registry {
    items: Vec<String>,
    hosts: BTreeSet<String>,
}

fn emit(conn: &gio::DBusConnection, signal: &str, args: Option<&Variant>) {
    let _ = conn.emit_signal(None, PATH, NAME, signal, args);
}

fn changed(conn: &gio::DBusConnection, prop: &str, value: Variant) {
    let props: HashMap<String, Variant> = [(prop.to_string(), value)].into();
    let body = (NAME, props, Vec::<String>::new()).to_variant();
    let _ = conn.emit_signal(None, PATH, "org.freedesktop.DBus.Properties", "PropertiesChanged", Some(&body));
}

pub fn main() -> i32 {
    let Ok(conn) = gio::bus_get_sync(gio::BusType::Session, gio::Cancellable::NONE) else { return 1 };
    let node = gio::DBusNodeInfo::for_xml(XML).expect("static introspection XML");
    let interface = node.lookup_interface(NAME).expect("interface in XML");
    let state = Arc::new(Mutex::new(Registry::default()));

    let calls = state.clone();
    let gets = state.clone();
    let registered = conn.register_object(
        PATH,
        &interface,
        move |conn, sender, _path, _iface, method, params, invocation| {
            let service: String = params.try_child_value(0).and_then(|v| v.get()).unwrap_or_default();
            let mut reg = calls.lock().unwrap();
            if method == "RegisterStatusNotifierItem" {
                // a bare object path means "this path on the caller's connection"
                let item = if service.starts_with('/') {
                    format!("{sender}{service}")
                } else {
                    format!("{service}/StatusNotifierItem")
                };
                if !reg.items.contains(&item) {
                    reg.items.push(item.clone());
                    emit(&conn, "StatusNotifierItemRegistered", Some(&(item,).to_variant()));
                    changed(&conn, "RegisteredStatusNotifierItems", reg.items.to_variant());
                }
            } else if method == "RegisterStatusNotifierHost" {
                let first = reg.hosts.is_empty();
                reg.hosts.insert(sender.to_string());
                if first {
                    emit(&conn, "StatusNotifierHostRegistered", None);
                    changed(&conn, "IsStatusNotifierHostRegistered", true.to_variant());
                }
            }
            invocation.return_value(None);
        },
        move |_conn, _sender, _path, _iface, prop| {
            let reg = gets.lock().unwrap();
            match prop {
                "RegisteredStatusNotifierItems" => reg.items.to_variant(),
                "IsStatusNotifierHostRegistered" => (!reg.hosts.is_empty()).to_variant(),
                _ => 0i32.to_variant(),
            }
        },
        |_, _, _, _, _, _| false,
    );
    if registered.is_err() {
        return 1;
    }

    let owners = state.clone();
    let _watch = conn.signal_subscribe(
        Some("org.freedesktop.DBus"),
        Some("org.freedesktop.DBus"),
        Some("NameOwnerChanged"),
        Some("/org/freedesktop/DBus"),
        None,
        gio::DBusSignalFlags::NONE,
        move |conn, _, _, _, _, params| {
            let Some((name, _old, new)) = params.get::<(String, String, String)>() else { return };
            if !new.is_empty() {
                return;
            }
            let mut reg = owners.lock().unwrap();
            let gone: Vec<String> =
                reg.items.iter().filter(|i| i.split('/').next() == Some(name.as_str())).cloned().collect();
            for item in gone {
                reg.items.retain(|i| *i != item);
                emit(conn, "StatusNotifierItemUnregistered", Some(&(item,).to_variant()));
                changed(conn, "RegisteredStatusNotifierItems", reg.items.to_variant());
            }
            if reg.hosts.remove(&name) && reg.hosts.is_empty() {
                emit(conn, "StatusNotifierHostUnregistered", None);
                changed(conn, "IsStatusNotifierHostRegistered", false.to_variant());
            }
        },
    );

    let main_loop = glib::MainLoop::new(None, false);
    let quit = main_loop.clone();
    let _owner = gio::bus_own_name_on_connection(
        &conn,
        NAME,
        gio::BusNameOwnerFlags::DO_NOT_QUEUE,
        |_, _| {},
        move |_, _| {
            eprintln!("sni-watcher: another watcher owns the name - exiting");
            quit.quit();
        },
    );
    main_loop.run();
    0
}
