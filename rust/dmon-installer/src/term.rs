//! Questions and colours on the terminal, shared with dmon-recovery.
//!
//! Ctrl+C never ends the program on the spot: it makes the question or command
//! that is running fail, so that an installation can still unmount its target.
use std::io::{IsTerminal, Write, stdin, stdout};
use std::os::fd::AsRawFd;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, Ordering};

/// Why a task stopped.
#[derive(Debug, PartialEq)]
pub enum Stop {
    Failed(String),
    /// Ctrl+C
    Interrupted,
    EndOfInput,
}

impl std::fmt::Display for Stop {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        f.write_str(match self {
            Stop::Failed(why) => why,
            Stop::Interrupted => "interrupted",
            Stop::EndOfInput => "no more input",
        })
    }
}

impl From<String> for Stop {
    fn from(why: String) -> Stop {
        Stop::Failed(why)
    }
}

pub type Result<T = ()> = std::result::Result<T, Stop>;

pub fn fail<T>(why: impl Into<String>) -> Result<T> {
    Err(Stop::Failed(why.into()))
}

static INTERRUPTED: AtomicBool = AtomicBool::new(false);

extern "C" fn on_signal(_: libc::c_int) {
    INTERRUPTED.store(true, Ordering::SeqCst);
}

/// Turn Ctrl+C (and a request to end) into `Stop::Interrupted`.
pub fn catch_interrupts() {
    // SAFETY: the handler only stores to an atomic. Without SA_RESTART a read
    // that waits for input returns.
    unsafe {
        let mut action: libc::sigaction = std::mem::zeroed();
        action.sa_sigaction = on_signal as extern "C" fn(libc::c_int) as usize;
        libc::sigemptyset(&mut action.sa_mask);
        for signal in [libc::SIGINT, libc::SIGTERM] {
            libc::sigaction(signal, &action, std::ptr::null_mut());
        }
    }
}

/// Whether Ctrl+C was pressed since the last call.
pub fn interrupted() -> bool {
    INTERRUPTED.swap(false, Ordering::SeqCst)
}

// ---- colours

fn coloured() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| stdout().is_terminal() && std::env::var_os("NO_COLOR").is_none_or(|v| v.is_empty()))
}

macro_rules! colours {
    ($($name:ident $code:literal)*) => {
        $(pub fn $name() -> &'static str { if coloured() { $code } else { "" } })*
    };
}

colours! {
    lime "\x1b[38;2;184;245;61m"
    red "\x1b[38;2;255;92;122m"
    dim "\x1b[2m"
    bold "\x1b[1m"
    off "\x1b[0m"
}

// ---- questions

/// One byte from a file descriptor; none at the end of the input.
pub fn read_byte(fd: i32) -> Result<Option<u8>> {
    let mut byte = 0u8;
    loop {
        if interrupted() {
            return Err(Stop::Interrupted);
        }
        // SAFETY: one byte into a live local variable
        match unsafe { libc::read(fd, (&raw mut byte).cast(), 1) } {
            1 => return Ok(Some(byte)),
            0 => return Ok(None),
            _ => {
                let error = std::io::Error::last_os_error();
                if error.kind() != std::io::ErrorKind::Interrupted {
                    return fail(format!("cannot read the answer: {error}"));
                }
            }
        }
    }
}

fn read_line(fd: i32) -> Result<Vec<u8>> {
    let mut line = Vec::new();
    loop {
        match read_byte(fd)? {
            None if line.is_empty() => return Err(Stop::EndOfInput),
            None | Some(b'\n') => return Ok(line),
            Some(byte) => line.push(byte),
        }
    }
}

pub fn ask(question: &str, default: &str) -> Result<String> {
    let hint = if default.is_empty() { String::new() } else { format!(" [{default}]") };
    print!("{}?{} {question}{hint}: ", lime(), off());
    let _ = stdout().flush();
    let line = read_line(stdin().as_raw_fd())?;
    let answer = String::from_utf8_lossy(&line).trim().to_string();
    Ok(if answer.is_empty() { default.into() } else { answer })
}

pub fn yes(question: &str, default: bool) -> Result<bool> {
    Ok(ask(&format!("{question} (y/n)"), if default { "y" } else { "n" })?.to_lowercase().starts_with('y'))
}

/// The number of one of `count` choices, counted from 0.
pub fn number(answer: &str, count: usize) -> Option<usize> {
    let digits = !answer.is_empty() && answer.bytes().all(|b| b.is_ascii_digit());
    answer.parse().ok().filter(|n| digits && (1..=count).contains(n)).map(|n| n - 1)
}

/// Terminal settings that are put back when this goes out of scope.
pub struct Mode {
    fd: i32,
    saved: libc::termios,
}

impl Mode {
    /// None when `fd` is not a terminal.
    pub fn change(fd: i32, change: impl Fn(&mut libc::termios)) -> Option<Mode> {
        // SAFETY: plain termios calls on a local structure
        unsafe {
            let mut saved: libc::termios = std::mem::zeroed();
            if libc::tcgetattr(fd, &mut saved) != 0 {
                return None;
            }
            let mut new = saved;
            change(&mut new);
            libc::tcsetattr(fd, libc::TCSADRAIN, &new);
            Some(Mode { fd, saved })
        }
    }
}

impl Drop for Mode {
    fn drop(&mut self) {
        // SAFETY: as above, with settings that came from the same terminal
        unsafe { libc::tcsetattr(self.fd, libc::TCSADRAIN, &self.saved) };
    }
}

/// A line that is not shown while it is typed.
fn hidden(question: &str) -> Result<String> {
    let mut tty = std::fs::OpenOptions::new().read(true).write(true).open("/dev/tty").ok();
    let prompt = format!("{}?{} {question}: ", lime(), off());
    let fd = match &mut tty {
        Some(tty) => {
            let _ = tty.write_all(prompt.as_bytes());
            tty.as_raw_fd()
        }
        None => {
            print!("{prompt}");
            let _ = stdout().flush();
            stdin().as_raw_fd()
        }
    };
    let mode = Mode::change(fd, |t| t.c_lflag &= !libc::ECHO);
    let line = read_line(fd);
    drop(mode);
    println!();
    String::from_utf8(line?).or_else(|_| fail("the password is not valid text"))
}

pub fn password(question: &str, shortest: usize) -> Result<String> {
    loop {
        let first = hidden(question)?;
        if first.chars().count() < shortest {
            println!("{}at least {shortest} characters{}", red(), off());
        } else if first != hidden("again to confirm")? {
            println!("{}they do not match{}", red(), off());
        } else {
            return Ok(first);
        }
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn choices_are_counted_from_one() {
        assert_eq!([super::number("1", 3), super::number("3", 3)], [Some(0), Some(2)]);
        assert_eq!([super::number("0", 3), super::number("4", 3), super::number("", 3), super::number("+1", 3)], [None; 4]);
    }
}
