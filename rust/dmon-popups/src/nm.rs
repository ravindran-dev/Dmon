//! NetworkManager over D-Bus: nearby networks, saved profiles and connecting.
use gtk::gio::{self, prelude::*};
use gtk::glib::{self, Variant, variant::ObjectPath};
use std::collections::{HashMap, HashSet};
use std::time::Duration;

const NM: &str = "org.freedesktop.NetworkManager";
const ROOT: &str = "/org/freedesktop/NetworkManager";
const SETTINGS: &str = "/org/freedesktop/NetworkManager/Settings";
const WIFI_DEVICE: u32 = 2;
const ACTIVATED: u32 = 2;
const DEACTIVATED: u32 = 4;

const PRIVACY: u32 = 0x1; // 802.11 AP flag
const PSK: u32 = 0x100; // key management flags
const SAE: u32 = 0x400;

type Settings = HashMap<String, HashMap<String, Variant>>;
type Objects = HashMap<String, HashMap<String, HashMap<String, Variant>>>;

#[derive(Clone, Debug, PartialEq, Default)]
pub struct Network {
    pub ssid: String,
    pub strength: u8,
    pub security: &'static str,
    pub in_use: bool,
    pub saved: bool,
    path: String,
    key_mgmt: u32,
}

#[derive(Clone, Debug, Default)]
pub struct Profile {
    pub id: String,
    pub ssid: String,
    path: String,
}

/// Everything the Wi-Fi popup shows, read in one go.
#[derive(Clone, Debug, Default)]
pub struct Snapshot {
    pub enabled: bool,
    pub device: Option<String>,
    pub networks: Vec<Network>,
    pub profiles: Vec<Profile>,
    pub active: Vec<String>,
}

#[derive(Clone)]
pub struct Nm(gio::DBusConnection);

fn object_path(path: &str) -> Variant {
    ObjectPath::try_from(path.to_string()).map_or_else(|_| "/".to_variant(), |p| p.to_variant())
}

fn get<T: glib::FromVariant>(properties: &HashMap<String, Variant>, key: &str) -> Option<T> {
    properties.get(key)?.get()
}

fn path_of(properties: &HashMap<String, Variant>, key: &str) -> String {
    properties.get(key).and_then(|v| v.str()).unwrap_or("/").to_string()
}

fn ssid_text(bytes: Vec<u8>) -> String {
    String::from_utf8(bytes).unwrap_or_else(|e| e.into_bytes().iter().map(|b| *b as char).collect())
}

fn security(flags: u32, wpa: u32, rsn: u32) -> &'static str {
    match (wpa, rsn) {
        (0, 0) if flags & PRIVACY != 0 => "WEP",
        (0, 0) => "",
        (_, rsn) if rsn & SAE != 0 => "WPA3",
        (_, 0) => "WPA",
        _ => "WPA2",
    }
}

/// One entry per name, the strongest; the current network first.
fn unique(points: Vec<Network>) -> Vec<Network> {
    let mut found: Vec<Network> = Vec::new();
    for point in points.into_iter().filter(|p| !p.ssid.is_empty()) {
        match found.iter_mut().find(|f| f.ssid == point.ssid) {
            Some(known) if known.strength >= point.strength => {}
            Some(known) => *known = point,
            None => found.push(point),
        }
    }
    found.sort_by_key(|n| (!n.in_use, 255 - n.strength));
    found
}

/// The message without the D-Bus error name in front of it.
fn reason(error: &glib::Error) -> String {
    let text = error.message();
    let plain = text.strip_prefix("GDBus.Error:").and_then(|t| t.split_once(": ")).map_or(text, |(_, rest)| rest);
    plain.to_string()
}

impl Nm {
    pub async fn connect() -> Option<Self> {
        gio::bus_get_future(gio::BusType::System).await.ok().map(Self)
    }

    async fn call(&self, path: &str, interface: &str, method: &str, args: Option<Variant>) -> Result<Variant, String> {
        self.0
            .call_future(Some(NM), path, interface, method, args.as_ref(), None, gio::DBusCallFlags::NONE, 25_000)
            .await
            .map_err(|e| reason(&e))
    }

