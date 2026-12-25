//! Dmon cursor theme: a neon arrow whose colours come from the active theme.
//!
//! `build` writes an Xcursor theme (cursors/*, index.theme) without needing
//! xcursorgen. Shapes are drawn with cairo at several sizes: an accent body
//! (glossy, lighter on top), a dark outline and a thin light rim with a glow.
use crate::theme::{Theme, mix};
use cairo::{Antialias, Context, Format, ImageSurface, LineCap, LineJoin, LinearGradient};
use std::f64::consts::PI;
use std::path::Path;

const SIZES: [i32; 5] = [24, 32, 48, 64, 96];
const DESIGN: f64 = 128.0;
const WAIT_FRAMES: usize = 12;
const WAIT_DELAY: u32 = 80; // ms

type Drawn = Result<(), cairo::Error>;
type Point = (f64, f64);

pub struct Palette {
    body: String,
    hi: String,
    lo: String,
    rim: String,
    line: String,
    error: String,
}

impl Palette {
    pub fn new(t: &Theme) -> Palette {
        let error = t.color("error").to_string();
        if t.light() {
            // Black body with a crisp white border for light themes (e.g. Frost).
            let [body, hi, lo, rim, line] = ["#0B0D10", "#222730", "#040507", "#FFFFFF", "#FFFFFF"].map(String::from);
            return Palette { body, hi, lo, rim, line, error };
        }
        let body = t.color("accent").to_string();
        Palette {
            hi: t.find("accent_hover").unwrap_or(&body).to_string(),
            lo: mix(&body, "#000000", 0.30),
            rim: t.color("fg").to_string(), // thin light hairline so it reads on dark and light
            line: t.color("bg0").to_string(),
            body,
            error,
        }
    }
}

fn rgb(hex: &str) -> (f64, f64, f64) {
    let (r, g, b) = crate::theme::rgb(hex);
    (f64::from(r) / 255.0, f64::from(g) / 255.0, f64::from(b) / 255.0)
}

fn paint(c: &Context, hex: &str, alpha: f64) {
    let (r, g, b) = rgb(hex);
    c.set_source_rgba(r, g, b, alpha);
}

// ---- shapes ---------------------------------------------------------------

fn rounded(c: &Context, x: f64, y: f64, w: f64, h: f64, r: f64) {
    c.new_sub_path();
    c.arc(x + w - r, y + r, r, -PI / 2.0, 0.0);
    c.arc(x + w - r, y + h - r, r, 0.0, PI / 2.0);
    c.arc(x + r, y + h - r, r, PI / 2.0, PI);
    c.arc(x + r, y + r, r, PI, 1.5 * PI);
    c.close_path();
}

fn polygon(c: &Context, points: &[Point]) {
    c.new_sub_path();
    c.move_to(points[0].0, points[0].1);
    for p in &points[1..] {
        c.line_to(p.0, p.1);
    }
    c.close_path();
}

/// Add a path turned by `degrees` around the middle; the gradient stays vertical.
fn turned(c: &Context, degrees: f64, points: &[Point]) -> Drawn {
    c.save()?;
    c.translate(64.0, 64.0);
    c.rotate(degrees.to_radians());
    c.translate(-64.0, -64.0);
    polygon(c, points);
    c.restore()
}

fn gloss(c: &Context, p: &Palette, y0: f64, y1: f64) -> Drawn {
    let gradient = LinearGradient::new(0.0, y0, 0.0, y1);
    for (at, color) in [(0.0, &p.hi), (0.5, &p.body), (1.0, &p.lo)] {
        let (r, g, b) = rgb(color);
        gradient.add_color_stop_rgba(at, r, g, b, 1.0);
    }
    c.set_source(&gradient)
}

fn edge_glow(c: &Context, p: &Palette, path: &dyn Fn() -> Drawn, width: f64) -> Drawn {
    for (extra, alpha) in [(14.0, 0.09), (9.0, 0.16), (5.0, 0.23), (2.0, 0.30)] {
        path()?;
        paint(c, &p.rim, alpha);
        c.set_line_width(width + extra);
        c.stroke()?;
    }
    Ok(())
}

