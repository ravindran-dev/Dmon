//! Screen recorder: a screen, an area or one window, with sound if wanted.
//!
//! `record start screen|area|window`, `record stop`, `record toggle`,
//! `record pause` (again to go on) and `record bar` for the running time on the bar. The pictures go to ffmpeg, which
//! writes a file that is still good after a crash; it becomes an MP4 at the end.
//! A pause ends that file and going on starts another, so picture and sound stay
//! together; the parts are joined without encoding again.
use crate::capture::{Capture, Picture, Target, Transform};
use crate::{sway, util};
use gtk::gio::prelude::*;
use gtk::{gio, glib};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::cell::Cell;
use std::io::{self, Write};
use std::os::fd::AsRawFd;
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

static STOP: AtomicBool = AtomicBool::new(false);
static PAUSE: AtomicBool = AtomicBool::new(false);
const RATE: u64 = 30;
/// Recording ends by itself before the disk is full.
const ROOM: u64 = 500 << 20;

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Sound {
    pub system: bool,
    pub microphone: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Running {
    pid: i32,
    /// When the current part began, in milliseconds.
    started: u64,
    /// Length of the parts before it, in milliseconds.
    before: u64,
    pub paused: bool,
    pub what: String,
    pub sound: Sound,
    pub file: PathBuf,
}

impl Running {
    fn length(&self, now: u64) -> u64 {
        (self.before + if self.paused { 0 } else { now.saturating_sub(self.started) }) / 1000
    }

    /// Seconds in the video so far.
    pub fn elapsed(&self) -> u64 {
        self.length(now())
    }

    fn save(&self) -> Result<(), String> {
        util::write_atomic(&state_file(), json!(self).to_string().as_bytes()).map_err(|e| e.to_string())
    }
}

fn settings_file() -> PathBuf {
    util::config_home().join("dmon/recorder.json")
}

pub fn sound() -> Sound {
    std::fs::read_to_string(settings_file()).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default()
}

pub fn set_sound(sound: &Sound) -> io::Result<()> {
    util::write_atomic(&settings_file(), json!(sound).to_string().as_bytes())
}

fn state_file() -> PathBuf {
    util::runtime_dir().join("dmon-recording.json")
}

fn now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_millis() as u64)
}

/// The recording that is going on, if its program is really still there.
pub fn running() -> Option<Running> {
    let running: Running = serde_json::from_str(&std::fs::read_to_string(state_file()).ok()?).ok()?;
    let line = std::fs::read(format!("/proc/{}/cmdline", running.pid)).ok()?;
    let mut words = line.split(|b| *b == 0);
    let program = words.next().is_some_and(|w| w.ends_with(b"dmon-popups"));
    (program && words.next() == Some(b"record") && running.pid > 1).then_some(running)
}

fn signal(signal: libc::c_int) -> bool {
    let Some(running) = running() else { return false };
    // SAFETY: a plain signal to the recorder checked just above.
    unsafe { libc::kill(running.pid, signal) == 0 }
}

pub fn stop() -> bool {
    signal(libc::SIGTERM)
}

/// Pause the recording, or go on with it.
pub fn pause(on: bool) -> bool {
    signal(if on { libc::SIGUSR1 } else { libc::SIGUSR2 })
}

/// Recordings go to the user's video folder.
pub fn folder() -> PathBuf {
    glib::user_special_dir(glib::UserDirectory::Videos).unwrap_or_else(|| util::home().join("Videos")).join("Recordings")
}

pub fn clock(seconds: u64) -> String {
    let (h, m, s) = (seconds / 3600, seconds / 60 % 60, seconds % 60);
    if h > 0 { format!("{h}:{m:02}:{s:02}") } else { format!("{m:02}:{s:02}") }
}

/// Part of the picture in its own pixels: x, y, width, height.
type Part = (u32, u32, u32, u32);

struct Scene {
    target: Target,
    /// The wanted area and the screen's size, both in the desktop's units.
    area: Option<([f64; 4], (f64, f64))>,
}

