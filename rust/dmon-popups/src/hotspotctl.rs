//! Starting, stopping and watching the hotspot while keeping this laptop online.
//!
//! A virtual interface next to the Wi-Fi connection is used when the adapter can
//! do it; otherwise callers must ask before the connected interface is taken over.
//! Root work goes through pkexec. Everything here blocks: use a worker thread.
use crate::hotspotdoctor::{self as doctor, Advice, Facts, Uplink};
use crate::{nm, util};
use regex::Regex;
use rusqlite::{Connection, OptionalExtension};
use std::collections::{BTreeMap, BTreeSet};
use std::io::{Read, Write};
use std::net::{Ipv4Addr, UdpSocket};
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

pub const PROFILE: &str = "Waybar-Hotspot";
pub const RUN_DIR: &str = "/run/graphite-hotspot";
const HELPER: &str = "graphite-hotspot-helper"; // no password
const AP_HELPER: &str = "graphite-hotspot-ap"; // asks for one
const P2P_HOSTAPD: &str = "/usr/local/libexec/graphite-hostapd-p2p";
const POLICY: &str = "/usr/share/polkit-1/actions/org.graphite.hotspot.policy";
const VIF: &str = "ap0";
const NO_NAME: &str = "Wi-Fi device";
const NOT_INSTALLED: &str = "Hotspot helper not installed (run: sudo ~/dmon/install-root.sh)";

// ---- commands --------------------------------------------------------------

struct Output {
    ok: bool,
    out: String,
    err: String,
}

fn command(args: &[&str], input: Option<&str>, timeout: Duration) -> Result<Output, String> {
    let mut child = Command::new(args[0])
        .args(&args[1..])
        .stdin(if input.is_some() { Stdio::piped() } else { Stdio::null() })
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| format!("{}: {e}", args[0]))?;
    if let (Some(mut pipe), Some(text)) = (child.stdin.take(), input) {
        let _ = pipe.write_all(text.as_bytes());
    }
    let reader = |pipe: Option<Box<dyn Read + Send>>| {
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let mut buf = Vec::new();
            if let Some(mut pipe) = pipe {
                let _ = pipe.read_to_end(&mut buf);
            }
                let _ = tx.send(String::from_utf8_lossy(&buf).into_owned());
        });
        rx
    };
    let out = reader(child.stdout.take().map(|p| Box::new(p) as _));
    let err = reader(child.stderr.take().map(|p| Box::new(p) as _));
    let deadline = Instant::now() + timeout;
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) if Instant::now() < deadline => std::thread::sleep(Duration::from_millis(5)),
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(format!("{} did not answer in time", args[0]));
            }
        }
    };
    // a background grandchild may keep a pipe open: do not wait for it
    let text = |rx: std::sync::mpsc::Receiver<String>| rx.recv_timeout(Duration::from_secs(1)).unwrap_or_default();
    Ok(Output { ok: status.success(), out: text(out), err: text(err) })
}

fn checked(args: &[&str], input: Option<&str>, timeout: u64) -> Result<String, String> {
    checked_output(args, input, timeout).map(|out| out.trim().to_owned())
}

fn checked_output(args: &[&str], input: Option<&str>, timeout: u64) -> Result<String, String> {
    let done = command(args, input, Duration::from_secs(timeout))?;
    if done.ok {
        return Ok(done.out);
    }
    let fallback = format!("{} failed", args[0]);
    Err([done.err.trim(), done.out.trim(), &fallback].into_iter().find(|m| !m.is_empty()).unwrap_or_default().into())
}

/// Output of a read-only query, empty when it fails.
fn query(args: &[&str]) -> String {
    command(args, None, Duration::from_secs(10)).map(|o| o.out.trim().to_owned()).unwrap_or_default()
}

pub fn nmcli(args: &[&str]) -> Result<String, String> {
    let mut all = vec!["nmcli", "--wait", "20"];
    all.extend_from_slice(args);
    checked(&all, None, 30)
}

fn executable(path: &str) -> bool {
    std::fs::metadata(path).is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
}

pub fn helper_ready() -> bool {
    executable(&util::root_helper(HELPER, "bin")) && executable(&util::root_helper(AP_HELPER, "bin")) && Path::new(POLICY).exists()
}

fn helper(args: &[&str]) -> Result<String, String> {
    if !helper_ready() {
        return Err(NOT_INSTALLED.into());
    }
    let program = util::root_helper(HELPER, "bin");
    let mut all = vec!["pkexec", &program];
    all.extend_from_slice(args);
    checked(&all, None, 30)
}

// ---- files -----------------------------------------------------------------

fn data_dir() -> PathBuf {
    util::home().join(".local/share/waybar-hotspot")
}

/// The Wi-Fi connection the hotspot displaced, so that stopping restores it.
fn resume_file() -> PathBuf {
    util::runtime_dir().join("hotspot-resume-connection")
}

fn read_list<T: serde::de::DeserializeOwned + Ord>(name: &str) -> BTreeSet<T> {
    let text = std::fs::read_to_string(data_dir().join(name)).unwrap_or_default();
    serde_json::from_str::<Vec<T>>(&text).unwrap_or_default().into_iter().collect()
}

fn save_list<T: serde::Serialize>(name: &str, list: &BTreeSet<T>) -> Result<(), String> {
    let text = serde_json::to_string_pretty(list).map_err(|e| e.to_string())?;
    util::write_atomic(&data_dir().join(name), format!("{text}\n").as_bytes()).map_err(|e| e.to_string())
}

const BAD_CHANNELS: &str = "no-concurrent-channels.json";
const PAUSED: &str = "paused.json";

pub fn paused() -> BTreeSet<String> {
    read_list::<String>(PAUSED).into_iter().filter(|mac| mac_ok(mac)).map(|mac| mac.to_ascii_lowercase()).collect()
}

// ---- the adapter -------------------------------------------------------------

