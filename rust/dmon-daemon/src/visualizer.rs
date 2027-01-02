//! Waybar "now playing": playerctl metadata plus a cava waveform while playing.
use crate::util;
use serde_json::json;
use std::io::{BufRead, BufReader};
use std::process::{Child, Command, Stdio};
use std::sync::mpsc::{self, RecvTimeoutError, Sender};
use std::time::{Duration, Instant};

const BARS: [char; 8] = ['▁', '▂', '▃', '▄', '▅', '▆', '▇', '█'];
const BAR_COUNT: usize = 8;
const MAX_LABEL: usize = 20;
const SEP: char = '\x1f';
/// Resting waveform when nothing is playing.
const STATIC_WAVE: &str = "▂▂▂▂▂▂▂▂";
const FORMAT: &str = "{{status}}\x1f{{title}}\x1f{{artist}}\x1f{{playerName}}";

fn is_phone_player(name: &str) -> bool {
    name == "dmon_phone" || name.starts_with("kdeconnect")
}

fn phone_wave(tick: u64) -> String {
    (0..BAR_COUNT)
        .map(|i| {
            let phase = (tick as f64) * 0.42 + (i as f64) * 0.85;
            let amp = (phase.sin() * 0.5 + 0.5) * 0.68 + ((phase * 0.55 + 1.3).cos() * 0.5 + 0.5) * 0.32;
            let idx = (amp * 6.0 + 1.0).round() as usize;
            BARS[idx.min(7)]
        })
        .collect()
}

fn marquee(text: &str, width: usize, offset: usize) -> String {
    let chars: Vec<char> = text.chars().collect();
    if chars.len() <= width {
        return text.to_string();
    }
    let sep: Vec<char> = "   •   ".chars().collect();
    let total = chars.len() + sep.len();
    let start = offset % total;
    (0..width)
        .map(|i| {
            let idx = (start + i) % total;
            if idx < chars.len() { chars[idx] } else { sep[idx - chars.len()] }
        })
        .collect()
}

fn query_playing() -> Vec<(String, String, String)> {
    let Ok(out) = Command::new("playerctl")
        .args(["-a", "--format", FORMAT, "metadata"])
        .stderr(Stdio::null())
        .output()
    else {
        return Vec::new();
    };
    let mut rows: Vec<(String, String, String)> = Vec::new();
    let mut has_dmon_phone = false;
    let raw = String::from_utf8_lossy(&out.stdout);
    let mut parsed: Vec<(String, String, String, String)> = Vec::new();
    for line in raw.lines() {
        let parts: Vec<&str> = line.split(SEP).collect();
        if let [status, title, artist, player] = parts[..] {
            if status == "Playing" && !title.trim().is_empty() {
                if player == "dmon_phone" {
                    has_dmon_phone = true;
                }
                parsed.push((title.trim().into(), artist.trim().into(), player.into(), status.into()));
            }
        }
    }
    let mut seen_titles = std::collections::HashSet::new();
    for (title, artist, player, _) in parsed {
        if has_dmon_phone && player.starts_with("kdeconnect") {
            continue;
        }
        if seen_titles.insert(title.clone()) {
            rows.push((title, artist, player));
        }
    }
    rows
}

enum Msg {
    Track(String),
    FollowExited,
    Levels(u64, String),
}

#[derive(Default)]
struct State {
    status: String,
    title: String,
    artist: String,
    player: String,
    wave: String,
    playing: Vec<(String, String, String)>,
    scroll: usize,
    cache_key: Option<(String, String, String, usize)>,
}

impl State {
    fn view(&self) -> (String, &'static str, String) {
        if self.playing.len() >= 2 {
            let joined = self
                .playing
                .iter()
                .map(|(t, _, _)| t.as_str())
                .collect::<Vec<_>>()
                .join("  •  ");
            let label = marquee(&joined, MAX_LABEL, self.scroll);
            let tooltip = self
                .playing
                .iter()
                .map(|(t, a, p)| {
                    if a.is_empty() {
                        format!("{p}: {t}")
                    } else {
                        format!("{p}: {t} — {a}")
                    }
                })
                .collect::<Vec<_>>()
                .join("\n");
            let wave = if self.wave.is_empty() { STATIC_WAVE } else { &self.wave };
            return (format!("{wave}  {label}"), "playing", tooltip);
        }
        if self.status.is_empty() {
            return (STATIC_WAVE.into(), "idle", "Nothing playing".into());
        }
        let title = if self.title.is_empty() { "Unknown" } else { &self.title };
        let label = if self.artist.is_empty() { title.to_string() } else { format!("{title} — {}", self.artist) };
        let label = util::clip(&label, MAX_LABEL);
        let by = if self.artist.is_empty() { String::new() } else { format!("\nby {}", self.artist) };
        let tooltip = format!("{title}{by}\n{}", self.status);
        if self.status != "Playing" {
            return (format!("{STATIC_WAVE}  {label}"), "paused", tooltip);
        }
        let wave = if self.wave.is_empty() { STATIC_WAVE } else { &self.wave };
        (format!("{wave}  {label}"), "playing", tooltip)
    }

