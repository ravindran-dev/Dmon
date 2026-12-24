//! Popup lifecycle: warm FIFO triggers, PID files and "one popup at a time".
use crate::{aiusage, bluetooth, calendar, clipboard, gpupanel, hotspotpanel, hub, launcher, media, motion, netspeed, notifications, picker, power, profilepanel, util, volume, wifi};
use gtk::gio;
use gtk::prelude::*;
use std::cell::RefCell;
use std::ffi::CString;
use std::fs::{File, OpenOptions};
use std::io::Read;
use std::os::fd::AsRawFd;
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

/// A built, not yet visible popup.
pub struct Popup {
    pub window: gtk::Window,
    /// Position the panel and map the window.
    pub show: Box<dyn FnOnce()>,
    /// Stop timers and child processes before the window goes away.
    pub cleanup: Box<dyn FnOnce()>,
}

struct Open {
    name: &'static str,
    generation: u64,
    window: gtk::Window,
    cleanup: Box<dyn FnOnce()>,
}

#[derive(Default)]
struct State {
    open: Option<Open>,
    generation: u64,
    provider: Option<gtk::CssProvider>,
    args: Vec<String>,
}

/// Arguments of the trigger that opened the current popup, e.g. `--fixed`.
pub fn has_arg(name: &str) -> bool {
    STATE.with(|s| s.borrow().args.iter().any(|a| a == name))
}

/// What a new trigger is compared with, for a popup with several bar buttons.
pub fn set_args(args: Vec<String>) {
    STATE.with(|s| s.borrow_mut().args = args);
}

/// The word after `name`, e.g. the output in `--output eDP-1`.
pub fn arg_value(name: &str) -> Option<String> {
    STATE.with(|s| {
        let args = &s.borrow().args;
        args.iter().position(|a| a == name).and_then(|i| args.get(i + 1).cloned())
    })
}

thread_local!(static STATE: RefCell<State> = RefCell::default());

/// Lets a popup close itself; a stale handle never closes a newer popup.
#[derive(Clone, Copy)]
pub struct Handle(u64);

impl Handle {
    pub fn close(self) {
        if STATE.with(|s| s.borrow().open.as_ref().is_some_and(|o| o.generation == self.0)) {
            close_current(false, true);
        }
    }

    /// The same without the closing animation, for commands that look at the
    /// screen: a screenshot must not catch a half-faded popup.
    pub fn close_now(self) {
        if self.is_open() {
            close_current(false, false);
        }
    }

    pub fn is_open(self) -> bool {
        STATE.with(|s| s.borrow().open.as_ref().is_some_and(|o| o.generation == self.0))
    }
}

pub fn popup_dir(name: &str) -> PathBuf {
    if name == "ai-usage" {
        // installed on its own, also without the rest of Dmon
        let home = util::env_path("AI_USAGE_HOME").unwrap_or_else(|| util::data_home().join("ai-usage"));
        return home.join("popup");
    }
    util::config_home().join("sway/waybar").join(format!("{name}-popup"))
}

/// Apply a popup's stylesheet for as long as it is open.
pub fn install_css(provider: gtk::CssProvider) {
    let Some(screen) = gtk::gdk::Screen::default() else { return };
    gtk::StyleContext::add_provider_for_screen(&screen, &provider, gtk::STYLE_PROVIDER_PRIORITY_APPLICATION);
    STATE.with(|s| s.borrow_mut().provider = Some(provider));
}

pub fn load_stylesheet(name: &str) {
    let provider = gtk::CssProvider::new();
    let path = popup_dir(name).join("styles.css");
    if let Err(e) = provider.load_from_path(&path.to_string_lossy()) {
        eprintln!("{} failed to load: {e}", path.display());
    }
    install_css(provider);
}

fn watch_palette() -> Option<gio::FileMonitor> {
    let screen = gtk::gdk::Screen::default()?;
    let path = util::config_home().join("dmon/theme/colors.css");
    let provider = gtk::CssProvider::new();
    // GTK keeps the named colors from its user stylesheet for the life of the
    // process. Give the generated palette priority over those cached colors.
    gtk::StyleContext::add_provider_for_screen(&screen, &provider, gtk::STYLE_PROVIDER_PRIORITY_USER + 1);
    let file = gio::File::for_path(&path);
    let monitor = file.monitor_file(gio::FileMonitorFlags::WATCH_MOVES, gio::Cancellable::NONE);
    let refresh = move || {
        if path.is_file() {
            if let Err(error) = provider.load_from_path(&path.to_string_lossy()) {
                eprintln!("{} failed to load: {error}", path.display());
            }
        }
    };
    refresh();
    let monitor = monitor.ok()?;
    // The theme renderer replaces colors.css atomically.
    monitor.connect_changed(move |_, _, _, _| refresh());
    Some(monitor)
}