fn number(value: &Value) -> f64 {
    value.as_f64().unwrap_or(0.0)
}

/// The screen an area lies on, and where on it. An area over two screens is cut.
fn locate(geometry: &str, outputs: &[Value]) -> Option<Scene> {
    let (at, size) = geometry.trim().split_once(' ')?;
    let ((x, y), (w, h)) = (at.split_once(',')?, size.split_once('x')?);
    let [x, y, w, h]: [f64; 4] = [x.parse().ok()?, y.parse().ok()?, w.parse().ok()?, h.parse().ok()?];
    outputs.iter().filter(|o| o["active"] == true).find_map(|output| {
        let r = &output["rect"];
        let (ox, oy, ow, oh) = (number(&r["x"]), number(&r["y"]), number(&r["width"]), number(&r["height"]));
        let (left, top) = (x - ox, y - oy);
        let inside = left >= 0.0 && top >= 0.0 && left < ow && top < oh;
        inside.then(|| Scene {
            target: Target::Screen(output["name"].as_str().unwrap_or_default().into()),
            area: Some(([left, top, w.min(ow - left), h.min(oh - top)], (ow, oh))),
        })
    })
}

fn scene(what: &str) -> Result<Option<Scene>, String> {
    match what {
        "screen" => {
            let outputs = sway::outputs();
            let output = outputs.iter().find(|o| o["focused"] == true).or_else(|| outputs.first()).ok_or("No screen found.")?;
            Ok(Some(Scene { target: Target::Screen(output["name"].as_str().unwrap_or_default().into()), area: None }))
        }
        "area" => {
            let out = Command::new("slurp").output().map_err(|_| "Choosing an area needs slurp.")?;
            if !out.status.success() {
                return Ok(None); // Escape
            }
            let geometry = String::from_utf8_lossy(&out.stdout).into_owned();
            locate(&geometry, &sway::outputs()).map(Some).ok_or_else(|| "That area is not on a screen.".into())
        }
        "window" => {
            let tree = sway::tree().ok_or("Sway does not answer.")?;
            let mut id = None;
            sway::walk(&tree, |node, _| {
                if node["focused"] == true {
                    id = node["foreign_toplevel_identifier"].as_str().map(str::to_string);
                }
            });
            Ok(Some(Scene { target: Target::Window(id.ok_or("Click the window first, then record it.")?), area: None }))
        }
        _ => Err("usage: dmon-popups record start screen|area|window".into()),
    }
}

/// The size after the screen's turn is taken into account.
fn upright(size: (u32, u32), turned: Transform) -> (u32, u32) {
    use Transform::{_90, _270, Flipped90, Flipped270};
    if matches!(turned, _90 | _270 | Flipped90 | Flipped270) { (size.1, size.0) } else { size }
}

fn turn(turned: Transform) -> &'static str {
    match turned {
        Transform::_90 => "transpose=clock,",
        Transform::_180 => "hflip,vflip,",
        Transform::_270 => "transpose=cclock,",
        Transform::Flipped => "hflip,",
        Transform::Flipped90 => "transpose=cclock_flip,",
        Transform::Flipped180 => "vflip,",
        Transform::Flipped270 => "transpose=clock_flip,",
        _ => "",
    }
}

/// Video needs even sizes: what is cut out of a picture of `size`.
fn part(size: (u32, u32), area: Option<([f64; 4], (f64, f64))>) -> Part {
    let (x, y, w, h) = match area {
        None => (0, 0, size.0, size.1),
        Some(([x, y, w, h], (sw, sh))) => {
            let (kx, ky) = (f64::from(size.0) / sw, f64::from(size.1) / sh);
            let (x, y) = (((x * kx) as u32).min(size.0 - 1), ((y * ky) as u32).min(size.1 - 1));
            (x, y, ((w * kx).round() as u32).min(size.0 - x), ((h * ky).round() as u32).min(size.1 - y))
        }
    };
    (x, y, w & !1, h & !1)
}

/// The graphics chip converts the colours as well.
const CHIP: &str = "hwupload,scale_vaapi=format=nv12:out_color_matrix=bt709:out_range=tv";

