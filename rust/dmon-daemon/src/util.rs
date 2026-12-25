//! Small helpers shared by every subcommand.
use std::env;
use std::fs::{self, File, OpenOptions};
use std::io::{self, Read, Write};
use std::net::{TcpStream, ToSocketAddrs};
use std::os::fd::AsRawFd;
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

pub fn uid() -> u32 {
    // SAFETY: getuid cannot fail.
    unsafe { libc::getuid() }
}

pub fn env_path(name: &str) -> Option<PathBuf> {
    env::var_os(name).filter(|v| !v.is_empty()).map(PathBuf::from)
}

pub fn home() -> PathBuf {
    env_path("HOME").unwrap_or_else(|| PathBuf::from("/"))
}

pub fn runtime_dir() -> PathBuf {
    env_path("XDG_RUNTIME_DIR").unwrap_or_else(|| PathBuf::from(format!("/run/user/{}", uid())))
}

pub fn config_home() -> PathBuf {
    env_path("XDG_CONFIG_HOME").unwrap_or_else(|| home().join(".config"))
}

pub fn data_home() -> PathBuf {
    env_path("XDG_DATA_HOME").unwrap_or_else(|| home().join(".local/share"))
}

/// Non-blocking exclusive lock. `None` means another instance holds it.
pub fn single_instance(path: &Path) -> Option<File> {
    if let Some(dir) = path.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    let file = OpenOptions::new().create(true).truncate(false).write(true).open(path).ok()?;
    // SAFETY: flock on a descriptor we own.
    let rc = unsafe { libc::flock(file.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) };
    (rc == 0).then_some(file)
}

/// Like `single_instance`, but give another holder some time to finish. A holder
/// that hangs can therefore delay the caller, never stop it for good.
#[allow(dead_code)] // not every program sharing this file needs it
pub fn lock_within(path: &Path, limit: Duration) -> Option<File> {
    let deadline = Instant::now() + limit;
    loop {
        if let Some(lock) = single_instance(path) {
            return Some(lock);
        }
        if Instant::now() >= deadline {
            return None;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
}

/// A name next to `path` that no other process or thread is writing to.
pub fn staged_path(path: &Path) -> PathBuf {
    static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let next = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let name = path.file_name().unwrap_or_default().to_string_lossy();
    path.with_file_name(format!(".{name}.{}-{next}.tmp", std::process::id()))
}

/// Make a long-running child die with us, so nothing is ever orphaned.
/// Only use from the main thread: the signal follows the spawning thread.
pub fn die_with_parent(command: &mut Command) -> &mut Command {
    // SAFETY: prctl is async-signal-safe.
    unsafe {
        command.pre_exec(|| {
            libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGTERM);
            Ok(())
        })
    }
}

/// Run a command with a deadline. Returns (success, stdout).
pub fn run(args: &[&str], timeout: Duration) -> (bool, String) {
    let Ok(mut child) = Command::new(args[0])
        .args(&args[1..])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
    else {
        return (false, String::new());
    };
    let mut pipe = child.stdout.take().expect("piped stdout");
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let mut buf = Vec::new();
        let _ = pipe.read_to_end(&mut buf);
        let _ = tx.send(buf);
    });
    let deadline = Instant::now() + timeout;
    let ok = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status.success(),
            Ok(None) if Instant::now() < deadline => std::thread::sleep(Duration::from_millis(5)),
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                return (false, String::new());
            }
        }
    };
    // a background grandchild may keep the pipe open: do not wait for it forever
    let left = deadline.saturating_duration_since(Instant::now()).max(Duration::from_millis(100));
    let Ok(out) = rx.recv_timeout(left) else { return (false, String::new()) };
    (ok, String::from_utf8_lossy(&out).into_owned())
}

/// The program with the popups and toasts, installed next to this one.
#[allow(dead_code)] // not used by dmon-popups, which shares this file
/// A helper that runs as root: the packaged one, else the one `local/install.sh` scripts put in /usr/local.
pub fn root_helper(name: &str, local: &str) -> String {
    let packaged = format!("/usr/lib/dmon/{name}");
    if Path::new(&packaged).is_file() { packaged } else { format!("/usr/local/{local}/{name}") }
}

pub fn popups_program() -> PathBuf {
    env_path("DMON_POPUPS").unwrap_or_else(|| env::current_exe().unwrap_or_default().with_file_name("dmon-popups"))
}

/// Start a detached process that outlives us (toasts and the like).
pub fn spawn_detached(command: &mut Command) {
    command.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).process_group(0);
    if let Ok(mut child) = command.spawn() {
        std::thread::spawn(move || {
            let _ = child.wait();
        });
    }
}