fn pid_path(name: &str) -> PathBuf {
    util::runtime_dir().join(format!("{name}-popup.pid"))
}

/// The process holding a popup PID file, if it really is that popup.
fn active_pid(path: &Path) -> Option<i32> {
    let pid: i32 = util::read_trim(path).parse().ok().filter(|p| *p > 1)?;
    let cmdline = std::fs::read(format!("/proc/{pid}/cmdline")).ok()?;
    let expected = format!("{}_popup", path.file_stem()?.to_str()?.strip_suffix("-popup")?);
    let args: Vec<&[u8]> = cmdline.split(|&b| b == 0).collect();
    let base = |a: &[u8]| a.rsplit(|&b| b == b'/').next().map(<[u8]>::to_vec);
    let host = args.first().and_then(|a| base(a)) == Some(b"dmon-popups".to_vec())
        && args.iter().any(|a| *a == expected.as_bytes());
    host.then_some(pid)
}

/// Close any popup another process has open, then publish ourselves.
fn publish(name: &str, show: impl FnOnce()) {
    let runtime = util::runtime_dir();
    // a program that hangs while it holds this must not freeze every popup
    let _lock = util::lock_within(&runtime.join("dmon-popup-transition.lock"), Duration::from_secs(1));
    let own = pid_path(name);
    let me = std::process::id() as i32;
    let mut closing = Vec::new();
    for entry in std::fs::read_dir(&runtime).into_iter().flatten().flatten() {
        let path = entry.path();
        if path == own || !path.to_string_lossy().ends_with("-popup.pid") {
            continue;
        }
        match active_pid(&path) {
            Some(pid) if pid != me => {
                // SAFETY: signalling a process verified to be a Dmon popup.
                unsafe { libc::kill(pid, libc::SIGUSR1) };
                closing.push((path, pid));
            }
            _ => {
                let _ = std::fs::remove_file(path);
            }
        }
    }
    let deadline = Instant::now() + Duration::from_millis(160);
    while Instant::now() < deadline && closing.iter().any(|(p, pid)| active_pid(p) == Some(*pid)) {
        std::thread::sleep(Duration::from_millis(10));
    }
    let staged = own.with_extension("pid.new");
    if std::fs::write(&staged, me.to_string()).is_ok() {
        let _ = std::fs::rename(staged, &own);
    }
    show();
}

/// A closed popup that is still fading out.
struct Leaving {
    window: gtk::Window,
    provider: Option<gtk::CssProvider>,
}

thread_local!(static LEAVING: RefCell<Option<Leaving>> = const { RefCell::new(None) });

fn finish_leaving() {
    let Some(leaving) = LEAVING.take() else { return };
    // SAFETY: the window is a toplevel we created and no longer reference.
    unsafe { leaving.window.destroy() };
    if let (Some(provider), Some(screen)) = (leaving.provider, gtk::gdk::Screen::default()) {
        gtk::StyleContext::remove_provider_for_screen(&screen, &provider);
    }
}

fn close_current(switching: bool, fade: bool) {
    finish_leaving();
    // take everything out first: cleanup and destroy may call back into us
    let (open, provider) = STATE.with(|s| {
        let mut s = s.borrow_mut();
        (s.open.take(), s.provider.take())
    });
    let Some(open) = open else { return };
    if switching {
        motion::record_closing(&open.window);
    } else {
        motion::clear_closing();
    }
    (open.cleanup)();
    let _ = std::fs::remove_file(pid_path(open.name));
    let window = open.window.clone();
    LEAVING.set(Some(Leaving { window: open.window, provider }));
    if fade && !switching {
        // a stylesheet belongs to one popup: opening the next one ends this early
        let mine = window.clone();
        motion::dismiss(&window, move || {
            // never destroy a window from inside its own frame callback
            gtk::glib::idle_add_local_once(move || {
                if LEAVING.with(|l| l.borrow().as_ref().is_some_and(|l| l.window == mine)) {
                    finish_leaving();
                }
            });
        });
    } else {
        finish_leaving();
    }
}

