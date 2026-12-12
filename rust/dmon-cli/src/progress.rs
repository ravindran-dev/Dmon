//! Dmon's launch toast as a progress display, fed over a private pipe.
use crate::out::{have, own_session};
use crate::util;
use serde_json::{Value, json};
use std::io::Write;
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};

pub struct Progress {
    title: String,
    subtitle: String,
    icon: &'static str,
    delay: &'static str,
    pipe: Option<ChildStdin>,
    started: bool,
    previous: Value,
}

impl Progress {
    pub fn new(title: &str, subtitle: &str, icon: &'static str) -> Progress {
        let (title, subtitle) = (title.to_string(), subtitle.to_string());
        Progress { title, subtitle, icon, delay: "0.3", pipe: None, started: false, previous: Value::Null }
    }

    /// Show the toast immediately; normally work that ends within a moment shows nothing.
    pub fn at_once(mut self) -> Progress {
        self.delay = "0";
        self
    }

    fn start(&self) -> Option<Child> {
        util::env_path("WAYLAND_DISPLAY")?;
        let mut command = Command::new(util::config_home().join("sway/dmon-run.sh"));
        command
            .args(["launch-toast", "--icon", self.icon, "--sub", &self.subtitle])
            .args(["--progress-stdin", "--delay", self.delay, "--", &self.title])
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        own_session(&mut command).spawn().ok()
    }

    /// `fraction` is 0 to 1, or None while the amount of work is unknown.
    pub fn update(&mut self, fraction: Option<f64>, message: Option<&str>) {
        if !self.started {
            self.started = true;
            if let Some(mut child) = self.start() {
                self.pipe = child.stdin.take();
                std::thread::spawn(move || child.wait());
            }
        }
        let message = message.unwrap_or(&self.subtitle);
        self.send(json!({"fraction": fraction, "message": message}));
    }

    /// `result` is complete, failed or cancelled.
    pub fn finish(mut self, result: &str, message: Option<&str>) {
        self.send(json!({"result": result, "message": message}));
    }

    fn send(&mut self, event: Value) {
        let Some(pipe) = &mut self.pipe else { return };
        if event == self.previous {
            return;
        }
        if writeln!(pipe, "{event}").is_err() {
            self.pipe = None; // the toast was closed
        }
        self.previous = event;
    }
}

static INTERRUPTED: AtomicBool = AtomicBool::new(false);

extern "C" fn interrupted(_: libc::c_int) {
    INTERRUPTED.store(true, Ordering::Relaxed);
}

/// Run a command with a progress popup. Returns its exit code.
pub fn command(title: &str, argv: &[String]) -> i32 {
    use crate::out::fail;
    use std::os::unix::process::ExitStatusExt;
    let Some(program) = argv.first() else { fail("provide a command after the progress title", 2) };
    if !have(program) {
        fail(format!("{program}: command not found"), 127);
    }
    // Ctrl+C reaches the command too: let it stop, then say "cancelled"
    let handler = interrupted as extern "C" fn(libc::c_int) as libc::sighandler_t;
    // SAFETY: the handler only stores to an atomic. Commands we start get the default back.
    unsafe { libc::signal(libc::SIGINT, handler) };
    let mut progress = Progress::new(title, "Working", "system-run-symbolic");
    progress.update(None, None);
    let status = match Command::new(program).args(&argv[1..]).status() {
        Ok(status) => status,
        Err(e) => {
            progress.finish("failed", None);
            fail(format!("{program}: {e}"), 126)
        }
    };
    if INTERRUPTED.load(Ordering::Relaxed) {
        progress.finish("cancelled", None);
        return 130;
    }
    progress.finish(if status.success() { "complete" } else { "failed" }, None);
    status.code().unwrap_or_else(|| 128 + status.signal().unwrap_or(0))
}