    pub async fn snapshot(&self) -> Result<Snapshot, String> {
        let reply =
            self.call("/org/freedesktop", "org.freedesktop.DBus.ObjectManager", "GetManagedObjects", None).await?;
        let objects: Objects = reply
            .child_value(0)
            .iter()
            .filter_map(|e| Some((e.child_value(0).str()?.to_string(), e.child_value(1).get()?)))
            .collect();
        let empty = HashMap::new();
        let props = |path: &str, interface: &str| {
            objects.get(path).and_then(|o| o.get(&format!("{NM}{interface}"))).unwrap_or(&empty)
        };
        let manager = props(ROOT, "");
        let paths = |map: &HashMap<String, Variant>, key: &str| -> Vec<String> {
            get::<Vec<ObjectPath>>(map, key).unwrap_or_default().iter().map(|p| p.as_str().to_string()).collect()
        };
        let mut profiles = Vec::new();
        for path in objects.keys().filter(|p| p.starts_with(SETTINGS) && p.len() > SETTINGS.len()) {
            // a profile may vanish while we read: skip it
            let Ok(settings) = self.settings(path).await else { continue };
            let text = |group: &str, key: &str| settings.get(group).and_then(|g| get::<String>(g, key));
            let ssid = settings.get("802-11-wireless").and_then(|w| get::<Vec<u8>>(w, "ssid"));
            profiles.push(Profile {
                id: text("connection", "id").unwrap_or_default(),
                ssid: ssid.map(ssid_text).unwrap_or_default(),
                path: path.clone(),
            });
        }
        let device = paths(manager, "Devices")
            .into_iter()
            .find(|d| get::<u32>(props(d, ".Device"), "DeviceType") == Some(WIFI_DEVICE));
        let mut networks = Vec::new();
        if let Some(device) = &device {
            let wifi = props(device, ".Device.Wireless");
            let current = props(&path_of(wifi, "ActiveAccessPoint"), ".AccessPoint");
            let current = get::<Vec<u8>>(current, "Ssid").map(ssid_text).filter(|s| !s.is_empty());
            let saved: HashSet<&str> = profiles.iter().map(|p| p.ssid.as_str()).collect();
            let points = paths(wifi, "AccessPoints").into_iter().map(|path| {
                let point = props(&path, ".AccessPoint");
                let ssid = get(point, "Ssid").map(ssid_text).unwrap_or_default();
                let flags = |key: &str| get::<u32>(point, key).unwrap_or(0);
                let (wpa, rsn) = (flags("WpaFlags"), flags("RsnFlags"));
                Network {
                    strength: get(point, "Strength").unwrap_or(0),
                    security: security(flags("Flags"), wpa, rsn),
                    in_use: current.as_ref() == Some(&ssid),
                    saved: saved.contains(ssid.as_str()),
                    key_mgmt: wpa | rsn,
                    ssid,
                    path,
                }
            });
            networks = unique(points.collect());
        }
        Ok(Snapshot {
            enabled: get(manager, "WirelessEnabled").unwrap_or(false),
            active: paths(manager, "ActiveConnections")
                .iter()
                .filter_map(|p| get(props(p, ".Connection.Active"), "Id"))
                .collect(),
            device,
            networks,
            profiles,
        })
    }

    async fn settings(&self, path: &str) -> Result<Settings, String> {
        let reply = self.call(path, &format!("{NM}.Settings.Connection"), "GetSettings", None).await?;
        reply.child_value(0).get().ok_or_else(|| "unexpected reply".into())
    }

