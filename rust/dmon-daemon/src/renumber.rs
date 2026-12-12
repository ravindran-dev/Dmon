//! Keep numbered workspaces contiguous (1, 2, 3 ...).
use crate::{sway, util};
use std::sync::mpsc;
use std::time::Duration;

const DEBOUNCE: Duration = Duration::from_millis(250);

/// Renames needed, in an order that never collides (ascending).
fn plan(names: &[&str]) -> Vec<(String, String)> {
    let mut numbered: Vec<(i64, &str)> =
        names.iter().filter_map(|n| n.trim().parse().ok().map(|i| (i, *n))).collect();
    numbered.sort_by_key(|p| p.0);
    numbered
        .iter()
        .enumerate()
        .filter_map(|(i, (_, old))| {
            let new = (i + 1).to_string();
            (*old != new).then(|| (old.to_string(), new))
        })
        .collect()
}

fn renumber() {
    let workspaces = sway::workspaces();
    let names: Vec<&str> = workspaces.iter().filter_map(|w| w["name"].as_str()).collect();
    for (old, new) in plan(&names) {
        sway::command(&format!("rename workspace \"{old}\" to \"{new}\""));
    }
}

pub fn main() -> i32 {
    let Some(_lock) = util::single_instance(&util::runtime_dir().join("workspace-renumber-rs.lock")) else {
        return 0;
    };
    loop {
        renumber();
        let Ok(mut events) = sway::Events::subscribe(r#"["workspace","window"]"#) else {
            if sway::session_gone() {
                return 0;
            }
            std::thread::sleep(Duration::from_secs(1));
            continue;
        };
        let (tx, rx) = mpsc::channel();
        std::thread::spawn(move || {
            while let Ok(event) = events.next_event() {
                // title changes must not count: a spinning title would defer us forever
                let relevant = matches!(event["change"].as_str(), Some("new" | "close" | "move" | "init" | "empty" | "focus"));
                if relevant && tx.send(()).is_err() {
                    break;
                }
            }
        });
        while rx.recv().is_ok() {
            while rx.recv_timeout(DEBOUNCE).is_ok() {}
            renumber();
        }
        if sway::session_gone() {
            return 0;
        }
        std::thread::sleep(Duration::from_secs(1));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn closes_gaps_and_leaves_named_workspaces() {
        let s = |a: &str, b: &str| (a.to_string(), b.to_string());
        assert_eq!(plan(&["5", "1", "3:web", "3"]), vec![s("3", "2"), s("5", "3")]);
        assert!(plan(&["1", "2"]).is_empty());
    }
}
