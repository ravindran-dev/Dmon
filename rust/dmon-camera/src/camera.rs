//! Capture and recording. ffmpeg owns the device and the encoders; frames come
//! back over a pipe, and a recording is fed from the same frames so the preview
//! never stops.
use crate::imaging::{Image, random_hex};
use crate::system::{self, which};
use crate::v4l2::{self, Format};
use std::io::{BufRead, BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::mpsc::{SyncSender, sync_channel};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

pub enum Event {
    /// A new frame is waiting in [`Camera::frame`].
    Frame(u64),
    Ended(u64, String),
    Level(i32),
    VideoDone(Result<PathBuf, String>),
}

pub type Sender = glib::Sender<Event>;
type Shared<T> = Arc<Mutex<T>>;

#[derive(Clone)]
pub struct Encoding {
    pub label: String,
    pub suffix: &'static str,
    video: &'static str,
    audio: &'static str,
}

pub struct Recording {
    pub target: PathBuf,
    pub encoding: Encoding,
    pub microphone: Option<String>,
    pub muted: bool,
    pub quality: usize,
    pub kilobits: i64,
    pub fps: f64,
    pub hardware: bool,
}

struct Segment {
    child: Child,
    writer: JoinHandle<()>,
    started: Instant,
}

struct Video {
    options: Recording,
    segments: Vec<PathBuf>,
    active: Option<Segment>,
    closing: Vec<JoinHandle<bool>>,
    elapsed: Duration,
    stopping: bool,
    failure: String,
    size: (usize, usize),
}

pub struct Camera {
    events: Sender,
    pub devices: Vec<(String, String)>,
    pub selected: Option<String>,
    pub formats: Vec<Format>,
    /// `None` means the camera's default.
    pub chosen: Option<Format>,
    process: Option<Child>,
    generation: u64,
    latest: Shared<Option<Arc<Image>>>,
    tap: Shared<Option<SyncSender<Arc<Image>>>>,
    pub frame: Option<Arc<Image>>,
    pub requested: bool,
    started: Instant,
    last_frame: Instant,
    video: Option<Video>,
    meter: Option<Child>,
}

/// An ffmpeg lavfi description that stands in for a webcam, for tests.
fn test_feed() -> Option<String> {
    std::env::var("DMON_CAMERA_FEED").ok().filter(|f| !f.is_empty())
}

pub fn devices() -> Vec<(String, String)> {
    match test_feed() {
        Some(_) => vec![("test:".into(), "Test feed".into())],
        None => v4l2::devices(),
    }
}

impl Camera {
    pub fn new(events: Sender) -> Camera {
        Camera {
            events,
            devices: Vec::new(),
            selected: None,
            formats: Vec::new(),
            chosen: None,
            process: None,
            generation: 0,
            latest: Default::default(),
            tap: Default::default(),
            frame: None,
            requested: false,
            started: Instant::now(),
            last_frame: Instant::now(),
            video: None,
            meter: None,
        }
    }

    pub fn active(&self) -> bool {
        self.process.is_some()
    }

    pub fn ready(&self) -> bool {
        self.active() && self.frame.is_some()
    }

    pub fn name(&self) -> String {
        let found = self.devices.iter().find(|d| Some(&d.0) == self.selected.as_ref());
        found.map(|d| d.1.clone()).unwrap_or_default()
    }

    pub fn select(&mut self, node: &str) -> Result<(), String> {
        if self.video_busy() {
            return Ok(());
        }
        let same = self.selected.as_deref() == Some(node);
        let restart = self.requested && !same;
        if !same {
            self.enable(false)?;
            self.chosen = None;
        }
        self.selected = Some(node.to_string());
        self.formats = if test_feed().is_some() {
            vec![Format { width: 1280, height: 720, fps: 30.0, mjpeg: true }]
        } else {
            v4l2::formats(node)
        };
        if restart { self.enable(true) } else { Ok(()) }
    }

    pub fn select_format(&mut self, format: Option<Format>) -> Result<(), String> {
        if self.video_busy() || self.chosen == format {
            return Ok(());
        }
        let restart = self.requested;
        self.enable(false)?;
        self.chosen = format;
        if restart { self.enable(true) } else { Ok(()) }
    }

    /// The format a stream opened now would use.
    pub fn format(&self) -> Option<Format> {
        // the default is the largest that still moves smoothly
        self.chosen.clone().or_else(|| {
            self.formats.iter().find(|f| f.fps >= 23.0).or_else(|| self.formats.first()).cloned()
        })
    }

    pub fn enable(&mut self, on: bool) -> Result<(), String> {
        self.requested = on;
        if !on {
            if self.video_busy() {
                self.stop_recording();
            }
            self.close();
            return Ok(());
        }
        if self.process.is_some() {
            return Ok(());
        }
        let result = self.open();
        if result.is_err() {
            self.requested = false;
        }
        result
    }

    fn close(&mut self) {
        self.generation += 1;
        if let Some(mut child) = self.process.take() {
            let _ = child.kill();
            let _ = child.wait();
        }
        self.frame = None;
        self.latest.lock().unwrap().take();
    }

    fn open(&mut self) -> Result<(), String> {
        let node = self
            .selected
            .clone()
            .ok_or("No compatible camera found. Connect a webcam and try again.")?;
        let ffmpeg = which("ffmpeg").ok_or("Install FFmpeg to use the camera.")?;
        let format = self.format().ok_or("This camera offers no usable picture format.")?;
        let size = format!("{}x{}", format.width, format.height);
        let mut command = Command::new(ffmpeg);
        command.args(["-hide_banner", "-loglevel", "error", "-nostdin"]);
        match test_feed() {
            Some(feed) => {
                command.args(["-re", "-f", "lavfi", "-i", &feed]);
            }
            None => {
                command.args(["-fflags", "nobuffer", "-f", "v4l2"]);
                if format.mjpeg {
                    command.args(["-input_format", "mjpeg"]);
                }
                if format.fps > 0.0 {
                    command.args(["-framerate", &format.fps.to_string()]);
                }
                command.args(["-video_size", &size, "-i", &node]);
            }
        }
        command.args(["-an", "-vf", &format!("scale={}:{}", format.width, format.height), "-f", "rawvideo", "-pix_fmt", "bgra", "pipe:1"]);
        let mut child = command
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|e| format!("Camera access failed: {e}"))?;
        let mut picture = child.stdout.take().ok_or("Camera access failed.")?;
        let errors = child.stderr.take().ok_or("Camera access failed.")?;
        self.generation += 1;
        let generation = self.generation;
        let (events, latest, tap) = (self.events.clone(), self.latest.clone(), self.tap.clone());
        let (width, height) = (format.width as usize, format.height as usize);
        std::thread::spawn(move || {
            let last = Arc::new(Mutex::new(String::new()));
            let collect = last.clone();
            let log = std::thread::spawn(move || {
                for line in BufReader::new(errors).lines().map_while(Result::ok) {
                    *collect.lock().unwrap() = line;
                }
            });
            loop {
                let mut data = vec![0; width * height * 4];
                if picture.read_exact(&mut data).is_err() {
                    break;
                }
                let image = Arc::new(Image::from_bgra(width, height, data));
                if let Some(recorder) = tap.lock().unwrap().as_ref() {
                    // a slow encoder drops frames rather than stalling the preview
                    let _ = recorder.try_send(image.clone());
                }
                // wake the interface only when it has taken the previous frame
                if latest.lock().unwrap().replace(image).is_none() && events.send(Event::Frame(generation)).is_err() {
                    break;
                }
            }
            let _ = log.join();
            let message = last.lock().unwrap().clone();
            let _ = events.send(Event::Ended(generation, message));
        });
        self.process = Some(child);
        self.started = Instant::now();
        self.last_frame = Instant::now();
        Ok(())
    }

    /// Take the newest frame. `Some(true)` when it is the stream's first.
    pub fn receive(&mut self, generation: u64) -> Option<bool> {
        let image = self.latest.lock().unwrap().take()?;
        if generation != self.generation || self.process.is_none() {
            return None;
        }
        let first = self.frame.is_none();
        self.frame = Some(image);
        self.last_frame = Instant::now();
        Some(first)
    }

    /// The stream stopped by itself: returns the reason if it is the current one.
    pub fn ended(&mut self, generation: u64, message: &str) -> Option<String> {
        if generation != self.generation || self.process.is_none() {
            return None;
        }
        let reason = if message.contains("Permission denied") {
            "Camera permission was denied.".to_string()
        } else if message.contains("busy") {
            "The camera is in use by another application.".to_string()
        } else if message.contains("No such") {
            "The selected camera disconnected.".to_string()
        } else {
            "Camera access failed.".to_string()
        };
        if let Some(video) = self.video.as_mut() {
            video.failure = reason.clone();
        }
        self.enable(false).ok();
        Some(reason)
    }

    /// Periodic checks: a silent camera, and a disk filling under a recording.
    pub fn tick(&mut self) -> Option<String> {
        if self.process.is_some() && self.frame.is_none() && self.started.elapsed() > Duration::from_secs(10) {
            self.enable(false).ok();
            return Some("No frames received. Check camera access or select a different format.".into());
        }
        if self.video.as_ref().is_some_and(|v| !v.stopping && system::disk(&v.options.target).is_none_or(|d| d.0 < 8 << 20)) {
            if let Some(video) = self.video.as_mut() {
                video.failure = "Recording stopped because storage is nearly full.".into();
            }
            self.stop_recording();
        }
        let dead = self.video.as_mut().and_then(|v| v.active.as_mut()).is_some_and(|s| !matches!(s.child.try_wait(), Ok(None)));
        if dead {
            if let Some(video) = self.video.as_mut() {
                video.failure = "Recording failed.".into();
            }
            self.stop_recording();
        }
        None
    }

    // ---- recording

    pub fn video_busy(&self) -> bool {
        self.video.is_some()
    }

    pub fn recording(&self) -> bool {
        self.video.as_ref().is_some_and(|v| !v.stopping)
    }

    pub fn paused(&self) -> bool {
        self.video.as_ref().is_some_and(|v| !v.stopping && v.active.is_none())
    }

    pub fn duration(&self) -> Duration {
        self.video.as_ref().map_or(Duration::ZERO, |v| {
            v.elapsed + v.active.as_ref().map_or(Duration::ZERO, |s| s.started.elapsed())
        })
    }

    pub fn record(&mut self, options: Recording) -> Result<(), String> {
        let Some(frame) = self.frame.clone().filter(|_| !self.video_busy()) else { return Ok(()) };
        if system::disk(&options.target).is_none_or(|d| d.0 < 8 << 20) {
            return Err("Video destination is unavailable or low on space.".into());
        }
        let mut video = Video {
            options,
            segments: Vec::new(),
            active: None,
            closing: Vec::new(),
            elapsed: Duration::ZERO,
            stopping: false,
            failure: String::new(),
            size: (frame.width, frame.height),
        };
        self.start_segment(&mut video)?;
        self.video = Some(video);
        self.start_meter();
        Ok(())
    }

    fn start_segment(&mut self, video: &mut Video) -> Result<(), String> {
        let ffmpeg = which("ffmpeg").ok_or("Install FFmpeg to record video.")?;
        let o = &video.options;
        let stem = o.target.file_stem().and_then(|s| s.to_str()).unwrap_or("video");
        let path = o.target.with_file_name(format!(".{stem}.recording.{}.{}", video.segments.len(), o.encoding.suffix));
        let fps = if o.fps > 0.0 { o.fps } else { self.format().map_or(30.0, |f| if f.fps > 0.0 { f.fps } else { 30.0 }) };
        let device = o.hardware.then(|| hardware_device(o.encoding.video)).flatten();
        let mut command = Command::new(ffmpeg);
        command.args(["-hide_banner", "-loglevel", "error", "-y"]);
        if let Some((node, _)) = &device {
            command.args(["-vaapi_device", node]);
        }
        command.args(["-use_wallclock_as_timestamps", "1", "-f", "rawvideo", "-pix_fmt", "bgra"]);
        command.args(["-s", &format!("{}x{}", video.size.0, video.size.1), "-i", "pipe:0"]);
        if let Some(microphone) = &o.microphone {
            command.args(["-f", "pulse", "-name", "Dmon Camera", "-i", microphone]);
        }
        let even = format!("fps={fps},scale=trunc(iw/2)*2:trunc(ih/2)*2");
        let crf = ["34", "29", "24", "21", "18"][o.quality.min(4)];
        match &device {
            Some((_, codec)) => {
                command.args(["-vf", &format!("{even},format=nv12,hwupload"), "-c:v", codec, "-qp", crf]);
            }
            None => {
                command.args(["-vf", &format!("{even},format=yuv420p"), "-c:v", o.encoding.video]);
                match o.encoding.video {
                    "libx264" | "libx265" => command.args(["-preset", "veryfast", "-crf", crf]),
                    "libvpx" | "libvpx-vp9" => command.args(["-deadline", "realtime", "-cpu-used", "6", "-crf", crf, "-b:v", "0"]),
                    "libsvtav1" => command.args(["-preset", "10", "-crf", crf]),
                    "libaom-av1" => command.args(["-usage", "realtime", "-cpu-used", "8", "-crf", crf]),
                    _ => command.args(["-q:v", ["12", "8", "5", "3", "2"][o.quality.min(4)]]),
                };
            }
        }
        if o.kilobits > 0 {
            command.args(["-b:v", &format!("{}k", o.kilobits)]);
        }
        if o.microphone.is_some() {
            command.args(["-c:a", o.encoding.audio, "-shortest"]);
        }
        command.arg(&path);
        let mut child = command
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|e| format!("Recording failed: {e}"))?;
        let mut pipe = child.stdin.take().ok_or("Recording failed.")?;
        let (tx, rx) = sync_channel::<Arc<Image>>(8);
        let writer = std::thread::spawn(move || {
            for frame in rx {
                if pipe.write_all(&frame.data).is_err() {
                    break;
                }
            }
        });
        *self.tap.lock().unwrap() = Some(tx);
        video.segments.push(path);
        if o.muted && o.microphone.is_some() {
            mute_process(child.id(), true);
        }
        video.active = Some(Segment { child, writer, started: Instant::now() });
        Ok(())
    }

    fn end_segment(&mut self, video: &mut Video) {
        self.tap.lock().unwrap().take();
        if let Some(segment) = video.active.take() {
            video.elapsed += segment.started.elapsed();
            video.closing.push(std::thread::spawn(move || finish_segment(segment)));
        }
    }

    pub fn toggle_pause(&mut self) {
        let Some(mut video) = self.video.take() else { return };
        if !video.stopping {
            if video.active.is_some() {
                self.stop_meter();
                self.end_segment(&mut video);
            } else if let Err(error) = self.start_segment(&mut video) {
                video.failure = error;
            }
        }
        let failed = !video.failure.is_empty();
        self.video = Some(video);
        if failed {
            self.stop_recording();
        } else {
            self.start_meter();
        }
    }

    pub fn mute(&mut self, muted: bool) {
        let Some(video) = self.video.as_mut() else { return };
        video.options.muted = muted;
        if let Some(segment) = video.active.as_ref().filter(|_| video.options.microphone.is_some()) {
            mute_process(segment.child.id(), muted);
        }
        if muted { self.stop_meter() } else { self.start_meter() }
    }

    pub fn stop_recording(&mut self) {
        self.stop_meter();
        let Some(mut video) = self.video.take() else { return };
        if video.stopping {
            self.video = Some(video);
            return;
        }
        video.stopping = true;
        self.end_segment(&mut video);
        let closing = std::mem::take(&mut video.closing);
        let (segments, target, failure) = (video.segments.clone(), video.options.target.clone(), video.failure.clone());
        let events = self.events.clone();
        std::thread::spawn(move || {
            for handle in closing {
                let _ = handle.join();
            }
            let _ = events.send(Event::VideoDone(assemble(&segments, &target, &failure)));
        });
        self.video = Some(video);
    }

    pub fn video_done(&mut self) {
        self.video = None;
    }

    fn start_meter(&mut self) {
        let Some(video) = self.video.as_ref().filter(|v| v.active.is_some() && !v.options.muted && !v.stopping) else { return };
        let (Some(microphone), Some(tool), true) = (video.options.microphone.clone(), which("parec"), self.meter.is_none()) else {
            return;
        };
        let Ok(mut child) = Command::new(tool)
            .args(["--format=s16le", "--rate=8000", "--channels=1", "--latency-msec=60", &format!("--device={microphone}")])
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
        else {
            return;
        };
        if let Some(mut samples) = child.stdout.take() {
            let events = self.events.clone();
            std::thread::spawn(move || {
                let mut block = [0u8; 1600];
                while samples.read_exact(&mut block).is_ok() {
                    let peak = block.chunks_exact(2).map(|s| i16::from_le_bytes([s[0], s[1]]).unsigned_abs()).max().unwrap_or(0);
                    let decibels = 20.0 * (peak as f64 / 32768.0).max(0.001).log10();
                    let level = ((decibels + 60.0) * 100.0 / 60.0).round().clamp(0.0, 100.0) as i32;
                    if events.send(Event::Level(level)).is_err() {
                        break;
                    }
                }
            });
        }
        self.meter = Some(child);
    }

    fn stop_meter(&mut self) {
        if let Some(mut child) = self.meter.take() {
            let _ = child.kill();
            let _ = child.wait();
            let _ = self.events.send(Event::Level(0));
        }
    }
}

