//! Small bridges to the rest of the desktop: toasts, notifications and helpers.
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

pub fn which(name: &str) -> Option<PathBuf> {
    std::env::var_os("PATH").and_then(|path| {
        std::env::split_paths(&path).map(|dir| dir.join(name)).find(|p| p.is_file())
    })
}

/// Run a helper to completion with a deadline; `None` if it fails or overruns.
pub fn output(command: &mut Command, limit: Duration) -> Option<Vec<u8>> {
    let mut child = command.stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::null()).spawn().ok()?;
    let mut pipe = child.stdout.take()?;
    let reader = std::thread::spawn(move || {
        let mut data = Vec::new();
        std::io::Read::read_to_end(&mut pipe, &mut data).map(|_| data).ok()
    });
    let start = Instant::now();
    loop {
        match child.try_wait() {
            Ok(Some(status)) => return reader.join().ok().flatten().filter(|_| status.success()),
            Ok(None) if start.elapsed() < limit => std::thread::sleep(Duration::from_millis(10)),
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                return None;
            }
        }
    }
}

/// Start a program and leave it running, reaping it when it ends.
pub fn detach(command: &mut Command) -> bool {
    match command.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).spawn() {
        Ok(mut child) => {
            std::thread::spawn(move || child.wait());
            true
        }
        Err(_) => false,
    }
}

pub fn interrupt(child: &Child, signal: i32) {
    // SAFETY: the pid belongs to a child this process has not yet reaped.
    unsafe { libc::kill(child.id() as libc::pid_t, signal) };
}

/// Bytes free and total on the filesystem holding `path` (or its nearest existing parent).
pub fn disk(path: &Path) -> Option<(u64, u64)> {
    let existing = path.ancestors().find(|p| p.exists())?;
    let name = std::ffi::CString::new(existing.as_os_str().as_encoded_bytes()).ok()?;
    // SAFETY: statvfs fills the zeroed struct for a valid C string.
    let mut info: libc::statvfs = unsafe { std::mem::zeroed() };
    (unsafe { libc::statvfs(name.as_ptr(), &mut info) } == 0)
        .then(|| (info.f_bavail * info.f_frsize, info.f_blocks * info.f_frsize))
}

pub fn size_text(bytes: u64) -> String {
    let units = ["bytes", "KiB", "MiB", "GiB", "TiB"];
    let mut value = bytes as f64;
    let mut unit = 0;
    while value >= 1024.0 && unit + 1 < units.len() {
        value /= 1024.0;
        unit += 1;
    }
    if unit == 0 { format!("{bytes} bytes") } else { format!("{value:.2} {}", units[unit]) }
}

/// A Dmon Pulse progress toast, shown by dmon-popups when it is installed.
pub struct Pulse {
    child: Option<Child>,
}

impl Pulse {
    pub fn new(operation: &str) -> Self {
        let child = std::env::var_os("WAYLAND_DISPLAY").and_then(|_| which("dmon-popups")).and_then(|tool| {
            Command::new(tool)
                .args(["launch-toast", "--icon", "org.dmon.Camera", "--sub", "Working", "--progress-stdin", "--delay", "0.2", "--", operation])
                .stdin(Stdio::piped())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .spawn()
                .ok()
        });
        Pulse { child }
    }

    fn send(&mut self, message: serde_json::Value) {
        if let Some(pipe) = self.child.as_mut().and_then(|c| c.stdin.as_mut()) {
            let _ = writeln!(pipe, "{message}");
        }
    }

    pub fn progress(&mut self, message: &str, fraction: Option<f64>) {
        self.send(serde_json::json!({"message": message, "fraction": fraction.map(|f| f.clamp(0.0, 1.0))}));
    }

    fn end(&mut self, result: &str, message: &str) {
        self.send(serde_json::json!({"result": result, "message": message}));
        if let Some(mut child) = self.child.take() {
            drop(child.stdin.take());
            std::thread::spawn(move || {
                // the toast shows its own completion state before leaving
                let start = Instant::now();
                while start.elapsed() < Duration::from_secs(4) && matches!(child.try_wait(), Ok(None)) {
                    std::thread::sleep(Duration::from_millis(100));
                }
                let _ = child.kill();
                let _ = child.wait();
            });
        }
    }

    pub fn finish(mut self, success: bool, message: &str) {
        self.end(if success { "complete" } else { "failed" }, message);
    }
}

impl Drop for Pulse {
    fn drop(&mut self) {
        if self.child.is_some() {
            self.end("cancelled", "");
        }
    }
}

pub fn notify(message: &str) {
    if let Some(tool) = which("notify-send") {
        detach(Command::new(tool).args(["--app-name=Dmon Camera", "--icon=org.dmon.Camera", "--", "Dmon Camera", message]));
    }
}