struct Style {
    /// Vertical extent of the body gradient.
    span: (f64, f64),
    rim: bool,
    width: f64,
    /// > 0 rounds every corner: the body is stroked as well as filled, so the
    /// > polygon is the *inner* shape and grow/2 is the corner radius.
    grow: f64,
}

/// Soft shadow, subtle glow, light hairline, dark outline, glossy accent body.
fn layers(c: &Context, p: &Palette, path: &dyn Fn() -> Drawn, style: Style) -> Drawn {
    let Style { span: (y0, y1), rim, width, grow } = style;
    c.set_line_join(LineJoin::Round);
    c.set_line_cap(LineCap::Round);
    let dark = grow + width;
    for (extra, alpha) in [(7.0, 0.07), (4.0, 0.10), (1.0, 0.14)] {
        c.save()?;
        c.translate(1.5, 3.5);
        path()?;
        c.set_source_rgba(0.0, 0.0, 0.0, alpha);
        c.set_line_width(dark + 5.0 + extra);
        c.stroke()?;
        c.restore()?;
    }
    edge_glow(c, p, path, if rim { dark + 5.0 } else { dark })?;
    if rim {
        path()?;
        paint(c, &p.rim, 0.95);
        c.set_line_width(dark + 5.0);
        c.stroke()?;
    }
    path()?;
    paint(c, &p.line, 1.0);
    c.set_line_width(dark);
    c.stroke()?;
    path()?;
    gloss(c, p, y0, y1)?;
    c.fill()?;
    if grow > 0.0 {
        path()?;
        gloss(c, p, y0, y1)?;
        c.set_line_width(grow);
        c.stroke()?;
    }
    Ok(())
}

/// Chunky rounded pointer: upright left edge, long right wing, notched tail.
const ARROW: [Point; 4] = [(27.0, 17.0), (98.0, 80.0), (58.0, 82.0), (33.0, 106.0)];
const ARROW_HOT: Point = (20.0, 10.0);

fn arrow(c: &Context, p: &Palette, scale: f64) -> Drawn {
    c.save()?;
    c.scale(scale, scale);
    let path = || {
        polygon(c, &ARROW);
        Ok(())
    };
    layers(c, p, &path, Style { span: (10.0, 112.0), rim: true, width: 8.0, grow: 16.0 })?;
    // glint down the left edge and across the wing
    c.set_line_cap(LineCap::Round);
    for (from, to, alpha, width) in
        [((26.0, 36.0), (30.0, 88.0), 0.5, 4.0), ((40.0, 34.0), (70.0, 58.0), 0.28, 3.0)]
    {
        c.new_path();
        c.move_to(from.0, from.1);
        c.line_to(to.0, to.1);
        c.set_source_rgba(1.0, 1.0, 1.0, alpha);
        c.set_line_width(width);
        c.stroke()?;
    }
    c.restore()
}

const DOUBLE_ARROW: [Point; 10] = [
    (10.0, 64.0), (42.0, 36.0), (42.0, 54.0), (86.0, 54.0), (86.0, 36.0), (118.0, 64.0), (86.0, 92.0), (86.0, 74.0),
    (42.0, 74.0), (42.0, 92.0),
];

fn resize(c: &Context, p: &Palette, degrees: f64) -> Drawn {
    let path = || turned(c, degrees, &DOUBLE_ARROW);
    layers(c, p, &path, Style { span: (20.0, 108.0), rim: false, width: 9.0, grow: 0.0 })
}

fn four_way(c: &Context, p: &Palette) -> Drawn {
    let arm = [(64.0, 6.0), (90.0, 34.0), (73.0, 34.0), (73.0, 55.0), (55.0, 55.0), (55.0, 34.0), (38.0, 34.0)];
    let path = || {
        for degrees in [0.0, 90.0, 180.0, 270.0] {
            turned(c, degrees, &arm)?;
        }
        rounded(c, 54.0, 54.0, 20.0, 20.0, 3.0);
        Ok(())
    };
    layers(c, p, &path, Style { span: (6.0, 122.0), rim: false, width: 9.0, grow: 0.0 })
}