fn show(name: &'static str, args: Vec<String>) {
    // Alt+Tab again moves on instead of closing
    if name == "switcher" && STATE.with(|s| s.borrow().open.as_ref().is_some_and(|o| o.name == name)) {
        return crate::switcher::step(args.iter().any(|a| a == "back"));
    }
    // a second trigger for the open popup toggles it closed
    // AI Usage buttons can move it, while an explicit Hub destination opens it.
    let same = STATE.with(|s| {
        let s = s.borrow();
        s.open.as_ref().is_some_and(|o| {
            o.name == name && match name {
                "hub" | "tools" => args.is_empty(),
                "ai-usage" => s.args == args,
                _ => true,
            }
        })
    });
    let bar_popup = !matches!(name, "hub" | "launcher" | "clipboard" | "wallpaper" | "themes" | "switcher");
    close_current(!same && bar_popup, same);
    if same {
        return;
    }
    let generation = STATE.with(|s| {
        let mut s = s.borrow_mut();
        s.generation += 1;
        s.args = args;
        s.generation
    });
    motion::follow_power_mode();
    let handle = Handle(generation);
    let popup = match name {
        "ai-usage" => aiusage::build(handle),
        "power" => power::build(handle),
        "profile" => profilepanel::build(handle),
        "battery" => crate::batterypanel::build(handle),
        "shield" => crate::shieldpanel::build(handle),
        "focus" => crate::focuspanel::build(handle),
        "tools" => crate::toolspanel::build(handle),
        "themes" => crate::themepicker::build(handle),
        "switcher" => crate::switcher::build(handle),
        "recorder" if crate::record::running().is_some() => crate::recorderpanel::build(handle),
        "volume" => volume::build(handle),
        "calendar" => calendar::build(handle),
        "clipboard" => clipboard::build(handle),
        "bluetooth" => bluetooth::build(handle),
        "media" => media::build(handle),
        "wallpaper" => picker::build(handle),
        "hub" => hub::build(handle),
        "gpu" => gpupanel::build(handle),
        "launcher" => launcher::build(handle),
        "notifications" => notifications::build(handle),
        "netspeed" => netspeed::build(handle),
        "wifi" => wifi::build(handle),
        "hotspot" => hotspotpanel::build(handle),
        _ => return,
    };
    STATE.with(|s| {
        s.borrow_mut().open = Some(Open { name, generation, window: popup.window, cleanup: popup.cleanup })
    });
    publish(name, popup.show);
}

/// The arguments of a `show [args]` line from the FIFO, if there is one.
fn wants_show(text: &str) -> Option<Vec<String>> {
    text.lines().find_map(|l| {
        let mut words = l.split_whitespace().map(String::from);
        (words.next()? == "show").then(|| words.collect())
    })
}

/// Own the warm-start FIFO of one popup. None if a Python server holds it.
fn listen(name: &'static str) -> Option<(File, File)> {
    let runtime = util::runtime_dir();
    let lock = util::single_instance(&runtime.join(format!("graphite-{name}_popup.serve.lock")))?;
    let path = runtime.join(format!("graphite-{name}_popup.fifo"));
    if let Ok(c) = CString::new(path.as_os_str().as_encoded_bytes()) {
        // SAFETY: a valid path; failure (already there) is fine.
        unsafe { libc::mkfifo(c.as_ptr(), 0o600) };
    }
    // read+write so there is always a reader for popup.sh and never an EOF
    let fifo = OpenOptions::new().read(true).write(true).custom_flags(libc::O_NONBLOCK).open(&path).ok()?;
    let mut reader = fifo.try_clone().ok()?;
    let source = fifo.as_raw_fd();
    gtk::glib::source::unix_fd_add_local(source, gtk::glib::IOCondition::IN, move |_, _| {
        let mut text = Vec::new();
        let mut chunk = [0u8; 256];
        while let Ok(n @ 1..) = reader.read(&mut chunk) {
            text.extend_from_slice(&chunk[..n]);
        }
        if let Some(args) = wants_show(&String::from_utf8_lossy(&text)) {
            show(name, args);
        }
        gtk::glib::ControlFlow::Continue
    });
    Some((lock, fifo))
}

pub fn serve(args: &[String]) -> i32 {
    if gtk::init().is_err() {
        eprintln!("dmon-popups: no display");
        return 1;
    }
    let held: Vec<_> = crate::PORTED
        .iter()
        .filter(|n| args.iter().any(|a| a.strip_suffix("_popup") == Some(n)))
        .filter_map(|n| listen(n).map(|listener| (*n, listener)))
        .collect();
    if held.is_empty() {
        return 0; // another warm instance is already waiting
    }
    for signal in [libc::SIGUSR1, libc::SIGTERM] {
        gtk::glib::unix_signal_add_local(signal, move || {
            close_current(false, signal != libc::SIGTERM);
            if signal == libc::SIGTERM {
                gtk::main_quit();
            }
            gtk::glib::ControlFlow::Continue
        });
    }
    motion::watch_session();
    let _palette = watch_palette();
    if held.iter().any(|(name, _)| *name == "hub") {
        crate::desktop_widgets::start();
    }
    if held.iter().any(|(name, _)| *name == "hotspot") {
        crate::hotspotdoctor::start();
    }
    if held.iter().any(|(name, _)| *name == "notifications") {
        crate::arrivals::start();
    }
    if held.iter().any(|(name, _)| *name == "battery") {
        crate::batterypanel::start();
    }
    gtk::main();
    drop(held);
    0
}
