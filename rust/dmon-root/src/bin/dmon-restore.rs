//! Restore points before updates. Runs as root: from pacman's hook, or through polkit.
use dmon_root::restore::Store;
use std::time::{SystemTime, UNIX_EPOCH};

fn run(args: &[&str]) -> std::io::Result<()> {
    let store = Store::real();
    let now = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs());
    let lock = store.lock()?;
    // going back runs pacman too, and has made its own point
    if args == ["hook"] && lock.is_none() {
        return Ok(());
    }
    if lock.is_none() {
        return Err(std::io::Error::other("a restore point is being made or used right now"));
    }
    match args {
        ["hook"] => store.create(now, "Before an update", None).map(|id| println!("{}", if id.is_some() { "restore point saved" } else { "restore point is current" })),
        ["create"] => store.create(now, "Made by you", None).map(|id| println!("{}", id.unwrap_or_else(|| "current".into()))),
        ["undo", id] => store.undo(id, now).map(|p| println!("went back: {} changed, {} returned, {} removed", p.change.len(), p.back.len(), p.remove.len())),
        ["remove", id] => store.remove(id),
        _ => Err(std::io::Error::other("usage: dmon-restore create | undo ID | remove ID")),
    }
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    // SAFETY: no preconditions.
    if unsafe { libc::geteuid() } != 0 {
        eprintln!("dmon-restore: run it as root");
        std::process::exit(1);
    }
    if let Err(error) = run(&args.iter().map(String::as_str).collect::<Vec<_>>()) {
        eprintln!("dmon-restore: {error}");
        std::process::exit(1);
    }
}