/// A graphics chip that encodes H.264. The NVIDIA card stays asleep.
fn encoder(pixels: &str) -> Option<PathBuf> {
    let mut nodes: Vec<PathBuf> = std::fs::read_dir("/dev/dri").ok()?.flatten().map(|e| e.path()).collect();
    nodes.sort();
    nodes.into_iter().find(|node| {
        let name = node.file_name().unwrap_or_default().to_string_lossy().into_owned();
        let vendor = std::fs::read_to_string(format!("/sys/class/drm/{name}/device/vendor")).unwrap_or_default();
        name.starts_with("renderD") && !vendor.is_empty() && vendor.trim() != "0x10de" && {
            let device = node.to_string_lossy();
            util::run(
                &["ffmpeg", "-v", "error", "-vaapi_device", &device, "-f", "lavfi", "-i", "color=s=640x480:d=0.1", "-vf",
                    &format!("format={pixels},{CHIP}"), "-c:v", "h264_vaapi", "-f", "null", "-"],
                Duration::from_secs(5),
            )
            .0
        }
    })
}

struct Film {
    size: (u32, u32),
    red_first: bool,
    turned: Transform,
    part: Part,
}

impl Film {
    fn pixels(&self) -> &'static str {
        if self.red_first { "rgb0" } else { "bgr0" }
    }
}

fn arguments(film: &Film, sound: &Sound, encoder: Option<&Path>, file: &Path) -> Vec<String> {
    let mut args: Vec<String> = ["-v", "error", "-nostdin", "-y"].map(Into::into).into();
    let mut add = |words: &[&str]| args.extend(words.iter().map(|w| w.to_string()));
    if let Some(device) = encoder {
        add(&["-vaapi_device", &device.to_string_lossy()]);
    }
    let sources: Vec<&str> = [(sound.system, "@DEFAULT_MONITOR@"), (sound.microphone, "@DEFAULT_SOURCE@")].iter().filter(|s| s.0).map(|s| s.1).collect();
    add(&["-f", "rawvideo", "-pixel_format", film.pixels(), "-video_size", &format!("{}x{}", film.size.0, film.size.1)]);
    add(&["-framerate", &RATE.to_string(), "-i", "pipe:0"]);
    for source in &sources {
        // the format is known: looking at it first would cost the first second of
        // the recording, again after every pause; 3840 bytes are 20 ms
        add(&["-f", "pulse", "-probesize", "32", "-analyzeduration", "0", "-fragment_size", "3840", "-i", source]);
    }
    let (x, y, w, h) = film.part;
    let cut = format!("{}crop={w}:{h}:{x}:{y}", turn(film.turned));
    // colours as players expect them for HD video
    let look = if encoder.is_some() { CHIP } else { "scale=out_color_matrix=bt709:out_range=tv,format=yuv420p" };
    let mut graph = format!("[0:v]{cut},{look}[v]");
    match sources.len() {
        0 => {}
        1 => graph += ";[1:a]aresample=async=1[a]",
        _ => graph += ";[1:a][2:a]amix=inputs=2:duration=longest:normalize=0,aresample=async=1[a]",
    }
    add(&["-filter_complex", &graph, "-map", "[v]"]);
    match encoder {
        Some(_) => add(&["-c:v", "h264_vaapi", "-qp", "22"]),
        None => add(&["-c:v", "libx264", "-preset", "veryfast", "-crf", "21"]),
    }
    add(&["-colorspace", "bt709", "-color_primaries", "bt709", "-color_trc", "bt709", "-color_range", "tv", "-g", "60"]);
    if !sources.is_empty() {
        add(&["-map", "[a]", "-c:a", "aac", "-b:a", "160k", "-shortest"]);
    }
    add(&["-f", "matroska", &file.to_string_lossy()]);
    args
}

