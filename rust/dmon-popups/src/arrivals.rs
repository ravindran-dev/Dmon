//! When each notification arrived. mako does not say, so the warm popup process
//! writes it down as they come in.
use crate::util;
use gtk::gio::{self, prelude::*};
use gtk::glib;
use serde_json::{Value, json};
use std::cell::RefCell;
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

const KEPT: usize = 100;
const TIMEOUT: i32 = 2000;

type Changed = Box<dyn Fn()>;

thread_local! {
    /// Seconds since 1970 by notification id; 0 for those that were there before us.
    static TIMES: RefCell<BTreeMap<i64, u64>> = RefCell::default();
    static CHANGED: RefCell<Option<Changed>> = RefCell::default();
}

fn file() -> PathBuf {
    util::runtime_dir().join("notifications-times.json")
}

fn now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs())
}

/// `owner` is mako's name on the bus: another mako counts from 1 again.
fn load(text: &str, owner: &str) -> BTreeMap<i64, u64> {
    let data: Value = serde_json::from_str(text).unwrap_or(Value::Null);
    if data["mako"] != owner {
        return BTreeMap::new();
    }
    data["times"].as_object().into_iter().flatten().filter_map(|(id, at)| Some((id.parse().ok()?, at.as_u64()?))).collect()
}

/// Note the new ones; true if there were any.
fn stamp(times: &mut BTreeMap<i64, u64>, ids: &[i64], at: u64) -> bool {
    let before = times.len();
    for id in ids {
        times.entry(*id).or_insert(at);
    }
    let added = times.len() > before;
    while times.len() > KEPT {
        times.pop_first();
    }
    added
}

async fn look(proxy: &gio::DBusProxy, at: u64) {
    let Some(owner) = proxy.g_name_owner() else { return };
    let Ok(answer) = proxy.call_future("ListNotifications", None, gio::DBusCallFlags::NONE, TIMEOUT).await else { return };
    let Some(list) = answer.try_child_value(0) else { return };
    let ids: Vec<i64> = list.iter().filter_map(|n| glib::VariantDict::new(Some(&n)).lookup::<u32>("id").ok()?.map(i64::from)).collect();
    let text = TIMES.with_borrow_mut(|times| stamp(times, &ids, at).then(|| json!({"mako": owner.as_str(), "times": times}).to_string()));
    if let Some(text) = text {
        let _ = util::write_atomic(&file(), text.as_bytes());
    }
}

/// Listen for as long as this process lives.
pub fn start() {
    glib::spawn_future_local(async {
        // without its properties the proxy would not hear of changes either
        let flags = gio::DBusProxyFlags::DO_NOT_AUTO_START;
        let proxy = gio::DBusProxy::for_bus_future(gio::BusType::Session, flags, None, "org.freedesktop.Notifications", "/fr/emersion/Mako", "fr.emersion.Mako").await;
        let Ok(proxy) = proxy else { return };
        if let Some(owner) = proxy.g_name_owner() {
            TIMES.set(load(&std::fs::read_to_string(file()).unwrap_or_default(), &owner));
        }
        look(&proxy, 0).await;
        proxy.connect_g_name_owner_notify(|_| TIMES.with_borrow_mut(BTreeMap::clear));
        let listener = proxy.clone();
        proxy.connect_local("g-properties-changed", false, move |_| {
            let (proxy, at) = (listener.clone(), now());
            glib::spawn_future_local(async move {
                look(&proxy, at).await;
                CHANGED.with_borrow(|changed| changed.iter().for_each(|f| f()));
            });
            None
        });
        // the proxy and its listener hold each other: they stay until the process ends
    });
}

/// Called after every change while the notification centre is open.
pub fn follow(changed: Option<Changed>) {
    CHANGED.set(changed);
}

/// "now", "5 min", "2 h"; nothing when it is not known.
pub fn ago(id: Option<i64>) -> Option<String> {
    let at = TIMES.with_borrow(|times| times.get(&id?).copied()).filter(|at| *at > 0)?;
    Some(words(now().saturating_sub(at)))
}

fn words(seconds: u64) -> String {
    match seconds {
        0..60 => "now".into(),
        60..3600 => format!("{} min", seconds / 60),
        3600..86400 => format!("{} h", seconds / 3600),
        86400..172_800 => "1 day".into(),
        _ => format!("{} days", seconds / 86400),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn remembers_the_first_time_and_forgets_the_oldest() {
        let mut times = BTreeMap::new();
        assert!(stamp(&mut times, &[1, 2], 0) && stamp(&mut times, &[2, 3], 50));
        assert_eq!((times[&2], times[&3]), (0, 50));
        assert!(!stamp(&mut times, &[3], 99) && times[&3] == 50);
        assert!(stamp(&mut times, &(4..200).collect::<Vec<_>>(), 60));
        assert_eq!((times.len(), times.contains_key(&3), times[&199]), (KEPT, false, 60));
    }

    #[test]
    fn times_belong_to_one_mako() {
        let text = r#"{"mako":":1.5","times":{"7":1000}}"#;
        assert_eq!(load(text, ":1.5")[&7], 1000);
        assert!(load(text, ":1.9").is_empty() && load("", ":1.5").is_empty());
        assert_eq!([5, 300, 7200, 90_000, 200_000].map(words), ["now", "5 min", "2 h", "1 day", "2 days"]);
    }
}