/// The laptop's own Wi-Fi interface (not the hotspot's virtual one).
fn parent() -> String {
    let mut names: Vec<String> = std::fs::read_dir("/sys/class/net")
        .into_iter()
        .flatten()
        .flatten()
        .filter(|e| e.path().join("wireless").is_dir())
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .filter(|n| n != VIF)
        .collect();
    names.sort();
    names.into_iter().next().unwrap_or_else(|| "wlo1".into())
}

fn phy() -> String {
    let name = util::read_trim(format!("/sys/class/net/{}/phy80211/name", parent()));
    if name.is_empty() { "phy0".into() } else { name }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Link {
    pub ssid: String,
    pub channel: u32,
    freq: u32,
}

fn parse_link(text: &str) -> Option<Link> {
    if text.starts_with("Not connected") {
        return None;
    }
    let after = |key: &str| text.lines().find_map(|l| l.trim().strip_prefix(key)).map(str::trim);
    let freq: u32 = after("freq:")?.split(|c: char| !c.is_ascii_digit()).next()?.parse().ok()?;
    let channel = if freq < 3000 { freq.saturating_sub(2407) / 5 } else { freq.saturating_sub(5000) / 5 };
    Some(Link { ssid: after("SSID:").unwrap_or("").into(), channel, freq })
}

fn client_link() -> Option<Link> {
    parse_link(&query(&["iw", "dev", &parent(), "link"]))
}

/// Does the radio's regulatory domain allow transmitting on `freq` while a
/// client link shares the channel?
fn ir_concurrent(regulatory: &str, freq: u32) -> bool {
    let own = regulatory.split_once("(self-managed)").map_or(regulatory, |(_, rest)| rest);
    let rule = Regex::new(r"\((\d+) - (\d+) @[^)]*\)([^\n]*)").expect("static regex");
    rule.captures_iter(own).any(|c| {
        let edge = |i: usize| c[i].parse::<u32>().unwrap_or(0);
        edge(1) + 10 <= freq && freq + 10 <= edge(2) && c[3].contains("IR-CONCURRENT")
    })
}

/// May this radio start a hotspot on `freq`? "No IR" is lifted next to a client
/// link where the regulatory domain says so, unless the kernel refused it before.
fn ap_allowed(freq: u32, concurrent: bool) -> bool {
    let channels = query(&["iw", "phy", &phy(), "channels"]);
    let marker = format!("* {freq} MHz");
    let Some(start) = channels.find(&marker) else { return false };
    let rest = &channels[start + marker.len()..];
    let next = Regex::new(r"\n\s*\* \d+ MHz").expect("static regex");
    let block = &rest[..next.find(rest).map_or(rest.len(), |m| m.start())];
    if block.contains("Disabled") || block.contains("Radar detection") {
        return false;
    }
    !block.contains("No IR")
        || (concurrent
            && ir_concurrent(&query(&["iw", "reg", "get"]), freq)
            && !read_list::<u32>(BAD_CHANNELS).contains(&freq))
}

/// Can the radio be a client and a Wi-Fi Direct group owner on two channels?
fn supports_p2p(info: &str) -> bool {
    let combinations = info.split_once("valid interface combinations:").map_or("", |(_, rest)| rest);
    let entry = Regex::new(r"(?m)^\s*\*\s*(#\{[^*]+?#channels\s*<=\s*(\d+))").expect("static regex");
    entry.captures_iter(combinations).any(|c| {
        c[1].contains("managed") && c[1].contains("P2P-GO") && c[2].parse::<u32>().unwrap_or(0) >= 2
    })
}

fn p2p_channel() -> Option<u32> {
    if !executable(P2P_HOSTAPD) || !supports_p2p(&query(&["iw", "phy", &phy(), "info"])) {
        return None;
    }
    [6, 1, 11].into_iter().find(|channel| ap_allowed(2407 + 5 * channel, false))
}

pub fn concurrent_active() -> bool {
    Path::new(RUN_DIR).join("active").exists()
}

pub fn active() -> bool {
    let list = || query(&["nmcli", "-t", "-e", "no", "-f", "NAME", "connection", "show", "--active"]);
    concurrent_active() || list().lines().any(|l| l == PROFILE)
}

// ---- what starting would do ----------------------------------------------------

#[derive(Clone, Debug, PartialEq)]
pub struct Alternative {
    pub ssid: String,
    connection: String,
}

/// What starting the hotspot would do right now.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Plan {
    /// A virtual interface next to the connection: (channel, uses Wi-Fi Direct).
    pub concurrent: Option<(u32, bool)>,
    pub disconnects: bool,
    pub link: Option<Link>,
    pub reason: String,
    pub alternative: Option<Alternative>,
}

/// A saved network in range whose channel can host a hotspot next to it, for
/// example the same router's 2.4 GHz name. The best signal wins.
fn alternative(link: &Link) -> Option<Alternative> {
    let mut saved = BTreeMap::new();
    for line in query(&["nmcli", "-t", "-f", "NAME,TYPE", "connection", "show"]).lines() {
        let Some((name, "802-11-wireless")) = line.rsplit_once(':') else { continue };
        let name = name.replace("\\:", ":");
        if name.is_empty() || name == PROFILE {
            continue;
        }
        let fields = "802-11-wireless.ssid,802-11-wireless.mode";
        let details = query(&["nmcli", "-g", fields, "connection", "show", &name]);
        let mut details = details.lines();
        if let (Some(ssid), Some("" | "infrastructure")) = (details.next(), details.next()) {
            saved.insert(ssid.to_string(), name);
        }
    }
    let nearby = query(&["nmcli", "-t", "-f", "SSID,FREQ,SIGNAL", "device", "wifi", "list", "--rescan", "auto"]);
    let mut best: Option<(u32, Alternative)> = None;
    for line in nearby.lines() {
        let line = line.replace("\\:", "\0");
        let mut parts = line.split(':');
        let (Some(ssid), Some(freq), Some(signal)) = (parts.next(), parts.next(), parts.next()) else { continue };
        let ssid = ssid.replace('\0', ":");
        let freq = freq.split_whitespace().next().and_then(|f| f.parse().ok());
        let (Some(freq), Ok(signal)) = (freq, signal.parse()) else { continue };
        let Some(connection) = saved.get(&ssid) else { continue };
        if ssid != link.ssid && best.as_ref().is_none_or(|b| signal > b.0) && ap_allowed(freq, false) {
            best = Some((signal, Alternative { ssid, connection: connection.clone() }));
        }
    }
    best.map(|b| b.1)
}

