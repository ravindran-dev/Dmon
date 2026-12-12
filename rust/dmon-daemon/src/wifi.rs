//! Smart Wi-Fi failover: leave the active network alone while it has internet.
use crate::util::{self, run};
use std::collections::HashMap;
use std::path::Path;
use std::time::{Duration, Instant};

const CHECK_INTERVAL: u64 = 20;
const FAILS_BEFORE_SWITCH: u32 = 2;
const COOLDOWN: Duration = Duration::from_secs(180);

fn nm(args: &[&str], timeout: u64) -> (bool, String) {
    let mut full = vec!["nmcli"];
    full.extend_from_slice(args);
    let (ok, out) = run(&full, Duration::from_secs(timeout));
    (ok, out.trim().to_string())
}

/// (device, connection) of the active non-AP Wi-Fi.
fn active_wifi() -> Option<(String, String)> {
    let (ok, out) = nm(&["-t", "-e", "no", "-f", "DEVICE,TYPE,STATE,CONNECTION", "device"], 8);
    if !ok {
        return None;
    }
    for line in out.lines() {
        let parts: Vec<&str> = line.splitn(4, ':').collect();
        if let [dev, "wifi", "connected", conn] = parts[..] {
            let (_, mode) = nm(&["-g", "802-11-wireless.mode", "connection", "show", conn], 8);
            return (mode != "ap").then(|| (dev.to_string(), conn.to_string()));
        }
    }
    None
}

/// A captive portal answers with its own page or a redirect: not internet.
fn has_internet() -> bool {
    [
        ("nmcheck.gnome.org", "/check_network_status.txt", 200, "NetworkManager is online"),
        ("connectivitycheck.gstatic.com", "/generate_204", 204, ""),
    ]
    .iter()
    .any(|(host, path, status, marker)| {
        util::http_get(host, 80, path, Duration::from_secs(3), 256)
            .is_some_and(|(code, body)| code == *status && String::from_utf8_lossy(&body).contains(marker))
    })
}

/// SSID -> profile for saved, secured, autoconnect client networks.
fn saved_profiles() -> HashMap<String, String> {
    let mut by_ssid = HashMap::new();
    let (ok, out) = nm(&["-t", "-e", "no", "-f", "NAME,TYPE,AUTOCONNECT", "connection", "show"], 8);
    if !ok {
        return by_ssid;
    }
    for line in out.lines() {
        let parts: Vec<&str> = line.rsplitn(3, ':').collect();
        let ["yes", "802-11-wireless", name] = parts[..] else { continue };
        let (ok, info) = nm(
            &["-e", "no", "-g", "802-11-wireless.ssid,802-11-wireless.mode,802-11-wireless-security.key-mgmt",
              "connection", "show", name],
            8,
        );
        if !ok {
            continue;
        }
        let mut lines = info.lines().map(str::trim);
        let (ssid, mode, key) = (lines.next().unwrap_or(""), lines.next().unwrap_or(""), lines.next().unwrap_or(""));
        // open networks are trivial to impersonate: never auto-switch to one
        if !ssid.is_empty() && mode != "ap" && !key.is_empty() && key != "--" {
            by_ssid.insert(ssid.to_string(), name.to_string());
        }
    }
    by_ssid
}

/// Best (profile, ssid, signal) from `IN-USE,SIGNAL,RATE,SSID` lines.
fn pick(
    listing: &str,
    saved: &HashMap<String, String>,
    current: &str,
    blocked: impl Fn(&str) -> bool,
) -> Option<(String, String, u32)> {
    let mut best = None;
    let mut best_score = 0;
    for line in listing.lines() {
        let parts: Vec<&str> = line.splitn(4, ':').collect(); // SSID last: it may contain ':'
        let [in_use, signal, rate, ssid] = parts[..] else { continue };
        let Some(profile) = saved.get(ssid) else { continue };
        if in_use.trim() == "*" || profile == current || blocked(profile) {
            continue;
        }
        let signal: u32 = signal.parse().unwrap_or(0);
        if signal < 35 {
            continue;
        }
        let rate: u32 = rate.split_whitespace().next().and_then(|r| r.parse().ok()).unwrap_or(0);
        let score = signal * 10 + rate.min(2400) / 20;
        if score > best_score {
            best_score = score;
            best = Some((profile.clone(), ssid.to_string(), signal));
        }
    }
    best
}

