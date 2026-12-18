//! The Dmon Awakening Plymouth theme (boot/plymouth/dmon).
//!
//! Every layer is rendered from logo.rs, so the boot splash can never drift
//! from the lion. Two scales are made: 1x (outputs below 1800 px) and 2x (4K).
use crate::logo::{self, LIME, LION_INK, LION_LIME, LION_WHITE, WHITE};
use crate::pictures;
use crate::tools::{self, About, Result, text};
use cairo::{Context, Format, ImageSurface};
use std::collections::HashMap;
use std::f64::consts::PI;
use std::path::{Path, PathBuf};

/// Pixels of the square canvas shared by every layer of the mark, at 1x.
const CANVAS: u32 = 256;
const REVEAL_FRAMES: u32 = 24;
const SWEEP_FRAMES: u32 = 12;
const LINE_FRAMES: u32 = 10;
/// Where the point and the lines start: the centre of the lion's box.
const CENTRE: (f64, f64) = (0.0, 0.0);
/// How far towards the centre each quarter of the mane starts.
const GATHER: f64 = 0.3;

/// Room for the mane's glow.
fn view() -> logo::View {
    logo::square(1.36)
}

/// Centre of a quarter of the lion's box.
fn middle((x, y, w, h): logo::View) -> (f64, f64) {
    (x + w / 2.0, y + h / 2.0)
}