    /// Run `changed` when the radio, the networks, a connection or a profile changes.
    pub fn watch(&self, changed: impl Fn() + 'static) -> Subscription {
        let id = self.0.signal_subscribe(
            Some(NM), None, None, None, None, gio::DBusSignalFlags::NONE,
            move |_, _, _, interface, signal, params| {
                let ours = interface.strip_prefix(NM);
                let relevant = match (ours, signal) {
                    (Some(".Settings"), "NewConnection" | "ConnectionRemoved") => true,
                    (Some(".Settings.Connection"), "Updated" | "Removed") => true,
                    (Some(".Device"), "StateChanged") => true,
                    (None, "PropertiesChanged") if params.n_children() >= 2 => {
                        let about: String = params.child_value(0).get().unwrap_or_default();
                        let values = glib::VariantDict::new(Some(&params.child_value(1)));
                        let keys: &[&str] = match about.strip_prefix(NM) {
                            Some("") => &["WirelessEnabled", "ActiveConnections", "Devices"],
                            Some(".Device.Wireless") => &["AccessPoints", "ActiveAccessPoint"],
                            _ => &[],
                        };
                        keys.iter().any(|k| values.contains(k))
                    }
                    _ => false,
                };
                if relevant {
                    changed();
                }
            },
        );
        Subscription(self.0.clone(), Some(id))
    }

    // ---- actions ------------------------------------------------------

    pub async fn set_enabled(&self, on: bool) -> Result<(), String> {
        let args = (NM, "WirelessEnabled", on.to_variant()).to_variant();
        self.call(ROOT, "org.freedesktop.DBus.Properties", "Set", Some(args)).await.map(drop)
    }

    /// NetworkManager refuses scans that come too soon; its list is fresh then.
    pub async fn scan(&self, device: &str) {
        let options: HashMap<String, Variant> = HashMap::new();
        let args = Variant::tuple_from_iter([options.to_variant()]);
        let _ = self.call(device, &format!("{NM}.Device.Wireless"), "RequestScan", Some(args)).await;
    }

    pub async fn disconnect(&self, device: &str) -> Result<(), String> {
        self.call(device, &format!("{NM}.Device"), "Disconnect", None).await.map(drop)
    }

    /// Connect and wait for the result. A profile created here is dropped again
    /// when it fails, so a wrong password is not remembered.
    pub async fn join(&self, now: &Snapshot, ssid: &str, password: &str) -> Result<(), String> {
        let device = now.device.as_deref().ok_or("No Wi-Fi device found")?;
        if let Some(saved) = now.profiles.iter().find(|p| p.ssid == ssid) {
            let args = Variant::tuple_from_iter([object_path(&saved.path), object_path(device), object_path("/")]);
            let reply = self.call(ROOT, NM, "ActivateConnection", Some(args)).await?;
            return self.activation(reply.child_value(0).str().unwrap_or("/")).await;
        }
        let point = now.networks.iter().find(|n| n.ssid == ssid);
        let mut settings: Settings = HashMap::new();
        let mut set = |group: &str, key: &str, value: Variant| {
            settings.entry(group.into()).or_default().insert(key.into(), value);
        };
        set("connection", "id", ssid.to_variant());
        set("connection", "type", "802-11-wireless".to_variant());
        set("802-11-wireless", "ssid", ssid.as_bytes().to_variant());
        if let Some(point) = point.filter(|p| !p.security.is_empty()) {
            let kind = match point.key_mgmt {
                flags if flags & PSK != 0 => "wpa-psk",
                flags if flags & SAE != 0 => "sae", // WPA3 only
                _ => return Err("This network type needs Wi-Fi Settings".into()),
            };
            set("802-11-wireless-security", "key-mgmt", kind.to_variant());
            set("802-11-wireless-security", "psk", password.to_variant());
        }
        let args = Variant::tuple_from_iter([
            settings.to_variant(),
            object_path(device),
            object_path(point.map_or("/", |p| &p.path)),
        ]);
        let reply = self.call(ROOT, NM, "AddAndActivateConnection", Some(args)).await?;
        let result = self.activation(reply.child_value(1).str().unwrap_or("/")).await;
        if result.is_err() {
            let profile = reply.child_value(0);
            let _ = self.call(profile.str().unwrap_or("/"), &format!("{NM}.Settings.Connection"), "Delete", None).await;
        }
        result
    }

