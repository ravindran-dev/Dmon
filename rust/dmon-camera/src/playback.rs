//! Video preview: ffmpeg decodes and plays the sound, we draw the pictures.
use crate::imaging::Image;
use crate::system::{self, which};
use crate::widgets::{self, class, label};
use gtk::prelude::*;
use std::cell::{Cell, RefCell};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::rc::Rc;
use std::sync::{Arc, Mutex};
use std::time::Duration;

#[derive(Default, Clone, Debug)]
pub struct Clip {
    pub width: usize,
    pub height: usize,
    pub fps: f64,
    pub seconds: f64,
    pub audio: bool,
}

pub fn probe(path: &Path) -> Option<Clip> {
    let data = system::output(
        Command::new(which("ffprobe")?)
            .args(["-v", "error", "-protocol_whitelist", "file,pipe", "-show_entries"])
            .args(["stream=codec_type,width,height,avg_frame_rate:format=duration", "-of", "json"])
            .arg(path),
        Duration::from_secs(4),
    )?;
    let json: serde_json::Value = serde_json::from_slice(&data).ok()?;
    let mut clip = Clip {
        seconds: json["format"]["duration"].as_str().and_then(|s| s.parse().ok()).unwrap_or(0.0),
        ..Default::default()
    };
    for stream in json["streams"].as_array()? {
        match stream["codec_type"].as_str() {
            Some("video") if clip.width == 0 => {
                clip.width = stream["width"].as_u64().unwrap_or(0) as usize;
                clip.height = stream["height"].as_u64().unwrap_or(0) as usize;
                let rate = stream["avg_frame_rate"].as_str().unwrap_or("");
                clip.fps = rate
                    .split_once('/')
                    .and_then(|(a, b)| Some(a.parse::<f64>().ok()? / b.parse::<f64>().ok()?))
                    .filter(|f| f.is_finite() && *f > 0.0)
                    .unwrap_or(30.0);
            }
            Some("audio") => clip.audio = true,
            _ => {}
        }
    }
    (clip.width > 0).then_some(clip)
}

fn timestamp(seconds: f64) -> String {
    let seconds = seconds.max(0.0) as u64;
    if seconds >= 3600 {
        format!("{}:{:02}:{:02}", seconds / 3600, seconds / 60 % 60, seconds % 60)
    } else {
        format!("{}:{:02}", seconds / 60, seconds % 60)
    }
}

struct Stream {
    child: Child,
    latest: Arc<Mutex<Option<Image>>>,
    frames: Arc<Mutex<(u64, bool)>>,
}

struct Player {
    path: PathBuf,
    clip: Clip,
    size: (usize, usize),
    stream: RefCell<Option<Stream>>,
    picture: RefCell<Option<gtk::cairo::ImageSurface>>,
    offset: Cell<f64>,
    paused: Cell<bool>,
    ended: Cell<bool>,
    seeking: Cell<u32>,
}

impl Player {
    fn position(&self) -> f64 {
        let shown = self.stream.borrow().as_ref().map_or(0, |s| s.frames.lock().unwrap().0);
        (self.offset.get() + shown as f64 / self.clip.fps).min(self.clip.seconds)
    }

    fn stop(&self) {
        if let Some(mut stream) = self.stream.borrow_mut().take() {
            let _ = stream.child.kill();
            let _ = stream.child.wait();
        }
    }

    fn start(&self, at: f64) {
        self.stop();
        self.offset.set(at);
        self.ended.set(false);
        self.paused.set(false);
        let Some(ffmpeg) = which("ffmpeg") else { return };
        let (width, height) = self.size;
        let mut command = Command::new(ffmpeg);
        command.args(["-v", "error", "-nostdin", "-ss", &format!("{at:.3}"), "-re", "-protocol_whitelist", "file,pipe", "-i"]);
        command.arg(&self.path);
        command.args(["-map", "0:v:0", "-vf", &format!("scale={width}:{height}"), "-f", "rawvideo", "-pix_fmt", "bgra", "pipe:1"]);
        if self.clip.audio && which("pactl").is_some() {
            command.args(["-map", "0:a:0", "-f", "pulse", "-name", "Dmon Camera", "default"]);
        }
        let Ok(mut child) = command.stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::null()).spawn() else { return };
        let Some(mut pipe) = child.stdout.take() else { return };
        let latest: Arc<Mutex<Option<Image>>> = Default::default();
        let frames: Arc<Mutex<(u64, bool)>> = Default::default();
        let (slot, count) = (latest.clone(), frames.clone());
        std::thread::spawn(move || {
            loop {
                let mut data = vec![0; width * height * 4];
                if pipe.read_exact(&mut data).is_err() {
                    break;
                }
                *slot.lock().unwrap() = Some(Image::from_bgra(width, height, data));
                count.lock().unwrap().0 += 1;
            }
            count.lock().unwrap().1 = true;
        });
        *self.stream.borrow_mut() = Some(Stream { child, latest, frames });
    }
}

impl Drop for Player {
    fn drop(&mut self) {
        self.stop();
    }
}

