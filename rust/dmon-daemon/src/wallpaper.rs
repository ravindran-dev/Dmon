//! Wallpaper backend for awww: list, apply, restore, retheme, thumbnails.
//! Cache names and the state file are unchanged since the first Python version.
use crate::{sway, util};
use serde_json::{Value, json};
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::Duration;

const SYSTEM_DIR: &str = "/usr/share/backgrounds/dmon"; // shipped by dmon-wallpapers
const SYSTEM_SUFFIX: &str = "-1920x1080";
const EXTENSIONS: [&str; 6] = ["png", "jpg", "jpeg", "webp", "bmp", "gif"];
const THUMB: &str = "440x248"; // 2x of the 220x124 tile
const TRANSITION_SECS: &str = "2";
const USAGE: &str = "usage: wallpaper list | set <path> [--mono|--color] | random [--mono|--color] \
| restore | redraw | retheme [--still] | thumbs";

#[derive(Clone, Debug, PartialEq)]
pub struct Wallpaper {
    pub path: String,
    pub name: String,
    pub group: String,
}

fn cache(kind: &str) -> PathBuf {
    util::home().join(".cache/graphite-wallpapers").join(kind)
}

fn sway_dir() -> PathBuf {
    util::config_home().join("sway/graphite")
}

fn files_under(dir: &Path, found: &mut Vec<PathBuf>) {
    for entry in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        match entry.file_type() {
            Ok(t) if t.is_dir() => files_under(&entry.path(), found), // links to folders are not followed
            Ok(_) if entry.path().is_file() => found.push(entry.path()),
            _ => {}
        }
    }
}

fn scan(root: &Path, system: bool) -> Vec<Wallpaper> {
    let mut files = Vec::new();
    files_under(root, &mut files);
    files.retain(|p| {
        let known = p.extension().is_some_and(|e| EXTENSIONS.contains(&e.to_string_lossy().to_lowercase().as_str()));
        known && (!system || p.to_string_lossy().ends_with("-1920x1080.png"))
    });
    files.sort_by_cached_key(|p| (p.components().count(), p.to_string_lossy().to_lowercase()));
    files
        .iter()
        .map(|p| {
            let stem = p.file_stem().unwrap_or_default().to_string_lossy();
            let stem = if system { stem.trim_end_matches(SYSTEM_SUFFIX) } else { &stem };
            let folders = p.parent().and_then(|d| d.strip_prefix(root).ok());
            let folders: Vec<_> = folders.into_iter().flatten().map(|c| c.to_string_lossy()).collect();
            Wallpaper {
                path: p.to_string_lossy().into_owned(),
                name: stem.replace(['_', '-'], " ").split_whitespace().collect::<Vec<_>>().join(" "),
                group: if system { "Dmon".into() } else { folders.join(" / ") },
            }
        })
        .collect()
}

pub fn wallpapers() -> Vec<Wallpaper> {
    let mut all = scan(&util::home().join("Pictures/wallpapers"), false);
    all.extend(scan(Path::new(SYSTEM_DIR), true));
    all
}

fn cache_key(path: &str) -> Result<String, String> {
    let meta = std::fs::metadata(path).map_err(|e| format!("{path}: {e}"))?;
    let modified = meta.mtime() as i128 * 1_000_000_000 + meta.mtime_nsec() as i128;
    let text = format!("{path}:{modified}:{}", meta.size());
    let sum = glib::compute_checksum_for_bytes(glib::ChecksumType::Sha1, &glib::Bytes::from(text.as_bytes())).ok_or("no SHA-1")?;
    Ok(sum[..16].to_string())
}

fn run(args: &[&str]) -> Result<(), String> {
    let out = Command::new(args[0]).args(&args[1..]).stdin(Stdio::null()).output();
    let out = out.map_err(|e| format!("{}: {e}", args[0]))?;
    if out.status.success() {
        return Ok(());
    }
    let error = String::from_utf8_lossy(&out.stderr);
    Err(format!("{}: {}", args[0], error.lines().next().unwrap_or("failed")))
}