/// Replace a private file in one step, so a reader never sees half of it.
#[allow(dead_code)] // used by dmon-popups, which shares this file
pub fn write_atomic(path: &Path, data: &[u8]) -> io::Result<()> {
    use std::os::unix::fs::OpenOptionsExt;
    let dir = path.parent().unwrap_or(Path::new("."));
    fs::DirBuilder::new().recursive(true).create(dir)?;
    let staged = staged_path(path);
    let mut file = fs::OpenOptions::new().write(true).create(true).truncate(true).mode(0o600).open(&staged)?;
    let done = file.write_all(data).and_then(|()| fs::rename(&staged, path));
    if done.is_err() {
        let _ = fs::remove_file(staged);
    }
    done
}

pub fn read_trim(path: impl AsRef<Path>) -> String {
    std::fs::read_to_string(path).map(|s| s.trim().to_string()).unwrap_or_default()
}

/// One JSON line for Waybar. A closed pipe means the bar is gone: exit quietly.
pub fn emit(value: &serde_json::Value) {
    let mut out = io::stdout().lock();
    if writeln!(out, "{value}").and_then(|_| out.flush()).is_err() {
        std::process::exit(0);
    }
}

/// Seconds since 1970.
#[allow(dead_code)]
pub fn now() -> f64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0.0, |d| d.as_secs_f64())
}

pub fn html_escape(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&#x27;")
}

/// Truncate to `max` characters, ending in an ellipsis.
pub fn clip(text: &str, max: usize) -> String {
    if text.chars().count() <= max {
        return text.to_string();
    }
    let mut out: String = text.chars().take(max - 1).collect();
    out.push('…');
    out
}

/// Minimal plain-HTTP GET (HTTP/1.0, so never chunked, never follows redirects).
pub fn http_get(host: &str, port: u16, path: &str, timeout: Duration, limit: usize) -> Option<(u16, Vec<u8>)> {
    // the resolver has no timeout of its own: give it a thread and a deadline
    let (tx, rx) = std::sync::mpsc::channel();
    let name = host.to_string();
    std::thread::spawn(move || {
        let _ = tx.send((name.as_str(), port).to_socket_addrs().map(|a| a.collect::<Vec<_>>()));
    });
    let addrs = rx.recv_timeout(timeout).ok()?.ok()?;
    // try them all: a host with broken IPv6 is still online over IPv4
    let mut stream = addrs.iter().find_map(|a| TcpStream::connect_timeout(a, timeout).ok())?;
    stream.set_read_timeout(Some(timeout)).ok()?;
    stream.set_write_timeout(Some(timeout)).ok()?;
    // one write: a server may answer, and close, as soon as it has read the first part
    let request = format!("GET {path} HTTP/1.0\r\nHost: {host}\r\nUser-Agent: dmon\r\nConnection: close\r\n\r\n");
    stream.write_all(request.as_bytes()).ok()?;
    let deadline = Instant::now() + timeout;
    let mut data = Vec::new();
    let mut chunk = [0u8; 4096];
    let head_end = loop {
        if let Some(i) = data.windows(4).position(|w| w == b"\r\n\r\n") {
            if data.len() - (i + 4) >= limit {
                break i;
            }
        }
        match stream.read(&mut chunk) {
            Ok(0) | Err(_) => break data.windows(4).position(|w| w == b"\r\n\r\n")?,
            Ok(n) => data.extend_from_slice(&chunk[..n]),
        }
        if Instant::now() > deadline || data.len() > limit + 16 * 1024 {
            break data.windows(4).position(|w| w == b"\r\n\r\n")?;
        }
    };
    let status = std::str::from_utf8(&data[..head_end]).ok()?.split_whitespace().nth(1)?.parse().ok()?;
    let mut body = data.split_off(head_end + 4);
    body.truncate(limit);
    Some((status, body))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::TcpListener;

    #[test]
    fn run_is_bounded_even_if_a_grandchild_keeps_the_pipe() {
        let start = Instant::now();
        assert!(!run(&["sh", "-c", "sleep 5 & echo hi"], Duration::from_millis(300)).0);
        assert!(!run(&["sleep", "5"], Duration::from_millis(300)).0);
        assert!(start.elapsed() < Duration::from_secs(2));
        assert_eq!(run(&["echo", "hi"], Duration::from_secs(2)), (true, "hi\n".into()));
    }

    #[test]
    fn http_get_falls_back_to_ipv4() {
        // "localhost" resolves to ::1 first; only 127.0.0.1 is listening
        let server = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = server.local_addr().unwrap().port();
        std::thread::spawn(move || {
            let (mut s, _) = server.accept().unwrap();
            let _ = s.read(&mut [0; 512]);
            let _ = s.write_all(b"HTTP/1.1 204 No Content\r\n\r\n");
        });
        assert_eq!(http_get("localhost", port, "/", Duration::from_secs(2), 64), Some((204, vec![])));
    }
}
