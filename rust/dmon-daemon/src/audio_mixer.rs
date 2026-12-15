//! Apply saved category levels to existing and newly opened playback streams.
use crate::audio_levels::{self, Category, SOUND_PLAYER};
use crate::util;
use gio::prelude::*;
use serde_json::Value;
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::ffi::OsStr;
use std::path::Path;
use std::rc::Rc;
use std::time::Duration;

const LIMIT: Duration = Duration::from_secs(2);

fn category(properties: &Value) -> Option<Category> {
    use Category::*;
    let property = |key: &str| properties[key].as_str().unwrap_or_default();
    if property("application.id") == SOUND_PLAYER
        || matches!(
            property("node.name"),
            "echo-cancel-playback" | "speech-dispatcher-dummy"
        )
    {
        return None;
    }

    match property("media.role").to_ascii_lowercase().as_str() {
        "filter" => return None,
        "alarm" | "timer" => return Some(Alarms),
        "event" | "notification" | "alert" | "feedback" | "system" => return Some(Notifications),
        "phone" | "communication" | "conference" | "voip" => return Some(Calls),
        "music" | "video" | "movie" | "media" | "game" | "production" => return Some(Media),
        _ => {}
    }

    for key in [
        "application.process.binary",
        "application.id",
        "application.name",
    ] {
        match property(key).to_ascii_lowercase().as_str() {
            "discord"
            | "com.discordapp.discord"
            | "zoom"
            | "zoom.us"
            | "teams"
            | "teams-for-linux" => return Some(Calls),
            "brave"
            | "brave-browser"
            | "chromium"
            | "chrome"
            | "google chrome"
            | "firefox"
            | "firefox-bin"
            | "microsoft-edge"
            | "msedge"
            | "vivaldi"
            | "zen"
            | "mpv"
            | "vlc"
            | "spotify"
            | "hertix"
            | "org.mozilla.firefox"
            | "org.videolan.vlc"
            | "com.spotify.client" => return Some(Media),
            _ => {}
        }
    }
    Some(Other)
}

#[derive(Default)]
struct Mixer {
    queued: Cell<bool>,
    applied: RefCell<HashMap<u32, (Category, u8)>>,
}

impl Mixer {
    fn queue(self: &Rc<Self>) {
        if !self.queued.replace(true) {
            let mixer = self.clone();
            glib::timeout_add_local_once(Duration::from_millis(45), move || {
                mixer.queued.set(false);
                mixer.refresh();
            });
        }
    }

    fn refresh(&self) {
        let levels: HashMap<_, _> = Category::ALL
            .iter()
            .filter_map(|&kind| kind.saved().map(|level| (kind, level)))
            .collect();
        let mut applied = self.applied.borrow_mut();
        if levels.is_empty() {
            applied.clear();
            return;
        }

        let (ok, output) = util::run(&["pactl", "-f", "json", "list", "sink-inputs"], LIMIT);
        if !ok {
            return;
        }
        let Ok(streams) = serde_json::from_str::<Vec<Value>>(&output) else {
            return;
        };
        let mut current = HashMap::new();
        for stream in streams {
            let Some(id) = stream["index"]
                .as_u64()
                .and_then(|id| u32::try_from(id).ok())
            else {
                continue;
            };
            let Some(kind) = category(&stream["properties"]) else {
                continue;
            };
            let Some(&level) = levels.get(&kind) else {
                continue;
            };
            let target = (kind, level);
            // Our own volume changes emit events too. Apply each target once
            // so app-owned volume adjustments do not cause a feedback loop.
            if applied.get(&id) == Some(&target)
                || util::run(
                    &[
                        "pactl",
                        "set-sink-input-volume",
                        &id.to_string(),
                        &format!("{level}%"),
                    ],
                    LIMIT,
                )
                .0
            {
                current.insert(id, target);
            }
        }
        *applied = current;
    }
}

fn read_events(stream: gio::DataInputStream, mixer: Rc<Mixer>, ended: impl FnOnce() + 'static) {
    let next = stream.clone();
    stream.read_line_utf8_async(
        glib::Priority::DEFAULT,
        gio::Cancellable::NONE,
        move |result| match result {
            Ok(Some(line)) => {
                if line.contains(" on sink-input #") {
                    mixer.queue();
                }
                read_events(next, mixer, ended);
            }
            _ => ended(),
        },
    );
}