impl Drop for Camera {
    fn drop(&mut self) {
        self.stop_meter();
        self.tap.lock().unwrap().take();
        if let Some(segment) = self.video.as_mut().and_then(|v| v.active.take()) {
            finish_segment(segment);
        }
        self.close();
    }
}

/// How long an encoder may take to finish a clip.
const FINISH_LIMIT: Duration = Duration::from_secs(20);

/// Close the encoder's input and wait for it to write the container.
fn finish_segment(mut segment: Segment) -> bool {
    // An encoder that stopped reading would keep the writer waiting for ever:
    // the kill below then frees it.
    let begun = Instant::now();
    while !segment.writer.is_finished() && begun.elapsed() < FINISH_LIMIT {
        std::thread::sleep(Duration::from_millis(10));
    }
    if !segment.writer.is_finished() {
        let _ = segment.child.kill();
        let _ = segment.child.wait();
        return false;
    }
    let start = Instant::now();
    let mut interrupted = false;
    loop {
        match segment.child.try_wait() {
            Ok(Some(status)) => return status.success() || interrupted,
            Ok(None) if start.elapsed() < FINISH_LIMIT => {
                // a live microphone keeps ffmpeg waiting for more
                if !interrupted && start.elapsed() > Duration::from_millis(1500) {
                    system::interrupt(&segment.child, libc::SIGINT);
                    interrupted = true;
                }
                std::thread::sleep(Duration::from_millis(30));
            }
            _ => {
                let _ = segment.child.kill();
                let _ = segment.child.wait();
                return false;
            }
        }
    }
}

