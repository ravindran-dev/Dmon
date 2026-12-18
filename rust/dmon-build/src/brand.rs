//! Every Dmon logo asset, from the geometry in logo.rs.
//!
//! Output is deterministic: running it again only changes files when the logo does.
use crate::logo::{self, Scheme, n};
use crate::tools::{self, About, Result, file_name, text};
use std::path::Path;

/// At or below this many pixels the simplified mark is used.
const SMALL_MAX: u32 = 32;

fn write_changed(path: &Path, content: &str) -> Result {
    if let Some(dir) = path.parent() {
        tools::make_dir(dir)?;
    }
    if std::fs::read_to_string(path).is_ok_and(|old| old == content) { Ok(()) } else { tools::write(path, content) }
}

fn raster(svg: &Path, png: &Path, width: u32) -> Result {
    if let Some(dir) = png.parent() {
        tools::make_dir(dir)?;
    }
    tools::run("rsvg-convert", &["-w", &width.to_string(), &text(svg), "-o", &text(png)], b"").map(drop)
}

/// App tile for 16-32 px: same tile, the simplified lion.
fn small_app_icon() -> String {
    let view @ (x, y, s, _) = logo::square(1.22);
    let tile = format!(r##"<rect x="{x:.1}" y="{y:.1}" width="{s:.1}" height="{s:.1}" rx="{:.1}" fill="#101419"/>"##, s * 0.22);
    logo::svg(view, &(tile + "\n  " + &logo::mark_group(Scheme::Dark, true)), "Dmon")
}

/// Animated lion (CSS keyframes) mirroring the Dmon Awakening boot intro: the
/// lime mane gathers from the centre, the lion fades in around it and a light
/// sweeps across. With prefers-reduced-motion the finished lion shows at once.
fn awakening() -> String {
    let (silhouette, white, lime) = (logo::layer("silhouette"), logo::layer("white"), logo::layer("lime"));
    let quarters: String = logo::quarters().iter().enumerate().map(|(i, (x, y, w, h))| {
        format!(r#"<clipPath id="q{i}"><rect x="{}" y="{}" width="{}" height="{}"/></clipPath>"#, n(*x), n(*y), n(*w), n(*h))
    }).collect();
    let mane: String = (0..4).map(|i| {
        format!(r#"<g class="tile t{i}"><path d="{lime}" fill="{}" clip-path="url(#q{i})"/></g>"#, logo::LION_LIME)
    }).collect();
    let inner = format!(
        "<defs><style>{}</style>{quarters}<clipPath id=\"bodyclip\"><path d=\"{silhouette}\"/></clipPath>\
         <linearGradient id=\"sw\" x1=\"0\" x2=\"1\"><stop offset=\"0\" stop-color=\"#fff\" stop-opacity=\"0\"/>\
         <stop offset=\".5\" stop-color=\"#fff\" stop-opacity=\".55\"/><stop offset=\"1\" stop-color=\"#fff\" stop-opacity=\"0\"/></linearGradient>\
         <radialGradient id=\"glow\"><stop offset=\"0\" stop-color=\"{lime_colour}\"/><stop offset=\"1\" stop-color=\"{lime_colour}\" stop-opacity=\"0\"/></radialGradient></defs>\n  \
         <circle class=\"pt\" cx=\"0\" cy=\"0\" r=\"72\" fill=\"url(#glow)\"/>\n  \
         <g class=\"body\"><path d=\"{silhouette}\" fill=\"{}\"/><path d=\"{white}\" fill=\"{}\"/></g>\n  {mane}\n  \
         <g clip-path=\"url(#bodyclip)\"><rect class=\"sweep\" x=\"-650\" y=\"-930\" width=\"340\" height=\"1860\" fill=\"url(#sw)\" \
         transform=\"rotate(18)\"/></g>",
        include_str!("../assets/awakening.css"),
        logo::LION_INK,
        logo::LION_WHITE,
        lime_colour = logo::LION_LIME,
    );
    logo::svg(logo::square(1.2), &inner, "Dmon")
}

#[derive(Clone, Copy, PartialEq)]
enum Part {
    Body,
    Accent,
}

/// The lion's black is left to the terminal's background, as on a dark panel.
fn part([r, g, b, a]: [f64; 4]) -> Option<Part> {
    if a < 120.0 || r.max(g).max(b) < 90.0 {
        None
    } else if g > r + 25.0 && g > b + 60.0 {
        Some(Part::Accent)
    } else {
        Some(Part::Body)
    }
}

/// Half-block rendering of the lion: plain, and coloured for fastfetch
/// ($1 white, $2 lime). Each character is two pixels tall.
fn ascii(svg: &Path, columns: u32) -> Result<(String, String)> {
    let png = tools::run("rsvg-convert", &["-w", &columns.to_string(), &text(svg)], b"")?;
    let mut decoder = png::Decoder::new(png.as_slice());
    decoder.set_transformations(png::Transformations::normalize_to_color8() | png::Transformations::ALPHA);
    let mut reader = decoder.read_info().about("rsvg-convert's picture")?;
    let mut data = vec![0; reader.output_buffer_size()];
    let info = reader.next_frame(&mut data).about("rsvg-convert's picture")?;
    let (w, h) = (info.width as usize, info.height as usize);
    let at = |x: usize, y: usize| {
        let pixel = (y < h).then(|| &data[(y * w + x) * 4..][..4])?;
        part([pixel[0], pixel[1], pixel[2], pixel[3]].map(f64::from))
    };
    let (mut plain, mut coloured) = (Vec::new(), Vec::new());
    for y in (0..h).step_by(2) {
        let (mut row, mut row_coloured, mut current) = (String::new(), String::new(), None);
        for x in 0..w {
            let (glyph, colour) = match (at(x, y), at(x, y + 1)) {
                (None, None) => (' ', None),
                (Some(top), Some(bottom)) => {
                    let rank = |p: Part| [Part::Accent, Part::Body].iter().position(|o| *o == p);
                    ('█', Some(if rank(bottom) < rank(top) { bottom } else { top }))
                }
                (Some(top), None) => ('▀', Some(top)),
                (None, Some(bottom)) => ('▄', Some(bottom)),
            };
            row.push(glyph);
            if colour.is_some() && colour != current {
                row_coloured += if colour == Some(Part::Accent) { "$2" } else { "$1" };
                current = colour;
            }
            row_coloured.push(glyph);
        }
        plain.push(row.trim_end().to_string());
        coloured.push(row_coloured.trim_end().to_string());
    }
    let first = plain.iter().position(|r| !r.is_empty()).unwrap_or(0);
    let last = plain.iter().rposition(|r| !r.is_empty()).map_or(0, |l| l + 1);
    let joined = |rows: &[String]| rows[first..last].join("\n") + "\n";
    Ok((joined(&plain), joined(&coloured)))
}

fn masters() -> [(&'static str, String); 18] {
    use Scheme::{Accent, Black, Dark, Light, Symbolic, White};
    [
        ("dmon-mark", logo::mark(Dark, false, 0.08)),
        ("dmon-mark-light", logo::mark(Light, false, 0.08)),
        ("dmon-mark-white", logo::mark(White, false, 0.08)),
        ("dmon-mark-black", logo::mark(Black, false, 0.08)),
        ("dmon-mark-accent", logo::mark(Accent, false, 0.08)),
        ("dmon-mark-small", logo::mark(Dark, true, 0.08)),
        ("dmon-mark-small-light", logo::mark(Light, true, 0.08)),
        ("dmon-symbolic", logo::mark(Symbolic, true, 0.02)),
        ("dmon-app-icon", logo::app_icon()),
        ("dmon-app-icon-small", small_app_icon()),
        ("dmon-wordmark", logo::wordmark_svg(logo::WHITE)),
        ("dmon-wordmark-light", logo::wordmark_svg(logo::INK)),
        ("dmon-lockup-horizontal", logo::horizontal(Dark)),
        ("dmon-lockup-horizontal-light", logo::horizontal(Light)),
        ("dmon-lockup-vertical", logo::vertical(Dark, false)),
        ("dmon-lockup-vertical-light", logo::vertical(Light, false)),
        ("dmon-lockup-vertical-tagline", logo::vertical(Dark, true)),
        ("dmon-awakening", awakening()),
    ]
}

pub fn build() -> Result {
    tools::need(&["rsvg-convert", "magick"])?;
    let out = tools::repo()?.join("assets/brand");
    let svg = |name: &str| out.join("svg").join(format!("{name}.svg"));
    let png = |name: String| out.join("png").join(name + ".png");
    for (name, content) in masters() {
        write_changed(&svg(name), &content)?;
    }
    write_changed(&svg("favicon"), &small_app_icon())?;

    for size in [16, 24, 32, 48, 64, 128, 256, 512, 1024] {
        let small = if size <= SMALL_MAX { "-small" } else { "" };
        raster(&svg(&format!("dmon-app-icon{small}")), &png(format!("app-icon/dmon-{size}")), size)?;
        raster(&svg(&format!("dmon-mark{small}")), &png(format!("mark/dmon-mark-{size}")), size)?;
        raster(&svg(&format!("dmon-mark{small}-light")), &png(format!("mark-light/dmon-mark-light-{size}")), size)?;
    }
    let white = tools::read(&svg("dmon-symbolic"))?.replace("currentColor", logo::WHITE);
    let tray = out.join("png/tray/.tmp.svg");
    write_changed(&tray, &white)?;
    for size in [16, 22, 24, 32] {
        raster(&tray, &png(format!("tray/dmon-tray-{size}")), size)?;
    }
    tools::remove(&tray)?;
    for name in ["white", "black", "accent"] {
        raster(&svg(&format!("dmon-mark-{name}")), &png(format!("mono/dmon-mark-{name}-1024")), 1024)?;
    }
    for name in ["lockup-horizontal", "lockup-horizontal-light", "lockup-vertical", "lockup-vertical-light",
                 "lockup-vertical-tagline", "wordmark", "wordmark-light"] {
        for width in [1024, 2048] {
            raster(&svg(&format!("dmon-{name}")), &png(format!("lockup/dmon-{name}-{width}")), width)?;
        }
    }
    let sizes = [16, 32, 48].map(|s| text(&png(format!("app-icon/dmon-{s}"))));
    tools::run("magick", &[&sizes[0], &sizes[1], &sizes[2], &text(&out.join("favicon.ico"))], b"")?;

    let tight = out.join("ascii/.mark.svg");
    write_changed(&tight, &logo::tight_mark())?;
    let (plain, coloured) = ascii(&tight, 32)?;
    tools::remove(&tight)?;
    write_changed(&out.join("ascii/dmon.txt"), &plain)?;
    write_changed(&out.join("ascii/dmon-fastfetch.txt"), &coloured)?;
    println!("brand assets: {} files in assets/{}", tools::files(&out)?.len(), file_name(&out));
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_shipped_svgs_are_the_ones_built_here() {
        let svg = tools::repo().unwrap().join("assets/brand/svg");
        for (name, content) in masters() {
            assert!(tools::read(&svg.join(format!("{name}.svg"))).unwrap() == content, "{name}.svg: run dmon-build brand");
        }
    }
}