/// The preview with its transport row; playback starts at once.
pub fn widget(path: &Path) -> gtk::Box {
    let root = widgets::column(8);
    let clip = probe(path).unwrap_or_default();
    let ratio = (960.0 / clip.width.max(1) as f64).min(540.0 / clip.height.max(1) as f64).min(1.0);
    let even = |v: usize| ((v as f64 * ratio).round() as usize / 2 * 2).max(2);
    let player = Rc::new(Player {
        path: path.to_path_buf(),
        size: (even(clip.width), even(clip.height)),
        clip: clip.clone(),
        stream: Default::default(),
        picture: Default::default(),
        offset: Cell::new(0.0),
        paused: Cell::new(false),
        ended: Cell::new(false),
        seeking: Cell::new(0),
    });
    let surface = gtk::DrawingArea::new();
    surface.set_size_request(220, 150);
    widgets::named(&surface, "Video preview");
    let shown = player.clone();
    surface.connect_draw(move |area, cr| {
        if let Some(picture) = shown.picture.borrow().as_ref() {
            let (w, h) = (area.allocated_width() as f64, area.allocated_height() as f64);
            let scale = (w / picture.width() as f64).min(h / picture.height() as f64);
            cr.translate((w - picture.width() as f64 * scale) / 2.0, (h - picture.height() as f64 * scale) / 2.0);
            cr.scale(scale, scale);
            let _ = cr.set_source_surface(picture, 0.0, 0.0);
            let _ = cr.paint();
        }
        glib::Propagation::Stop
    });
    let (play, face) = widgets::button("Play", Some("play"), "");
    let seek = gtk::Scale::new(gtk::Orientation::Horizontal, None::<&gtk::Adjustment>);
    seek.set_range(0.0, 10000.0);
    seek.set_increments(50.0, 1000.0);
    seek.set_draw_value(false);
    seek.set_sensitive(clip.seconds > 0.0);
    widgets::named(&seek, "Playback position");
    let time = label("", "");
    let details = label("", "muted");
    let format = path.extension().and_then(|e| e.to_str()).unwrap_or("").to_uppercase();
    details.set_text(&if clip.width > 0 {
        format!("{format} · {} × {} · {} fps", clip.width, clip.height, (clip.fps * 100.0).round() / 100.0)
    } else {
        "This video cannot be read.".to_string()
    });
    let transport = widgets::row(8);
    transport.pack_start(&play, false, false, 0);
    transport.pack_start(&seek, true, true, 0);
    transport.pack_start(&time, false, false, 0);
    class(&details, "playback-details");
    root.pack_start(&surface, true, true, 0);
    root.pack_start(&transport, false, false, 0);
    root.pack_start(&details, false, false, 0);

    let p = player.clone();
    play.connect_clicked(move |_| {
        if p.ended.get() || p.stream.borrow().is_none() {
            p.start(0.0);
            return;
        }
        let paused = !p.paused.get();
        p.paused.set(paused);
        if let Some(stream) = p.stream.borrow().as_ref() {
            system::interrupt(&stream.child, if paused { libc::SIGSTOP } else { libc::SIGCONT });
        }
    });
    let p = player.clone();
    seek.connect_change_value(move |_, _, value| {
        let at = p.clip.seconds * value.clamp(0.0, 10000.0) / 10000.0;
        let request = p.seeking.get().wrapping_add(1);
        p.seeking.set(request);
        let p = p.clone();
        glib::timeout_add_local_once(Duration::from_millis(140), move || {
            if p.seeking.get() == request {
                p.seeking.set(0);
                p.start(at);
            }
        });
        glib::Propagation::Proceed
    });
    let p = player.clone();
    let area = surface.clone();
    let timer = glib::timeout_add_local(Duration::from_millis(30), move || {
        let (frame, finished) = match p.stream.borrow().as_ref() {
            Some(s) => (s.latest.lock().unwrap().take(), s.frames.lock().unwrap().1),
            None => (None, false),
        };
        if let Some(frame) = frame {
            *p.picture.borrow_mut() = frame.surface().ok();
            area.queue_draw();
        }
        p.ended.set(finished);
        let position = if finished { p.clip.seconds } else { p.position() };
        time.set_text(&format!("{} / {}", timestamp(position), timestamp(p.clip.seconds)));
        if p.seeking.get() == 0 && p.clip.seconds > 0.0 {
            seek.set_value(position / p.clip.seconds * 10000.0);
        }
        let playing = !finished && !p.paused.get();
        face.set_text(if playing { "Pause" } else if finished { "Replay" } else { "Play" });
        if let Some(icon) = &face.icon {
            icon.set(if playing { "pause" } else { "play" });
        }
        glib::ControlFlow::Continue
    });
    let timer = RefCell::new(Some(timer));
    let p = player.clone();
    root.connect_destroy(move |_| {
        if let Some(timer) = timer.borrow_mut().take() {
            timer.remove();
        }
        p.stop();
    });
    if clip.width > 0 {
        player.start(0.0);
    }
    root
}
