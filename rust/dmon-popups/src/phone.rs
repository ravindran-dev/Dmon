//! Your phone, through Dmon Plus or KDE Connect: both answer to the same D-Bus
//! name. Everything here blocks: use a worker thread.
use crate::util;
use gtk::gio;
use gtk::glib::{self, ToVariant, Variant, VariantTy};
use std::path::Path;

const NAME: &str = "org.kde.kdeconnect";
const ROOT: &str = "/modules/kdeconnect";
/// The ports KDE Connect uses on both sides.
pub const PORTS: &str = "1714-1764";

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Pair {
    No,
    /// We asked; the phone has to accept.
    Asked,
    /// The phone asked.
    Asks,
    Yes,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Phone {
    pub id: String,
    pub name: String,
    pub kind: String,
    pub near: bool,
    pub pair: Pair,
    /// The same on both screens while pairing.
    pub code: String,
    /// Percent, charging.
    pub battery: Option<(i32, bool)>,
    pub can: Vec<String>,
}

pub fn installed() -> bool {
    ["dmon-plusd", "kdeconnectd"].iter().any(|name| glib::find_program_in_path(name).is_some()) || Path::new("/usr/lib/kdeconnectd").exists()
}

fn call(path: &str, interface: &str, method: &str, body: Option<&Variant>) -> Result<Variant, String> {
    let bus = gio::bus_get_sync(gio::BusType::Session, gio::Cancellable::NONE).map_err(|e| e.to_string())?;
    bus.call_sync(Some(NAME), path, interface, method, body, None, gio::DBusCallFlags::NONE, 5000, gio::Cancellable::NONE).map_err(|e| {
        let text = e.message();
        text.split_once(": ").map_or(text, |(_, why)| why).to_string()
    })
}

/// An id only holds letters, digits and `_`: it becomes part of a path.
fn valid(id: &str) -> bool {
    !id.is_empty() && id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
}

fn properties(path: &str, interface: &str) -> Option<glib::VariantDict> {
    let all = call(path, "org.freedesktop.DBus.Properties", "GetAll", Some(&(interface,).to_variant())).ok()?;
    let all = all.child_value(0);
    all.is_type(VariantTy::VARDICT).then(|| glib::VariantDict::new(Some(&all)))
}

fn phone(id: String) -> Option<Phone> {
    let path = format!("{ROOT}/devices/{id}");
    let p = properties(&path, "org.kde.kdeconnect.device")?;
    let text = |key: &str| p.lookup::<String>(key).ok().flatten().unwrap_or_default();
    let near = p.lookup::<bool>("isReachable").ok().flatten().unwrap_or(false);
    let pair = match p.lookup::<i32>("pairState").ok().flatten() {
        Some(1) => Pair::Asked,
        Some(2) => Pair::Asks,
        Some(3) => Pair::Yes,
        _ => Pair::No,
    };
    let battery = (near && pair == Pair::Yes).then(|| properties(&format!("{path}/battery"), "org.kde.kdeconnect.device.battery")).flatten();
    let battery = battery.and_then(|b| {
        let charge = b.lookup::<i32>("charge").ok().flatten().filter(|c| (0..=100).contains(c))?;
        Some((charge, b.lookup::<bool>("isCharging").ok().flatten().unwrap_or(false)))
    });
    Some(Phone {
        name: text("name"),
        kind: text("type"),
        near,
        pair,
        code: if matches!(pair, Pair::Asked | Pair::Asks) { text("verificationKey") } else { String::new() },
        battery,
        can: p.lookup::<Vec<String>>("supportedPlugins").ok().flatten().unwrap_or_default(),
        id,
    })
}

/// Paired ones first, then whatever answers on this network.
pub fn phones() -> Result<Vec<Phone>, String> {
    let ids = call(ROOT, "org.kde.kdeconnect.daemon", "devices", Some(&(false, false).to_variant()))?;
    let ids = ids.child_value(0).get::<Vec<String>>().unwrap_or_default();
    let mut all: Vec<Phone> = ids.into_iter().filter(|id| valid(id)).filter_map(phone).filter(|p| p.near || p.pair == Pair::Yes).collect();
    all.sort_by_key(|p| (p.pair != Pair::Yes, !p.near, p.name.clone()));
    Ok(all)
}

/// Look for phones again.
pub fn search() -> Result<(), String> {
    call(ROOT, "org.kde.kdeconnect.daemon", "forceOnNetworkChange", None).map(drop)
}

/// `part` is empty for the device itself, or a plugin such as `findmyphone`.
pub fn tell(id: &str, part: &str, method: &str, argument: Option<Variant>) -> Result<Variant, String> {
    if !valid(id) {
        return Err("Unknown phone.".into());
    }
    let (path, interface) = match part {
        "" => (format!("{ROOT}/devices/{id}"), "org.kde.kdeconnect.device".to_string()),
        _ => (format!("{ROOT}/devices/{id}/{part}"), format!("org.kde.kdeconnect.device.{part}")),
    };
    call(&path, &interface, method, argument.map(|a| Variant::tuple_from_iter([a])).as_ref())
}

pub fn send(id: &str, uris: &[String]) -> Result<(), String> {
    tell(id, "share", "shareUrls", Some(uris.to_variant())).map(drop)
}

/// Whether Dmon Shield keeps the phone out.
pub fn shut_out() -> bool {
    crate::shield::firewall().on && {
        let saved = crate::shield::saved_rules();
        !["tcp", "udp"].iter().all(|p| saved.contains(&format!("{p} {PORTS}")))
    }
}

pub fn let_in() -> Result<(), String> {
    for protocol in ["tcp", "udp"] {
        crate::shield::change(&["allow", protocol, PORTS])?;
    }
    Ok(())
}

/// The app behind it, for everything else: (name, command).
pub fn app() -> (&'static str, &'static str) {
    if glib::find_program_in_path("dmon-plus").is_some() { ("Dmon Plus", "dmon-plus") } else { ("KDE Connect", "kdeconnect-app") }
}

pub fn open_app() {
    util::spawn_detached(&mut std::process::Command::new(app().1));
}