/// Join the pieces left by pausing and give the result its final name.
fn assemble(segments: &[PathBuf], target: &Path, failure: &str) -> Result<PathBuf, String> {
    let written: Vec<&PathBuf> = segments.iter().filter(|p| p.metadata().is_ok_and(|m| m.len() > 0)).collect();
    if !failure.is_empty() || written.is_empty() {
        let mut message = if failure.is_empty() { "Could not finalize the video.".to_string() } else { failure.to_string() };
        if let Some(partial) = written.first() {
            message += &format!(" Partial recording kept at {}", partial.display());
        }
        return Err(message);
    }
    let joined = if written.len() == 1 {
        written[0].clone()
    } else {
        let list = target.with_file_name(format!(".dmon-concat-{}.txt", random_hex(6)));
        let lines: String = written.iter().map(|p| format!("file '{}'\n", p.display().to_string().replace('\'', "'\\''"))).collect();
        let extension = target.extension().and_then(|e| e.to_str()).unwrap_or("mp4");
        let joined = target.with_file_name(format!(".dmon-joined-{}.{extension}", random_hex(6)));
        let done = std::fs::write(&list, lines).is_ok()
            && which("ffmpeg").is_some_and(|ffmpeg| {
                system::output(
                    Command::new(ffmpeg).args(["-v", "error", "-f", "concat", "-safe", "0", "-i"]).arg(&list).args(["-c", "copy"]).arg(&joined),
                    Duration::from_secs(120),
                )
                .is_some()
            });
        let _ = std::fs::remove_file(list);
        if !done {
            return Err(format!("Could not finalize the video. The pieces are kept beside {}", target.display()));
        }
        for piece in &written {
            let _ = std::fs::remove_file(piece);
        }
        joined
    };
    if target.exists() || std::fs::rename(&joined, target).is_err() {
        return Err(format!("Could not finalize the video. Partial recording kept at {}", joined.display()));
    }
    Ok(target.to_path_buf())
}

