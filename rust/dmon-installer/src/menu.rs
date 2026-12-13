//! Arrow-key menu.
//!
//! Up/Down (or j/k) move the highlight, Enter selects, "/" searches, and typing
//! an item's number jumps to it. Without a real terminal the caller asks for a
//! line of input instead, which also works on a serial console.
use crate::term::{Mode, Result, Stop, read_byte};
use std::io::{IsTerminal, Write, stdin, stdout};
use std::os::fd::AsRawFd;

const BAR: &str = "\x1b[7;38;2;184;245;61m";
const DIM: &str = "\x1b[2m";
const OFF: &str = "\x1b[0m";

pub fn interactive() -> bool {
    let env = |name: &str| std::env::var(name).unwrap_or_default();
    stdin().is_terminal() && stdout().is_terminal() && !["", "dumb"].contains(&env("TERM").as_str()) && env("DMON_PLAIN_MENU") != "1"
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Key {
    Up,
    Down,
    Home,
    End,
    Enter,
    Back,
    Escape,
    Char(char),
    Unknown,
}

/// What is highlighted, separate from drawing so it can be tested.
struct State<'a> {
    labels: &'a [&'a str],
    index: usize,
    /// None: not searching
    query: Option<String>,
    number: String,
}

impl State<'_> {
    fn new<'a>(labels: &'a [&'a str], start: usize) -> State<'a> {
        State { labels, index: if start < labels.len() { start } else { 0 }, query: None, number: String::new() }
    }

    fn visible(&self) -> Vec<usize> {
        let query = self.query.as_deref().unwrap_or_default().to_lowercase();
        (0..self.labels.len()).filter(|i| self.labels[*i].to_lowercase().contains(&query)).collect()
    }

    /// Apply one key; returns the chosen index on Enter.
    fn press(&mut self, key: Key) -> Option<usize> {
        let shown = self.visible();
        let key = match key {
            Key::Char('j') if self.query.is_none() => Key::Down,
            Key::Char('k') if self.query.is_none() => Key::Up,
            key => key,
        };
        match key {
            Key::Enter => return shown.contains(&self.index).then_some(self.index),
            Key::Up | Key::Down | Key::Home | Key::End => {
                self.number.clear();
                if !shown.is_empty() {
                    let at = shown.iter().position(|i| *i == self.index).unwrap_or(0);
                    self.index = shown[match key {
                        Key::Up => (at + shown.len() - 1) % shown.len(),
                        Key::Down => (at + 1) % shown.len(),
                        Key::Home => 0,
                        _ => shown.len() - 1,
                    }];
                }
            }
            Key::Escape => {
                self.query = None;
                self.number.clear();
            }
            Key::Back => {
                if let Some(query) = &mut self.query
                    && query.pop().is_none()
                {
                    self.query = None;
                }
            }
            Key::Char(c) => match &mut self.query {
                Some(query) => {
                    query.push(c);
                    let shown = self.visible();
                    if !shown.is_empty() && !shown.contains(&self.index) {
                        self.index = shown[0];
                    }
                }
                None if c == '/' => {
                    self.query = Some(String::new());
                    self.number.clear();
                }
                None if c.is_ascii_digit() => {
                    // another digit of the same number, or else a new number
                    let candidates = [format!("{}{c}", self.number), c.to_string()];
                    let usable = |n: &String| n.parse().is_ok_and(|n: usize| (1..=self.labels.len()).contains(&n));
                    if let Some(number) = candidates.into_iter().find(usable) {
                        self.index = number.parse::<usize>().unwrap_or(1) - 1;
                        self.number = number;
                    }
                }
                None => {}
            },
            Key::Unknown => {}
        }
        None
    }
}

fn more_input(fd: i32) -> bool {
    let mut poll = libc::pollfd { fd, events: libc::POLLIN, revents: 0 };
    // SAFETY: one valid pollfd
    unsafe { libc::poll(&mut poll, 1, 50) > 0 }
}

fn read_key(fd: i32) -> Result<Key> {
    let mut data = vec![read_byte(fd)?.ok_or(Stop::EndOfInput)?];
    if data[0] == 0x1b {
        // an arrow key arrives as one burst
        while data.len() < 6 && more_input(fd) {
            data.extend(read_byte(fd)?);
            if data.len() > 2 && data.last().is_some_and(|b| b.is_ascii_alphabetic() || *b == b'~') {
                break;
            }
        }
    }
    Ok(match data.as_slice() {
        b"\x1b[A" | b"\x1bOA" => Key::Up,
        b"\x1b[B" | b"\x1bOB" => Key::Down,
        b"\x1b[H" | b"\x1b[1~" => Key::Home,
        b"\x1b[F" | b"\x1b[4~" => Key::End,
        b"\r" | b"\n" => Key::Enter,
        b"\x7f" | b"\x08" => Key::Back,
        b"\x1b" => Key::Escape,
        [byte] if !char::from(*byte).is_control() => Key::Char(char::from(*byte)),
        _ => Key::Unknown,
    })
}

fn cut(text: &str, length: usize) -> String {
    text.chars().take(length).collect()
}

/// A value next to a label, with its colour.
pub type Shown<'a> = (&'a str, &'a str);