/// A shape made of rounded boxes (x, y, width, height, radius).
fn boxes(c: &Context, p: &Palette, span: Point, parts: &[[f64; 5]]) -> Drawn {
    let path = || {
        for [x, y, w, h, r] in parts {
            rounded(c, *x, *y, *w, *h, *r);
        }
        Ok(())
    };
    layers(c, p, &path, Style { span, rim: true, width: 8.0, grow: 0.0 })
}

fn forbidden(c: &Context, p: &Palette) -> Drawn {
    c.set_line_cap(LineCap::Round);
    let ring = || {
        c.new_path();
        c.arc(64.0, 64.0, 42.0, 0.0, 2.0 * PI);
        Ok(())
    };
    let slash = || {
        c.new_path();
        c.move_to(34.0, 34.0);
        c.line_to(94.0, 94.0);
        Ok(())
    };
    edge_glow(c, p, &ring, 24.0)?;
    for (color, width) in [(&p.line, 24.0), (&p.error, 12.0)] {
        for path in [&ring as &dyn Fn() -> Drawn, &slash] {
            path()?;
            paint(c, color, 1.0);
            c.set_line_width(width);
            c.stroke()?;
        }
    }
    Ok(())
}

fn spinner(c: &Context, p: &Palette, (x, y): Point, radius: f64, width: f64, frame: usize) -> Drawn {
    const SEGMENTS: usize = 10;
    c.set_line_cap(LineCap::Round);
    let step = 2.0 * PI / SEGMENTS as f64;
    let spin = 2.0 * PI * frame as f64 / WAIT_FRAMES as f64;
    for i in 0..SEGMENTS {
        let from = spin + i as f64 * step;
        let segment = || {
            c.new_path();
            c.arc(x, y, radius, from, from + step * 0.52);
            Ok(())
        };
        edge_glow(c, p, &segment, width + 8.0)?;
        segment()?;
        paint(c, &p.line, 1.0);
        c.set_line_width(width + 8.0);
        c.stroke()?;
        segment()?;
        let t = i as f64 / (SEGMENTS - 1) as f64;
        paint(c, &mix(&p.body, &p.rim, t), 1.0 - 0.3 * t);
        c.set_line_width(width);
        c.stroke()?;
    }
    Ok(())
}

fn help(c: &Context, p: &Palette) -> Drawn {
    arrow(c, p, 0.82)?;
    c.save()?;
    c.translate(94.0, 94.0);
    let badge = || {
        c.new_path();
        c.arc(0.0, 0.0, 21.0, 0.0, 2.0 * PI);
        Ok(())
    };
    edge_glow(c, p, &badge, 0.0)?;
    badge()?;
    paint(c, &p.line, 1.0);
    c.fill()?;
    paint(c, &p.body, 1.0);
    c.select_font_face("sans-serif", cairo::FontSlant::Normal, cairo::FontWeight::Bold);
    c.set_font_size(32.0);
    let size = c.text_extents("?")?;
    c.move_to(-size.width() / 2.0 - size.x_bearing(), size.height() / 2.0);
    c.show_text("?")?;
    c.restore()
}

// ---- the theme ------------------------------------------------------------

struct Shape {
    /// The file, and the names that link to it.
    name: &'static str,
    aliases: &'static str,
    hot: Point,
    frames: usize,
    draw: fn(&Context, &Palette, usize) -> Drawn,
}

const MIDDLE: Point = (64.0, 64.0);