/// Copy a picture into the film's fixed size; a window may have been resized.
fn place(canvas: &mut [u8], size: (u32, u32), picture: &Picture) {
    let (from, to) = (picture.size.0 as usize * 4, size.0 as usize * 4);
    if picture.size == size {
        return canvas.copy_from_slice(picture.data);
    }
    canvas.fill(0);
    let width = from.min(to);
    for (line, source) in canvas.chunks_exact_mut(to).zip(picture.data.chunks_exact(from)) {
        line[..width].copy_from_slice(&source[..width]);
    }
}

fn free(path: &Path) -> u64 {
    let info = gio::File::for_path(path).query_filesystem_info("filesystem::free", gio::Cancellable::NONE);
    info.map_or(u64::MAX, |i| i.attribute_uint64("filesystem::free"))
}

extern "C" fn end(_: libc::c_int) {
    STOP.store(true, Ordering::Relaxed);
}

extern "C" fn hold(signal: libc::c_int) {
    PAUSE.store(signal == libc::SIGUSR1, Ordering::Relaxed);
}

/// Removes the state when the recorder ends, however it ends.
struct State;

impl Drop for State {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(state_file());
    }
}

/// One stretch of the recording between two pauses.
struct Stretch {
    file: PathBuf,
    child: Child,
    pipe: ChildStdin,
    begun: Instant,
    frames: u64,
}

impl Stretch {
    fn begin(film: &Film, sound: &Sound, encoder: Option<&Path>, file: PathBuf) -> Result<Self, String> {
        // SIGTERM for the recorder must let ffmpeg finish: it ends with its input
        let mut child = Command::new("ffmpeg")
            .args(arguments(film, sound, encoder, &file))
            .process_group(0)
            .stdin(Stdio::piped())
            .spawn()
            .map_err(|_| "Recording needs ffmpeg.")?;
        let pipe = child.stdin.take().ok_or("Recording could not start.")?;
        // SAFETY: only asks for a larger buffer on our own pipe.
        unsafe { libc::fcntl(pipe.as_raw_fd(), libc::F_SETPIPE_SZ, 1 << 20) };
        Ok(Self { file, child, pipe, begun: Instant::now(), frames: 0 })
    }

    fn length(&self) -> u64 {
        self.frames * 1000 / RATE
    }

    /// The file if it holds anything, and whether ffmpeg was content.
    fn finish(self) -> (Option<PathBuf>, bool) {
        let Self { file, mut child, pipe, frames, .. } = self;
        drop(pipe);
        let end = Instant::now() + Duration::from_secs(20);
        let good = loop {
            match child.try_wait() {
                Ok(Some(status)) => break status.success(),
                Ok(None) if Instant::now() < end => std::thread::sleep(Duration::from_millis(20)),
                _ => {
                    let _ = child.kill();
                    let _ = child.wait();
                    break false;
                }
            }
        };
        if frames == 0 || !file.metadata().is_ok_and(|m| m.len() > 0) {
            let _ = std::fs::remove_file(&file);
            return (None, good);
        }
        (Some(file), good)
    }
}

/// The list ffmpeg joins; a quote in a name is closed, escaped and opened again.
fn list(parts: &[PathBuf]) -> String {
    parts.iter().map(|p| format!("file '{}'\n", p.to_string_lossy().replace('\'', "'\\''"))).collect()
}

/// One MP4 from all parts: no new encoding, only the container browsers and phones like.
fn join(parts: &[PathBuf], target: &Path) -> bool {
    let to = target.to_string_lossy();
    let wait = Duration::from_secs(300);
    if let [only] = parts {
        return util::run(&["ffmpeg", "-v", "error", "-nostdin", "-y", "-i", &only.to_string_lossy(), "-c", "copy", "-movflags", "+faststart", &to], wait).0;
    }
    let file = util::runtime_dir().join("dmon-recording-parts.txt");
    if util::write_atomic(&file, list(parts).as_bytes()).is_err() {
        return false;
    }
    let (good, _) = util::run(&["ffmpeg", "-v", "error", "-nostdin", "-y", "-f", "concat", "-safe", "0", "-i", &file.to_string_lossy(),
        "-c", "copy", "-movflags", "+faststart", &to], wait);
    let _ = std::fs::remove_file(&file);
    good
}

