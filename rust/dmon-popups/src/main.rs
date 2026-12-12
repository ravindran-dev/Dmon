//! One warm process that hosts the Dmon bar popups.
//!
//! It speaks the same protocol as the Python popups so the two can be mixed:
//! `popup.sh` writes `show` into `graphite-<name>.fifo`, the open popup publishes
//! `<name>-popup.pid`, and SIGUSR1 closes it. Only one popup is open at a time.
mod account;
mod anchor;
mod bluetooth;
mod calendar;
mod clipboard;
#[allow(dead_code)]
#[path = "../../dmon-daemon/src/gpu.rs"]
mod gpu;
mod gpupanel;
mod host;
mod hotspotctl;
mod hotspotpanel;
mod hub;
mod hubaccount;
mod launch;
mod launcher;
mod media;
mod motion;
mod netspeed;
mod nm;
mod notifications;
mod picker;
mod power;
mod search;
#[allow(dead_code)]
#[path = "../../dmon-daemon/src/sway.rs"]
mod sway;
mod symbols;
mod theme;
mod ui;
#[allow(dead_code)]
#[path = "../../dmon-daemon/src/util.rs"]
mod util;
mod volume;
mod wifi;
#[allow(dead_code)]
#[path = "../../dmon-daemon/src/wallpaper.rs"]
mod wallpaper;

/// Names as used in `<name>_popup` / `<name>-popup.pid`.
pub const PORTED: [&str; 14] = ["power", "volume", "calendar", "clipboard", "bluetooth", "media", "wallpaper", "gpu", "launcher",
    "notifications", "netspeed", "wifi", "hotspot", "hub"];

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.first().map(String::as_str) {
        Some("list") => println!("{}", PORTED.join(" ")),
        // the names stay in argv: popup.sh greps the command line for them
        Some("serve") => std::process::exit(host::serve(&args[1..])),
        // the bar's right click
        Some("hotspot-toggle") => std::process::exit(hotspotpanel::toggle_from_bar()),
        _ => {
            eprintln!("usage: dmon-popups list | hotspot-toggle | serve <name_popup>...");
            std::process::exit(2);
        }
    }
}
