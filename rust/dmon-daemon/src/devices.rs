//! USB / Bluetooth / Ethernet connect and disconnect toasts.
use crate::util;
use std::collections::HashMap;
use std::io::{BufRead, BufReader};
use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::mpsc;
use std::time::{Duration, Instant};

const COALESCE: Duration = Duration::from_millis(850);
const NET_POLL: Duration = Duration::from_secs(1);
const IGNORE_NET: [&str; 8] = ["lo", "veth", "docker", "br-", "virbr", "tun", "tap", "wg"];

type Props = HashMap<String, String>;

fn ignored_iface(name: &str) -> bool {
    IGNORE_NET.iter().any(|p| name.starts_with(p)) || name.starts_with("tailscale")
}

fn prop<'a>(p: &'a Props, key: &str) -> &'a str {
    p.get(key).map(String::as_str).unwrap_or("")
}

/// Decode udev `\x20` escapes and normalise underscores and spaces.
fn clean_label(raw: &str) -> String {
    let mut text = String::new();
    let mut rest = raw;
    while let Some(i) = rest.find("\\x") {
        let code = rest.get(i + 2..i + 4).and_then(|h| u8::from_str_radix(h, 16).ok());
        match code {
            Some(c) => {
                text.push_str(&rest[..i]);
                text.push(c as char);
                rest = &rest[i + 4..];
            }
            None => {
                text.push_str(&rest[..i + 2]);
                rest = &rest[i + 2..];
            }
        }
    }
    text.push_str(rest);
    text.replace('_', " ").split_whitespace().collect::<Vec<_>>().join(" ")
}

/// `1-2`, `1-2.1` ...
fn is_port(s: &str) -> bool {
    let digits = |s: &str| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit());
    s.split_once('-').is_some_and(|(bus, path)| digits(bus) && path.split('.').all(digits))
}

/// The deepest physical USB port in DEVPATH.
fn usb_port_key(devpath: &str) -> Option<String> {
    let parts: Vec<&str> = devpath.split('/').filter(|p| !p.is_empty()).collect();
    let is_root = |p: &str| p.strip_prefix("usb").is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()));
    let idx = parts.iter().position(|p| is_root(p))?;
    let first = *parts.get(idx + 1)?;
    let deepest = parts[idx + 1..].iter().take_while(|n| is_port(n)).last();
    Some(deepest.copied().unwrap_or(first).to_string())
}

fn sys_dir(sys_root: &Path, devpath: &str) -> std::path::PathBuf {
    sys_root.join(devpath.trim_start_matches('/'))
}

fn usb_classes(devpath: &str, p: &Props, sys_root: &Path) -> Vec<String> {
    let mut classes: Vec<String> = prop(p, "ID_USB_INTERFACES")
        .split(':')
        .skip(1)
        .filter_map(|seg| seg.get(..2))
        .filter(|h| h.bytes().all(|b| b.is_ascii_hexdigit()))
        .map(str::to_lowercase)
        .collect();
    if !devpath.is_empty() {
        let dir = sys_dir(sys_root, devpath);
        classes.push(util::read_trim(dir.join("bDeviceClass")).to_lowercase());
        for child in std::fs::read_dir(&dir).into_iter().flatten().flatten() {
            if child.file_name().to_string_lossy().contains(':') {
                classes.push(util::read_trim(child.path().join("bInterfaceClass")).to_lowercase());
            }
        }
    }
    classes
}

fn vendor(p: &Props) -> String {
    let v = prop(p, "ID_VENDOR_FROM_DATABASE");
    clean_label(if v.is_empty() { prop(p, "ID_VENDOR") } else { v })
}

/// Prefix the maker's name when it is short and not already part of the model.
fn with_vendor(maker: &str, name: String) -> String {
    if !maker.is_empty() && !name.to_lowercase().contains(&maker.to_lowercase()) && maker.chars().count() <= 16 {
        format!("{maker} {name}")
    } else {
        name
    }
}

fn useful(name: &str) -> bool {
    !name.is_empty() && !["unknown", "usb device"].contains(&name.to_lowercase().as_str())
}