pub fn plan() -> Plan {
    let Some(link) = client_link() else { return Plan::default() };
    let ready = helper_ready();
    let standard = ready && (executable("/usr/bin/hostapd") || executable("/usr/sbin/hostapd"));
    let concurrent = if standard && ap_allowed(link.freq, true) {
        Some((link.channel, false))
    } else if ready {
        p2p_channel().map(|channel| (channel, true))
    } else {
        None
    };
    if concurrent.is_some() {
        return Plan { concurrent, link: Some(link), ..Plan::default() };
    }
    let reason = if standard {
        format!(
            "{} is on channel {}, where this Wi-Fi adapter cannot start a hotspot alongside the current connection.",
            link.ssid, link.channel
        )
    } else {
        "Install hostapd and the hotspot helper to keep Wi-Fi connected while sharing.".into()
    };
    let alternative = if standard { alternative(&link) } else { None };
    Plan { disconnects: true, reason, alternative, link: Some(link), concurrent: None }
}

// ---- start and stop ------------------------------------------------------------

pub fn exists() -> bool {
    command(&["nmcli", "connection", "show", PROFILE], None, Duration::from_secs(10)).is_ok_and(|o| o.ok)
}

fn random_password() -> Result<String, String> {
    const LETTERS: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";
    let mut bytes = [0u8; 16];
    std::fs::File::open("/dev/urandom").and_then(|mut f| f.read_exact(&mut bytes)).map_err(|e| e.to_string())?;
    Ok(bytes.iter().map(|b| LETTERS[(b & 63) as usize] as char).collect())
}

pub fn new_password() -> String {
    random_password().map(|p| p[..12].to_string()).unwrap_or_default()
}

pub fn default_ssid() -> String {
    format!("{}-hotspot", util::read_trim("/proc/sys/kernel/hostname"))
}

/// Create the shared profile, with a random password, if there is none yet.
pub fn ensure() -> Result<(), String> {
    if exists() {
        return Ok(());
    }
    let devices = nmcli(&["-t", "-f", "DEVICE,TYPE", "device", "status"])?;
    let wifi = devices.lines().find_map(|l| l.strip_suffix(":wifi")).ok_or("No Wi-Fi adapter found.")?;
    let ssid: String = default_ssid().chars().take(32).collect();
    nmcli(&[
        "connection", "add", "type", "wifi", "ifname", wifi, "con-name", PROFILE, "ssid", &ssid,
        "802-11-wireless.mode", "ap", "802-11-wireless.band", "bg", "802-11-wireless.channel", "6",
        "wifi-sec.key-mgmt", "wpa-psk", "wifi-sec.proto", "rsn", "wifi-sec.pairwise", "ccmp",
        "wifi-sec.group", "ccmp", "wifi-sec.pmf", "optional", "wifi-sec.psk", &random_password()?,
        "ipv4.method", "shared", "ipv6.method", "disabled", "connection.autoconnect", "no",
    ])
    .map(drop)
}

pub fn password() -> Result<String, String> {
    profile_values("802-11-wireless-security.psk", true)
}

fn profile_values(fields: &str, secrets: bool) -> Result<String, String> {
    let mut args = vec!["nmcli"];
    if secrets {
        args.push("--show-secrets");
    }
    args.extend(["-e", "no", "-g", fields, "connection", "show", PROFILE]);
    let out = checked_output(&args, None, 30)?;
    Ok(out.strip_suffix('\n').unwrap_or(&out).to_owned())
}

fn current_connection() -> String {
    nmcli(&["-g", "GENERAL.CONNECTION", "device", "show", &parent()]).unwrap_or_default()
}

fn apply_pauses(paused: &BTreeSet<String>) -> Result<(), String> {
    let mut args = vec!["apply-pauses"];
    args.extend(paused.iter().map(String::as_str));
    helper(&args).map(drop)
}

fn restore_pauses() -> Result<(), StartError> {
    let paused = paused();
    if !paused.is_empty() {
        apply_pauses(&paused).map_err(|error| StartError::Failed(format!("Hotspot is sharing, but saved pauses could not be restored. {error}")))?;
    }
    Ok(())
}

pub enum StartError {
    /// Starting would cut this laptop's Wi-Fi: ask first.
    WouldDisconnect(String),
    Failed(String),
}

impl From<String> for StartError {
    fn from(message: String) -> Self {
        Self::Failed(message)
    }
}

/// Move the laptop to the plan's alternative network, to share next to it.
fn switch_network() -> Result<(), String> {
    let before = plan();
    let target = before.alternative.ok_or("No saved network on a shareable channel is in range.")?;
    if let Some(link) = before.link {
        let current = current_connection();
        let _ = std::fs::write(resume_file(), if current.is_empty() { link.ssid } else { current });
    }
    nmcli(&["connection", "up", "id", &target.connection])?;
    for _ in 0..40 {
        if client_link().is_some_and(|l| l.ssid == target.ssid) {
            break;
        }
        std::thread::sleep(Duration::from_millis(250));
    }
    Ok(())
}

/// Whether starting next to Wi-Fi asks for the password now: it is remembered for
/// a few minutes. Does not ask itself.
pub fn asks_password() -> bool {
    let me = std::process::id().to_string();
    !util::run(&["pkcheck", "--action-id", "org.graphite.hotspot.ap", "--process", &me], Duration::from_secs(5)).0
}

/// Would a start run next to the Wi-Fi connection?
pub fn starts_beside_wifi() -> bool {
    plan().concurrent.is_some()
}

