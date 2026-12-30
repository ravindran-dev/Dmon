//! Hotspot doctor: why the hotspot is slow or drops, and what helps.
use crate::{hotspotctl as ctl, util};
use gtk::{gio, glib};
use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet};
use std::time::Duration;

/// Below this the laptop's own Wi-Fi drops now and then.
const WEAK_UPLINK: i32 = -75;
const WEAK_PHONE: i32 = -78;
const CHECK_SECONDS: u32 = 60;
const CLIENT_POLL_SECONDS: u32 = 5;
const UNKNOWN_NAME: &str = "Unknown device";

#[derive(Clone, Debug, Default, PartialEq)]
pub enum Uplink {
    #[default]
    None,
    Cable,
    Wifi { ssid: String, channel: u32, dbm: i32 },
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Facts {
    pub uplink: Uplink,
    /// There is a network socket with no cable in it.
    pub free_socket: bool,
    /// The hotspot's channel, when the adapter is also a Wi-Fi client.
    pub channel: Option<u32>,
    /// Name and signal in dBm.
    pub phones: Vec<(String, i32)>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Advice {
    pub title: String,
    pub detail: String,
    /// Worth a notification while the panel is closed.
    pub urgent: bool,
}

/// The percentage people know from the bar.
pub fn percent(dbm: i32) -> i32 {
    ((dbm + 100) * 2).clamp(0, 100)
}

pub fn advise(facts: &Facts) -> Vec<Advice> {
    let mut found = Vec::new();
    let mut say = |title: String, detail: String, urgent| found.push(Advice { title, detail, urgent });
    let cable = if facts.free_socket { "Plug in an ethernet cable" } else { "Use an ethernet adapter" };
    match &facts.uplink {
        Uplink::None => say(
            "No internet to share".into(),
            format!("Phones can join, but nothing will load. {cable} to share a wired connection."),
            true,
        ),
        Uplink::Wifi { ssid, dbm, .. } if *dbm <= WEAK_UPLINK => say(
            format!("{ssid} is weak ({}%)", percent(*dbm)),
            format!("Phones will be slow or drop. {cable}, or move closer to the router."),
            true,
        ),
        Uplink::Wifi { ssid, channel, .. } if facts.channel.is_some_and(|own| own != *channel) => say(
            "Wi-Fi is doing two jobs".into(),
            format!("The adapter switches between {ssid} and the hotspot. {cable} for full speed."),
            false,
        ),
        _ => {}
    }
    for (name, dbm) in facts.phones.iter().filter(|(_, dbm)| *dbm <= WEAK_PHONE) {
        say(
            format!("{name} is far away ({}%)", percent(*dbm)),
            "Bring it closer to this laptop.".into(),
            false,
        );
    }
    found
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Mark {
    Good,
    Tip,
    Bad,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Check {
    pub mark: Mark,
    pub title: String,
    pub detail: String,
}

/// Everything the doctor page looks at.
#[derive(Clone, Debug, Default)]
pub struct Exam {
    pub facts: Facts,
    pub active: bool,
    /// The hotspot's own name.
    pub name: String,
    /// NetworkManager's word: full, portal, limited, none or unknown.
    pub internet: String,
    /// Lost answers in percent and the average time in milliseconds.
    pub router: Option<(u32, f64)>,
    pub plan: ctl::Plan,
    pub helper: bool,
}

/// Every check in the order the data travels: internet, router, this laptop, phones.
pub fn checks(exam: &Exam) -> Vec<Check> {
    let mut found = Vec::new();
    let mut say = |mark, title: String, detail: String| found.push(Check { mark, title, detail });
    let facts = &exam.facts;
    let advice = advise(facts);
    let told = |urgent: bool| advice.iter().find(|a| a.urgent == urgent);

    match (&facts.uplink, told(true)) {
        (_, Some(problem)) => say(Mark::Bad, problem.title.clone(), problem.detail.clone()),
        (Uplink::Wifi { ssid, dbm, .. }, _) => {
            say(Mark::Good, format!("{ssid} is strong enough ({}%)", percent(*dbm)), "This is the connection you share.".into());
        }
        _ => say(Mark::Good, "Internet comes from a cable".into(), "The best source for a hotspot.".into()),
    }
    if facts.uplink != Uplink::None {
        match exam.internet.as_str() {
            "full" => say(Mark::Good, "The internet works".into(), String::new()),
            "portal" => say(
                Mark::Bad,
                "This network wants you to sign in".into(),
                "Open its login page on this laptop first. Until then phones load nothing.".into(),
            ),
            "limited" | "none" => say(
                Mark::Bad,
                "Connected, but no internet".into(),
                "The router itself is offline. Restart it or use another network.".into(),
            ),
            _ => {}
        }
        // no answer at all: many routers ignore the question
        match exam.router.filter(|(lost, _)| *lost < 100) {
            Some((lost, ms)) if lost >= 20 || ms >= 150.0 => say(
                Mark::Bad,
                format!("The router answers badly ({ms:.0} ms, {lost}% lost)"),
                "Video and calls will stutter. Move closer or use a less busy network.".into(),
            ),
            Some((lost, ms)) if lost > 0 || ms >= 50.0 => say(
                Mark::Tip,
                format!("The router is a little slow ({ms:.0} ms, {lost}% lost)"),
                "Fine for browsing; calls may stutter now and then.".into(),
            ),
            Some((_, ms)) => say(Mark::Good, format!("The router answers fast ({ms:.0} ms)"), String::new()),
            None => {}
        }
    }

    let plan = &exam.plan;
    if !exam.helper {
        say(Mark::Bad, "The hotspot helper is missing".into(), "Install it with install-root.sh in the Dmon folder.".into());
    } else if exam.active {
        match advice.iter().find(|a| !a.urgent && matches!(facts.uplink, Uplink::Wifi { channel, .. } if facts.channel.is_some_and(|c| c != channel))) {
            Some(shared) => say(Mark::Tip, shared.title.clone(), shared.detail.clone()),
            None => say(Mark::Good, format!("{} is on", exam.name), String::new()),
        }
    } else if plan.disconnects {
        let help = plan.alternative.as_ref().map(|a| format!(" Connect to {} first to keep both.", a.ssid));
        say(Mark::Tip, "Starting the hotspot drops your Wi-Fi".into(), format!("{}{}", plan.reason, help.unwrap_or_default()));
    } else {
        say(Mark::Good, "The hotspot is off and ready to start".into(), "Your Wi-Fi stays connected.".into());
    }

    if exam.active && facts.phones.is_empty() {
        say(Mark::Tip, "No phones connected".into(), "Join from the phone's Wi-Fi settings; the password is in the hotspot panel.".into());
    }
    for (name, dbm) in &facts.phones {
        if *dbm <= WEAK_PHONE {
            say(Mark::Tip, format!("{name} is far away ({}%)", percent(*dbm)), "Bring it closer to this laptop.".into());
        } else {
            say(Mark::Good, format!("{name} has a good signal ({}%)", percent(*dbm)), String::new());
        }
    }
    found
}

/// Says a problem once, after two checks in a row, and again only if it went away.
#[derive(Default)]
struct Watch {
    pending: Option<String>,
    told: Option<String>,
}

impl Watch {
    fn next(&mut self, advice: Option<&Advice>) -> bool {
        // the percentage in the title changes all the time: compare the advice
        let problem = advice.map(|a| a.detail.clone());
        let again = problem.is_some() && problem == self.pending && problem != self.told;
        if again || problem.is_none() && self.pending.is_none() {
            self.told = problem.clone();
        }
        self.pending = problem;
        again
    }
}

/// Tracks connected hotspot devices and emits each newly joined device once.
#[derive(Default)]
struct JoinWatch {
    /// `None` before the first poll so already-connected devices do not spam on startup.
    seen: Option<BTreeSet<String>>,
    /// Devices seen once without a hostname or IP yet; wait one poll for DHCP to fill them in.
    pending: BTreeMap<String, u8>,
}

impl JoinWatch {
    fn next(&mut self, active: Option<&[ctl::Device]>) -> Vec<ctl::Device> {
        let Some(devices) = active else {
            self.seen = Some(BTreeSet::new());
            self.pending.clear();
            return Vec::new();
        };
        let Some(seen) = self.seen.as_mut() else {
            self.seen = Some(devices.iter().map(|d| d.mac.clone()).collect());
            return Vec::new();
        };
        let current: BTreeSet<String> = devices.iter().map(|d| d.mac.clone()).collect();
        seen.retain(|mac| current.contains(mac));
        self.pending.retain(|mac, _| current.contains(mac));

        let mut joined = Vec::new();
        for d in devices {
            if seen.contains(&d.mac) {
                continue;
            }
            let unnamed = d.name.is_empty() || d.name == UNKNOWN_NAME;
            if unnamed && d.ip.is_empty() {
                let waits = self.pending.entry(d.mac.clone()).or_insert(0);
                if *waits < 1 {
                    *waits += 1;
                    continue;
                }
            }
            self.pending.remove(&d.mac);
            seen.insert(d.mac.clone());
            joined.push(d.clone());
        }
        joined
    }
}

fn joined_notification(device: &ctl::Device) -> (String, String) {
    let unnamed = device.name.is_empty() || device.name == UNKNOWN_NAME;
    let label = if unnamed { device.mac.as_str() } else { device.name.as_str() };
    let title = format!("{label} connected");
    let detail = if !device.ip.is_empty() {
        format!("Joined your hotspot · {}", device.ip)
    } else if !unnamed {
        format!("Joined your hotspot · {}", device.mac)
    } else {
        "Joined your hotspot".into()
    };
    (title, detail)
}

thread_local! {
    static WATCH: RefCell<Watch> = RefCell::default();
    static JOIN_WATCH: RefCell<JoinWatch> = RefCell::default();
}

/// Count each phone's data, warn about trouble, and notify when a device joins.
pub fn start() {
    glib::timeout_add_seconds_local(CLIENT_POLL_SECONDS, || {
        glib::spawn_future_local(async {
            let Ok(active) = gio::spawn_blocking(ctl::connected_clients).await else { return };
            let joined = JOIN_WATCH.with_borrow_mut(|w| w.next(active.as_deref()));
            for device in joined {
                let (title, detail) = joined_notification(&device);
                let _ = gio::spawn_blocking(move || {
                    let args = ["notify-send", "-a", "Hotspot", "-i", "network-wireless-hotspot", &title, &detail];
                    util::run(&args, Duration::from_secs(3))
                })
                .await;
            }
        });
        glib::ControlFlow::Continue
    });
    glib::timeout_add_seconds_local(CHECK_SECONDS, || {
        glib::spawn_future_local(async {
            let Ok(advice) = gio::spawn_blocking(ctl::check).await else { return };
            let urgent = advice.unwrap_or_default().into_iter().find(|a| a.urgent);
            if WATCH.with_borrow_mut(|w| w.next(urgent.as_ref())) {
                let Some(Advice { title, detail, .. }) = urgent else { return };
                let _ = gio::spawn_blocking(move || {
                    let args = ["notify-send", "-a", "Hotspot doctor", "-i", "network-wireless-hotspot", &title, &detail];
                    util::run(&args, Duration::from_secs(3))
                })
                .await;
            }
        });
        glib::ControlFlow::Continue
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn wifi(dbm: i32) -> Uplink {
        Uplink::Wifi { ssid: "Campus".into(), channel: 36, dbm }
    }

    #[test]
    fn a_cable_needs_no_advice() {
        assert!(advise(&Facts { uplink: Uplink::Cable, channel: Some(6), ..Facts::default() }).is_empty());
        assert!(advise(&Facts { uplink: wifi(-50), channel: Some(36), ..Facts::default() }).is_empty());
    }

    #[test]
    fn weak_wifi_suggests_the_cable() {
        let found = advise(&Facts { uplink: wifi(-91), free_socket: true, channel: Some(6), ..Facts::default() });
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].title, "Campus is weak (18%)");
        assert!(found[0].urgent && found[0].detail.contains("Plug in an ethernet cable"));
        let shared = advise(&Facts { uplink: wifi(-50), channel: Some(6), ..Facts::default() });
        assert!(!shared[0].urgent && shared[0].detail.contains("Use an ethernet adapter"));
    }

    #[test]
    fn names_the_phone_that_is_far_away() {
        let phones = vec![("Pixel".into(), -85), ("Tablet".into(), -50)];
        let found = advise(&Facts { uplink: Uplink::Cable, phones, ..Facts::default() });
        assert_eq!(found.iter().map(|a| a.title.as_str()).collect::<Vec<_>>(), ["Pixel is far away (30%)"]);
        assert!(advise(&Facts::default())[0].urgent, "no internet");
    }

    #[test]
    fn the_page_reports_every_step() {
        let healthy = Exam {
            facts: Facts { uplink: wifi(-50), channel: Some(36), phones: vec![("Pixel".into(), -50)], ..Facts::default() },
            active: true, name: "Mine".into(), internet: "full".into(), router: Some((0, 4.0)), helper: true, ..Exam::default()
        };
        let found = checks(&healthy);
        assert!(found.len() == 5 && found.iter().all(|c| c.mark == Mark::Good), "{found:?}");
        let marks = |exam: &Exam| checks(exam).iter().map(|c| c.mark).collect::<Vec<_>>();
        let portal = Exam { internet: "portal".into(), router: Some((100, 0.0)), active: false, ..healthy.clone() };
        assert!(marks(&portal).contains(&Mark::Bad));
        assert!(!checks(&portal).iter().any(|c| c.title.contains("router")), "a silent router is no fault");
        let off = Exam { helper: true, plan: ctl::Plan { disconnects: true, reason: "Why.".into(), ..Default::default() }, ..Exam::default() };
        assert_eq!(marks(&off), [Mark::Bad, Mark::Tip]); // no internet, and it would drop the Wi-Fi
        let split = Exam { facts: Facts { channel: Some(6), ..healthy.facts.clone() }, ..healthy };
        assert!(checks(&split).iter().any(|c| c.mark == Mark::Tip && c.title.contains("two jobs")));
    }

    #[test]
    fn warns_once_until_the_problem_was_gone() {
        let weak = |dbm| advise(&Facts { uplink: wifi(dbm), ..Facts::default() }).remove(0);
        let mut watch = Watch::default();
        assert!(!watch.next(Some(&weak(-80))), "one bad moment is not news");
        assert!(watch.next(Some(&weak(-82))));
        assert!(!watch.next(Some(&weak(-90))));
        assert!(!watch.next(None) && !watch.next(Some(&weak(-80))), "a short recovery does not repeat it");
        assert!(!watch.next(None) && !watch.next(None));
        assert!(!watch.next(Some(&weak(-80))) && watch.next(Some(&weak(-80))));
    }

    #[test]
    fn notifies_when_a_device_joins_and_rejoins() {
        let dev = |mac: &str, name: &str, ip: &str| ctl::Device {
            mac: mac.into(), name: name.into(), ip: ip.into(), ..ctl::Device::default()
        };
        let mut watch = JoinWatch::default();
        // first poll seeds existing clients without notifying
        assert!(watch.next(Some(&[dev("aa:01", "Pixel", "10.42.1.10")])).is_empty());
        // still connected
        assert!(watch.next(Some(&[dev("aa:01", "Pixel", "10.42.1.10")])).is_empty());
        // new unnamed device waits one poll for DHCP
        assert!(watch.next(Some(&[dev("aa:01", "Pixel", "10.42.1.10"), dev("aa:02", UNKNOWN_NAME, "")])).is_empty());
        // next poll notifies with resolved name and IP
        let joined = watch.next(Some(&[dev("aa:01", "Pixel", "10.42.1.10"), dev("aa:02", "Tablet", "10.42.1.20")]));
        assert_eq!(joined.len(), 1);
        assert_eq!(joined_notification(&joined[0]), ("Tablet connected".into(), "Joined your hotspot · 10.42.1.20".into()));
        // disconnect and rejoin notifies again
        assert!(watch.next(Some(&[dev("aa:01", "Pixel", "10.42.1.10")])).is_empty());
        let rejoined = watch.next(Some(&[dev("aa:01", "Pixel", "10.42.1.10"), dev("aa:02", UNKNOWN_NAME, "")]));
        assert!(rejoined.is_empty());
        let rejoined = watch.next(Some(&[dev("aa:01", "Pixel", "10.42.1.10"), dev("aa:02", UNKNOWN_NAME, "")]));
        assert_eq!(rejoined.len(), 1);
        assert_eq!(joined_notification(&rejoined[0]), ("aa:02 connected".into(), "Joined your hotspot".into()));
        // turning hotspot off clears seen state
        assert!(watch.next(None).is_empty());
        let after_on = watch.next(Some(&[dev("aa:01", "Pixel", "10.42.1.10")]));
        assert_eq!(after_on.len(), 1);
    }
}