    /// "Started" is not "connected": wait until the connection settles.
    async fn activation(&self, active: &str) -> Result<(), String> {
        let args = (format!("{NM}.Connection.Active"), "State").to_variant();
        for _ in 0..45 * 4 {
            let state = self.call(active, "org.freedesktop.DBus.Properties", "Get", Some(args.clone())).await;
            // the object is gone once the attempt has failed
            let state = state.ok().and_then(|r| r.child_value(0).as_variant()?.get::<u32>()).unwrap_or(DEACTIVATED);
            match state {
                ACTIVATED => return Ok(()),
                DEACTIVATED => return Err("Couldn't connect - check the password".into()),
                _ => glib::timeout_future(Duration::from_millis(250)).await,
            }
        }
        Err("Connection timed out".into())
    }
}

pub struct Subscription(gio::DBusConnection, Option<gio::SignalSubscriptionId>);

impl Drop for Subscription {
    fn drop(&mut self) {
        if let Some(id) = self.1.take() {
            self.0.signal_unsubscribe(id);
        }
    }
}

/// Update Wi-Fi credentials together without putting the password in a process argument list.
/// Blocking: call from a worker thread.
pub fn set_wifi_credentials(profile: &str, ssid: Option<&str>, psk: &str) -> Result<(), String> {
    let bus = gio::bus_get_sync(gio::BusType::System, gio::Cancellable::NONE).map_err(|e| e.message().to_string())?;
    let interface = format!("{NM}.Settings.Connection");
    let call = |path: &str, interface: &str, method: &str, args: Option<&Variant>| {
        bus.call_sync(Some(NM), path, interface, method, args, None, gio::DBusCallFlags::NONE, 10_000, gio::Cancellable::NONE)
            .map_err(|e| reason(&e))
    };
    let listed = call(SETTINGS, &format!("{NM}.Settings"), "ListConnections", None)?;
    for path in listed.child_value(0).iter() {
        let path = path.str().unwrap_or("/");
        let Ok(reply) = call(path, &interface, "GetSettings", None) else { continue };
        let Some(mut settings) = reply.child_value(0).get::<Settings>() else { continue };
        if settings.get("connection").and_then(|c| get::<String>(c, "id")).as_deref() != Some(profile) {
            continue;
        }
        if let Some(ssid) = ssid {
            let Some(wireless) = settings.get_mut("802-11-wireless") else { break };
            wireless.insert("ssid".into(), ssid.as_bytes().to_variant());
        }
        let Some(security) = settings.get_mut("802-11-wireless-security") else { break };
        security.insert("psk".into(), psk.to_variant());
        return call(path, &interface, "Update", Some(&Variant::tuple_from_iter([settings.to_variant()]))).map(drop);
    }
    Err(format!("No secured connection named {profile}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_the_security_like_the_old_popup() {
        assert_eq!(security(0, 0, 0), "");
        assert_eq!(security(PRIVACY, 0, 0), "WEP");
        assert_eq!(security(PRIVACY, PSK, 0), "WPA");
        assert_eq!(security(PRIVACY, PSK, PSK), "WPA2");
        assert_eq!(security(PRIVACY, 0, PSK | SAE), "WPA3");
    }

    #[test]
    fn one_row_per_name_current_first() {
        let point = |ssid: &str, strength: u8, in_use: bool| Network { ssid: ssid.into(), strength, in_use, ..Network::default() };
        let rows = unique(vec![point("a", 40, false), point("", 99, false), point("b", 90, false), point("a", 70, false), point("me", 30, true)]);
        let seen: Vec<(&str, u8)> = rows.iter().map(|n| (n.ssid.as_str(), n.strength)).collect();
        assert_eq!(seen, [("me", 30), ("b", 90), ("a", 70)]);
    }

    #[test]
    fn settings_survive_a_round_trip() {
        let mut s: Settings = HashMap::new();
        s.entry("802-11-wireless".into()).or_default().insert("ssid".into(), "caf\u{e9}".as_bytes().to_variant());
        assert_eq!(s.to_variant().type_().as_str(), "a{sa{sv}}");
        let back: Settings = s.to_variant().get().unwrap();
        assert_eq!(get::<Vec<u8>>(&back["802-11-wireless"], "ssid").map(ssid_text).as_deref(), Some("caf\u{e9}"));
    }
}