fn svg(inner: &str, defs: &str) -> String {
    let (x, y, w, h) = view();
    format!(r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="{x:.2} {y:.2} {w:.2} {h:.2}"><defs>{defs}</defs>{inner}</svg>"#)
}

/// Pie wedge from the top of the mane sweeping `degrees` clockwise.
fn wedge(degrees: f64) -> String {
    if degrees >= 359.9 {
        return r#"<rect x="-3000" y="-3000" width="6000" height="6000"/>"#.into();
    }
    let (start, r) = (-90.0f64, 2000.0);
    let (a0, a1) = (start.to_radians(), (start + degrees).to_radians());
    let large = u8::from(degrees > 180.0);
    format!(r#"<path d="M0 0 L{:.1} {:.1} A{r} {r} 0 {large} 1 {:.1} {:.1} Z"/>"#, r * a0.cos(), r * a0.sin(), r * a1.cos(), r * a1.sin())
}

struct Layers {
    out: PathBuf,
    scale: u32,
}

impl Layers {
    fn file(&self, name: &str) -> PathBuf {
        self.out.join(format!("{}{name}.png", if self.scale == 1 { "" } else { "x2-" }))
    }

    fn raster(&self, name: &str, svg: &str, width: u32) -> Result {
        let width = (width * self.scale).to_string();
        tools::run("rsvg-convert", &["-w", &width, "-o", &text(&self.file(name))], svg.as_bytes()).map(drop)
    }

    fn mark(&self, name: &str, inner: &str, defs: &str) -> Result {
        self.raster(name, &svg(inner, defs), CANVAS)
    }

    fn build(&self) -> Result {
        let (silhouette, white, lime) = (logo::layer("silhouette"), logo::layer("white"), logo::layer("lime"));
        let body = format!(r#"<path d="{silhouette}" fill="{LION_INK}"/><path d="{white}" fill="{LION_WHITE}"/>"#);
        // an angular wipe around the lion, starting at the top of the mane
        for i in 0..REVEAL_FRAMES {
            let e = f64::from(i + 1) / f64::from(REVEAL_FRAMES);
            let e = e * e * (3.0 - 2.0 * e);
            let mask = format!(r##"<mask id="m"><g fill="#fff">{}</g></mask>"##, wedge(360.0 * e));
            self.mark(&format!("reveal-{i}"), &format!(r#"<g mask="url(#m)">{body}</g>"#), &mask)?;
        }
        self.mark("body", &body, "")?;
        let blur = r#"<filter id="b" x="-1" y="-1" width="3" height="3"><feGaussianBlur stdDeviation="52"/></filter>"#;
        self.mark("glow", &format!(r#"<path d="{lime}" fill="{LION_LIME}" filter="url(#b)"/>"#), blur)?;
        // the lime mane, a quarter per layer, above the lion
        for (i, (x, y, w, h)) in logo::quarters().into_iter().enumerate() {
            let clip = format!(r#"<clipPath id="q"><rect x="{x}" y="{y}" width="{w}" height="{h}"/></clipPath>"#);
            self.mark(&format!("tile-{i}"), &format!(r#"<path d="{lime}" fill="{LION_LIME}" clip-path="url(#q)"/>"#), &clip)?;
        }
        // light sweep, clipped to the lion
        let sweep = format!(
            "<clipPath id=\"c\"><path d=\"{silhouette}\"/></clipPath>\
             <linearGradient id=\"g\" x1=\"0\" x2=\"1\"><stop offset=\"0\" stop-color=\"#fff\" stop-opacity=\"0\"/>\
             <stop offset=\".5\" stop-color=\"#fff\" stop-opacity=\".5\"/>\
             <stop offset=\"1\" stop-color=\"#fff\" stop-opacity=\"0\"/></linearGradient>"
        );
        for i in 0..SWEEP_FRAMES {
            let x = -880.0 + 1760.0 * f64::from(i) / f64::from(SWEEP_FRAMES - 1) - 140.0;
            let beam = format!(r#"<g clip-path="url(#c)"><rect x="{x:.1}" y="-1400" width="280" height="2800" fill="url(#g)" transform="rotate(20)"/></g>"#);
            self.mark(&format!("sweep-{i}"), &beam, &sweep)?;
        }
        // the point everything starts from, and lines crossing it
        let (gx, gy) = CENTRE;
        let point = format!(r##"<circle cx="{gx}" cy="{gy}" r="110" fill="url(#p)"/><circle cx="{gx}" cy="{gy}" r="14" fill="#F7FFE6"/>"##);
        let shine = format!(
            r#"<radialGradient id="p"><stop offset="0" stop-color="{LIME}" stop-opacity=".9"/><stop offset=".35" stop-color="{LIME}" stop-opacity=".35"/><stop offset="1" stop-color="{LIME}" stop-opacity="0"/></radialGradient>"#
        );
        self.mark("point", &point, &shine)?;
        for i in 0..LINE_FRAMES {
            let e = f64::from(i + 1) / f64::from(LINE_FRAMES);
            let half = 240.0 * (1.0 - (1.0 - e).powi(3));
            let lines = format!(
                r#"<g stroke="{LIME}" stroke-width="8" stroke-linecap="round" stroke-opacity=".85"><path d="M{:.1} {gy}H{:.1}M{gx} {:.1}V{:.1}"/></g>"#,
                gx - half, gx + half, gy - half, gy + half
            );
            self.mark(&format!("lines-{i}"), &lines, "")?;
        }
        // the finished mark: reduced motion, shutdown, fallback
        self.mark("static", &logo::mark_group(logo::Scheme::Dark, false), "")?;
        let (word, width) = logo::wordmark();
        let (pad, ascent) = (8.0, logo::WM_ASC);
        let word = format!(
            r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="{} {} {} {}"><path d="{word}" fill="none" stroke="{WHITE}" stroke-width="{}"/></svg>"#,
            -pad, -ascent - pad, width + 2.0 * pad, logo::WM_X + ascent + 2.0 * pad, logo::WM_W
        );
        self.raster("wordmark", &word, 138)?;
        for (name, fill, opacity) in [("seg-off", WHITE, 0.1), ("seg-on", LIME, 1.0)] {
            self.raster(name, &format!(r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 28 6"><rect width="28" height="6" rx="3" fill="{fill}" fill-opacity="{opacity}"/></svg>"#), 28)?;
        }
        // password field
        self.raster("entry", r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 260 40"><rect x=".5" y=".5" width="259" height="39" rx="12" fill="#101419" stroke="#2A323C"/></svg>"##, 260)?;
        self.raster("bullet", &format!(r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 10 10"><circle cx="5" cy="5" r="4" fill="{WHITE}"/></svg>"#), 10)
    }
}

pub fn build() -> Result {
    tools::need(&["rsvg-convert", "magick"])?;
    let here = tools::repo()?.join("boot/plymouth");
    let out = here.join("dmon");
    tools::make_dir(&out)?;
    for old in tools::entries(&out)?.iter().filter(|p| p.extension().is_some_and(|e| e == "png")) {
        tools::remove(old)?;
    }
    for scale in [1, 2] {
        Layers { out: out.clone(), scale }.build()?;
    }
    // UKI stub splash (dmon boot install --fast): the finished lockup stays
    // visible in the small gaps before Plymouth starts and after it exits, at
    // the same place as in Plymouth's last frame.
    let word_x = (CANVAS - 138) / 2;
    tools::run("magick", &[
        "-size", &format!("{CANVAS}x{}", CANVAS + 112), "xc:black", &text(&out.join("static.png")), "-geometry", "+0+0", "-composite",
        &text(&out.join("wordmark.png")), "-geometry", &format!("+{word_x}+249"), "-composite", "-alpha", "off", "-type", "TrueColor",
        &format!("BMP3:{}", out.join("dmon-stub.bmp").display()),
    ], b"")?;
    // geometry the script needs, in 1x pixels
    let k = f64::from(CANVAS) / view().2;
    let offsets: Vec<String> = logo::quarters().into_iter().enumerate().map(|(i, quarter)| {
        let (x, y) = middle(quarter);
        format!("tile_dx[{i}] = {:.1}; tile_dy[{i}] = {:.1};", (CENTRE.0 - x) * GATHER * k, (CENTRE.1 - y) * GATHER * k)
    }).collect();
    let script = tools::read(&here.join("dmon.script.in"))?
        .replace("@TILE_OFFSETS@", &offsets.join("\n"))
        .replace("@REVEAL_FRAMES@", &REVEAL_FRAMES.to_string())
        .replace("@SWEEP_FRAMES@", &SWEEP_FRAMES.to_string())
        .replace("@LINE_FRAMES@", &LINE_FRAMES.to_string());
    tools::write(&out.join("dmon.script"), script)?;
    tools::copy(&here.join("dmon.plymouth"), &out.join("dmon.plymouth"))?;
    let files = tools::entries(&out)?;
    let size: u64 = files.iter().filter_map(|f| f.metadata().ok()).map(|m| m.len()).sum();
    println!("Dmon Awakening: {} files, {} KiB in boot/plymouth/dmon", files.len(), size / 1024);
    Ok(())
}

// ---- preview

fn ease(v: f64) -> f64 {
    let v = v.clamp(0.0, 1.0);
    v * v * (3.0 - 2.0 * v)
}

/// Replay the timeline of dmon.script with the generated layers.
pub fn preview(out: &Path, (width, height): (i32, i32), frames: u32, gif: bool) -> Result {
    let theme = tools::repo()?.join("boot/plymouth/dmon");
    tools::make_dir(out)?;
    let scale = if height >= 1800 { 2 } else { 1 };
    let k = f64::from(scale);
    let layers = Layers { out: theme.clone(), scale: scale as u32 };
    let mut pictures: HashMap<String, ImageSurface> = HashMap::new();
    for file in tools::entries(&theme)? {
        let name = file.file_stem().unwrap_or_default().to_string_lossy().trim_start_matches("x2-").to_string();
        if file == layers.file(&name) {
            pictures.insert(name, pictures::load(&file)?);
        }
    }
    let size = |name: &str| pictures.get(name).map(|p| (f64::from(p.width()), f64::from(p.height()))).ok_or(name).about("missing layer");
    let script = tools::read(&theme.join("dmon.script"))?;
    let offsets: Vec<(f64, f64)> = script.lines().filter(|l| l.starts_with("tile_dx[")).filter_map(|l| {
        let mut values = l.split(';').filter_map(|p| p.split_once('=')?.1.trim().parse().ok());
        Some((values.next()?, values.next()?))
    }).collect();
    let (w, h) = (f64::from(width), f64::from(height));
    let canvas = size("static")?.0;
    let (cx, my) = (w / 2.0, h / 2.0 - 56.0 * k);
    let (mx0, my0) = (cx - canvas / 2.0, my - canvas / 2.0);
    let (word, segment, gap) = (size("wordmark")?, size("seg-off")?.0, 6.0 * k);
    let (word_x, word_y) = (cx - word.0 / 2.0, my + canvas * 0.37 + 26.0 * k);
    let (line_x, line_y) = (cx - (4.0 * segment + 3.0 * gap) / 2.0, word_y + word.1 + 30.0 * k);

    for frame in 1..=frames {
        let t = f64::from(frame);
        let span = |a: f64, b: f64| ((t - a) / (b - a)).clamp(0.0, 1.0);
        let mut shown: Vec<(String, f64, f64, f64)> = Vec::new();
        let mut put = |name: String, x: f64, y: f64, opacity: f64| shown.push((name, x, y, opacity));
        put("glow".into(), mx0, my0, (ease(span(62.0, 74.0)) * 0.6 - ease(span(74.0, 92.0)) * 0.38).clamp(0.0, 1.0));
        put(format!("lines-{}", (span(10.0, 28.0) * 9.0) as u32), mx0, my0, ease(span(10.0, 14.0)) * (1.0 - ease(span(32.0, 46.0))));
        let point = ease(span(0.0, 10.0)) * (1.0 + 0.25 * (span(8.0, 22.0) * PI).sin()) * (1.0 - ease(span(30.0, 46.0)));
        put("point".into(), mx0, my0, point.clamp(0.0, 1.0));
        if t >= 36.0 {
            let body = if t >= 62.0 { "body".into() } else { format!("reveal-{}", (span(36.0, 62.0) * 23.0) as u32) };
            put(body, mx0, my0, 1.0);
        }
        // the mane sits above the lion
        for (i, (dx, dy)) in offsets.iter().enumerate() {
            let from = 18.0 + 3.0 * i as f64;
            let e = ease(span(from, from + 22.0));
            put(format!("tile-{i}"), mx0 + dx * k * (1.0 - e), my0 + dy * k * (1.0 - e), e);
        }
        if (66.0..84.0).contains(&t) {
            put(format!("sweep-{}", (span(66.0, 83.0) * 11.0) as u32), mx0, my0, 1.0);
        }
        let e = ease(span(74.0, 92.0));
        put("wordmark".into(), word_x, word_y + 10.0 * k * (1.0 - e), e);
        let fade = ease(span(86.0, 100.0));
        let head = f64::from(frame % 70) / 70.0 * 5.0 - 0.5;
        for i in 0..4 {
            let i = f64::from(i);
            let v = (1.0 - (head - i).abs() / 1.25).clamp(0.0, 1.0);
            put("seg-off".into(), line_x + i * (segment + gap), line_y, fade);
            put("seg-on".into(), line_x + i * (segment + gap), line_y, v * v * fade);
        }
        let draw = || {
            let surface = ImageSurface::create(Format::Rgb24, width, height)?;
            let cr = Context::new(&surface)?;
            cr.set_source_rgb(0.035, 0.043, 0.055);
            cr.paint()?;
            for (name, x, y, opacity) in shown.iter().filter(|s| s.3 > 0.0) {
                if let Some(picture) = pictures.get(name) {
                    cr.set_source_surface(picture, *x, *y)?;
                    cr.paint_with_alpha(opacity.min(1.0))?;
                }
            }
            Ok::<_, cairo::Error>(surface)
        };
        pictures::save(&draw().about("drawing a frame")?, &out.join(format!("f{frame:04}.png")))?;
    }
    if gif {
        tools::need(&["magick"])?;
        let target = out.join("awakening.gif");
        let mut args: Vec<String> = ["-delay", "4", "-loop", "0"].map(String::from).into(); // 25 fps
        args.extend((1..=frames).step_by(2).map(|f| text(&out.join(format!("f{f:04}.png")))));
        args.extend(["-resize", "50%", "-layers", "Optimize", &text(&target)].map(String::from));
        tools::run("magick", &args, b"")?;
        println!("{}", target.display());
    }
    Ok(())
}
