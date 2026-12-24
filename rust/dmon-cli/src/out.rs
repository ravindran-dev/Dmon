//! What `dmon` prints, and the small process helpers every command uses.
use crate::util;
use serde_json::Value;
use std::fmt::Display;
use std::io::{IsTerminal, Write};
use std::os::unix::fs::PermissionsExt;
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::LazyLock;

static TTY: LazyLock<bool> =
    LazyLock::new(|| std::io::stdout().is_terminal() && std::env::var_os("NO_COLOR").is_none());

/// One line on stdout. A reader that went away (`dmon ... | head`) ends us quietly.
pub fn line(text: impl Display) {
    let mut out = std::io::stdout().lock();
    if writeln!(out, "{text}").and_then(|()| out.flush()).is_err() {
        std::process::exit(0);
    }
}

pub fn paint(code: &str, text: &str) -> String {
    if *TTY { format!("\x1b[{code}m{text}\x1b[0m") } else { text.into() }
}

pub fn swatch(color: &str) -> String {
    if !*TTY {
        return String::new();
    }
    let (r, g, b) = crate::theme::rgb(color);
    format!("\x1b[48;2;{r};{g};{b}m  \x1b[0m")
}

pub const GREEN: &str = "38;2;184;245;61";
pub const YELLOW: &str = "38;2;245;196;81";
pub const RED: &str = "38;2;248;113;113";

pub fn ok(text: impl Display) {
    line(format!("  {} {text}", paint(GREEN, "✓")));
}

pub fn info(text: impl Display) {
    line(format!("  {} {text}", paint("2", "·")));
}

pub fn warn(text: impl Display) {
    eprintln!("  {} {text}", paint(YELLOW, "!"));
}

pub fn head(text: impl Display) {
    line(paint("1", &text.to_string()));
}

/// Exit codes: 1 error, 2 usage.
pub fn fail(text: impl Display, code: i32) -> ! {
    eprintln!("dmon: {text}");
    std::process::exit(code)
}

/// Indented JSON in plain ASCII.
pub fn pretty(value: &Value) -> String {
    let text = serde_json::to_string_pretty(value).unwrap_or_default();
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        if c.is_ascii() {
            out.push(c);
        } else {
            for unit in c.encode_utf16(&mut [0; 2]) {
                out += &format!("\\u{unit:04x}");
            }
        }
    }
    out
}

pub fn json(value: &Value) {
    line(pretty(value));
}

/// 'text', the way messages quote what the user typed.
pub fn quoted(text: &str) -> String {
    if text.contains('\'') { format!("\"{text}\"") } else { format!("'{text}'") }
}

pub fn which(name: &str) -> Option<PathBuf> {
    let usable = |p: &Path| p.metadata().is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0);
    if name.contains('/') {
        return Some(PathBuf::from(name)).filter(|p| usable(p));
    }
    std::env::split_paths(&std::env::var_os("PATH")?).map(|d| d.join(name)).find(|p| usable(p))
}

pub fn have(name: &str) -> bool {
    which(name).is_some()
}

#[derive(Default)]
pub struct Done {
    pub ok: bool,
    pub out: String,
    pub err: String,
}

/// Run a command and keep what it printed. A missing command counts as failed.
pub fn run<S: AsRef<std::ffi::OsStr>>(args: &[S]) -> Done {
    match Command::new(&args[0]).args(&args[1..]).output() {
        Ok(o) => Done {
            ok: o.status.success(),
            out: String::from_utf8_lossy(&o.stdout).into_owned(),
            err: String::from_utf8_lossy(&o.stderr).into_owned(),
        },
        Err(e) => Done { err: e.to_string(), ..Done::default() },
    }
}

/// Start a program in its own session, silent, that outlives this command.
pub fn detach(command: &mut Command) {
    command.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
    own_session(command);
    if let Ok(mut child) = command.spawn() {
        std::thread::spawn(move || child.wait());
    }
}

pub fn own_session(command: &mut Command) -> &mut Command {
    // SAFETY: setsid is async-signal-safe.
    unsafe {
        command.pre_exec(|| {
            libc::setsid();
            Ok(())
        })
    }
}

/// Become another program. Only returns by failing.
pub fn become_program(command: &mut Command) -> ! {
    let error = command.exec();
    fail(format!("{}: {error}", command.get_program().to_string_lossy()), 1)
}

/// Command line for one of the desktop's programs (see sway/dmon-run.sh).
pub fn dmon_run(args: &[&str]) -> Vec<String> {
    let runner = util::config_home().join("sway/dmon-run.sh");
    std::iter::once(runner.to_string_lossy().into_owned()).chain(args.iter().map(|a| a.to_string())).collect()
}

pub fn pgrep(args: &[&str]) -> bool {
    run(&[&["pgrep"], args].concat()).ok
}

/// Replace a file in one step, only when its text changes, keeping its permissions.
pub fn write_changed(path: &Path, text: &str) -> std::io::Result<()> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    if std::fs::read(path).is_ok_and(|old| old == text.as_bytes()) {
        return Ok(());
    }
    let staged = crate::util::staged_path(path);
    let write = || {
        std::fs::write(&staged, text)?;
        if let Ok(meta) = path.metadata() {
            std::fs::set_permissions(&staged, meta.permissions())?;
        }
        std::fs::rename(&staged, path)
    };
    let done = write();
    if done.is_err() {
        let _ = std::fs::remove_file(&staged);
    }
    done
}

pub fn confirm(question: &str) -> bool {
    if !std::io::stdin().is_terminal() {
        warn("not a terminal; pass --yes to confirm");
        return false;
    }
    print!("{question} [y/N] ");
    let _ = std::io::stdout().flush();
    let mut answer = String::new();
    let _ = std::io::stdin().read_line(&mut answer);
    matches!(answer.trim().to_lowercase().as_str(), "y" | "yes")
}

/// Local time for file names.
pub fn stamp() -> String {
    crate::account::format(&crate::account::now(), "%Y%m%d-%H%M%S")
}