const SHAPES: [Shape; 13] = [
    Shape {
        name: "default",
        aliases: "left_ptr arrow top_left_arrow context-menu copy alias dnd-copy dnd-link zoom-in zoom-out right_ptr center_ptr",
        hot: ARROW_HOT, frames: 1, draw: |c, p, _| arrow(c, p, 1.0),
    },
    Shape { name: "help", aliases: "question_arrow whats_this left_ptr_help", hot: ARROW_HOT, frames: 1, draw: |c, p, _| help(c, p) },
    Shape {
        name: "text", aliases: "xterm ibeam vertical-text", hot: MIDDLE, frames: 1,
        draw: |c, p, _| boxes(c, p, (12.0, 116.0), &[[36.0, 12.0, 56.0, 15.0, 5.0], [56.0, 20.0, 16.0, 88.0, 3.0], [36.0, 101.0, 56.0, 15.0, 5.0]]),
    },
    Shape {
        name: "pointer", aliases: "hand2 hand1 pointing_hand grab openhand grabbing closedhand dnd-move",
        hot: (49.0, 8.0), frames: 1,
        draw: |c, p, _| boxes(c, p, (8.0, 118.0), &[
            [38.0, 8.0, 22.0, 76.0, 11.0], // index finger
            [60.0, 40.0, 21.0, 50.0, 10.0],
            [80.0, 46.0, 20.0, 46.0, 10.0],
            [99.0, 56.0, 18.0, 40.0, 9.0],
            [24.0, 62.0, 94.0, 56.0, 22.0], // palm
            [12.0, 66.0, 28.0, 30.0, 13.0], // thumb
        ]),
    },
    Shape { name: "move", aliases: "fleur all-scroll size_all", hot: MIDDLE, frames: 1, draw: |c, p, _| four_way(c, p) },
    Shape {
        name: "ew-resize",
        aliases: "sb_h_double_arrow h_double_arrow size_hor col-resize split_h e-resize w-resize left_side right_side",
        hot: MIDDLE, frames: 1, draw: |c, p, _| resize(c, p, 0.0),
    },
    Shape {
        name: "ns-resize",
        aliases: "sb_v_double_arrow v_double_arrow size_ver row-resize split_v n-resize s-resize top_side bottom_side",
        hot: MIDDLE, frames: 1, draw: |c, p, _| resize(c, p, 90.0),
    },
    Shape {
        name: "nwse-resize",
        aliases: "size_fdiag nw-resize se-resize bd_double_arrow top_left_corner bottom_right_corner",
        hot: MIDDLE, frames: 1, draw: |c, p, _| resize(c, p, 45.0),
    },
    Shape {
        name: "nesw-resize",
        aliases: "size_bdiag ne-resize sw-resize fd_double_arrow top_right_corner bottom_left_corner",
        hot: MIDDLE, frames: 1, draw: |c, p, _| resize(c, p, -45.0),
    },
    Shape {
        name: "crosshair", aliases: "cross tcross cross_reverse diamond_cross plus cell", hot: MIDDLE, frames: 1,
        draw: |c, p, _| boxes(c, p, (8.0, 120.0), &[[58.0, 8.0, 12.0, 112.0, 5.0], [8.0, 58.0, 112.0, 12.0, 5.0]]),
    },
    Shape {
        name: "not-allowed", aliases: "crossed_circle forbidden no-drop circle dnd-no-drop",
        hot: MIDDLE, frames: 1, draw: |c, p, _| forbidden(c, p),
    },
    Shape { name: "wait", aliases: "watch", hot: MIDDLE, frames: WAIT_FRAMES, draw: |c, p, f| spinner(c, p, MIDDLE, 40.0, 14.0, f) },
    Shape {
        name: "progress", aliases: "left_ptr_watch half-busy", hot: ARROW_HOT, frames: WAIT_FRAMES,
        draw: |c, p, f| {
            arrow(c, p, 0.8)?;
            spinner(c, p, (92.0, 92.0), 18.0, 8.0, f)
        },
    },
];

/// The pixels (native-endian ARGB) of one frame.
fn pixels(shape: &Shape, p: &Palette, size: i32, frame: usize) -> Result<Vec<u8>, cairo::Error> {
    let mut surface = ImageSurface::create(Format::ARgb32, size, size)?;
    {
        let c = Context::new(&surface)?;
        c.set_antialias(Antialias::Best);
        c.scale(f64::from(size) / DESIGN, f64::from(size) / DESIGN);
        (shape.draw)(&c, p, frame)?;
    }
    surface.flush();
    surface.data().map(|d| d.to_vec()).map_err(|_| cairo::Error::SurfaceFinished)
}

fn words(out: &mut Vec<u8>, values: &[u32]) {
    out.extend(values.iter().flat_map(|v| v.to_le_bytes()));
}

