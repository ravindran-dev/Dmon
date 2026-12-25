//! What Dmon Shield knows: firewall, pending updates, ports open to the network.
//! Everything here blocks: use a worker thread.
use crate::util::{self, run};
use serde_json::Value;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

fn helper() -> String {
    util::root_helper("dmon-shield", "libexec")
}
const UNIT: &str = "dmon-firewall.service";
const PORTS: &str = "/etc/dmon/firewall-ports";
const TRACKER: &str = "https://security.archlinux.org/issues/all.json";
const QUICK: Duration = Duration::from_secs(5);
/// Packages that face the internet or guard the login: update these first.
const EXPOSED: [&str; 22] = [
    "linux", "linux-lts", "linux-zen", "linux-firmware", "firefox", "chromium", "google-chrome", "brave-bin", "thunderbird",
    "openssl", "openssh", "gnutls", "curl", "glibc", "systemd", "sudo", "polkit", "pam", "webkit2gtk-4.1", "networkmanager",
    "wpa_supplicant", "bluez",
];

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Firewall {
    pub installed: bool,
    pub on: bool,
    /// Another firewall that is running.
    pub other: Option<&'static str>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Port {
    pub protocol: &'static str,
    pub port: u16,
    pub program: String,
    pub allowed: bool,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Ports {
    pub open: Vec<Port>,
    /// Listening for programs on this computer only.
    pub private: usize,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Updates {
    pub total: usize,
    /// Fixes a problem listed in Arch's security tracker: package, severity.
    pub fixes: Vec<(String, String)>,
    pub exposed: Vec<String>,
    /// The tracker could not be read, so `fixes` says nothing.
    pub tracker_missing: bool,
}

pub fn firewall() -> Firewall {
    let active = |unit: &str| run(&["systemctl", "is-active", "--quiet", unit], QUICK).0;
    Firewall {
        installed: Path::new(&helper()).is_file(),
        on: active(UNIT),
        other: ["firewalld", "ufw"].into_iter().find(|name| active(&format!("{name}.service"))),
    }
}

/// Runs the root helper; polkit asks for the password.
pub fn change(args: &[&str]) -> Result<(), String> {
    let done = std::process::Command::new("pkexec")
        .arg(helper())
        .args(args)
        .stdin(std::process::Stdio::null())
        .output()
        .map_err(|e| e.to_string())?;
    match done.status.code() {
        Some(0) => Ok(()),
        Some(126 | 127) => Err("Nothing was changed: the password was not confirmed.".into()),
        _ => {
            let why = String::from_utf8_lossy(&done.stderr).trim().to_string();
            Err(if why.is_empty() { "The firewall could not be changed.".into() } else { why })
        }
    }
}

// ---- ports -------------------------------------------------------------------------

fn known(protocol: &str, port: u16) -> String {
    match (protocol, port) {
        ("tcp", 22) => "Remote login (SSH)",
        (_, 53) => "Hotspot names (DNS)",
        ("udp", 67) => "Hotspot addresses (DHCP)",
        ("udp", 68 | 546) => "Network address (DHCP)",
        ("udp", 5353) => "Device discovery (mDNS)",
        ("udp", 5355) => "Name lookup (LLMNR)",
        ("tcp", 80 | 443 | 8000 | 8080) => "Web server",
        (_, 139 | 445) => "File sharing (Samba)",
        (_, 631) => "Printing (CUPS)",
        (_, 1714..=1764) => "Phone link (Dmon Plus, KDE Connect)",
        (_, 11434) => "Ollama",
        (_, 53317) => "LocalSend",
        _ => "System service",
    }
    .into()
}

/// Ports the firewall always lets in, so the network itself keeps working.
fn needed(protocol: &str, port: u16) -> bool {
    matches!((protocol, port), (_, 53) | ("udp", 67 | 68 | 546 | 5353))
}

/// The saved list as it is, one `protocol port` or `protocol first-last` a line.
pub fn saved_rules() -> String {
    std::fs::read_to_string(PORTS).unwrap_or_default()
}

fn allowed_ports(text: &str) -> Vec<(&str, std::ops::RangeInclusive<u16>)> {
    let range = |n: &str| {
        let (first, last) = n.split_once('-').unwrap_or((n, n));
        Some(first.parse().ok()?..=last.parse().ok()?)
    };
    text.lines().filter_map(|l| l.split_once(' ')).filter_map(|(p, n)| Some((p, range(n.trim())?))).collect()
}

fn parse_ports(text: &str, saved: &str, temporary_from: u16) -> Ports {
    let saved = allowed_ports(saved);
    let mut open: BTreeMap<(&'static str, u16), String> = BTreeMap::new();
    let mut private = std::collections::BTreeSet::new();
    for line in text.lines() {
        let words: Vec<&str> = line.split_whitespace().collect();
        let [kind, _, _, _, local, ..] = words[..] else { continue };
        let protocol = if kind == "udp" { "udp" } else { "tcp" };
        let Some((address, port)) = local.rsplit_once(':') else { continue };
        let Ok(port) = port.parse::<u16>() else { continue };
        let address = address.trim_matches(['[', ']']).trim_start_matches("::ffff:");
        if address.starts_with("127.") || address == "::1" || address.ends_with("%lo") {
            private.insert((protocol, port));
            continue;
        }
        // calls and video open such a port for as long as they last
        if protocol == "udp" && port >= temporary_from {
            continue;
        }
        let program = line.split_once("users:((\"").and_then(|(_, rest)| rest.split('"').next());
        let program = program.map_or_else(|| known(protocol, port), String::from);
        open.entry((protocol, port)).or_insert(program);
    }
    let open = open
        .into_iter()
        .map(|((protocol, port), program)| {
            let allowed = needed(protocol, port) || saved.iter().any(|(p, range)| *p == protocol && range.contains(&port));
            Port { protocol, port, program, allowed }
        })
        .collect();
    Ports { open, private: private.len() }
}

pub fn ports() -> Result<Ports, String> {
    let (ok, text) = run(&["ss", "-H", "-tulnp"], QUICK);
    if !ok {
        return Err("The open ports could not be read.".into());
    }
    let range = util::read_trim("/proc/sys/net/ipv4/ip_local_port_range");
    let temporary = range.split_whitespace().next().and_then(|n| n.parse().ok()).unwrap_or(32768);
    Ok(parse_ports(&text, &std::fs::read_to_string(PORTS).unwrap_or_default(), temporary))
}

// ---- updates -----------------------------------------------------------------------

fn cache(name: &str) -> PathBuf {
    util::env_path("XDG_CACHE_HOME").unwrap_or_else(|| util::home().join(".cache")).join("dmon").join(name)
}

fn fresh(path: &Path, hours: u64) -> Option<String> {
    let age = SystemTime::now().duration_since(path.metadata().ok()?.modified().ok()?).unwrap_or_default();
    (age < Duration::from_secs(hours * 3600)).then(|| std::fs::read_to_string(path).ok()).flatten()
}

/// Arch's public list of security problems, kept for half a day.
fn tracker() -> Option<Value> {
    let file = cache("security-tracker.json");
    if let Some(list) = fresh(&file, 12).and_then(|text| serde_json::from_str(&text).ok()) {
        return Some(list);
    }
    let (ok, text) = run(&["curl", "-fsS", "--proto", "=https", "--max-time", "20", "--max-filesize", "20000000", TRACKER],
        Duration::from_secs(25));
    let list: Option<Value> = ok.then(|| serde_json::from_str(&text).ok()).flatten().filter(Value::is_array);
    match list {
        Some(list) => {
            let _ = util::write_atomic(&file, text.as_bytes());
            Some(list)
        }
        // an old list still knows the old problems
        None => std::fs::read_to_string(file).ok().and_then(|text| serde_json::from_str(&text).ok()),
    }
}

/// `name old -> new`
pub fn pending(text: &str) -> Vec<(&str, &str, &str)> {
    text.lines()
        .filter_map(|line| match line.split_whitespace().collect::<Vec<_>>()[..] {
            [name, old, "->", new] => Some((name, old, new)),
            _ => None,
        })
        .collect()
}

fn rank(severity: &str) -> u8 {
    ["Critical", "High", "Medium", "Low"].iter().position(|s| *s == severity).map_or(9, |p| p as u8)
}

fn sort_updates(text: &str, tracker: Option<&Value>, older: impl Fn(&str, &str) -> bool) -> Updates {
    let pending = pending(text);
    let mut worst: BTreeMap<&str, &str> = BTreeMap::new();
    for issue in tracker.and_then(Value::as_array).into_iter().flatten() {
        let Some(fixed) = issue["fixed"].as_str() else { continue };
        let severity = issue["severity"].as_str().unwrap_or("Unknown");
        let packages = issue["packages"].as_array().into_iter().flatten().filter_map(Value::as_str);
        for package in packages {
            let Some((name, old, new)) = pending.iter().find(|p| p.0 == package) else { continue };
            // installed is older than the fix, and the update has it
            if older(old, fixed) && !older(new, fixed) && worst.get(name).is_none_or(|s| rank(severity) < rank(s)) {
                worst.insert(name, severity);
            }
        }
    }
    let mut fixes: Vec<_> = worst.iter().map(|(name, severity)| (name.to_string(), severity.to_string())).collect();
    fixes.sort_by_key(|(name, severity)| (rank(severity), name.clone()));
    let exposed = EXPOSED.iter().filter(|e| pending.iter().any(|p| p.0 == **e) && !worst.contains_key(*e));
    Updates {
        total: pending.len(),
        fixes,
        exposed: exposed.map(|e| e.to_string()).collect(),
        tracker_missing: tracker.is_none(),
    }
}

fn older(a: &str, b: &str) -> bool {
    run(&["vercmp", a, b], QUICK).1.trim().starts_with('-')
}

/// The copy of the package lists. In a folder of our own: anyone may create
/// things under the usual /tmp name first.
pub fn updates_db() -> std::path::PathBuf {
    util::runtime_dir().join("dmon-checkup-db")
}

/// `again` skips the copy from the last hour.
pub fn pending_text(again: bool) -> Result<String, String> {
    let file = cache("pending-updates.txt");
    // an update that ran in the meantime makes the copy wrong
    let changed = |p: &Path| p.metadata().and_then(|m| m.modified()).ok();
    let current = changed(&file) > changed(Path::new("/var/lib/pacman/local"));
    let text = match fresh(&file, 1).filter(|_| current && !again) {
        Some(text) => text,
        None => {
            // 0: updates, 2: none, 1: failed
            let done = std::process::Command::new("timeout").args(["60", "checkupdates", "--nocolor"]).env("CHECKUPDATES_DB", updates_db()).output();
            let done = done.map_err(|_| "Checking for updates needs pacman-contrib.")?;
            let text = String::from_utf8_lossy(&done.stdout).into_owned();
            match done.status.code() {
                Some(0 | 2) => {}
                Some(127) => return Err("Checking for updates needs pacman-contrib.".into()),
                _ => return Err("Couldn't check for updates. Are you online?".into()),
            }
            let _ = util::write_atomic(&file, text.as_bytes());
            text
        }
    };
    Ok(text)
}

/// Which of these updates matter most.
pub fn compare(text: &str) -> Updates {
    sort_updates(text, tracker().as_ref(), older)
}

pub fn updates(again: bool) -> Result<Updates, String> {
    pending_text(again).map(|text| compare(&text))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn tells_network_ports_from_private_ones() {
        let text = "udp UNCONN 0 0 172.16.40.146:43599 0.0.0.0:* users:((\"firefox\",pid=5161,fd=190))\n\
                    udp UNCONN 0 0 10.42.0.1:53 0.0.0.0:*\n\
                    udp UNCONN 0 0 0.0.0.0%lo:5300 0.0.0.0:*\n\
                    tcp LISTEN 0 512 127.0.0.1:631 0.0.0.0:*\ntcp LISTEN 0 512 [::1]:631 [::]:*\n\
                    tcp LISTEN 0 5 0.0.0.0:8000 0.0.0.0:* users:((\"python3\",pid=7,fd=3))\n\
                    tcp LISTEN 0 5 [::]:8000 [::]:* users:((\"python3\",pid=7,fd=4))\n\
                    tcp LISTEN 0 5 *:22 *:*\n";
        let ports = parse_ports(text, "tcp 22\nbroken\n", 32768);
        let seen: Vec<_> = ports.open.iter().map(|p| (p.protocol, p.port, p.program.as_str(), p.allowed)).collect();
        assert_eq!(seen, [
            ("tcp", 22, "Remote login (SSH)", true),
            ("tcp", 8000, "python3", false),
            ("udp", 53, "Hotspot names (DNS)", true),
        ]);
        assert_eq!(ports.private, 2);
    }

    #[test]
    fn finds_the_updates_that_fix_known_problems() {
        let text = "firefox 1 -> 4\ncurl 2 -> 3\nvim 1 -> 2\nzlib 5 -> 6\nnot a line\n";
        let issue = |package: &str, severity: &str, fixed: Value| json!({"packages": [package], "severity": severity, "fixed": fixed});
        let list = json!([
            issue("vim", "Low", json!("2")), issue("vim", "Critical", json!("2")),
            issue("firefox", "High", json!("1")),  // fixed long ago
            issue("zlib", "High", json!("9")),     // not in this update either
            issue("curl", "High", Value::Null),    // no fix yet
        ]);
        let updates = sort_updates(text, Some(&list), |a, b| a < b);
        assert_eq!(updates.total, 4);
        assert_eq!(updates.fixes, [("vim".to_string(), "Critical".to_string())]);
        assert_eq!(updates.exposed, ["firefox", "curl"]);
        assert!(sort_updates(text, None, |a, b| a < b).tracker_missing);
    }
}