/// Render into a private file first: two processes may want the same one.
fn magick(source: &str, args: &[&str], format: &str, target: &Path) -> Result<(), String> {
    if target.exists() {
        return Ok(());
    }
    if let Some(dir) = target.parent() {
        std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    }
    let extension = target.extension().unwrap_or_default().to_string_lossy();
    let staged = target.with_extension(format!("{}.tmp.{extension}", std::process::id()));
    let (input, output) = (format!("{source}[0]"), format!("{format}{}", staged.display()));
    let mut command = vec!["magick", input.as_str()];
    command.extend_from_slice(args);
    command.push(&output);
    let done = run(&command).and_then(|()| std::fs::rename(&staged, target).map_err(|e| e.to_string()));
    if done.is_err() {
        let _ = std::fs::remove_file(staged);
    }
    done
}

/// Cached, centre-cropped JPEG thumbnail, generated on demand.
pub fn thumb(path: &str) -> Result<PathBuf, String> {
    let target = cache("thumbs").join(format!("{}.jpg", cache_key(path)?));
    let fill = format!("{THUMB}^");
    magick(path, &["-thumbnail", &fill, "-gravity", "center", "-extent", THUMB, "-quality", "86"], "", &target)?;
    Ok(target)
}

fn output_mode() -> Value {
    sway::outputs().iter().find(|o| o["active"] == true).map_or(Value::Null, |o| o["current_mode"].clone())
}

fn output_size() -> (i64, i64) {
    let mode = output_mode();
    mode["width"].as_i64().zip(mode["height"].as_i64()).unwrap_or((1920, 1080))
}

/// Frames per second for the wallpaper's own animation: what the display shows.
/// sway gives the rate in thousandths of a hertz.
fn frame_rate(mode: &Value) -> i64 {
    mode["refresh"].as_i64().filter(|r| *r > 0).map_or(60, |r| ((r + 500) / 1000).clamp(30, 240))
}

/// No wallpaper animation in power-saver or with `dmon motion` turned down.
fn animated() -> bool {
    if util::runtime_dir().join("graphite-saver").exists() {
        return false;
    }
    let config = std::fs::read_to_string(util::config_home().join("dmon/config.toml")).unwrap_or_default();
    let config = config.parse::<toml::Table>().unwrap_or_default();
    config.get("appearance").and_then(|a| a.get("motion")?.as_str()).is_none_or(|m| m == "full")
}

/// The shipped wallpapers come in several sizes and the list shows one of each:
/// the smallest that fills a display of this size, else the largest there is.
fn best_size(path: &str, (width, height): (i64, i64)) -> String {
    let sized = |file: &str| {
        let (name, size) = file.strip_suffix(".png")?.rsplit_once('-')?;
        let (w, h) = size.split_once('x')?;
        Some((name.to_string(), w.parse::<i64>().ok()?, h.parse::<i64>().ok()?))
    };
    let shown = Path::new(path);
    let (Some(dir), Some((name, w, h))) = (shown.parent(), shown.file_name().and_then(|f| sized(&f.to_string_lossy()))) else {
        return path.into();
    };
    if format!("-{w}x{h}") != SYSTEM_SUFFIX || (width <= w && height <= h) {
        return path.into();
    }
    let files = std::fs::read_dir(dir).into_iter().flatten().flatten().map(|e| e.file_name().to_string_lossy().into_owned());
    // the same picture only: sizes of the same shape
    let sizes = files.filter_map(|f| sized(&f)).filter(|(n, a, b)| *n == name && a * h == b * w);
    let best = sizes.min_by_key(|(_, a, b)| if *a >= width && *b >= height { (0, *a) } else { (1, -a) });
    best.map_or_else(|| path.into(), |(name, a, b)| dir.join(format!("{name}-{a}x{b}.png")).to_string_lossy().into_owned())
}