/// Start the hotspot; returns whether Wi-Fi stays connected next to it.
pub fn start(allow_disconnect: bool, via_alternative: bool) -> Result<bool, StartError> {
    if via_alternative {
        switch_network()?;
    }
    let plan = plan();
    if plan.disconnects && !allow_disconnect {
        return Err(StartError::WouldDisconnect(plan.reason));
    }
    ensure()?;
    if let (Some((channel, p2p)), Some(link)) = (plan.concurrent, &plan.link) {
        let ssid = profile_values("802-11-wireless.ssid", false)?;
        let hex: String = ssid.bytes().map(|b| format!("{b:02x}")).collect();
        if !helper_ready() {
            return Err(StartError::Failed(NOT_INSTALLED.into()));
        }
        let (uplink, channel) = (parent(), channel.to_string());
        let mode = if p2p { "p2p" } else { "ap" };
        let program = util::root_helper(AP_HELPER, "bin");
        let args = ["pkexec", &program, "ap-start", VIF, &uplink, &channel, &hex, mode];
        // the passphrase goes through stdin; the long limit covers typing a password
        if let Err(message) = checked(&args, Some(&format!("{}\n", password()?)), 120) {
            let lower = message.to_lowercase();
            if !p2p && (lower.contains("no ir") || lower.contains("no-ir") || lower.contains("not allowed for ap")) {
                let mut bad = read_list::<u32>(BAD_CHANNELS);
                bad.insert(link.freq);
                let _ = save_list(BAD_CHANNELS, &bad);
            }
            return Err(StartError::Failed(message));
        }
        restore_pauses()?;
        return Ok(true);
    }
    // remember the connection the hotspot is about to displace
    let current = current_connection();
    let displaces = !["", "--", PROFILE].contains(&current.as_str());
    // a network that is only being retried is out of reach: nothing is cut
    if client_link().is_some() && !allow_disconnect {
        let reason = "Wi-Fi is connected. Starting the hotspot would take over the adapter.";
        return Err(StartError::WouldDisconnect(reason.into()));
    }
    if displaces {
        let _ = std::fs::write(resume_file(), &current);
    }
    nmcli(&[
        "connection", "modify", PROFILE, "connection.interface-name", &parent(),
        "802-11-wireless.band", "bg", "802-11-wireless.channel", "6",
    ])?;
    nmcli(&["connection", "up", PROFILE])?;
    restore_pauses()?;
    Ok(false)
}

/// Stop sharing; returns the Wi-Fi connection being brought back, if any.
///
/// Never `nmcli device connect`: that re-activates the device's last connection,
/// which is the hotspot itself.
pub fn stop() -> Result<String, String> {
    let concurrent = concurrent_active();
    if concurrent {
        helper(&["ap-stop"])?;
    } else {
        let _ = nmcli(&["connection", "down", PROFILE]);
        if Path::new("/sys/class/net").join(VIF).exists() && helper_ready() {
            helper(&["vif-del", VIF])?;
        }
    }
    if helper_ready() {
        if let Err(error) = apply_pauses(&BTreeSet::new()) {
            eprintln!("hotspot pause cleanup: {error}");
        }
    }
    let resume = util::read_trim(resume_file());
    let _ = std::fs::remove_file(resume_file());
    let current = client_link().map(|l| l.ssid);
    let wanted = if concurrent { current.as_ref() != Some(&resume) } else { current.is_none() };
    if resume.is_empty() || !wanted {
        return Ok(String::new());
    }
    // in the background: Wi-Fi takes a few seconds to associate again
    util::spawn_detached(Command::new("nmcli").args(["connection", "up", "id", &resume]));
    Ok(resume)
}

pub fn save_settings(ssid: Option<&str>, password: Option<&str>) -> Result<(), String> {
    match (ssid, password) {
        (ssid, Some(password)) => nm::set_wifi_credentials(PROFILE, ssid, password),
        (Some(ssid), None) => nmcli(&["connection", "modify", PROFILE, "802-11-wireless.ssid", ssid]).map(drop),
        (None, None) => Ok(()),
    }
}

// ---- devices ---------------------------------------------------------------------

fn hotspot_interface() -> Option<String> {
    if concurrent_active() {
        return Some(VIF.into());
    }
    query(&["nmcli", "-t", "-e", "no", "-f", "NAME,DEVICE", "connection", "show", "--active"])
        .lines()
        .filter_map(|line| line.rsplit_once(':'))
        .find(|&(name, device)| name == PROFILE && !device.is_empty())
        .map(|(_, device)| device.to_owned())
}

fn mac_ok(mac: &str) -> bool {
    mac.len() == 17 && mac.split(':').all(|p| p.len() == 2 && p.bytes().all(|b| b.is_ascii_hexdigit()))
}

/// Cut or restore one device's internet, and remember it for the next start.
pub fn pause(mac: &str, on: bool) -> Result<(), String> {
    let _lock = util::single_instance(&data_dir().join("paused.lock")).ok_or("Another hotspot pause change is in progress")?;
    let before = paused();
    let mut all = before.clone();
    if on {
        all.insert(mac.to_ascii_lowercase());
    } else {
        all.remove(&mac.to_ascii_lowercase());
    }
    let sharing = active();
    if sharing {
        apply_pauses(&all)?;
    } else if on {
        return Err("The hotspot has stopped".into());
    }
    if let Err(error) = save_list(PAUSED, &all) {
        if sharing {
            apply_pauses(&before).map_err(|restore| format!("{error}. Could not restore the previous pauses. {restore}"))?;
        }
        return Err(error);
    }
    Ok(())
}