    fn render(&mut self) {
        let (text, class, tooltip) = self.view();
        let key = (self.status.clone(), self.title.clone(), self.artist.clone(), text.chars().count());
        if self.cache_key.as_ref() != Some(&key) {
            self.cache_key = Some(key);
            let _ = std::fs::write(util::runtime_dir().join("graphite-bar-media.txt"), &text);
        }
        util::emit(&json!({"text": text, "class": class, "tooltip": tooltip}));
    }
}

fn wave(line: &str) -> Option<String> {
    let levels: Vec<i64> = line.trim().split(';').filter(|v| !v.is_empty()).map(str::parse).collect::<Result<_, _>>().ok()?;
    (levels.len() == BAR_COUNT).then(|| levels.iter().map(|&v| BARS[v.clamp(0, 7) as usize]).collect())
}

fn follow(tx: &Sender<Msg>) -> Option<Child> {
    let mut cmd = Command::new("playerctl");
    cmd.args(["--follow", "--format", FORMAT, "metadata"]).stdout(Stdio::piped()).stderr(Stdio::null());
    let mut child = util::die_with_parent(&mut cmd).spawn().ok()?;
    let out = child.stdout.take()?;
    let tx = tx.clone();
    std::thread::spawn(move || {
        for line in BufReader::new(out).split(b'\n').map_while(Result::ok) {
            if tx.send(Msg::Track(String::from_utf8_lossy(&line).into_owned())).is_err() {
                return;
            }
        }
        let _ = tx.send(Msg::FollowExited);
    });
    Some(child)
}

/// cava runs only while something is playing.
struct Cava {
    child: Option<Child>,
    generation: u64,
}

impl Cava {
    fn start(&mut self, tx: &Sender<Msg>) {
        if self.child.as_mut().is_some_and(|c| matches!(c.try_wait(), Ok(None))) {
            return;
        }
        self.stop();
        let config = util::config_home().join("sway/waybar/media-visualizer-cava.conf");
        let mut cmd = Command::new("cava");
        cmd.arg("-p").arg(config).stdout(Stdio::piped()).stderr(Stdio::null());
        let Ok(mut child) = util::die_with_parent(&mut cmd).spawn() else { return };
        let Some(out) = child.stdout.take() else { return };
        self.child = Some(child);
        let (tx, generation) = (tx.clone(), self.generation);
        std::thread::spawn(move || {
            for line in BufReader::new(out).lines().map_while(Result::ok) {
                if let Some(w) = wave(&line) {
                    if tx.send(Msg::Levels(generation, w)).is_err() {
                        break;
                    }
                }
            }
        });
    }

    fn stop(&mut self) {
        self.generation += 1;
        if let Some(mut child) = self.child.take() {
            // SAFETY: signalling our own, not yet reaped, child.
            unsafe { libc::kill(child.id() as i32, libc::SIGTERM) };
            let deadline = Instant::now() + Duration::from_secs(1);
            while matches!(child.try_wait(), Ok(None)) && Instant::now() < deadline {
                std::thread::sleep(Duration::from_millis(10));
            }
            let _ = child.kill();
            let _ = child.wait();
        }
    }
}