fn best_candidate(dev: &str, current: &str, cooldowns: &HashMap<String, Instant>) -> Option<(String, String, u32)> {
    let saved = saved_profiles();
    if saved.is_empty() {
        return None;
    }
    nm(&["device", "wifi", "rescan", "ifname", dev], 10);
    std::thread::sleep(Duration::from_millis(1500));
    let (ok, out) = nm(&["-t", "-e", "no", "-f", "IN-USE,SIGNAL,RATE,SSID", "device", "wifi", "list", "ifname", dev], 8);
    if !ok {
        return None;
    }
    let now = Instant::now();
    pick(&out, &saved, current, |p| cooldowns.get(p).is_some_and(|until| *until > now))
}

pub fn main(args: &[String]) -> i32 {
    if args.iter().any(|a| a == "--check") {
        println!("{}", if has_internet() { "online" } else { "offline" });
        return 0;
    }
    let runtime = util::runtime_dir();
    let Some(_lock) = util::single_instance(&runtime.join("graphite-wifi-smart.lock")) else { return 0 };
    let saver = runtime.join("graphite-saver");
    let hotspot = Path::new("/run/graphite-hotspot/active");
    let mut fails: HashMap<String, u32> = HashMap::new();
    let mut cooldowns: HashMap<String, Instant> = HashMap::new();
    while !crate::sway::session_gone() {
        let interval = Duration::from_secs(if saver.exists() { CHECK_INTERVAL * 3 } else { CHECK_INTERVAL });
        // a concurrent hotspot shares the radio channel: switching would break it
        match active_wifi().filter(|_| !hotspot.exists()) {
            None => fails.clear(),
            Some((_, conn)) if has_internet() => {
                fails.insert(conn, 0);
            }
            Some((dev, conn)) => {
                let count = fails.entry(conn.clone()).or_insert(0);
                *count += 1;
                if *count >= FAILS_BEFORE_SWITCH {
                    match best_candidate(&dev, &conn, &cooldowns) {
                        Some((profile, ssid, signal)) => {
                            cooldowns.insert(conn.clone(), Instant::now() + COOLDOWN);
                            if nm(&["connection", "up", &profile, "ifname", &dev], 15).0 {
                                fails.insert(conn.clone(), 0);
                                let body = format!("Connected to {ssid} ({signal}%) — no internet on {conn}");
                                run(&["notify-send", "-a", "Wi-Fi", "-t", "4000", "Switched Wi-Fi", &body],
                                    Duration::from_secs(3));
                            } else {
                                cooldowns.insert(profile, Instant::now() + COOLDOWN);
                            }
                        }
                        None => {
                            fails.insert(conn, 0);
                        }
                    }
                }
            }
        }
        std::thread::sleep(interval);
    }
    0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn picks_the_strongest_saved_network() {
        let saved: HashMap<String, String> =
            [("home:5G", "Home"), ("cafe", "Cafe"), ("cur", "Cur")].map(|(a, b)| (a.into(), b.into())).into();
        let list = "*:90:100 Mbit/s:cur\n :60:200 Mbit/s:cafe\n :70:100 Mbit/s:home:5G\n :99:1 Mbit/s:stranger\n";
        assert_eq!(pick(list, &saved, "Cur", |_| false).unwrap().0, "Home");
        assert_eq!(pick(list, &saved, "Cur", |p| p == "Home").unwrap().0, "Cafe");
        assert_eq!(pick(" :34:1:cafe", &saved, "Cur", |_| false), None);
    }
}
