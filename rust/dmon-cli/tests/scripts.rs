//! The shell scripts around the desktop, with stub programs. The real bar is never touched.
mod common;
use common::{Home, read, repo};
use std::fs;
use std::path::PathBuf;
use std::process::Child;
use std::time::{Duration, Instant};

fn wait_for(what: &str, mut ready: impl FnMut() -> bool) {
    let end = Instant::now() + Duration::from_secs(10);
    while !ready() {
        assert!(Instant::now() < end, "timed out: {what}");
        std::thread::sleep(Duration::from_millis(20));
    }
}

/// The desktop's helper program; `make test` builds it first.
fn daemon() -> Option<PathBuf> {
    let built = repo().join("rust/dmon-daemon/target/release/dmon-daemon");
    if !built.is_file() {
        eprintln!("skipped: build rust/dmon-daemon first");
    }
    Some(built).filter(|p| p.is_file())
}

#[test]
fn the_idle_script_asks_whether_to_lock() {
    let Some(daemon) = daemon() else { return };
    let mut home = Home::new();
    home.set("DMON_DAEMON", daemon);
    let allowed = |home: &Home| Home::finish(home.command(repo().join("sway/autolock-enabled.sh"))).code;
    home.dmon(&["init"]);
    assert_eq!((home.dmon(&["autolock"]).trim(), allowed(&home)), ("on", 0));
    home.dmon(&["autolock", "off"]);
    assert_eq!((home.dmon(&["config", "get", "lock.autolock"]).trim(), allowed(&home)), ("false", 1));
    assert!(home.dmon(&["autolock", "toggle", "--json"]).contains("\"autolock\": true"));
    assert_eq!(allowed(&home), 0);
}

#[test]
fn exam_mode_can_be_switched_off_again() {
    let mut home = Home::new();
    let config = home.path("config");
    home.set("XDG_CONFIG_HOME", &config);
    let runtime = home.path("runtime");
    fs::create_dir_all(&runtime).unwrap();
    home.set("XDG_RUNTIME_DIR", &runtime);
    // like the real one, switching auto-lock leaves an idle watcher running
    home.stub("dmon", "case \"$2\" in status) echo on ;; *) setsid -f sleep 5 >/dev/null 2>&1 ;; esac");
    home.stub("swaymsg", "exit 0");
    home.stub("makoctl", "exit 0");
    home.write("config/sway/dmon-run.sh", "#!/bin/sh\nexec sleep 5\n");
    let exam = |action: &str| {
        let mut script = home.command("bash");
        script.arg(repo().join("sway/exam-mode.sh")).arg(action);
        Home::finish(script)
    };
    assert_eq!(exam("on").code, 0);
    assert_eq!(exam("status").out.trim(), "on");
    let begun = Instant::now();
    let off = exam("off");
    assert!(off.code == 0 && begun.elapsed() < Duration::from_secs(4), "the lock was left behind");
    assert_eq!(exam("status").out.trim(), "off");
}

#[test]
fn exam_mode_survives_a_reload_and_a_crash_gives_auto_lock_back() {
    let mut home = Home::new();
    let (config, state, runtime) = (home.path("config"), home.path("state"), home.path("runtime"));
    fs::create_dir_all(&runtime).unwrap();
    home.set("XDG_CONFIG_HOME", &config);
    home.set("XDG_STATE_HOME", &state);
    home.set("XDG_RUNTIME_DIR", &runtime);
    home.stub("dmon", "echo \"$*\" >>\"$HOME/dmon-calls\"; case \"$2\" in status) echo on ;; esac");
    home.stub("swaymsg", "echo \"$*\" >>\"$HOME/sway-calls\"");
    home.stub("makoctl", "exit 0");
    home.write("config/sway/dmon-run.sh", "#!/bin/sh\nexit 0\n");
    let exam = |action: &str| {
        let mut script = home.command("bash");
        script.arg(repo().join("sway/exam-mode.sh")).arg(action);
        assert_eq!(Home::finish(script).code, 0, "{action}");
    };
    let calls = |name: &str| fs::read_to_string(home.path(name)).unwrap_or_default();

    exam("reapply");
    assert_eq!((calls("sway-calls"), calls("dmon-calls")), (String::new(), String::new()));
    exam("on");
    exam("reapply");
    assert_eq!(calls("sway-calls").matches("focus_on_window_activation none").count(), 2);
    assert!(!calls("dmon-calls").contains("config set"));
    // a restart empties the runtime folder
    fs::remove_file(runtime.join("dmon-exam")).unwrap();
    exam("reapply");
    exam("reapply");
    assert_eq!(calls("dmon-calls").matches("config set lock.autolock true").count(), 1);
    // an ordinary end leaves nothing to put back
    exam("on");
    exam("off");
    exam("reapply");
    assert_eq!(calls("dmon-calls").matches("config set lock.autolock true").count(), 1);
}