pub fn main() -> i32 {
    let saver_flag = util::runtime_dir().join("graphite-saver");
    let (tx, rx) = mpsc::channel();
    let mut state = State::default();
    let mut cava = Cava { child: None, generation: 0 };
    let mut saver = false;
    let mut last_wave = Instant::now() - Duration::from_secs(1);
    let mut last_scroll = Instant::now();
    let mut tick: u64 = 0;
    state.playing = query_playing();
    state.render();

    macro_rules! sync {
        () => {{
            saver = saver_flag.exists();
            let has_desktop_playing = state.playing.iter().any(|(_, _, p)| !is_phone_player(p));
            let any_playing = state.status == "Playing" || !state.playing.is_empty();
            if any_playing && (has_desktop_playing || !is_phone_player(&state.player) && state.playing.is_empty()) {
                cava.start(&tx);
            } else {
                cava.stop();
                if !any_playing {
                    state.wave.clear();
                } else if state.wave.is_empty() {
                    state.wave = phone_wave(tick);
                }
            }
        }};
    }
    macro_rules! track {
        ($line:expr) => {{
            let parts: Vec<&str> = $line.split(SEP).collect();
            match parts[..] {
                [status, title, artist, player] => {
                    (state.status, state.title, state.artist, state.player) =
                        (status.into(), title.into(), artist.into(), player.into());
                    sync!();
                    state.render();
                }
                [status, title, artist] => {
                    (state.status, state.title, state.artist) = (status.into(), title.into(), artist.into());
                    sync!();
                    state.render();
                }
                _ => {}
            }
        }};
    }

    // --follow only reports the NEXT change: read what is already playing.
    match Command::new("playerctl").args(["--format", FORMAT, "metadata"]).stderr(Stdio::null()).output() {
        Ok(out) => {
            let line = String::from_utf8_lossy(&out.stdout).trim_end_matches('\n').to_string();
            if !line.is_empty() {
                track!(line);
            }
        }
        Err(_) => {
            util::emit(&json!({"text": STATIC_WAVE, "class": "idle", "tooltip": "playerctl not installed"}));
            return 1;
        }
    }
    let mut follower = follow(&tx);
    let mut next_poll = Instant::now() + Duration::from_secs(2);
    let mut restart_at = None;

    loop {
        let multi_playing = state.playing.len() >= 2;
        let only_phone_playing = !state.playing.is_empty()
            && state.playing.iter().all(|(_, _, p)| is_phone_player(p))
            || (state.playing.is_empty() && state.status == "Playing" && is_phone_player(&state.player));
        let timeout = if only_phone_playing {
            Duration::from_millis(140)
        } else if multi_playing {
            Duration::from_millis(280)
        } else {
            next_poll.saturating_duration_since(Instant::now())
        };
        match rx.recv_timeout(timeout) {
            Ok(Msg::Track(line)) => {
                state.playing = query_playing();
                track!(line);
            }
            Ok(Msg::Levels(generation, w)) => {
                let due = !saver || last_wave.elapsed() >= Duration::from_millis(143);
                let scrolling = if multi_playing && last_scroll.elapsed() >= Duration::from_millis(280) {
                    state.scroll = state.scroll.wrapping_add(1);
                    last_scroll = Instant::now();
                    true
                } else {
                    false
                };
                if generation == cava.generation && (state.status == "Playing" || !state.playing.is_empty()) && ((w != state.wave && due) || scrolling) {
                    if w != state.wave && due {
                        state.wave = w;
                        last_wave = Instant::now();
                    }
                    state.render();
                }
            }
            Ok(Msg::FollowExited) => {
                if let Some(mut c) = follower.take() {
                    let _ = c.kill();
                    let _ = c.wait();
                }
                restart_at = Some(Instant::now() + Duration::from_millis(1500));
            }
            Err(RecvTimeoutError::Timeout) => {
                let mut changed = false;
                if only_phone_playing {
                    tick = tick.wrapping_add(1);
                    state.wave = phone_wave(tick);
                    last_wave = Instant::now();
                    changed = true;
                }
                if multi_playing && last_scroll.elapsed() >= Duration::from_millis(280) {
                    state.scroll = state.scroll.wrapping_add(1);
                    last_scroll = Instant::now();
                    changed = true;
                }
                if changed {
                    state.render();
                }
            }
            Err(RecvTimeoutError::Disconnected) => return 1,
        }
        if Instant::now() < next_poll {
            continue;
        }
        next_poll = Instant::now() + Duration::from_secs(2);
        if restart_at.is_some_and(|t| Instant::now() >= t) {
            follower = follow(&tx);
            restart_at = None;
        }
        state.playing = query_playing();
        if state.status.is_empty() && state.playing.is_empty() {
            continue;
        }
        sync!(); // follows power-saver on/off
        // --follow stays silent when a player quits: ask whether any is left
        let (_, players) = util::run(&["playerctl", "-l"], Duration::from_secs(2));
        if players.trim().is_empty() {
            state.playing.clear();
            (state.status, state.title, state.artist) = Default::default();
            sync!();
            state.render();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn renders_each_state_like_the_bar_expects() {
        let mut s = State::default();
        assert_eq!(s.view(), (STATIC_WAVE.into(), "idle", "Nothing playing".into()));
        (s.status, s.title, s.artist) = ("Paused".into(), "A very long track title".into(), "Band".into());
        assert_eq!(s.view().0, format!("{STATIC_WAVE}  A very long track t…"));
        assert_eq!(s.view().2, "A very long track title\nby Band\nPaused");
        assert_eq!(wave("0;1;2;3;4;5;6;9;"), Some("▁▂▃▄▅▆▇█".into()));
        assert_eq!(wave("1;2;"), None);
    }
}
