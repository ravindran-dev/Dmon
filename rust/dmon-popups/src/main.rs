//! One warm process that hosts the Dmon bar popups, and the small one-shot
//! windows: toasts and on-screen displays.
//!
//! `popup.sh` writes `show` into `graphite-<name>.fifo`, the open popup publishes
//! `<name>-popup.pid`, and SIGUSR1 closes it. Only one popup is open at a time.
mod account;
#[allow(dead_code)]
#[path = "../../dmon-daemon/src/aiconf.rs"]
mod aiconf;
mod aiusage;
mod anchor;
#[allow(dead_code)]
#[path = "../../dmon-daemon/src/audio_levels.rs"]
mod audio_levels;
mod batterypanel;
mod bluetooth;
mod calendar;
mod clipboard;
mod convert;
mod desktop_widgets;
mod exam;
mod fileprogress;
#[allow(dead_code)]
#[path = "../../dmon-daemon/src/focus.rs"]
mod focus;
mod focuspanel;
mod formatwheel;
#[allow(dead_code)]
#[path = "../../dmon-daemon/src/gpu.rs"]
mod gpu;
mod gpupanel;
mod host;
mod hotspotctl;
mod hotspotdoctor;
mod hotspotpanel;
mod hub;
mod hub_workspaces;
mod hubaccount;
mod hubflow;
mod launch;
mod launcher;
mod media;
mod motion;
mod netspeed;
mod nm;
mod notification_mute;
mod notifications;
mod osd;
mod overlay;
mod picker;
mod power;
mod profilepanel;
mod search;
mod sharepicker;
mod shield;
mod shieldpanel;
mod shottoast;
#[allow(dead_code)]
#[path = "../../dmon-daemon/src/sway.rs"]
mod sway;
mod symbols;
mod texttoast;
mod theme;
mod themepicker;
mod toast;
mod toolspanel;
mod ui;
mod update;
mod updatewindow;
#[allow(dead_code)]
#[path = "../../dmon-daemon/src/util.rs"]
mod util;
mod volume;
mod wifi;
#[allow(dead_code)]
#[path = "../../dmon-daemon/src/wallpaper.rs"]
mod wallpaper;

/// Names as used in `<name>_popup` / `<name>-popup.pid`.
pub const PORTED: [&str; 21] = ["power", "volume", "calendar", "clipboard", "bluetooth", "media", "wallpaper", "gpu", "launcher",
    "notifications", "netspeed", "wifi", "hotspot", "hub", "ai-usage", "profile", "battery", "shield", "focus", "tools", "themes"];

fn main() {
    if std::env::args_os().nth(1).as_deref() == Some(std::ffi::OsStr::new("format-wheel")) {
        std::process::exit(formatwheel::run(std::env::args_os().skip(2).map(std::path::PathBuf::from).collect()));
    }
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.first().map(String::as_str) {
        Some("list") => println!("{}", PORTED.join(" ")),
        // the names stay in argv: popup.sh greps the command line for them
        Some("serve") => std::process::exit(host::serve(&args[1..])),
        // the bar's right click
        Some("hotspot-toggle") => std::process::exit(hotspotpanel::toggle_from_bar()),
        Some("launch-toast") => std::process::exit(toast::main(&args[1..])),
        Some("screenshot-toast") => std::process::exit(shottoast::main(&args[1..])),
        Some("text-toast") => std::process::exit(texttoast::main()),
        Some("update-window") => std::process::exit(updatewindow::main()),
        Some("volume-osd") => std::process::exit(osd::volume()),
        Some("brightness-osd") => std::process::exit(osd::brightness()),
        Some("power-osd") => std::process::exit(osd::power(&args[1..])),
        Some("file-progress") => std::process::exit(fileprogress::main()),
        Some("share-picker") => std::process::exit(sharepicker::main()),
        _ => {
            eprintln!(
                "usage: dmon-popups list | serve <name_popup>... | hotspot-toggle | launch-toast NAME ... | \
                 screenshot-toast FILE | text-toast < TEXT | update-window | volume-osd | brightness-osd | power-osd PROFILE | file-progress | share-picker | format-wheel [FILE...]"
            );
            std::process::exit(2);
        }
    }
}