pub fn kick(mac: &str) -> Result<(), String> {
    helper(&["kick", mac]).map(drop)
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Device {
    pub mac: String,
    pub ip: String,
    pub name: String,
    pub signal: String,
    pub duration: String,
    pub rx: i64,
    pub tx: i64,
    /// Seconds since this device joined.
    pub connected: i64,
    /// Bytes both ways, kept over reconnects.
    pub today: i64,
    pub total: i64,
    /// Set for devices that are not connected any more.
    pub last_seen: Option<i64>,
}

fn duration(seconds: &str) -> String {
    let Ok(seconds) = seconds.parse::<u64>() else { return String::new() };
    let (hours, minutes) = (seconds / 3600, seconds / 60 % 60);
    if hours > 0 { format!("{hours}h {minutes:02}m") } else { format!("{minutes}m") }
}

fn stations(dump: &str) -> Vec<Device> {
    let mut found: Vec<Device> = Vec::new();
    for line in dump.lines().map(str::trim) {
        if let Some(rest) = line.strip_prefix("Station ") {
            let mac = rest.split_whitespace().next().unwrap_or("").to_lowercase();
            found.push(Device { mac, name: NO_NAME.into(), ..Device::default() });
        } else if let (Some(device), Some((key, value))) = (found.last_mut(), line.split_once(':')) {
            let first = value.split_whitespace().next().unwrap_or("");
            match key {
                "signal" => device.signal = first.into(),
                "connected time" => {
                    device.duration = duration(first);
                    device.connected = first.parse().unwrap_or(0);
                }
                "rx bytes" => device.rx = first.parse().unwrap_or(0),
                "tx bytes" => device.tx = first.parse().unwrap_or(0),
                _ => {}
            }
        }
    }
    found.retain(|d| mac_ok(&d.mac));
    found
}

fn dns_name(packet: &[u8], mut at: usize) -> Option<(Vec<String>, usize)> {
    let (mut labels, mut end) = (Vec::new(), None);
    for _ in 0..64 {
        let length = *packet.get(at)? as usize;
        if length & 0xC0 == 0xC0 {
            end.get_or_insert(at + 2);
            at = (length & 0x3F) << 8 | *packet.get(at + 1)? as usize;
        } else if length == 0 {
            return Some((labels, end.unwrap_or(at + 1)));
        } else {
            labels.push(String::from_utf8_lossy(packet.get(at + 1..at + 1 + length)?).into_owned());
            at += 1 + length;
        }
    }
    None // a pointer loop
}

fn reverse_query(ip: Ipv4Addr) -> Vec<u8> {
    let mut packet = b"\xab\xcd\x01\x00\x00\x01\x00\x00\x00\x00\x00\x00".to_vec();
    let octets = ip.octets().map(|o| o.to_string());
    for part in octets.iter().rev().map(String::as_str).chain(["in-addr", "arpa"]) {
        packet.push(part.len() as u8);
        packet.extend(part.as_bytes());
    }
    packet.extend(b"\x00\x00\x0c\x00\x01");
    packet
}

fn reverse_answer(packet: &[u8]) -> Option<String> {
    if packet.get(6..8)? == [0, 0] {
        return None;
    }
    let (_, at) = dns_name(packet, 12)?;
    let (_, at) = dns_name(packet, at + 4)?;
    if packet.get(at..at + 2)? != [0, 12] {
        return None;
    }
    dns_name(packet, at + 10)?.0.into_iter().next().map(|s| s.trim().to_string()).filter(|s| !s.is_empty())
}

/// Ask the hotspot's own dnsmasq for the name a device gave with its DHCP request.
fn dhcp_name(ip: &str, server: &str) -> Option<String> {
    let socket = UdpSocket::bind("0.0.0.0:0").ok()?;
    socket.set_read_timeout(Some(Duration::from_millis(250))).ok()?;
    socket.send_to(&reverse_query(ip.parse().ok()?), (server, 53)).ok()?;
    let mut buffer = [0u8; 512];
    let (size, _) = socket.recv_from(&mut buffer).ok()?;
    reverse_answer(&buffer[..size])
}

fn interface_address(interface: &str) -> String {
    let text = query(&["ip", "-4", "-o", "addr", "show", "dev", interface]);
    let mut words = text.split_whitespace().skip_while(|w| *w != "inet");
    words.nth(1).and_then(|a| a.split('/').next()).unwrap_or("10.42.0.1").to_string()
}

/// Devices on the hotspot. The lease file needs no privileges here, and
/// addresses otherwise come from the neighbour table.
fn connected(db: Option<&mut Connection>) -> Vec<Device> {
    let Some(interface) = hotspot_interface() else { return Vec::new() };
    let mut devices = stations(&query(&["iw", "dev", &interface, "station", "dump"]));
    for line in query(&["ip", "-4", "neigh", "show", "dev", &interface]).lines() {
        let words: Vec<&str> = line.split_whitespace().collect();
        let mac = words.iter().position(|w| *w == "lladdr").and_then(|i| words.get(i + 1));
        if let (Some(mac), true) = (mac, words[0].parse::<Ipv4Addr>().is_ok()) {
            if let Some(device) = devices.iter_mut().find(|d| d.mac == mac.to_lowercase()) {
                device.ip = words[0].into();
            }
        }
    }
    for line in util::read_trim(Path::new(RUN_DIR).join("leases")).lines() {
        let parts: Vec<&str> = line.split_whitespace().collect();
        let [_, mac, ip, name, ..] = parts[..] else { continue };
        if let Some(device) = devices.iter_mut().find(|d| d.mac == mac.to_lowercase()) {
            if device.ip.is_empty() {
                device.ip = ip.into();
            }
            if name != "*" {
                device.name = name.into();
            }
        }
    }
    let gateway = if devices.is_empty() { String::new() } else { interface_address(&interface) };
    for device in devices.iter_mut().filter(|d| !d.ip.is_empty() && d.name == NO_NAME) {
        let hosts = || {
            let found = query(&["getent", "hosts", &device.ip]);
            found.split_whitespace().nth(1).and_then(|n| n.split('.').next()).map(String::from)
        };
        if let Some(name) = dhcp_name(&device.ip, &gateway).or_else(hosts) {
            device.name = name;
        }
    }
    if let Some(db) = db {
        for device in &mut devices {
            if let Some(name) = known_name(db, &device.mac).filter(|n| n != NO_NAME) {
                device.name = name;
            }
        }
        if let Err(e) = remember(db, &devices).and_then(|()| add_usage(db, &mut devices)) {
            eprintln!("hotspot history: {e}");
        }
    }
    devices.sort_by_key(|d| d.name.to_lowercase());
    devices
}

// ---- device history ------------------------------------------------------------------

fn open_db(path: &Path) -> rusqlite::Result<Connection> {
    if let Some(dir) = path.parent() {
        use std::os::unix::fs::DirBuilderExt;
        let _ = std::fs::DirBuilder::new().recursive(true).mode(0o700).create(dir);
    }
    let db = Connection::open(path)?;
    db.busy_timeout(Duration::from_secs(5))?;
    db.pragma_update(None, "journal_mode", "WAL")?;
    db.execute_batch(
        "CREATE TABLE IF NOT EXISTS devices(mac TEXT PRIMARY KEY, hostname TEXT, alias TEXT,
           first_seen TEXT NOT NULL, last_seen TEXT NOT NULL, last_tx INTEGER DEFAULT 0,
           last_rx INTEGER DEFAULT 0, tx_total INTEGER DEFAULT 0, rx_total INTEGER DEFAULT 0);
         CREATE TABLE IF NOT EXISTS sessions(id INTEGER PRIMARY KEY, mac TEXT NOT NULL,
           connected_at TEXT NOT NULL, disconnected_at TEXT);
         CREATE TABLE IF NOT EXISTS usage(mac TEXT NOT NULL, day TEXT NOT NULL, bytes INTEGER NOT NULL DEFAULT 0,
           PRIMARY KEY(mac, day)) WITHOUT ROWID;",
    )?;
    Ok(db)
}

