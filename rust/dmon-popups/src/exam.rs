//! Exam mode, switched in Hub Settings; `sway/exam-mode.sh` does the work.
use crate::util;
use std::time::Duration;

/// Focus mode uses the same file for its lighter form.
fn is_exam(state: &str) -> bool {
    !state.contains("kind=focus")
}

pub fn active() -> bool {
    std::fs::read_to_string(util::runtime_dir().join("dmon-exam")).is_ok_and(|state| is_exam(&state))
}

/// The last windows that took the focus during an exam.
pub fn log() -> String {
    let state = util::env_path("XDG_STATE_HOME").unwrap_or_else(|| util::home().join(".local/state"));
    let log = std::fs::read(state.join("dmon/exam-focus.log")).unwrap_or_default();
    let log = String::from_utf8_lossy(&log);
    let lines: Vec<&str> = log.lines().collect();
    lines[lines.len().saturating_sub(5)..].join("\n")
}

/// Blocks until the script is done: use a worker thread.
pub fn set(on: bool) -> Result<(), String> {
    let script = util::config_home().join("sway/exam-mode.sh");
    if !script.is_file() {
        return Err(format!("Exam mode script not found at {}", script.display()));
    }
    let command = "PATH=\"$HOME/.local/bin:$PATH\" exec bash \"$1\" \"$2\" 2>&1";
    let action = if on { "on" } else { "off" };
    let (ok, out) = util::run(&["sh", "-c", command, "sh", &script.to_string_lossy(), action], Duration::from_secs(8));
    match (ok, out.trim()) {
        (true, _) => Ok(()),
        (_, "") => Err("Exam mode could not be changed.".into()),
        (_, why) => Err(why.into()),
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_focus_session_is_not_an_exam() {
        assert!(super::is_exam("kind=exam\nautolock=on\n") && super::is_exam("autolock=on\n"));
        assert!(!super::is_exam("kind=focus\nautolock=off\n"));
    }
}