/// One Xcursor file: every size, every frame.
fn encode(shape: &Shape, p: &Palette) -> Result<Vec<u8>, cairo::Error> {
    const IMAGE: u32 = 0xFFFD_0002;
    let count = SIZES.len() * shape.frames;
    let mut head = b"Xcur".to_vec();
    words(&mut head, &[16, 0x10000, count as u32]);
    let mut body = Vec::new();
    for size in SIZES {
        let spot = |v: f64| ((v * f64::from(size) / DESIGN).round_ties_even() as u32).min(size as u32 - 1);
        for frame in 0..shape.frames {
            words(&mut head, &[IMAGE, size as u32, (16 + 12 * count + body.len()) as u32]);
            let delay = if shape.frames > 1 { WAIT_DELAY } else { 0 };
            let (s, x, y) = (size as u32, spot(shape.hot.0), spot(shape.hot.1));
            words(&mut body, &[36, IMAGE, s, 1, s, s, x, y, delay]);
            body.extend(pixels(shape, p, size, frame)?);
        }
    }
    head.extend(body);
    Ok(head)
}

pub fn build(t: &Theme, dest: &Path, name: &str) -> Result<(), String> {
    let folder = dest.join("cursors");
    std::fs::create_dir_all(&folder).map_err(|e| e.to_string())?;
    let palette = &Palette::new(t);
    let folder = &folder;
    std::thread::scope(|scope| {
        let jobs: Vec<_> = SHAPES.iter().map(|shape| scope.spawn(move || write(shape, palette, folder))).collect();
        jobs.into_iter().try_for_each(|job| job.join().unwrap_or(Err("drawing failed".into())))
    })?;
    let index = format!("[Icon Theme]\nName={name}\nComment=Dmon neon cursor\nInherits=Adwaita\n");
    std::fs::write(dest.join("index.theme"), index).map_err(|e| e.to_string())
}

fn write(shape: &Shape, p: &Palette, folder: &Path) -> Result<(), String> {
    // SAFETY: plain call; on Linux it lowers this drawing thread only, so that
    // the wallpaper's animation keeps its frames.
    unsafe { libc::setpriority(libc::PRIO_PROCESS, 0, 10) };
    let data = encode(shape, p).map_err(|e| e.to_string())?;
    let staged = folder.join(format!("{}.tmp", shape.name));
    let saved = || -> std::io::Result<()> {
        std::fs::write(&staged, &data)?;
        std::fs::rename(&staged, folder.join(shape.name))?;
        for alias in shape.aliases.split(' ') {
            let link = folder.join(alias);
            if link.symlink_metadata().is_ok() {
                std::fs::remove_file(&link)?;
            }
            std::os::unix::fs::symlink(shape.name, &link)?;
        }
        Ok(())
    };
    saved().map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::theme::repo_theme;

    #[test]
    fn light_themes_get_a_black_body_with_a_white_border() {
        let p = Palette::new(&repo_theme("frost"));
        assert_eq!((p.line.as_str(), p.rim.as_str()), ("#FFFFFF", "#FFFFFF"));
        for color in [&p.hi, &p.body, &p.lo] {
            let (r, g, b) = rgb(color);
            assert!(r.max(g).max(b) < 0.25);
        }
    }

    #[test]
    fn dark_themes_use_the_accent_and_the_background() {
        let t = repo_theme("void");
        let p = Palette::new(&t);
        assert_eq!([&*p.body, &*p.line, &*p.rim], [t.color("accent"), t.color("bg0"), t.color("fg")]);
    }

    #[test]
    fn writes_a_complete_xcursor_theme() {
        let dir = tempfile::tempdir().unwrap();
        build(&repo_theme("frost"), dir.path(), "Dmon").unwrap();
        build(&repo_theme("void"), dir.path(), "Dmon").unwrap(); // replaces the links
        let cursors = dir.path().join("cursors");
        let data = std::fs::read(cursors.join("default")).unwrap();
        assert!(data.starts_with(b"Xcur"));
        let pixels: i32 = SIZES.iter().map(|s| s * s * 4).sum();
        assert_eq!(data.len(), 16 + SIZES.len() * (12 + 36) + pixels as usize);
        assert_eq!(std::fs::read_link(cursors.join("left_ptr")).unwrap(), Path::new("default"));
        assert!(std::fs::read_dir(cursors).unwrap().flatten().all(|e| !e.path().to_string_lossy().ends_with(".tmp")));
    }
}
