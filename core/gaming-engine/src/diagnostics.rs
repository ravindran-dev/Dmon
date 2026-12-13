use crate::platform;
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::os::unix::fs::OpenOptionsExt;
use std::path::Path;

pub fn log(path: &Path, level: &str, message: &str) {
    if let Some(parent) = path.parent()
        && fs::create_dir_all(parent).is_err()
    {
        return;
    }
    if let Ok(mut stream) = OpenOptions::new()
        .create(true)
        .append(true)
        .mode(0o600)
        .open(path)
    {
        let _ = writeln!(
            stream,
            "{} {level} [{}] {message}",
            chrono::Local::now().format("%Y-%m-%d %H:%M:%S%.3f"),
            std::process::id()
        );
    }
}
pub fn ui_session(run: impl FnOnce() -> i32) -> i32 {
    let state = platform::state();
    let logfile = state.join("gaming.log");
    if logfile.metadata().is_ok_and(|m| m.len() > 256_000) {
        let _ = fs::rename(state.join("gaming.log.1"), state.join("gaming.log.2"));
        let _ = fs::rename(&logfile, state.join("gaming.log.1"));
    }
    let crash = state.join("gaming-crash.log");
    let capture = logfile.clone();
    let hook = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |panic| {
        log(&capture, "ERROR", "Unhandled Rust panic in Gaming Hub");
        log(
            &crash,
            "ERROR",
            &format!("{panic}\n{}", std::backtrace::Backtrace::force_capture()),
        );
        hook(panic);
    }));
    log(&logfile, "INFO", "Gaming Hub starting");
    let result = run();
    log(&logfile, "INFO", "Gaming Hub exited");
    result
}