fn history() -> rusqlite::Result<Connection> {
    open_db(&data_dir().join("devices.sqlite3"))
}

fn known_name(db: &Connection, mac: &str) -> Option<String> {
    let sql = "SELECT COALESCE(NULLIF(alias,''), NULLIF(hostname,'')) FROM devices WHERE mac=?1";
    db.query_row(sql, [mac], |row| row.get(0)).ok().flatten()
}

fn remember(db: &mut Connection, devices: &[Device]) -> rusqlite::Result<()> {
    let change = db.transaction()?;
    let now: String = change.query_row("SELECT strftime('%Y-%m-%dT%H:%M:%S+00:00','now')", [], |r| r.get(0))?;
    let open: Vec<String> = change
        .prepare("SELECT DISTINCT mac FROM sessions WHERE disconnected_at IS NULL")?
        .query_map([], |r| r.get(0))?
        .collect::<rusqlite::Result<_>>()?;
    for d in devices {
        // the adapter counts from zero again each time a device joins
        let before = "SELECT last_tx, last_rx, CAST(strftime('%s','now') AS INTEGER) - CAST(strftime('%s',last_seen) AS INTEGER)
                      FROM devices WHERE mac=?1";
        let before = change
            .query_row(before, [&d.mac], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, i64>(1)?, r.get::<_, i64>(2)?)))
            .optional()?;
        let (tx, rx) = match before {
            Some((tx, rx, ago)) if d.tx >= tx && d.rx >= rx && d.connected >= ago => (d.tx - tx, d.rx - rx),
            _ => (d.tx, d.rx),
        };
        if tx + rx > 0 {
            change.execute(
                "INSERT INTO usage(mac,day,bytes) VALUES(?1,date('now','localtime'),?2)
                 ON CONFLICT(mac,day) DO UPDATE SET bytes=bytes+excluded.bytes",
                rusqlite::params![d.mac, tx + rx],
            )?;
        }
        change.execute(
            "INSERT INTO devices(mac,hostname,first_seen,last_seen,last_tx,last_rx,tx_total,rx_total)
               VALUES(?1,?2,?3,?3,?4,?5,?4,?5)
             ON CONFLICT(mac) DO UPDATE SET
               hostname=COALESCE(NULLIF(excluded.hostname,''),devices.hostname), last_seen=excluded.last_seen,
               tx_total=devices.tx_total+?6, rx_total=devices.rx_total+?7,
               last_tx=excluded.last_tx, last_rx=excluded.last_rx",
            rusqlite::params![d.mac, d.name, now, d.tx, d.rx, tx, rx],
        )?;
        if !open.contains(&d.mac) {
            change.execute("INSERT INTO sessions(mac,connected_at) VALUES(?1,?2)", [&d.mac, &now])?;
        }
    }
    for mac in open.iter().filter(|m| !devices.iter().any(|d| d.mac == **m)) {
        change.execute("UPDATE sessions SET disconnected_at=?1 WHERE mac=?2 AND disconnected_at IS NULL", [&now, mac])?;
    }
    change.commit()
}

fn add_usage(db: &Connection, devices: &mut [Device]) -> rusqlite::Result<()> {
    let sql = "SELECT COALESCE((SELECT bytes FROM usage WHERE mac=?1 AND day=date('now','localtime')),0),
                      COALESCE((SELECT tx_total+rx_total FROM devices WHERE mac=?1),0)";
    let mut query = db.prepare(sql)?;
    for d in devices {
        (d.today, d.total) = query.query_row([&d.mac], |r| Ok((r.get(0)?, r.get(1)?)))?;
    }
    Ok(())
}

/// Devices seen in the last week that are not connected now.
fn recent(db: &Connection, connected: &[Device]) -> rusqlite::Result<Vec<Device>> {
    let sql = "SELECT mac, COALESCE(alias, hostname, ''), CAST(strftime('%s', last_seen) AS INTEGER) AS seen
               FROM devices WHERE seen >= CAST(strftime('%s','now','-7 days') AS INTEGER)
               ORDER BY last_seen DESC LIMIT 12";
    let rows = db
        .prepare(sql)?
        .query_map([], |r| {
            let name: String = r.get(1)?;
            Ok(Device {
                mac: r.get(0)?,
                name: if name.is_empty() { NO_NAME.into() } else { name },
                last_seen: Some(r.get(2)?),
                ..Device::default()
            })
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    let mut left: Vec<Device> = rows.into_iter().filter(|r| !connected.iter().any(|c| c.mac == r.mac)).collect();
    add_usage(db, &mut left)?;
    Ok(left)
}

pub fn rename(mac: &str, alias: &str) -> Result<(), String> {
    let alias: String = alias.chars().take(64).collect();
    history()
        .and_then(|db| db.execute("UPDATE devices SET alias=?1 WHERE mac=?2", [&alias, mac]))
        .map(drop)
        .map_err(|e| e.to_string())
}

pub fn now() -> i64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs() as i64)
}