#[test]
fn screenshots_play_the_shutter_only_when_enabled() {
    let Some(daemon) = daemon() else { return };
    let mut home = Home::new();
    home.set("DMON_DAEMON", daemon);
    home.stub("grim", "for last; do :; done\nprintf image >\"$last\"");
    home.stub("slurp", "echo '0,0 10x10'");
    home.stub("wl-copy", "cat >/dev/null");
    home.stub("pw-play", "echo \"$1\" >\"$HOME/played\"");
    let shot = |home: &Home| {
        let mut script = home.command("sh");
        script.arg(repo().join("sway/screenshot.sh")).arg("clip");
        assert_eq!(Home::finish(script).code, 0);
    };
    let played = home.path("played");
    shot(&home);
    wait_for("the shutter sound", || fs::read_to_string(&played).is_ok_and(|p| p.contains("camera-shutter.oga")));
    fs::remove_file(&played).unwrap();
    home.dmon(&["config", "set", "sound.screenshot", "false"]);
    shot(&home);
    std::thread::sleep(Duration::from_millis(200));
    assert!(!played.exists());
}

#[test]
fn the_gpu_popup_needs_an_nvidia_card() {
    assert!(read(repo().join("waybar/scripts/popup.sh")).contains("No NVIDIA GPU"));
    assert!(read(repo().join("sway/config")).contains("sway/popups-serve.sh"));
    let serve = read(repo().join("sway/popups-serve.sh"));
    assert!(serve.contains("[ \"$p\" = gpu ] && ! grep -qs '^0x10de$' /sys/bus/pci/devices/*/vendor && continue"));
}

#[test]
fn every_script_parses() {
    let home = Home::new();
    for dir in ["sway", "waybar", "nvidia", "boot", "browser", "ai-usage"] {
        for path in common::files(&repo().join(dir)).into_iter().filter(|p| p.extension().is_some_and(|e| e == "sh")) {
            let shell = if read(&path).lines().next().unwrap_or("").contains("bash") { "bash" } else { "sh" };
            let mut check = home.command(shell);
            check.arg("-n").arg(&path);
            let done = Home::finish(check);
            assert_eq!(done.code, 0, "{}: {}", path.display(), done.err);
        }
    }
}

// ---- waybar-run.sh ----------------------------------------------------------

struct Bar {
    home: Home,
    running: Vec<Child>,
}

impl Bar {
    fn new() -> Bar {
        let mut home = Home::new();
        home.stub("waybar", "echo $$ >>\"$HOME/starts\"\nexec sleep 60");
        home.stub("swaymsg", "[ ! -e \"$HOME/sway-gone\" ]");
        home.set("WAYLAND_DISPLAY", "dmon-test");
        let socket = home.path("sway.sock");
        home.set("SWAYSOCK", socket);
        Bar { home, running: Vec::new() }
    }

    fn supervise(&mut self) -> usize {
        let mut script = self.home.command("bash");
        self.running.push(script.arg(repo().join("sway/waybar-run.sh")).spawn().unwrap());
        self.running.len() - 1
    }

    /// Wait until the bar was started this many times; returns the process ids.
    fn starts(&self, count: usize) -> Vec<i32> {
        let list = || -> Vec<i32> {
            let text = fs::read_to_string(self.home.path("starts")).unwrap_or_default();
            text.lines().filter_map(|l| l.parse().ok()).collect()
        };
        wait_for("the bar to start", || list().len() >= count);
        list()
    }
}

impl Drop for Bar {
    fn drop(&mut self) {
        for child in &mut self.running {
            // SAFETY: our own child, not waited for yet.
            unsafe { libc::kill(child.id() as i32, libc::SIGTERM) };
            let _ = child.wait();
        }
    }
}

fn signal(pid: i32, number: i32) -> bool {
    // SAFETY: only sent to processes this test started.
    unsafe { libc::kill(pid, number) == 0 }
}

#[test]
fn early_refresh_signals_do_not_kill_the_bar() {
    let mut bar = Bar::new();
    bar.supervise();
    let pid = bar.starts(1)[0];
    for number in [libc::SIGRTMIN() + 9, libc::SIGRTMIN() + 11, libc::SIGRTMIN() + 17, libc::SIGUSR2] {
        assert!(signal(pid, number));
    }
    std::thread::sleep(Duration::from_millis(800));
    assert_eq!(bar.starts(1), [pid]);
    assert!(signal(pid, 0));
}

#[test]
fn a_crashed_bar_is_restarted() {
    let mut bar = Bar::new();
    bar.supervise();
    assert!(signal(bar.starts(1)[0], libc::SIGKILL));
    assert!(signal(bar.starts(2)[1], 0));
    assert!(read(bar.home.path("cache/dmon/waybar.log")).contains("exited with code 137"));
}

#[test]
fn a_reload_replaces_the_old_bar() {
    let mut bar = Bar::new();
    let first = bar.supervise();
    let old = bar.starts(1)[0];
    bar.supervise();
    let new = bar.starts(2)[1];
    wait_for("the first supervisor to end", || bar.running[first].try_wait().unwrap().is_some_and(|s| s.success()));
    bar.running.remove(first);
    assert!(!signal(old, 0));
    assert!(signal(new, 0));
}

#[test]
fn logging_out_ends_the_supervisor() {
    let mut bar = Bar::new();
    let only = bar.supervise();
    let pid = bar.starts(1)[0];
    bar.home.write("sway-gone", "");
    assert!(signal(pid, libc::SIGTERM));
    wait_for("the supervisor to end", || bar.running[only].try_wait().unwrap().is_some_and(|s| s.success()));
    bar.running.clear();
    assert_eq!(bar.starts(1).len(), 1);
}