/// Mute ffmpeg's own record stream, leaving the microphone itself alone.
fn mute_process(pid: u32, muted: bool) {
    std::thread::spawn(move || {
        let Some(pactl) = which("pactl") else { return };
        for _ in 0..30 {
            let listing = system::output(Command::new(&pactl).args(["-f", "json", "list", "source-outputs"]), Duration::from_secs(2));
            let streams: serde_json::Value = listing.and_then(|d| serde_json::from_slice(&d).ok()).unwrap_or_default();
            let index = streams.as_array().into_iter().flatten().find_map(|s| {
                (s["properties"]["application.process.id"].as_str() == Some(&pid.to_string())).then(|| s["index"].as_u64()).flatten()
            });
            if let Some(index) = index {
                system::output(
                    Command::new(&pactl).args(["set-source-output-mute", &index.to_string(), if muted { "1" } else { "0" }]),
                    Duration::from_secs(2),
                );
                return;
            }
            std::thread::sleep(Duration::from_millis(100));
        }
    });
}

/// (source name, description) of every microphone, and the default one.
pub fn microphones() -> (Vec<(String, String)>, String) {
    let Some(pactl) = which("pactl") else { return Default::default() };
    let run = |args: &[&str]| system::output(Command::new(&pactl).args(args), Duration::from_secs(2));
    let sources: serde_json::Value = run(&["-f", "json", "list", "sources"]).and_then(|d| serde_json::from_slice(&d).ok()).unwrap_or_default();
    let found = sources
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|s| {
            let name = s["name"].as_str()?;
            (!name.ends_with(".monitor")).then(|| (name.to_string(), s["description"].as_str().unwrap_or(name).to_string()))
        })
        .collect();
    let default = run(&["get-default-source"]).map(|d| String::from_utf8_lossy(&d).trim().to_string()).unwrap_or_default();
    (found, default)
}