/// Records until told to stop. The finished file and why it ended early, if so.
fn record(scene: &Scene, what: &str, sound: &Sound) -> Result<(PathBuf, Option<String>), String> {
    let text = |e: io::Error| e.to_string();
    let mut capture = Capture::connect().map_err(text)?;
    let mut stream = capture.stream(&scene.target, true).map_err(text)?;
    let first = stream.next(Duration::from_secs(3)).map_err(text)?.ok_or("The screen gave no picture.")?;
    let whole = upright(first.size, first.turned);
    let film = Film { size: first.size, red_first: first.red_first, turned: first.turned, part: part(whole, scene.area) };
    if film.part.2 < 16 || film.part.3 < 16 {
        return Err("That area is too small to record.".into());
    }
    let mut canvas = vec![0; first.data.len()];
    place(&mut canvas, film.size, &first);

    let folder = folder();
    std::fs::create_dir_all(&folder).map_err(text)?;
    if free(&folder) < 2 * ROOM {
        return Err("The disk is almost full.".into());
    }
    let stamp = glib::DateTime::now_local().and_then(|t| t.format("%F %H-%M-%S")).map_err(|e| e.to_string())?;
    let target = folder.join(format!("Recording {stamp}.mp4"));
    let raw = target.with_extension("mkv");
    let encoder = encoder(film.pixels());
    let begin = |number: usize| {
        let file = if number == 1 { raw.clone() } else { folder.join(format!("Recording {stamp} part {number}.mkv")) };
        Stretch::begin(&film, sound, encoder.as_deref(), file)
    };
    let mut part = Some(begin(1)?);
    let _state = State;
    let mut running = Running { pid: std::process::id() as i32, started: now(), before: 0, paused: false, what: what.into(), sound: sound.clone(), file: target.clone() };
    running.save()?;

    let (mut why, mut parts, mut written, mut count) = (None, Vec::new(), true, 1);
    while !STOP.load(Ordering::Relaxed) && why.is_none() {
        if PAUSE.load(Ordering::Relaxed) {
            if let Some(done) = part.take() {
                running.before += done.length();
                running.paused = true;
                running.save()?;
                let (file, good) = done.finish();
                parts.extend(file);
                written &= good;
            }
            // keep looking, so that going on starts with the present picture
            match stream.next(Duration::from_millis(100)) {
                Ok(Some(picture)) => {
                    place(&mut canvas, film.size, &picture);
                    std::thread::sleep(Duration::from_millis(100));
                }
                Ok(None) => {}
                Err(error) => why = Some(error.to_string()),
            }
            continue;
        }
        let now_recording = match &mut part {
            Some(part) => part,
            None => {
                count += 1;
                match begin(count) {
                    Ok(next) => {
                        running.started = now();
                        running.paused = false;
                        running.save()?;
                        part.insert(next)
                    }
                    Err(error) => {
                        why = Some(error);
                        break;
                    }
                }
            }
        };
        if now_recording.pipe.write_all(&canvas).is_err() {
            why = Some("The video could not be written.".to_string());
            break;
        }
        now_recording.frames += 1;
        let frame = now_recording.frames;
        let due = now_recording.begun + Duration::from_millis(frame * 1000 / RATE);
        if frame % (RATE * 5) == 0 && free(&folder) < ROOM {
            why = Some("The disk is almost full.".into());
            break;
        }
        // The newest picture of this frame's time, if anything moved. Looks at
        // least once: with sound ffmpeg sets the pace, and we may always be late.
        loop {
            let left = due.saturating_duration_since(Instant::now());
            match stream.next(left) {
                Ok(Some(picture)) => place(&mut canvas, film.size, &picture),
                Ok(None) => {}
                Err(error) => {
                    why = Some(error.to_string());
                    break;
                }
            }
            if left.is_zero() {
                break;
            }
        }
    }
    if let Some(last) = part.take() {
        let (file, good) = last.finish();
        parts.extend(file);
        written &= good;
    }
    if parts.is_empty() {
        return Err(why.unwrap_or_else(|| "Nothing was recorded.".into()));
    }
    if !join(&parts, &target) {
        let _ = std::fs::remove_file(&target);
        let kept = if parts.len() == 1 { "It was kept as an MKV file.".into() } else { format!("It was kept as {} MKV files.", parts.len()) };
        return Ok((parts.swap_remove(0), Some(kept)));
    }
    for part in &parts {
        let _ = std::fs::remove_file(part);
    }
    if !written && why.is_none() {
        why = Some("The end may be missing.".into());
    }
    Ok((target, why))
}