fn device_name(p: &Props, fallback: &str, sys_root: &Path) -> String {
    for key in ["ID_FS_LABEL", "ID_MODEL_FROM_DATABASE", "ID_MODEL", "ID_USB_MODEL", "NAME", "HID_NAME"] {
        let val = clean_label(prop(p, key).trim_matches('"'));
        if useful(&val) {
            return if key == "ID_MODEL" { with_vendor(&vendor(p), val) } else { val };
        }
    }
    let devpath = prop(p, "DEVPATH");
    if !devpath.is_empty() {
        let dir = sys_dir(sys_root, devpath);
        for candidate in ["device/name", "name", "product"] {
            let val = clean_label(&util::read_trim(dir.join(candidate)));
            if useful(&val) {
                return with_vendor(&clean_label(&util::read_trim(dir.join("manufacturer"))), val);
            }
        }
    }
    let v = vendor(p);
    if v.is_empty() { fallback.to_string() } else { format!("{v} {fallback}").trim().to_string() }
}

#[derive(Debug, Clone, PartialEq)]
struct Info {
    key: String,
    prio: u8,
    title: String,
    icon: &'static str,
}

fn classify(p: &Props, sys_root: &Path) -> Option<Info> {
    let action = prop(p, "ACTION");
    if action != "add" && action != "remove" {
        return None;
    }
    let (devpath, devtype, bus) = (prop(p, "DEVPATH"), prop(p, "DEVTYPE"), prop(p, "ID_BUS"));
    let port = usb_port_key(devpath);
    let usb_or = |other: String| port.as_ref().map_or(other, |p| format!("usb:{p}"));
    let info = |key: String, prio, title: String, icon| Some(Info { key, prio, title, icon });
    match prop(p, "SUBSYSTEM") {
        "input" => {
            let devname = prop(p, "DEVNAME");
            if devname == "/dev/input/mice" || (bus != "usb" && bus != "bluetooth" && port.is_none()) {
                return None;
            }
            if devname.is_empty() && port.is_none() {
                return None;
            }
            let id = ["UNIQ", "PHYS", "NAME"].iter().map(|k| prop(p, k)).find(|v| !v.is_empty()).unwrap_or(devpath);
            let key = usb_or(format!("bt:{id}"));
            for (flag, fallback, icon) in [
                ("ID_INPUT_MOUSE", "Mouse", "input-mouse"),
                ("ID_INPUT_KEYBOARD", "Keyboard", "input-keyboard"),
                ("ID_INPUT_JOYSTICK", "Controller", "input-gaming"),
            ] {
                if prop(p, flag) == "1" {
                    return info(key, 3, device_name(p, fallback, sys_root), icon);
                }
            }
            None
        }
        "block" => {
            if (bus != "usb" && port.is_none()) || (devtype != "disk" && devtype != "partition") {
                return None;
            }
            let id = if prop(p, "DEVNAME").is_empty() { devpath } else { prop(p, "DEVNAME") };
            let prio = if devtype == "partition" && !prop(p, "ID_FS_LABEL").is_empty() { 4 } else { 2 };
            info(usb_or(format!("block:{id}")), prio, device_name(p, "USB Drive", sys_root), "drive-removable-media")
        }
        "net" => {
            let iface = prop(p, "INTERFACE");
            if iface.is_empty() || ignored_iface(iface) || devtype == "wlan" || (port.is_none() && bus != "usb") {
                return None;
            }
            info(usb_or(format!("net:{iface}")), 4, format!("Ethernet ({iface})"), "network-wired")
        }
        "sound" => {
            if bus != "usb" && port.is_none() {
                return None;
            }
            info(usb_or(format!("sound:{devpath}")), 3, device_name(p, "USB Audio", sys_root), "audio-headphones")
        }
        "usb" => {
            let port = port.as_ref()?;
            if devtype != "usb_device" {
                return None;
            }
            let model = if prop(p, "ID_MODEL").is_empty() { prop(p, "ID_MODEL_FROM_DATABASE") } else { prop(p, "ID_MODEL") };
            let classes = usb_classes(devpath, p, sys_root);
            let has = |c: &str| classes.iter().any(|x| x == c);
            if prop(p, "DRIVER") == "hub" || model.to_lowercase().contains("root hub") || has("09") {
                return None;
            }
            let key = format!("usb:{port}");
            if prop(p, "ID_MTP_DEVICE") == "1" || prop(p, "ID_GPHOTO2") == "1" {
                return info(key, 2, device_name(p, "Phone", sys_root), "phone");
            }
            // HID, mass storage and audio are announced by input/block/sound instead.
            if action == "add" && (has("03") || has("08") || has("01")) {
                return None;
            }
            info(key, 1, device_name(p, "USB Device", sys_root), "drive-harddisk-usb")
        }
        _ => None,
    }
}