/// The containers and codecs this ffmpeg can write.
pub fn encodings() -> Vec<Encoding> {
    let listing = which("ffmpeg")
        .and_then(|f| system::output(Command::new(f).args(["-hide_banner", "-encoders"]), Duration::from_secs(5)))
        .map(|d| String::from_utf8_lossy(&d).into_owned())
        .unwrap_or_default();
    let has = |name: &str| listing.lines().any(|l| l.split_whitespace().nth(1) == Some(name));
    const CODECS: [(&str, &[&str]); 6] = [
        ("H.264", &["libx264"]),
        ("H.265", &["libx265"]),
        ("VP9", &["libvpx-vp9"]),
        ("AV1", &["libsvtav1", "libaom-av1"]),
        ("VP8", &["libvpx"]),
        ("MPEG-4", &["mpeg4"]),
    ];
    let mut found = Vec::new();
    for (suffix, allowed) in [
        ("mp4", &["H.264", "H.265", "VP9", "AV1", "MPEG-4"][..]),
        ("mkv", &["H.264", "H.265", "VP9", "AV1", "VP8", "MPEG-4"][..]),
        ("webm", &["VP9", "AV1", "VP8"][..]),
    ] {
        let audio = if suffix == "webm" { "libopus" } else { "aac" };
        for (codec, encoders) in CODECS.iter().filter(|c| allowed.contains(&c.0)) {
            if let Some(video) = encoders.iter().copied().find(|e| has(e)) {
                found.push(Encoding { label: format!("{} · {codec}", suffix.to_uppercase()), suffix, video, audio });
            }
        }
    }
    found
}

