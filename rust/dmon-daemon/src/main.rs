//! Dmon Desktop background daemons and Waybar modules, one binary.
mod aiconf;
mod aiusage;
mod audio_levels;
mod audio_mixer;
mod autotiling;
mod config;
mod devices;
#[allow(dead_code)] // the popups use the rest
mod displays;
mod examlog;
mod focus;
mod focusbar;
mod gpu;
mod hotspot;
mod hubbutton;
mod keybindings;
mod openwatch;
mod openwhispr;
mod powermode;
mod renumber;
mod session_sleep;
mod sni;
mod sway;
mod title;
mod util;
mod visualizer;
mod wallpaper;
mod wifi;

const COMMANDS: &str = "autotiling workspace-renumber device-monitor wifi-smart-switch window-title \
media-visualizer exam-log sni-watcher open-watch openwhispr gpu-status hub-button hotspot-status wallpaper power-mode keybindings config ai-usage audio-mixer session-sleep focus displays";

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let (name, rest) = match args.split_first() {
        Some((n, r)) => (n.as_str(), r),
        None => ("", &args[..]),
    };
    // show up as e.g. "dmon:autotiling" in ps/top (15 characters at most)
    if let Ok(comm) = std::ffi::CString::new(format!("dmon:{name}")) {
        // SAFETY: a valid NUL-terminated string; the kernel truncates it.
        unsafe { libc::prctl(libc::PR_SET_NAME, comm.as_ptr()) };
    }
    std::process::exit(match name {
        "autotiling" => autotiling::main(),
        "workspace-renumber" => renumber::main(),
        "device-monitor" => devices::main(rest),
        "displays" => displays::main(rest),
        "session-sleep" => session_sleep::main(),
        "wifi-smart-switch" => wifi::main(rest),
        "window-title" => title::main(),
        "media-visualizer" => visualizer::main(),
        "focus" if rest.first().is_some_and(|a| a == "bar") => focusbar::main(),
        "focus" => focus::main(rest),
        "exam-log" => examlog::main(rest),
        "sni-watcher" => sni::main(),
        "open-watch" => openwatch::main(),
        "openwhispr" => openwhispr::main(rest),
        "gpu-status" => gpu::main(rest),
        "hub-button" => hubbutton::main(rest),
        "hotspot-status" => hotspot::main(rest),
        "wallpaper" => wallpaper::main(rest),
        "power-mode" => powermode::main(rest),
        "power-status" => powermode::status(),
        "keybindings" => keybindings::main(rest),
        "config" => config::main(rest),
        "ai-usage" => aiusage::main(rest),
        "audio-mixer" => audio_mixer::main(rest),
        _ => {
            eprintln!("usage: dmon-daemon <{}>", COMMANDS.replace(' ', "|"));
            2
        }
    });
}