fn wired_carriers(net_root: &Path) -> HashMap<String, bool> {
    let mut states = HashMap::new();
    for entry in std::fs::read_dir(net_root).into_iter().flatten().flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        let path = entry.path();
        if ignored_iface(&name) || !path.join("device").exists() || path.join("wireless").is_dir() {
            continue;
        }
        let carrier = util::read_trim(path.join("carrier")).parse::<i32>().unwrap_or(0) != 0;
        states.insert(name, carrier);
    }
    states
}

#[derive(Debug, Clone, PartialEq)]
struct Notice {
    title: String,
    connected: bool,
    icon: &'static str,
}

/// Coalesces multi-event udev bursts and keeps labels for unplug events.
#[derive(Default)]
struct Tracker {
    known: HashMap<String, Info>,
    pending: HashMap<(bool, String), (Instant, Info)>,
}

impl Tracker {
    fn remember(&mut self, info: &Info) {
        if self.known.get(&info.key).is_none_or(|prev| info.prio > prev.prio) {
            self.known.insert(info.key.clone(), info.clone());
        }
    }

    fn seed(&mut self, export_db: &str, sys_root: &Path) {
        let mut cur = Props::new();
        for line in export_db.lines().chain([""]) {
            if line.trim().is_empty() {
                if !cur.is_empty() {
                    cur.insert("ACTION".into(), "add".into());
                    if let Some(info) = classify(&cur, sys_root) {
                        self.remember(&info);
                    }
                    cur.clear();
                }
            } else if let Some((k, v)) = line.strip_prefix("E: ").and_then(|l| l.split_once('=')) {
                cur.insert(k.trim().into(), v.trim().into());
            }
        }
    }

    fn feed(&mut self, p: &Props, sys_root: &Path, now: Instant) {
        let Some(mut info) = classify(p, sys_root) else { return };
        let add = prop(p, "ACTION") == "add";
        if add {
            self.remember(&info);
        } else {
            let generic = ["Mouse", "Keyboard", "Controller", "USB Drive", "USB Audio", "USB Device"];
            match self.known.get(&info.key) {
                Some(c) if info.prio <= 2 || generic.contains(&info.title.as_str()) => {
                    (info.title, info.icon) = (c.title.clone(), c.icon);
                }
                None if info.prio == 1 && info.title == "USB Device" => return,
                _ => {}
            }
        }
        let pkey = (add, info.key.clone());
        match self.pending.get(&pkey) {
            Some((due, cur)) if info.prio > cur.prio => {
                let due = *due;
                self.pending.insert(pkey, (due, info));
            }
            None => {
                self.pending.insert(pkey, (now + COALESCE, info));
            }
            _ => {}
        }
    }

    fn flush(&mut self, now: Instant) -> Vec<Notice> {
        let ready: Vec<_> = self.pending.iter().filter(|(_, (due, _))| now >= *due).map(|(k, _)| k.clone()).collect();
        ready
            .into_iter()
            .filter_map(|pkey| {
                let (_, info) = self.pending.remove(&pkey)?;
                if !pkey.0 {
                    self.known.remove(&pkey.1);
                }
                Some(Notice { title: info.title, connected: pkey.0, icon: info.icon })
            })
            .collect()
    }
}

fn notify(n: &Notice) {
    let toast = util::config_home().join("sway/launch-toast.py");
    if !toast.is_file() || std::env::var_os("WAYLAND_DISPLAY").is_none() {
        return;
    }
    let status = if n.connected { "Connected" } else { "Disconnected" };
    util::spawn_detached(
        Command::new("python3")
            .arg(toast)
            .arg(&n.title)
            .args(["--icon", n.icon, "--sub", status, "--done", status, "--instant", "--hold", "1.8"])
            .args(["--tone", if n.connected { "ok" } else { "warn" }, "--timeout", "5.0"]),
    );
}

