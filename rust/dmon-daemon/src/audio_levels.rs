//! Saved output categories shared by the mixer, notification player and clock.
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};

pub const SOUND_PLAYER: &str = "org.dmon.Audio";

#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub enum Category {
    Notifications,
    Alarms,
    Media,
    Calls,
    Other,
}

impl Category {
    pub const ALL: [Self; 5] = [
        Self::Notifications,
        Self::Alarms,
        Self::Media,
        Self::Calls,
        Self::Other,
    ];

    pub fn key(self) -> &'static str {
        match self {
            Self::Notifications => "notifications",
            Self::Alarms => "alarms",
            Self::Media => "media",
            Self::Calls => "calls",
            Self::Other => "other",
        }
    }

    pub fn path(self) -> PathBuf {
        directory().join(self.key())
    }

    pub fn saved(self) -> Option<u8> {
        std::fs::read_to_string(self.path())
            .ok()?
            .trim()
            .parse()
            .ok()
            .filter(|&n| n <= 100)
    }

    pub fn level(self) -> u8 {
        self.saved().unwrap_or(100)
    }
}

pub fn directory() -> PathBuf {
    std::env::var_os("XDG_CONFIG_HOME")
        .filter(|value| !value.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            PathBuf::from(std::env::var_os("HOME").unwrap_or_else(|| "/".into())).join(".config")
        })
        .join("dmon/audio")
}

/// Start a short sound at its final volume so it cannot play at full gain
/// before the stream watcher sees it. Its private identity keeps that watcher
/// from overriding the gain, including the clock's per-alarm adjustment.
pub fn play(category: Category, path: &Path, level: u8) -> std::io::Result<Child> {
    let role = if category == Category::Alarms {
        "alarm"
    } else {
        "event"
    };
    Command::new("paplay")
        .arg(format!("--property=application.id={SOUND_PLAYER}"))
        .arg(format!("--property=media.role={role}"))
        .arg(format!("--volume={}", u32::from(level) * 65536 / 100))
        .arg("--")
        .arg(path)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .spawn()
}
