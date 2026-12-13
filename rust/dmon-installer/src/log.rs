//! The installation log, readable by root only. Passwords are taken out of
//! every line before it is written.
use std::fs::{DirBuilder, File, OpenOptions, Permissions};
use std::io::Write;
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::sync::Mutex;

struct Log {
    file: Option<File>,
    verbose: bool,
    secrets: Vec<String>,
}

static LOG: Mutex<Log> = Mutex::new(Log { file: None, verbose: false, secrets: Vec::new() });

fn locked() -> std::sync::MutexGuard<'static, Log> {
    LOG.lock().unwrap_or_else(|e| e.into_inner())
}

fn open_in(dir: &Path) -> std::io::Result<File> {
    DirBuilder::new().recursive(true).mode(0o700).create(dir)?;
    std::fs::set_permissions(dir, Permissions::from_mode(0o700))?;
    let file = OpenOptions::new().create(true).append(true).mode(0o600).open(dir.join("install.log"))?;
    file.set_permissions(Permissions::from_mode(0o600))?;
    Ok(file)
}

/// Start the log and return its folder: /var/log/dmon-installer, or the user's
/// cache where that cannot be written (dry runs).
pub fn start(verbose: bool) -> Result<PathBuf, String> {
    let dir = PathBuf::from(std::env::var_os("DMON_INSTALL_LOG_DIR").unwrap_or("/var/log/dmon-installer".into()));
    let cache = std::env::var_os("XDG_CACHE_HOME").filter(|c| !c.is_empty()).map(PathBuf::from);
    let cache = cache.unwrap_or_else(|| PathBuf::from(std::env::var_os("HOME").unwrap_or_default()).join(".cache")).join("dmon-installer");
    let (dir, file) = match open_in(&dir) {
        Ok(file) => (dir, file),
        Err(_) => {
            let file = open_in(&cache).map_err(|e| format!("{}: {e}", cache.display()))?;
            (cache, file)
        }
    };
    let mut log = locked();
    log.file = Some(file);
    log.verbose = verbose;
    Ok(dir)
}

pub fn hide(secrets: &crate::model::Secrets) {
    let mut values: Vec<String> = secrets.values().map(String::from).collect();
    // a password that contains another one goes first
    values.sort_by_key(|v| std::cmp::Reverse(v.len()));
    locked().secrets = values;
}

fn redacted(message: &str, secrets: &[String]) -> String {
    secrets.iter().fold(message.to_string(), |text, secret| text.replace(secret.as_str(), "********"))
}

fn write(level: &str, message: &str) {
    let mut log = locked();
    let message = redacted(message, &log.secrets);
    if log.verbose && level != "DEBUG" {
        eprintln!("{message}");
    }
    if let Some(file) = &mut log.file {
        let now = chrono::Local::now().format("%Y-%m-%d %H:%M:%S,%3f");
        let _ = writeln!(file, "{now} {level} {message}");
    }
}

pub fn debug(message: impl AsRef<str>) {
    write("DEBUG", message.as_ref());
}

pub fn info(message: impl AsRef<str>) {
    write("INFO", message.as_ref());
}

pub fn warning(message: impl AsRef<str>) {
    write("WARNING", message.as_ref());
}

pub fn error(message: impl AsRef<str>) {
    write("ERROR", message.as_ref());
}

#[cfg(test)]
mod tests {
    #[test]
    fn passwords_are_taken_out() {
        let secrets = ["correct horse".to_string(), "hunter2".to_string()];
        let line = super::redacted("pw=hunter2 luks=correct horse", &secrets);
        assert_eq!(line, "pw=******** luks=********");
    }
}