pub fn main(args: &[String]) -> i32 {
    // diagnostic: what each attached device would be announced as
    if args.iter().any(|a| a == "--list") {
        let mut tracker = Tracker::default();
        tracker.seed(&util::run(&["udevadm", "info", "--export-db"], Duration::from_secs(5)).1, Path::new("/sys"));
        let mut all: Vec<_> = tracker.known.values().collect();
        all.sort_by(|a, b| a.key.cmp(&b.key));
        for i in all {
            println!("{}\t{}\t{}\t{}", i.key, i.prio, i.title, i.icon);
        }
        return 0;
    }
    let Some(_lock) = util::single_instance(&util::runtime_dir().join("dmon-device-monitor.lock")) else {
        return 0;
    };
    let mut monitor = Command::new("udevadm");
    monitor.args(["monitor", "--udev", "--property"]);
    for s in ["usb", "block", "input", "net", "sound"] {
        monitor.arg(format!("--subsystem-match={s}"));
    }
    monitor.stdout(Stdio::piped()).stderr(Stdio::null());
    let Ok(mut child) = util::die_with_parent(&mut monitor).spawn() else { return 1 };
    let stdout = child.stdout.take().expect("piped stdout");

    let (tx, rx) = mpsc::channel::<Props>();
    std::thread::spawn(move || {
        let mut props = Props::new();
        for line in BufReader::new(stdout).split(b'\n').map_while(Result::ok) {
            let line = String::from_utf8_lossy(&line);
            if line.is_empty() {
                if !props.is_empty() && tx.send(std::mem::take(&mut props)).is_err() {
                    break;
                }
            } else if let Some((k, v)) = line.split_once('=') {
                props.insert(k.trim().into(), v.trim().into());
            }
        }
    });

    let sys = Path::new("/sys");
    let net = Path::new("/sys/class/net");
    let mut tracker = Tracker::default();
    tracker.seed(&util::run(&["udevadm", "info", "--export-db"], Duration::from_secs(2)).1, sys);
    let mut carriers = wired_carriers(net);
    let mut last_net = Instant::now();

    loop {
        // sleep a full poll period unless a coalesced notice is due sooner
        let next = tracker.pending.values().map(|v| v.0).chain([last_net + NET_POLL]).min().expect("non-empty");
        let mut net_event = false;
        match rx.recv_timeout(next.saturating_duration_since(Instant::now())) {
            Ok(p) => {
                net_event = prop(&p, "SUBSYSTEM") == "net";
                tracker.feed(&p, sys, Instant::now());
            }
            Err(mpsc::RecvTimeoutError::Timeout) => {}
            Err(mpsc::RecvTimeoutError::Disconnected) => break,
        }
        let now = Instant::now();
        tracker.flush(now).iter().for_each(notify);
        if net_event || now - last_net >= NET_POLL {
            last_net = now;
            let current = wired_carriers(net);
            for (iface, state) in &current {
                if carriers.get(iface).is_some_and(|prev| prev != state) {
                    notify(&Notice { title: format!("Ethernet ({iface})"), connected: *state, icon: "network-wired" });
                }
            }
            carriers = current;
        }
    }
    let _ = child.wait();
    1
}

#[cfg(test)]
mod tests {
    use super::*;

    fn props(pairs: &[(&str, &str)]) -> Props {
        pairs.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect()
    }

    #[test]
    fn ports_and_labels() {
        assert_eq!(usb_port_key("/devices/pci/usb1/1-2/1-2.1/1-2.1:1.0"), Some("1-2.1".into()));
        assert_eq!(usb_port_key("/devices/pci0000:00/net/eth0"), None);
        assert_eq!(clean_label("My\\x20USB_Stick  "), "My USB Stick");
    }

    #[test]
    fn a_drive_burst_is_one_toast_and_unplug_keeps_the_label() {
        let none = Path::new("/nonexistent");
        let dev = "/devices/x/usb1/1-2/host/block/sda";
        let disk = |a: &str| props(&[("ACTION", a), ("SUBSYSTEM", "block"), ("DEVTYPE", "disk"), ("DEVPATH", dev), ("ID_MODEL", "Ultra")]);
        let part = props(&[("ACTION", "add"), ("SUBSYSTEM", "block"), ("DEVTYPE", "partition"), ("DEVPATH", dev), ("ID_FS_LABEL", "PHOTOS")]);
        let mut t = Tracker::default();
        let start = Instant::now();
        t.feed(&disk("add"), none, start);
        t.feed(&part, none, start);
        assert!(t.flush(start).is_empty());
        let shown = t.flush(start + COALESCE);
        assert_eq!(shown, vec![Notice { title: "PHOTOS".into(), connected: true, icon: "drive-removable-media" }]);
        t.feed(&disk("remove"), none, start);
        assert_eq!(t.flush(start + COALESCE)[0].title, "PHOTOS");
    }
}