#[derive(Debug, PartialEq)]
pub enum Grade {
    Original,
    /// Two to four colours running from shadow to highlight.
    Ramp(Vec<String>),
    Graphite,
}

impl Grade {
    pub fn active() -> Grade {
        let tokens = std::fs::read_to_string(util::home().join(".config/dmon/theme/tokens.json")).unwrap_or_default();
        grade(&serde_json::from_str(&tokens).unwrap_or(Value::Null))
    }

    /// One pixel (0 to 1) as `themed` draws it, for previews.
    #[allow(dead_code)] // used by dmon-popups, which shares this file
    pub fn colour(&self, [r, g, b]: [f64; 3]) -> [f64; 3] {
        let grey = 0.2126 * r + 0.7152 * g + 0.0722 * b;
        match self {
            Grade::Graphite => [grey / 1.4 * 0.65; 3],
            Grade::Ramp(ramp) => {
                // the colours sit in the middle of equal parts
                let at = (grey * ramp.len() as f64 - 0.5).clamp(0.0, ramp.len() as f64 - 1.0);
                let part = |i: usize, channel: usize| {
                    let hex = ramp.get(i).and_then(|c| c.get(1 + channel * 2..3 + channel * 2)).unwrap_or("00");
                    f64::from(u8::from_str_radix(hex, 16).unwrap_or(0)) / 255.0
                };
                let (low, mix) = (at.floor() as usize, at.fract());
                let high = (low + 1).min(ramp.len() - 1);
                std::array::from_fn(|c| part(low, c) * (1.0 - mix) + part(high, c) * mix)
            }
            Grade::Original => {
                // -modulate 112,95 in HSL, then -sigmoidal-contrast 2x45%
                let (max, min) = (r.max(g).max(b), r.min(g).min(b));
                let light = (max + min) / 2.0;
                let brighter = (light * 1.12).min(1.0);
                let room = |l: f64| 1.0 - (2.0 * l - 1.0).abs();
                let gain = if room(light) > 0.0 { room(brighter) / room(light) * 0.95 } else { 0.0 };
                let curve = |u: f64| 1.0 / (1.0 + (2.0 * (0.45 - u)).exp());
                [r, g, b].map(|v| {
                    let v = (brighter + (v - light) * gain).clamp(0.0, 1.0);
                    (curve(v) - curve(0.0)) / (curve(1.0) - curve(0.0))
                })
            }
        }
    }
}

/// The active theme's wallpaper style.
fn grade(tokens: &Value) -> Grade {
    let colour = |c: &str| c.len() == 7 && c.starts_with('#') && c[1..].bytes().all(|b| b.is_ascii_hexdigit());
    match &tokens["wallpaper"] {
        Value::String(s) if s == "original" => Grade::Original,
        Value::Array(list) if (2..=4).contains(&list.len()) => {
            let ramp: Option<Vec<String>> =
                list.iter().map(|c| c.as_str().filter(|c| colour(c)).map(String::from)).collect();
            ramp.map_or(Grade::Graphite, Grade::Ramp)
        }
        _ => Grade::Graphite,
    }
}

