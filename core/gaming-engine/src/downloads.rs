use regex::bytes::Regex;
use serde::Serialize;
use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

static PERCENT: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"Progress:\s*(\d{1,3}(?:\.\d+)?)%").unwrap());
const SESSION: &[u8] = b"\n--- Dmon download session ---\n";
const COMPLETED: &[u8] = b"Finished installation process";

#[derive(Default, Serialize)]
pub struct DownloadStatus {
    pub progress: Option<f64>,
    pub completed: bool,
}

pub fn download_status(path: &Path) -> DownloadStatus {
    let Some(tail) = log_tail(path) else {
        return DownloadStatus::default();
    };
    let latest = tail
        .windows(SESSION.len())
        .rposition(|window| window == SESSION)
        .map_or(tail.as_slice(), |index| &tail[index + SESSION.len()..]);
    let progress = PERCENT
        .captures_iter(latest)
        .last()
        .and_then(|matched| {
            std::str::from_utf8(matched.get(1)?.as_bytes())
                .ok()?
                .parse::<f64>()
                .ok()
        })
        .map(|value| value.min(100.0));
    DownloadStatus {
        progress,
        completed: latest
            .windows(COMPLETED.len())
            .any(|window| window == COMPLETED),
    }
}

fn log_tail(path: &Path) -> Option<Vec<u8>> {
    let mut file = File::open(path).ok()?;
    let size = file.seek(SeekFrom::End(0)).ok()?;
    file.seek(SeekFrom::Start(size.saturating_sub(8192))).ok()?;
    let mut bytes = Vec::new();
    file.take(8192).read_to_end(&mut bytes).ok()?;
    Some(bytes)
}

pub fn epic_processes(
    legendary: &Path,
    directory: &Path,
    proc: &Path,
) -> Vec<(PathBuf, String, PathBuf)> {
    if !directory.is_dir() {
        return Vec::new();
    }
    let mut processes: Vec<_> = std::fs::read_dir(proc)
        .into_iter()
        .flatten()
        .filter_map(Result::ok)
        .filter_map(|entry| {
            let pid = entry.file_name().to_str()?.parse::<u32>().ok()?;
            Some((pid, entry.path()))
        })
        .collect();
    processes.sort_by_key(|(pid, _)| *pid);
    processes
        .into_iter()
        .filter_map(|(_, entry)| {
            let (app, log) = epic_process_log(legendary, directory, &entry)?;
            Some((entry, app, log))
        })
        .collect()
}

fn epic_process_log(
    legendary: &Path,
    directory: &Path,
    process: &Path,
) -> Option<(String, PathBuf)> {
    use std::os::unix::ffi::OsStrExt;
    use std::os::unix::fs::MetadataExt;
    static APP_ID: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"^[a-zA-Z0-9][a-zA-Z0-9_.-]{0,127}$").unwrap());
    // getuid reads the UID of the engine process.
    if process.metadata().ok()?.uid() != unsafe { libc::getuid() } {
        return None;
    }
    let cmdline = std::fs::read(process.join("cmdline")).ok()?;
    let arguments: Vec<_> = cmdline
        .split(|byte| *byte == 0)
        .filter(|arg| !arg.is_empty())
        .collect();
    for offset in [0, 1] {
        let Some([command, yes, install, appid, mode]) = arguments.get(offset..) else {
            continue;
        };
        if *command != legendary.as_os_str().as_bytes()
            || *yes != b"--yes"
            || *install != b"install"
            || *mode != b"--skip-sdl"
            || !APP_ID.is_match(appid)
        {
            continue;
        }
        let appid = std::str::from_utf8(appid).ok()?;
        let log = directory.join(format!("{appid}.log"));
        let actual = process.join("fd/1").metadata().ok()?;
        let expected = log.metadata().ok()?;
        if actual.dev() == expected.dev() && actual.ino() == expected.ino() {
            return Some((appid.to_owned(), log));
        }
    }
    None
}

pub fn interrupt_process(
    legendary: &Path,
    directory: &Path,
    appid: &str,
    pid: i32,
) -> std::io::Result<()> {
    use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
    if pid <= 1 {
        return Err(std::io::Error::from_raw_os_error(libc::ESRCH));
    }
    let raw = unsafe { libc::syscall(libc::SYS_pidfd_open, pid, 0) } as i32;
    if raw < 0 {
        return Err(std::io::Error::last_os_error());
    }
    let fd = unsafe { OwnedFd::from_raw_fd(raw) };
    let process = PathBuf::from(format!("/proc/{pid}"));
    if !epic_process_log(legendary, directory, &process).is_some_and(|(id, _)| id == appid) {
        return Err(std::io::Error::from_raw_os_error(libc::ESRCH));
    }
    let result = unsafe {
        libc::syscall(
            libc::SYS_pidfd_send_signal,
            fd.as_raw_fd(),
            libc::SIGINT,
            std::ptr::null::<libc::siginfo_t>(),
            0,
        )
    };
    if result == 0 {
        Ok(())
    } else {
        Err(std::io::Error::last_os_error())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn progress_and_completion_only_describe_the_latest_session() {
        let log = tempfile::NamedTempFile::new().unwrap();
        std::fs::write(
            log.path(),
            [
                b"Progress: 100%\nFinished installation process".as_slice(),
                SESSION,
                b"Progress: 8.32%\n",
            ]
            .concat(),
        )
        .unwrap();
        let status = download_status(log.path());
        assert_eq!(status.progress, Some(8.32));
        assert!(!status.completed);
    }
}
