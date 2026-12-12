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

/// App tile for 16-32 px: same tile, heavier simplified mark.
fn small_app_icon() -> String {
    let view @ (x, y, s, _) = logo::square(true, 1.30);
    let tile = format!(r##"<rect x="{x:.1}" y="{y:.1}" width="{s:.1}" height="{s:.1}" rx="{:.1}" fill="#101419"/>"##, s * 0.22);
    logo::svg(view, &(tile + "\n  " + &logo::mark_group(Scheme::Dark, true)), "Dmon")
}

/// Animated mark (CSS keyframes) mirroring the Dmon Awakening boot intro. With
/// prefers-reduced-motion the finished mark shows immediately.
fn awakening() -> String {
    let (lime, white) = (logo::LIME, logo::WHITE);
    let (body, tab) = (logo::body_path(&logo::NORMAL), logo::tab_path(&logo::NORMAL));
    let tiles: String = logo::tiles().iter().enumerate().map(|(i, (x, y, lit))| {
        let fill = if *lit { lime } else { logo::SLATE };
        format!(r#"<rect class="tile t{i}" x="{x:.1}" y="{y:.1}" width="{t}" height="{t}" rx="{}" fill="{fill}"/>"#, n(logo::TILE_R), t = n(logo::TILE))
    }).collect();
    let inner = format!(
        "<defs><style>{}</style><clipPath id=\"bodyclip\"><path d=\"{body}\"/></clipPath>\
         <linearGradient id=\"sw\" x1=\"0\" x2=\"1\"><stop offset=\"0\" stop-color=\"#fff\" stop-opacity=\"0\"/>\
         <stop offset=\".5\" stop-color=\"#fff\" stop-opacity=\".55\"/><stop offset=\"1\" stop-color=\"#fff\" stop-opacity=\"0\"/></linearGradient>\
         <radialGradient id=\"glow\"><stop offset=\"0\" stop-color=\"{lime}\"/><stop offset=\"1\" stop-color=\"{lime}\" stop-opacity=\"0\"/></radialGradient></defs>\n  \
         <circle class=\"pt\" cx=\"0\" cy=\"0\" r=\"46\" fill=\"url(#glow)\"/>\n  {tiles}\n  \
         <path class=\"body\" d=\"{body}\" fill=\"{white}\" stroke=\"{white}\" stroke-width=\"2\" stroke-dasharray=\"2400\"/>\n  \
         <path class=\"tab\" d=\"{tab}\" fill=\"{lime}\"/>\n  \
         <g clip-path=\"url(#bodyclip)\"><rect class=\"sweep\" x=\"-420\" y=\"-600\" width=\"220\" height=\"1200\" fill=\"url(#sw)\" \
         transform=\"rotate(18)\"/></g>",
        include_str!("../assets/awakening.css")
    );
    logo::svg(logo::square(false, 1.2), &inner, "Dmon")
}

#[derive(Clone, Copy, PartialEq)]
enum Part {
    Body,
    Accent,
    Tile,
}

fn part([r, g, b, a]: [f64; 4]) -> Option<Part> {
    if a < 120.0 {
        None
    } else if g > r + 25.0 && g > b + 60.0 {
        Some(Part::Accent)
    } else if r > 150.0 {
        Some(Part::Body)
    } else {
        Some(Part::Tile)
    }
}

/// Half-block rendering of the mark: plain, and coloured for fastfetch
/// ($1 body, $2 accent, $3 tile). Each character is two pixels tall.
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
                    let rank = |p: Part| [Part::Accent, Part::Body, Part::Tile].iter().position(|o| *o == p);
                    ('█', Some(if rank(bottom) < rank(top) { bottom } else { top }))
                }
                (Some(top), None) => ('▀', Some(top)),
                (None, Some(bottom)) => ('▄', Some(bottom)),
            };
            row.push(glyph);
            if colour.is_some() && colour != current {
                row_coloured += match colour {
                    Some(Part::Body) => "$1",
                    Some(Part::Accent) => "$2",
                    _ => "$3",
                };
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
    let (plain, coloured) = ascii(&tight, 26)?;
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