// ---- hotspot doctor --------------------------------------------------------------------

/// Where the internet that is being shared comes from.
fn uplink(own: &str) -> Uplink {
    let routes = query(&["ip", "-4", "route", "show", "default"]);
    let best = routes
        .lines()
        .filter_map(|line| {
            let words: Vec<&str> = line.split_whitespace().collect();
            let after = |key: &str| words.iter().position(|w| *w == key).and_then(|i| words.get(i + 1)).copied();
            let metric = after("metric").and_then(|m| m.parse().ok()).unwrap_or(0u32);
            Some((metric, after("dev")?.to_string())).filter(|(_, dev)| dev != own && !words.contains(&"linkdown"))
        })
        .min();
    let Some((_, device)) = best else { return Uplink::None };
    if !Path::new("/sys/class/net").join(&device).join("wireless").is_dir() {
        return Uplink::Cable;
    }
    let text = query(&["iw", "dev", &device, "link"]);
    let signal = text.lines().find_map(|l| l.trim().strip_prefix("signal:")?.split_whitespace().next()?.parse().ok());
    match (parse_link(&text), signal) {
        (Some(link), Some(dbm)) => Uplink::Wifi { ssid: link.ssid, channel: link.channel, dbm },
        _ => Uplink::Cable, // a modem or tether: nothing to advise on
    }
}

/// A built-in network socket without a cable in it.
fn free_socket() -> bool {
    std::fs::read_dir("/sys/class/net").into_iter().flatten().flatten().map(|e| e.path()).any(|port| {
        port.join("device").exists()
            && !port.join("wireless").is_dir()
            && util::read_trim(port.join("type")) == "1"
            && util::read_trim(port.join("carrier")) != "1"
    })
}

fn facts(concurrent: bool, channel: Option<u32>, clients: &[Device]) -> Facts {
    let own = hotspot_interface().unwrap_or_default();
    Facts {
        uplink: uplink(&own),
        free_socket: free_socket(),
        channel: channel.filter(|_| concurrent),
        phones: clients.iter().filter_map(|c| Some((c.name.clone(), c.signal.parse().ok()?))).collect(),
    }
}

/// Current connected clients with saved aliases applied, without writing usage.
/// Returns `None` when no hotspot is active.
pub fn connected_clients() -> Option<Vec<Device>> {
    hotspot_interface()?;
    let mut devices = connected(None);
    if let Ok(db) = history() {
        for device in &mut devices {
            if let Some(name) = known_name(&db, &device.mac).filter(|n| n != NO_NAME) {
                device.name = name;
            }
        }
    }
    Some(devices)
}

/// Count data and look for trouble while the panel is closed.
pub fn check() -> Option<Vec<Advice>> {
    let interface = hotspot_interface()?;
    let mut db = history().map_err(|e| eprintln!("hotspot history: {e}")).ok();
    let clients = connected(db.as_mut());
    let link = query(&["iw", "dev", &interface, "info"]);
    let channel = link.lines().find_map(|l| l.trim().strip_prefix("channel ")?.split_whitespace().next()?.parse().ok());
    Some(doctor::advise(&facts(concurrent_active(), channel, &clients)))
}

/// Lost answers in percent and the average time, from ping's last lines.
fn ping_result(text: &str) -> Option<(u32, f64)> {
    let lost = text.split(',').find_map(|part| part.trim().strip_suffix("% packet loss").or_else(|| part.trim().split_once("% packet loss").map(|p| p.0)))?;
    let lost = lost.trim().parse::<f64>().ok()?.round() as u32;
    let average = text.lines().find_map(|l| l.split_once(" = ")?.1.split('/').nth(1)?.parse().ok());
    Some((lost, average.unwrap_or(0.0)))
}

/// Look at everything between the internet and the phones. Only reads.
pub fn examine() -> doctor::Exam {
    let gateway = || {
        let routes = query(&["ip", "-4", "route", "show", "default"]);
        let words: Vec<&str> = routes.lines().next()?.split_whitespace().collect();
        let address = words.iter().position(|w| *w == "via").and_then(|i| words.get(i + 1))?;
        ping_result(&query(&["ping", "-n", "-q", "-c", "8", "-i", "0.25", "-W", "1", address]))
    };
    std::thread::scope(|all| {
        let router = all.spawn(gateway);
        let internet = all.spawn(|| query(&["nmcli", "networking", "connectivity", "check"]).trim().to_string());
        let state = read_state().unwrap_or_default();
        doctor::Exam {
            facts: facts(state.concurrent, state.channel.parse().ok(), &state.clients),
            active: state.active,
            name: state.ssid,
            internet: internet.join().unwrap_or_default(),
            router: router.join().unwrap_or_default(),
            plan: state.plan,
            helper: helper_ready(),
        }
    })
}

// ---- everything the panel shows --------------------------------------------------------

#[derive(Clone, Debug, Default, PartialEq)]
pub struct State {
    pub exists: bool,
    pub active: bool,
    pub concurrent: bool,
    pub ssid: String,
    pub band: String,
    pub channel: String,
    pub clients: Vec<Device>,
    pub recent: Vec<Device>,
    pub paused: BTreeSet<String>,
    pub plan: Plan,
    /// What limits this hotspot right now, the most important first.
    pub advice: Vec<Advice>,
}