fn draw(state: &State, values: &[Shown], height: usize, width: usize) -> Vec<String> {
    let shown = state.visible();
    let at = shown.iter().position(|i| *i == state.index).unwrap_or(0);
    let first = at.saturating_sub(height / 2).min(shown.len().saturating_sub(height));
    let mut lines = Vec::new();
    for &i in shown.iter().skip(first).take(height) {
        let (label, (value, colour)) = (state.labels[i], values[i]);
        let number = format!("{:>2}) ", i + 1);
        let room = width.saturating_sub(2 + number.len() + 20 + 1);
        let value = cut(value, room);
        lines.push(if i == state.index {
            format!("{BAR}> {number}{label:<18} {value:<pad$}{OFF}", pad = room.min(24))
        } else {
            format!("  {number}{label:<18} {colour}{value}{OFF}")
        });
    }
    if shown.is_empty() {
        lines.push(format!("  {DIM}nothing matches{OFF}"));
    }
    let hint = match &state.query {
        Some(query) => format!("search: {query}_   (Esc to clear)"),
        None => "Up/Down move   Enter select   / search   or type a number".into(),
    };
    lines.push(format!("{DIM}  {}{OFF}", cut(&hint, width.saturating_sub(2))));
    lines
}

/// Lines and columns of the terminal.
fn size() -> (usize, usize) {
    // SAFETY: TIOCGWINSZ fills in the local structure
    let size = unsafe {
        let mut size: libc::winsize = std::mem::zeroed();
        libc::ioctl(stdout().as_raw_fd(), libc::TIOCGWINSZ, &mut size);
        size
    };
    let or = |n: u16, default: usize| if n == 0 { default } else { n.into() };
    (or(size.ws_row, 24), or(size.ws_col, 80))
}

/// The cursor comes back however the menu ends.
struct HiddenCursor;

impl Drop for HiddenCursor {
    fn drop(&mut self) {
        show("\x1b[?25h");
    }
}

fn show(text: &str) {
    let mut out = stdout().lock();
    let _ = out.write_all(text.as_bytes()).and_then(|()| out.flush());
}

/// Show the menu under the cursor and return the chosen index.
pub fn select(labels: &[&str], values: &[Shown], start: usize) -> Result<usize> {
    let fd = stdin().as_raw_fd();
    let _mode = Mode::change(fd, |t| {
        t.c_lflag &= !(libc::ECHO | libc::ICANON);
        t.c_cc[libc::VMIN] = 1;
        t.c_cc[libc::VTIME] = 0;
    });
    show("\x1b[?25l");
    let _cursor = HiddenCursor;
    let mut state = State::new(labels, start);
    let mut drawn = 0;
    loop {
        let (height, width) = size();
        let lines = draw(&state, values, height.saturating_sub(3).max(3), width - 1);
        let up = if drawn > 0 { format!("\x1b[{drawn}F") } else { String::new() };
        show(&format!("{up}\x1b[J{}\n", lines.join("\n")));
        drawn = lines.len();
        if let Some(chosen) = state.press(read_key(fd)?) {
            return Ok(chosen);
        }
    }
}

pub fn clear() {
    if interactive() {
        show("\x1b[2J\x1b[H");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const LABELS: [&str; 5] = ["Language", "Keyboard", "Disk", "Hostname", "Review and install"];

    fn press(state: &mut State, keys: &[Key]) -> Option<usize> {
        keys.iter().map(|k| state.press(*k)).last().flatten()
    }

    fn chosen(keys: &[Key]) -> Option<usize> {
        press(&mut State::new(&LABELS, 0), keys)
    }

    #[test]
    fn arrows_wrap_and_enter_selects() {
        assert_eq!(chosen(&[Key::Down, Key::Down, Key::Enter]), Some(2));
        assert_eq!(chosen(&[Key::Up, Key::Enter]), Some(4));
        assert_eq!(chosen(&[Key::End, Key::Char('j'), Key::Char('k'), Key::Enter]), Some(4));
    }

    #[test]
    fn search_filters_and_escape_clears() {
        let mut state = State::new(&LABELS, 0);
        let typed = [Key::Char('/'), Key::Char('h'), Key::Char('o'), Key::Char('s'), Key::Enter];
        assert_eq!(press(&mut state, &typed), Some(3));
        state.press(Key::Escape);
        assert_eq!(state.visible().len(), LABELS.len());
        assert_eq!(chosen(&[Key::Char('/'), Key::Char('z'), Key::Enter]), None);
        assert_eq!(chosen(&[Key::Char('/'), Key::Char('z'), Key::Back, Key::Back, Key::Char('2'), Key::Enter]), Some(1));
    }

    #[test]
    fn typing_a_number_works() {
        assert_eq!(chosen(&[Key::Char('3'), Key::Enter]), Some(2));
        assert_eq!(chosen(&[Key::Char('9'), Key::Enter]), Some(0));
        let many: Vec<&str> = std::iter::repeat_n("x", 22).collect();
        assert_eq!(press(&mut State::new(&many, 0), &[Key::Char('2'), Key::Char('1'), Key::Enter]), Some(20));
        assert_eq!(press(&mut State::new(&many, 0), &[Key::Char('2'), Key::Char('9'), Key::Enter]), Some(8));
    }

    #[test]
    fn key_bytes_from_a_terminal() {
        let (reader, mut writer) = std::io::pipe().unwrap();
        writer.write_all(b"\x1b[B\x1bOA\x1b[1~\x1b[F\r\x7fq\x1b").unwrap();
        let fd = reader.as_raw_fd();
        for key in [Key::Down, Key::Up, Key::Home, Key::End, Key::Enter, Key::Back, Key::Char('q'), Key::Escape] {
            assert_eq!(read_key(fd).unwrap(), key);
        }
    }

    #[test]
    fn lines_never_wrap() {
        let long = "x".repeat(200);
        let state = State::new(&LABELS, 0);
        let lines = draw(&state, &[(long.as_str(), ""); 5], 3, 60);
        assert_eq!(lines.len(), 4);
        for line in lines {
            let plain = line.replace(BAR, "").replace(DIM, "").replace(OFF, "");
            assert!(plain.chars().count() <= 60, "{plain}");
        }
    }
}