/// Theme-matched copy, cached per image, screen size and style.
fn themed(path: &str) -> Result<String, String> {
    let (w, h) = output_size();
    let (size, fill) = (format!("{w}x{h}"), format!("{w}x{h}^"));
    let fit = ["-resize", &fill, "-gravity", "center", "-extent", &size];
    let style = Grade::active();
    let mut colours = Vec::new();
    let mut ops: Vec<&str> = Vec::new();
    let mut suffix = String::new();
    match &style {
        Grade::Original => {
            // full colour, lifted a little for daylight
            suffix.push_str("-original");
            ops.extend(fit);
            ops.extend(["-modulate", "112,95,100", "-clamp", "-sigmoidal-contrast", "2x45%"]);
        }
        Grade::Ramp(ramp) => {
            // gradient map: keeps the picture's depth
            suffix = ramp.iter().fold("-".into(), |s, c| s + &c[1..]);
            colours.extend(ramp.iter().map(|c| format!("xc:{c}")));
            ops.extend(["-colorspace", "Gray"]);
            ops.extend(fit);
            ops.extend(["-colorspace", "sRGB", "(", "-size", "1x1"]);
            ops.extend(colours.iter().map(String::as_str));
            ops.extend(["+append", "-filter", "triangle", "-resize", "256x1!", ")", "-clut"]);
        }
        Grade::Graphite => {
            // pulled down so brights never glare
            ops.extend(["-colorspace", "Gray"]);
            ops.extend(fit);
            ops.extend(["-level", "0%,140%", "-modulate", "65"]);
        }
    }
    let target = cache("mono").join(format!("{}-{size}{suffix}.png", cache_key(path)?));
    magick(path, &ops, "PNG24:", &target)?;
    Ok(target.to_string_lossy().into_owned())
}

pub struct State {
    pub path: Option<String>,
    pub mono: bool,
}

pub fn state() -> State {
    let data = saved_choice();
    State { path: data["path"].as_str().map(String::from), mono: data["mono"] == true }
}

fn saved_choice() -> Value {
    let text = std::fs::read_to_string(sway_dir().join("wallpaper.json")).unwrap_or_default();
    serde_json::from_str(&text).unwrap_or(Value::Null)
}