fn notify(title: &str, detail: &str, file: Option<&Path>) {
    let mut command = Command::new("notify-send");
    command.args(["-a", "Dmon Recorder", "-i", "camera-video-symbolic", "-t", "10000"]);
    if file.is_some() {
        command.args(["-A", "default=Play", "-A", "folder=Show in Files"]);
    }
    // it waits for the click
    let Ok(out) = command.args(["--", title, detail]).output() else { return };
    let Some(file) = file else { return };
    let place = file.parent().unwrap_or(file);
    match String::from_utf8_lossy(&out.stdout).trim() {
        "default" => util::spawn_detached(Command::new("xdg-open").arg(file)),
        "folder" => util::spawn_detached(Command::new("xdg-open").arg(place)),
        _ => {}
    }
}

fn start(what: &str) -> i32 {
    // held until this process ends: one recording at a time
    let Some(lock) = util::single_instance(&util::runtime_dir().join("dmon-recording.lock")) else {
        eprintln!("a recording is already running");
        return 1;
    };
    for signal in [libc::SIGTERM, libc::SIGINT, libc::SIGHUP] {
        // SAFETY: the handler only sets an atomic flag.
        unsafe { libc::signal(signal, end as *const () as libc::sighandler_t) };
    }
    for signal in [libc::SIGUSR1, libc::SIGUSR2] {
        // SAFETY: as above.
        unsafe { libc::signal(signal, hold as *const () as libc::sighandler_t) };
    }
    let scene = match scene(what) {
        Ok(Some(scene)) => scene,
        Ok(None) => return 0,
        Err(why) => {
            notify("Recording did not start", &why, None);
            return 1;
        }
    };
    let result = record(&scene, what, &sound());
    drop(lock); // the next recording need not wait for the notification
    match result {
        Ok((file, why)) => {
            println!("{}", file.display());
            let name = file.file_name().unwrap_or_default().to_string_lossy().into_owned();
            let detail = why.map_or(name.clone(), |why| format!("{name}\n{why}"));
            notify("Recording saved", &detail, Some(&file));
            0
        }
        Err(why) => {
            eprintln!("{why}");
            notify("Recording failed", &why, None);
            1
        }
    }
}

fn bar_text(running: Option<&Running>, now: u64, dot: &str) -> Value {
    let Some(r) = running else { return json!({"text": "", "class": "off"}) };
    let seconds = r.length(now);
    let time = clock(seconds);
    if r.paused {
        return json!({"text": format!("<span color='{dot}'>\u{F03E4}</span> {time}"), "class": "paused", "tooltip": "Recording paused\nLeft click: open\nRight click: go on"});
    }
    // it blinks with the seconds
    let light = if seconds.is_multiple_of(2) { "100%" } else { "25%" };
    json!({"text": format!("<span color='{dot}' alpha='{light}'>●</span> {time}"), "class": "on", "tooltip": "Recording the screen\nLeft click: pause or end\nRight click: pause"})
}

/// The theme's red.
fn dot() -> String {
    crate::theme::tokens().remove("error").unwrap_or_else(|| "red".into())
}