/// A render node that can really encode this codec with VA-API.
fn hardware_device(software: &str) -> Option<(String, &'static str)> {
    let codec = match software {
        "libx264" => "h264_vaapi",
        "libx265" => "hevc_vaapi",
        _ => return None,
    };
    let ffmpeg = which("ffmpeg")?;
    ["/dev/dri/renderD128", "/dev/dri/renderD129"].into_iter().filter(|n| Path::new(n).exists()).find_map(|node| {
        system::output(
            Command::new(&ffmpeg).args([
                "-v", "error", "-vaapi_device", node, "-f", "lavfi", "-i", "color=s=320x240:d=0.1",
                "-vf", "format=nv12,hwupload", "-c:v", codec, "-f", "null", "-",
            ]),
            Duration::from_secs(5),
        )
        .map(|_| (node.to_string(), codec))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Opens the real webcam and counts frames; nothing is saved. Run by hand:
    /// `cargo test --release real_webcam -- --ignored --nocapture`
    #[test]
    #[ignore = "turns the webcam on"]
    fn real_webcam_streams_every_offered_format() {
        let context = glib::MainContext::new();
        let _guard = context.acquire().unwrap();
        let (tx, rx) = glib::MainContext::channel(glib::Priority::DEFAULT);
        let camera = std::rc::Rc::new(std::cell::RefCell::new(Camera::new(tx)));
        let frames = std::rc::Rc::new(std::cell::Cell::new(0u32));
        let (c, f) = (camera.clone(), frames.clone());
        rx.attach(Some(&context), move |event| {
            match event {
                Event::Frame(g) => {
                    if c.borrow_mut().receive(g).is_some() {
                        f.set(f.get() + 1);
                    }
                }
                Event::Ended(_, reason) => println!("ended: {reason}"),
                _ => {}
            }
            glib::ControlFlow::Continue
        });
        let pump = |time: u64| {
            let end = Instant::now() + Duration::from_millis(time);
            while Instant::now() < end {
                context.iteration(false);
                std::thread::sleep(Duration::from_millis(2));
            }
        };
        let (node, name) = devices().into_iter().next().expect("a webcam");
        camera.borrow_mut().select(&node).unwrap();
        let formats = camera.borrow().formats.clone();
        println!("{name}: {} formats", formats.len());
        for format in std::iter::once(None).chain(formats.into_iter().map(Some)) {
            camera.borrow_mut().select_format(format.clone()).unwrap();
            camera.borrow_mut().enable(true).unwrap();
            pump(1500);
            frames.set(0);
            pump(1000);
            let size = camera.borrow().frame.as_ref().map(|i| (i.width, i.height));
            println!("{format:?}: {size:?}, {} frames/s", frames.get());
            assert!(frames.get() > 0, "no frames for {format:?}");
            camera.borrow_mut().enable(false).unwrap();
            pump(300);
        }
    }

    /// Drive a whole recording, with a pause, from the built-in test source.
    #[test]
    fn records_pauses_and_joins_a_clip() {
        // SAFETY: no other test reads this variable while it is being set.
        unsafe { std::env::set_var("DMON_CAMERA_FEED", "testsrc2=size=1280x720:rate=30") };
        let context = glib::MainContext::new();
        let _guard = context.acquire().unwrap();
        let (tx, rx) = glib::MainContext::channel(glib::Priority::DEFAULT);
        let camera = std::rc::Rc::new(std::cell::RefCell::new(Camera::new(tx)));
        let done = std::rc::Rc::new(std::cell::RefCell::new(None));
        let frames = std::rc::Rc::new(std::cell::Cell::new(0));
        let (c, d, f) = (camera.clone(), done.clone(), frames.clone());
        rx.attach(Some(&context), move |event| {
            match event {
                Event::Frame(g) => {
                    if c.borrow_mut().receive(g).is_some() {
                        f.set(f.get() + 1);
                    }
                }
                Event::VideoDone(result) => {
                    c.borrow_mut().video_done();
                    *d.borrow_mut() = Some(result);
                }
                _ => {}
            }
            glib::ControlFlow::Continue
        });
        let pump = |time: u64| {
            let end = Instant::now() + Duration::from_millis(time);
            while Instant::now() < end {
                context.iteration(false);
                std::thread::sleep(Duration::from_millis(5));
            }
        };
        let folder = std::env::temp_dir().join(format!("dmon-camera-rec-{}", random_hex(4)));
        std::fs::create_dir_all(&folder).unwrap();
        camera.borrow_mut().select("test:").unwrap();
        camera.borrow_mut().enable(true).unwrap();
        for _ in 0..150 {
            if camera.borrow().ready() && frames.get() > 5 {
                break;
            }
            pump(100);
        }
        assert!(camera.borrow().ready() && frames.get() > 5, "no frames");
        let encoding = encodings().into_iter().find(|e| e.label == "MP4 · H.264").expect("x264");
        camera
            .borrow_mut()
            .record(Recording {
                target: folder.join("clip.mp4"),
                encoding,
                microphone: None,
                muted: false,
                quality: 2,
                kilobits: 0,
                fps: 0.0,
                hardware: false,
            })
            .unwrap();
        pump(900);
        camera.borrow_mut().toggle_pause();
        assert!(camera.borrow().paused());
        pump(400);
        camera.borrow_mut().toggle_pause();
        pump(900);
        camera.borrow_mut().stop_recording();
        for _ in 0..100 {
            if done.borrow().is_some() {
                break;
            }
            pump(100);
        }
        let result = done.borrow_mut().take().expect("finished");
        let path = result.unwrap();
        let probe = system::output(
            Command::new("ffprobe").args(["-v", "error", "-show_entries", "format=duration", "-of", "default=nw=1:nk=1"]).arg(&path),
            Duration::from_secs(10),
        )
        .unwrap();
        let seconds: f64 = String::from_utf8_lossy(&probe).trim().parse().unwrap();
        assert!((1.2..3.0).contains(&seconds), "paused time must not be recorded: {seconds}");
        assert_eq!(std::fs::read_dir(&folder).unwrap().count(), 1, "segments cleaned up");
        camera.borrow_mut().enable(false).unwrap();
        assert!(!camera.borrow().active());
        let _ = std::fs::remove_dir_all(folder);
    }
}