fn ensure_daemon() {
    let ready = || run(&["awww", "query"]).is_ok();
    if ready() {
        return;
    }
    // --no-cache: the choice lives in our state file; awww's own cache would
    // restore whatever another desktop showed last over it
    util::spawn_detached(Command::new("awww-daemon").args(["--format", "argb", "--no-cache"]));
    for _ in 0..50 {
        if ready() {
            return;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
}

/// Blurred, darkened copy for the lock screen, made in the background: after the
/// wallpaper's animation, at the lowest priority, and only for the last choice.
fn lockscreen(image: &str, animating: bool) {
    let script = "sleep \"$5\"; [ \"$(cat \"$6\")\" = \"$1\" ] || exit 0; \
                  nice -n 19 magick \"$1\" -resize \"$4^\" -gravity center -extent \"$4\" \
                  -blur 0x28 -modulate 55 \"$2\" && mv \"$2\" \"$3\" || rm -f \"$2\"";
    let dir = sway_dir();
    let (width, height) = output_size();
    let last = dir.join("lockscreen.for");
    if std::fs::write(&last, image).is_err() {
        return;
    }
    util::spawn_detached(
        Command::new("sh")
            .args(["-c", script, "_", image])
            // its own name: the next wallpaper may be chosen before this is done
            .arg(dir.join(format!("lockscreen.{}.tmp.png", std::process::id())))
            .arg(dir.join("lockscreen.png"))
            .arg(format!("{width}x{height}"))
            .arg(if animating { "3" } else { "0" })
            .arg(last),
    );
}

pub fn apply(path: &str, mono: bool, transition: bool) -> Result<(), String> {
    show(path, mono, transition, transition)
}

/// `moving`: something is animated, by awww or by the theme change.
fn show(path: &str, mono: bool, transition: bool, moving: bool) -> Result<(), String> {
    let sized = best_size(path, output_size());
    let image = if mono { themed(&sized)? } else { sized };
    ensure_daemon();
    let transition = transition && animated();
    let rate = frame_rate(&output_mode()).to_string();
    let mut command = vec!["awww", "img", image.as_str()];
    if transition {
        command.extend(["--transition-fps", &rate, "--transition-type", "any"]);
        command.extend(["--transition-duration", TRANSITION_SECS, "--transition-bezier", ".43,1.19,1,.4"]);
    } else {
        command.extend(["--transition-type", "none"]);
    }
    run(&command)?;
    let dir = sway_dir();
    let save = || {
        std::fs::create_dir_all(&dir)?;
        // the listed picture, not the size shown: the picker marks it as current
        // and another display gets its own size
        let data = json!({ "path": path, "mono": mono, "image": image });
        let staged = dir.join(format!("wallpaper.{}.tmp", std::process::id()));
        std::fs::write(&staged, format!("{}\n", serde_json::to_string_pretty(&data)?))?;
        std::fs::rename(staged, dir.join("wallpaper.json"))
    };
    save().map_err(|e: std::io::Error| format!("could not save the choice: {e}"))?;
    lockscreen(&image, moving);
    Ok(())
}

/// Any wallpaper but the current one.
pub fn pick_random(all: &[Wallpaper], current: Option<&str>) -> Option<String> {
    let choices: Vec<&Wallpaper> = all.iter().filter(|w| Some(w.path.as_str()) != current).collect();
    let mut bytes = [0u8; 8];
    use std::io::Read;
    std::fs::File::open("/dev/urandom").and_then(|mut f| f.read_exact(&mut bytes)).ok()?;
    let index = u64::from_ne_bytes(bytes) as usize % choices.len().max(1);
    choices.get(index).map(|w| w.path.clone())
}

fn restore(state: State) -> Result<(), String> {
    if let Some(path) = state.path.filter(|p| Path::new(p).exists()) {
        return apply(&path, state.mono, false);
    }
    // first run: the theme's default render, or the one Dmon Linux installs
    let default = sway_dir().join("wallpaper.png");
    let shipped = format!("{SYSTEM_DIR}/dmon-void{SYSTEM_SUFFIX}.png");
    if default.exists() {
        ensure_daemon();
        return run(&["awww", "img", &default.to_string_lossy(), "--transition-type", "none"]);
    }
    if Path::new(&shipped).exists() { apply(&shipped, false, false) } else { Ok(()) }
}

fn redraw(state: State) -> Result<(), String> {
    let choice = saved_choice();
    if let Some(image) = choice["image"].as_str().filter(|p| Path::new(p).is_file()) {
        ensure_daemon();
        return run(&["awww", "img", image, "--transition-type", "none"]);
    }
    restore(state)
}

pub fn main(args: &[String]) -> i32 {
    let has = |flag: &str| args.iter().any(|a| a == flag);
    let state = state();
    let mono = if has("--mono") { true } else { !has("--color") && state.mono };
    let result = match (args.first().map_or("restore", String::as_str), args.get(1)) {
        ("list", _) => {
            let list: Vec<Value> =
                wallpapers().iter().map(|w| json!({"path": w.path, "name": w.name, "group": w.group})).collect();
            util::emit(&Value::Array(list));
            Ok(())
        }
        ("set", Some(path)) => apply(path, mono, true),
        ("random", _) => match pick_random(&wallpapers(), state.path.as_deref()).or(state.path) {
            Some(path) => apply(&path, mono, true),
            None => Err("no wallpapers in ~/Pictures/wallpapers".into()),
        },
        ("restore", _) => restore(state),
        ("redraw", _) => redraw(state),
        ("retheme", _) => match state.path.filter(|p| state.mono && Path::new(p).exists()) {
            // the theme change has an animation of its own over it
            Some(path) => show(&path, true, !has("--still"), true),
            None => Ok(()),
        },
        ("thumbs", _) => {
            wallpapers().iter().for_each(|w| drop(thumb(&w.path)));
            Ok(())
        }
        _ => {
            eprintln!("{USAGE}");
            return 2;
        }
    };
    if let Err(e) = &result {
        eprintln!("wallpaper: {e}");
    }
    i32::from(result.is_err())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lists_pictures_by_depth_then_name() {
        let root = std::env::temp_dir().join(format!("dmon-wallpaper-test-{}", std::process::id()));
        std::fs::create_dir_all(root.join("Night/City")).unwrap();
        for f in ["b_second-one.PNG", "A first.jpg", "notes.txt", "Night/City/lights.webp"] {
            std::fs::write(root.join(f), "x").unwrap();
        }
        let found = scan(&root, false);
        std::fs::remove_dir_all(&root).unwrap();
        let names: Vec<_> = found.iter().map(|w| (w.name.as_str(), w.group.as_str())).collect();
        assert_eq!(names, [("A first", ""), ("b second one", ""), ("lights", "Night / City")]);
    }

    #[test]
    fn theme_styles_are_validated() {
        assert_eq!(grade(&json!({"wallpaper": "original"})), Grade::Original);
        let ramp = json!({"wallpaper": ["#000000", "#B8F53D"]});
        assert_eq!(grade(&ramp), Grade::Ramp(vec!["#000000".into(), "#B8F53D".into()]));
        for bad in [json!({}), Value::Null, json!({"wallpaper": ["#000000"]}), json!({"wallpaper": ["#000000", "red; x"]})] {
            assert_eq!(grade(&bad), Grade::Graphite);
        }
    }

    #[test]
    fn the_animation_runs_at_the_displays_rate() {
        for (refresh, fps) in [(144003, 144), (59940, 60), (0, 60), (500000, 240)] {
            assert_eq!(frame_rate(&json!({ "refresh": refresh })), fps);
        }
        assert_eq!(frame_rate(&Value::Null), 60);
    }

    /// Previews and the wallpaper itself have to show the same colours.
    #[test]
    fn a_preview_pixel_matches_the_wallpaper() {
        let near = |got: [f64; 3], want: [u8; 3]| {
            let got = got.map(|v| (v * 255.0).round() as i32);
            assert!(got.iter().zip(want).all(|(g, w)| (g - i32::from(w)).abs() <= 4), "{got:?} is not {want:?}");
        };
        let ramp = Grade::Ramp(["#0E0503", "#45190D", "#B85A2A", "#FFDCAE"].map(String::from).to_vec());
        near(ramp.colour([0.0; 3]), [0x0E, 0x05, 0x03]);
        near(ramp.colour([1.0; 3]), [0xFF, 0xDC, 0xAE]);
        // what the same steps of ImageMagick give
        for (pixel, by_ramp, by_original, by_graphite) in [
            ([51, 102, 204], [74, 28, 14], [78, 124, 212], [46, 46, 46]),
            ([192, 128, 64], [144, 67, 32], [203, 148, 90], [64, 64, 64]),
            ([32, 40, 48], [20, 7, 4], [34, 43, 51], [18, 18, 18]),
        ] {
            let pixel = pixel.map(|v: u8| f64::from(v) / 255.0);
            near(ramp.colour(pixel), by_ramp);
            near(Grade::Original.colour(pixel), by_original);
            near(Grade::Graphite.colour(pixel), by_graphite);
        }
    }

    #[test]
    fn random_avoids_the_current_one() {
        let all = ["/a", "/b"].map(|p| Wallpaper { path: p.into(), name: String::new(), group: String::new() });
        assert_eq!(pick_random(&all, Some("/a")).as_deref(), Some("/b"));
        assert_eq!(pick_random(&all[..1], Some("/a")), None);
    }

    #[test]
    fn a_large_display_gets_the_large_picture() {
        let dir = tempfile::tempdir().unwrap();
        for size in ["1920x1080", "2560x1440", "3840x2160", "1080x1920"] {
            std::fs::write(dir.path().join(format!("aurora-{size}.png")), "").unwrap();
        }
        let shown = dir.path().join("aurora-1920x1080.png").to_string_lossy().into_owned();
        for (display, size) in [((1920, 1080), "1920x1080"), ((1366, 768), "1920x1080"), ((2560, 1440), "2560x1440"),
                                ((2880, 1800), "3840x2160"), ((7680, 4320), "3840x2160")] {
            assert!(best_size(&shown, display).ends_with(&format!("aurora-{size}.png")), "{display:?}");
        }
        assert_eq!(best_size("/home/x/photo.png", (3840, 2160)), "/home/x/photo.png");
    }
}