fn bar() -> i32 {
    let ticking = Rc::new(Cell::new(false));
    let update = move || {
        let current = running();
        util::emit(&bar_text(current.as_ref(), now(), &dot()));
        if current.is_none() || ticking.replace(true) {
            return;
        }
        let ticking = ticking.clone();
        glib::timeout_add_local(Duration::from_secs(1), move || {
            let current = running();
            util::emit(&bar_text(current.as_ref(), now(), &dot()));
            ticking.set(current.is_some());
            if current.is_some() { glib::ControlFlow::Continue } else { glib::ControlFlow::Break }
        });
    };
    let monitor = gio::File::for_path(state_file()).monitor_file(gio::FileMonitorFlags::WATCH_MOVES, gio::Cancellable::NONE);
    update();
    let Ok(monitor) = monitor else { return 1 };
    monitor.connect_changed(move |_, _, _, _| update());
    glib::MainLoop::new(None, false).run();
    0
}

pub fn main(args: &[String]) -> i32 {
    match args.iter().map(String::as_str).collect::<Vec<_>>()[..] {
        ["start", what] => start(what),
        ["stop"] => i32::from(!stop()),
        ["toggle"] => if stop() { 0 } else { start("screen") },
        ["pause"] => i32::from(!running().is_some_and(|r| pause(!r.paused))),
        ["bar"] => bar(),
        _ => {
            eprintln!("usage: dmon-popups record start screen|area|window | stop | toggle | pause | bar");
            2
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_the_screen_of_an_area_and_its_pixels() {
        let outputs = [
            json!({"name": "eDP-1", "active": true, "rect": {"x": 0, "y": 0, "width": 1920, "height": 1080}}),
            json!({"name": "DP-1", "active": true, "rect": {"x": 1920, "y": 0, "width": 1280, "height": 720}}),
        ];
        let scene = locate("2020,100 5000x301\n", &outputs).unwrap();
        assert!(matches!(&scene.target, Target::Screen(name) if name == "DP-1"));
        // the screen has 2560×1440 pixels at scale 2; sizes become even
        assert_eq!(part((2560, 1440), scene.area), (200, 200, 2360, 602));
        assert!(locate("9000,0 10x10", &outputs).is_none() && locate("nonsense", &outputs).is_none());
        assert_eq!(part((1367, 769), None), (0, 0, 1366, 768));
    }

    #[test]
    fn a_resized_window_stays_inside_the_film() {
        let grow = |size: (u32, u32)| {
            let data = vec![9; (size.0 * size.1 * 4) as usize];
            let mut canvas = vec![1; 2 * 2 * 4];
            place(&mut canvas, (2, 2), &Picture { size, alpha: false, red_first: false, turned: Transform::Normal, data: &data });
            canvas.iter().filter(|b| **b == 9).count()
        };
        assert_eq!((grow((2, 2)), grow((3, 3)), grow((1, 1))), (16, 16, 4));
    }

    #[test]
    fn asks_ffmpeg_only_for_the_chosen_sound() {
        let film = Film { size: (4, 4), red_first: true, turned: Transform::_90, part: (0, 0, 4, 4) };
        let line = |system, microphone| arguments(&film, &Sound { system, microphone }, None, Path::new("/x.mkv")).join(" ");
        assert!(!line(false, false).contains("pulse") && line(false, false).contains("transpose=clock,crop=4:4:0:0"));
        assert!(line(true, false).contains("@DEFAULT_MONITOR@") && !line(true, false).contains("@DEFAULT_SOURCE@"));
        assert!(line(true, true).contains("amix=inputs=2"));
        let mut run = Running { pid: 2, started: 10_000, before: 4_500, paused: false, what: "screen".into(), sound: Sound::default(), file: "/x.mp4".into() };
        assert_eq!(run.length(12_000), 6);
        run.paused = true;
        assert_eq!(run.length(99_000), 4); // a pause does not count
        assert!(bar_text(Some(&run), 99_000, "red")["text"].as_str().unwrap().ends_with(" 00:04"));
        assert_eq!(bar_text(None, 0, "red")["text"], "");
        assert_eq!(list(&["/a/it's.mkv".into(), "/b.mkv".into()]), "file '/a/it'\\''s.mkv'\nfile '/b.mkv'\n");
        assert_eq!((clock(65), clock(3725)), ("01:05".into(), "1:02:05".into()));
    }
}