pub fn read_state() -> Result<State, String> {
    let concurrent = concurrent_active();
    let mut state = State { exists: exists(), concurrent, paused: paused(), plan: plan(), ..State::default() };
    if !state.exists {
        return Ok(state);
    }
    state.active = concurrent || active();
    let values = profile_values("802-11-wireless.ssid,802-11-wireless.band,802-11-wireless.channel", false)?;
    let mut values = values.lines().map(String::from);
    let mut next = || values.next().unwrap_or_default();
    (state.ssid, state.band, state.channel) = (next(), next(), next());
    if concurrent {
        let text = util::read_trim(Path::new(RUN_DIR).join("active"));
        if let Some(Ok(channel)) = text.split_whitespace().nth(2).map(str::parse::<u32>) {
            state.channel = channel.to_string();
            state.band = if channel <= 14 { "bg" } else { "a" }.into();
        }
    }
    let mut db = history().map_err(|e| eprintln!("hotspot history: {e}")).ok();
    if state.active {
        state.clients = connected(db.as_mut());
        state.advice = doctor::advise(&facts(concurrent, state.channel.parse().ok(), &state.clients));
    }
    if let Some(db) = &db {
        state.recent = recent(db, &state.clients).unwrap_or_default();
    }
    Ok(state)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_iw_output() {
        let text = "Connected to aa:bb:cc:dd:ee:ff (on wlo1)\n\tSSID: Home 5G\n\tfreq: 5180.0\n\tsignal: -50 dBm";
        assert_eq!(parse_link(text), Some(Link { ssid: "Home 5G".into(), channel: 36, freq: 5180 }));
        assert_eq!(parse_link("Not connected."), None);
        assert_eq!(parse_link(""), None);

        let reg = "global\n(5170 - 5250 @ 80), (N/A, 23), (N/A), IR-CONCURRENT\nphy#0 (self-managed) country IN: DFS\n\
                   \t(2402 - 2437 @ 40), (6, 22), (N/A), AUTO-BW\n\t(5170 - 5190 @ 160), (6, 22), (N/A), NO-OUTDOOR, IR-CONCURRENT\n";
        assert!(ir_concurrent(reg, 5180));
        assert!(!ir_concurrent(reg, 5240) && !ir_concurrent(reg, 2412));

        let info = |channels: u32| format!(
            "valid interface combinations:\n\t\t * #{{ managed }} <= 1, #{{ AP, P2P-client, P2P-GO }} <= 1,\n\t\t   total <= 3, #channels <= {channels}\n"
        );
        assert!(supports_p2p(&info(2)) && !supports_p2p(&info(1)));
    }

    #[test]
    fn reads_ping() {
        let text = "8 packets transmitted, 6 received, 25% packet loss, time 1765ms\nrtt min/avg/max/mdev = 1.2/4.5/9.8/2.0 ms\n";
        assert_eq!(ping_result(text), Some((25, 4.5)));
        assert_eq!(ping_result("8 packets transmitted, 0 received, 100% packet loss, time 1ms\n"), Some((100, 0.0)));
        assert_eq!(ping_result(""), None);
    }

    #[test]
    fn reads_stations() {
        let dump = "Station AA:bb:cc:dd:ee:01 (on ap0)\n\trx bytes:\t100\n\ttx bytes:\t2048\n\tsignal:  \t-41 [-41] dBm\n\tconnected time:\t3725 seconds\nStation bad (on ap0)\n";
        let found = stations(dump);
        assert_eq!(found.len(), 1);
        assert_eq!((found[0].mac.as_str(), found[0].rx, found[0].tx), ("aa:bb:cc:dd:ee:01", 100, 2048));
        assert_eq!((found[0].signal.as_str(), found[0].duration.as_str()), ("-41", "1h 02m"));
    }

    #[test]
    fn names_from_dns_and_no_endless_pointers() {
        let mut packet = reverse_query("10.42.1.9".parse().unwrap());
        packet[7] = 1;
        packet.extend(b"\xc0\x0c\x00\x0c\x00\x01\x00\x00\x00\x00\x00\x0b\x05phone\x03lan\x00");
        assert_eq!(reverse_answer(&packet).as_deref(), Some("phone"));
        assert_eq!(reverse_answer(&packet[..packet.len() - 4]), None);
        packet[12..14].copy_from_slice(&[0xc0, 0x0c]);
        assert_eq!(reverse_answer(&packet), None);
        assert_eq!(reverse_answer(b"short"), None);
    }

    #[test]
    fn history_keeps_totals_sessions_and_aliases() {
        let dir = std::env::temp_dir().join(format!("dmon-hotspot-test-{}", std::process::id()));
        let mut db = open_db(&dir.join("d.sqlite3")).unwrap();
        let device = |rx: i64| Device { mac: "aa:bb:cc:dd:ee:01".into(), name: "phone".into(), rx, ..Device::default() };
        remember(&mut db, &[device(100)]).unwrap();
        remember(&mut db, &[device(150)]).unwrap();
        remember(&mut db, &[device(30)]).unwrap(); // reconnected: the counter restarted
        assert_eq!(db.query_row("SELECT rx_total FROM devices", [], |r| r.get::<_, i64>(0)).unwrap(), 180);
        // away for a minute and back with a higher count: all of it is new
        db.execute("UPDATE devices SET last_seen=strftime('%Y-%m-%dT%H:%M:%S+00:00','now','-60 seconds')", []).unwrap();
        remember(&mut db, &[Device { connected: 20, ..device(70) }]).unwrap();
        // connected all along: only the difference
        db.execute("UPDATE devices SET last_seen=strftime('%Y-%m-%dT%H:%M:%S+00:00','now','-60 seconds')", []).unwrap();
        remember(&mut db, &[Device { connected: 90, ..device(100) }]).unwrap();
        let mut seen = [device(0)];
        add_usage(&db, &mut seen).unwrap();
        assert_eq!((seen[0].today, seen[0].total), (280, 280));
        assert!(recent(&db, &[device(0)]).unwrap().is_empty());
        remember(&mut db, &[]).unwrap();
        let ended = "SELECT COUNT(*) FROM sessions WHERE disconnected_at IS NOT NULL";
        assert_eq!(db.query_row(ended, [], |r| r.get::<_, i64>(0)).unwrap(), 1);
        db.execute("UPDATE devices SET alias='Mine'", []).unwrap();
        assert_eq!(known_name(&db, "aa:bb:cc:dd:ee:01").as_deref(), Some("Mine"));
        let left = recent(&db, &[]).unwrap();
        assert!(left[0].name == "Mine" && (now() - left[0].last_seen.unwrap()).abs() < 5);
        drop(db);
        std::fs::remove_dir_all(dir).unwrap();
    }
}