fn subscribe(mixer: Rc<Mixer>, child: Rc<RefCell<Option<gio::Subprocess>>>) {
    let process = gio::Subprocess::newv(
        &[OsStr::new("pactl"), OsStr::new("subscribe")],
        gio::SubprocessFlags::STDOUT_PIPE | gio::SubprocessFlags::STDERR_SILENCE,
    )
    .ok();
    let pipe = process.as_ref().and_then(|process| process.stdout_pipe());
    child.replace(process);
    let retry = {
        let mixer = mixer.clone();
        move || {
            if let Some(process) = child.take() {
                process.force_exit();
            }
            mixer.applied.borrow_mut().clear();
            glib::timeout_add_local_once(Duration::from_secs(1), move || subscribe(mixer, child));
        }
    };
    if let Some(pipe) = pipe {
        mixer.queue();
        read_events(gio::DataInputStream::new(&pipe), mixer, retry);
    } else {
        retry();
    }
}

fn watch() -> Result<(), glib::Error> {
    let Some(_lock) = util::single_instance(&util::runtime_dir().join("dmon-audio-mixer.lock"))
    else {
        return Ok(());
    };
    let directory = audio_levels::directory();
    let monitor = gio::File::for_path(&directory)
        .monitor_directory(gio::FileMonitorFlags::WATCH_MOVES, gio::Cancellable::NONE)?;
    let mixer = Rc::new(Mixer::default());
    let changed = mixer.clone();
    monitor.connect_changed(move |_, file, other, _| {
        let is_level = |file: &gio::File| {
            file.basename().is_some_and(|name| {
                Category::ALL
                    .iter()
                    .any(|kind| name.as_os_str() == kind.key())
            })
        };
        if is_level(file) || other.is_some_and(is_level) {
            changed.queue();
        }
    });
    let main_loop = glib::MainLoop::new(None, false);
    let child = Rc::new(RefCell::new(None));
    let quit = main_loop.clone();
    glib::unix_signal_add_local_once(libc::SIGTERM, move || quit.quit());
    subscribe(mixer, child.clone());
    main_loop.run();
    if let Some(process) = child.take() {
        process.force_exit();
    }
    Ok(())
}

pub fn main(args: &[String]) -> i32 {
    match args {
        [command] if command == "watch" => {
            let result = std::fs::create_dir_all(audio_levels::directory())
                .map_err(|error| error.to_string())
                .and_then(|()| watch().map_err(|error| error.to_string()));
            if let Err(error) = result {
                eprintln!("audio-mixer: {error}");
                return 1;
            }
            0
        }
        [command, group, asset] if command == "play" && group == Category::Notifications.key() => {
            let level = Category::Notifications.level();
            if level == 0 {
                return 0;
            }
            match audio_levels::play(Category::Notifications, Path::new(asset), level)
                .and_then(|mut child| child.wait())
            {
                Ok(status) if status.success() => 0,
                Ok(status) => {
                    eprintln!("audio-mixer: paplay exited with {status}");
                    1
                }
                Err(error) => {
                    eprintln!("audio-mixer: {error}");
                    1
                }
            }
        }
        _ => {
            eprintln!("usage: audio-mixer watch | audio-mixer play notifications <sound>");
            2
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn uses_explicit_roles_before_app_names_and_ignores_system_streams() {
        use Category::*;
        assert_eq!(
            category(&json!({"media.role":"Phone", "application.process.binary":"firefox"})),
            Some(Calls)
        );
        assert_eq!(
            category(&json!({"media.role":"Notification"})),
            Some(Notifications)
        );
        assert_eq!(category(&json!({"media.role":"alarm"})), Some(Alarms));
        assert_eq!(
            category(&json!({"application.process.binary":"mpv"})),
            Some(Media)
        );
        assert_eq!(
            category(&json!({"application.name":"Unknown application"})),
            Some(Other)
        );
        assert_eq!(
            category(&json!({"media.role":"event", "application.id":SOUND_PLAYER})),
            None
        );
        assert_eq!(category(&json!({"node.name":"echo-cancel-playback"})), None);
    }
}
