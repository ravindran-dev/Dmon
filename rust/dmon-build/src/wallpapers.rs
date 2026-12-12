//! Dmon wallpaper collection: original, generated, exact for each resolution.
//!
//! Each collection comes in a branded and a logo-free variant:
//!   void      dark architectural tiling, one lime tile
//!   geometry  field of 2x2 tile clusters radiating from a focal point
//!   minimal   quiet gradient; the branded variant carries a faint mark
use crate::logo::{self, LIME, Scheme};
use crate::random::Random;
use crate::tools::{self, About, Result, text};
use serde_json::Value;
use std::path::Path;
use std::process::Command;

const ALL: [&str; 5] = ["1920x1080", "2560x1440", "3840x2160", "3440x1440", "1080x1920"];
const DEFAULT: &str = "2560x1440";

fn background(w: f64, h: f64, fx: f64, fy: f64) -> String {
    format!(
        "<defs><radialGradient id=\"bg\" cx=\"{fx}\" cy=\"{fy}\" r=\"{:.2}\" gradientUnits=\"objectBoundingBox\">\
         <stop offset=\"0\" stop-color=\"#151B22\"/><stop offset=\".55\" stop-color=\"#101419\"/>\
         <stop offset=\"1\" stop-color=\"#090B0E\"/></radialGradient>\
         <radialGradient id=\"glow\"><stop offset=\"0\" stop-color=\"{LIME}\" stop-opacity=\".22\"/>\
         <stop offset=\"1\" stop-color=\"{LIME}\" stop-opacity=\"0\"/></radialGradient></defs>\
         <rect width=\"{w}\" height=\"{h}\" fill=\"url(#bg)\"/>",
        w.max(h) / w.min(h) * 0.9
    )
}

fn split(rng: &mut Random, (x, y, w, h): logo::View, depth: u32, smallest: f64, out: &mut Vec<logo::View>) {
    if depth == 0 || (w < smallest * 2.0 && h < smallest * 2.0) {
        out.push((x, y, w, h));
        return;
    }
    let across = if rng.random() > 0.2 { w > h } else { w <= h };
    let ratio = rng.choice(&[0.5, 0.382, 0.618, 0.5]);
    if across && w >= smallest * 2.0 {
        let a = w * ratio;
        split(rng, (x, y, a, h), depth - 1, smallest, out);
        split(rng, (x + a, y, w - a, h), depth - 1, smallest, out);
    } else if h >= smallest * 2.0 {
        let a = h * ratio;
        split(rng, (x, y, w, a), depth - 1, smallest, out);
        split(rng, (x, y + a, w, h - a), depth - 1, smallest, out);
    } else {
        out.push((x, y, w, h));
    }
}

fn void(w: f64, h: f64) -> String {
    let s = w.min(h) / 1440.0;
    let mut rng = Random::new(7);
    let portrait = h > w;
    // the tiled structure is on the right (or below); generous empty space elsewhere
    let region = if portrait { (0.06 * w, 0.40 * h, 0.88 * w, 0.50 * h) } else { (0.46 * w, 0.14 * h, 0.48 * w, 0.72 * h) };
    let mut tiles = Vec::new();
    split(&mut rng, region, 4, 120.0 * s, &mut tiles);
    let gap = 14.0 * s;
    let mut out = if portrait { background(w, h, 0.5, 0.62) } else { background(w, h, 0.72, 0.4) };
    // accent: the smallest tile in the upper half of the structure
    let upper = |t: &logo::View| t.1 + t.3 / 2.0 < region.1 + region.3 / 2.0;
    let any = tiles.iter().any(upper);
    let candidates = tiles.iter().enumerate().filter(|(_, t)| !any || upper(t));
    let accent = candidates.min_by(|a, b| (a.1.2 * a.1.3).total_cmp(&(b.1.2 * b.1.3))).map(|t| t.0);
    for (i, (x, y, tw, th)) in tiles.into_iter().enumerate() {
        let (x, y, tw, th) = (x + gap / 2.0, y + gap / 2.0, tw - gap, th - gap);
        let alpha = 0.025 + 0.05 * rng.random();
        let tile = format!(r#"<rect x="{x:.1}" y="{y:.1}" width="{tw:.1}" height="{th:.1}" rx="{:.1}""#, 10.0 * s);
        if Some(i) == accent {
            out += &format!(r#"<circle cx="{:.1}" cy="{:.1}" r="{:.1}" fill="url(#glow)" opacity=".7"/>"#,
                            x + tw / 2.0, y + th / 2.0, tw.max(th) * 1.1);
            out += &format!(r#"{tile} fill="{LIME}" fill-opacity=".72"/>"#);
        } else {
            out += &format!(r##"{tile} fill="#FFFFFF" fill-opacity="{alpha:.3}" stroke="#FFFFFF" stroke-opacity=".06" stroke-width="{:.1}"/>"##,
                            (1.2 * s).max(1.0));
        }
    }
    out
}

fn geometry(w: f64, h: f64) -> String {
    let s = w.min(h) / 1440.0;
    let (cell, t, g) = (64.0 * s, 26.0 * s, 6.0 * s);
    let (fx, fy) = if w >= h { (0.68 * w, 0.46 * h) } else { (0.5 * w, 0.6 * h) };
    let mut out = background(w, h, fx / w, fy / h);
    let mut rng = Random::new(3);
    let reach = (w * w + h * h).sqrt() * 0.42;
    let mut lit = None;
    for row in 0..=(h / cell).floor() as u32 {
        for column in 0..=(w / cell).floor() as u32 {
            let (cx, cy) = (f64::from(column) * cell + cell / 2.0, f64::from(row) * cell + cell / 2.0);
            let distance = ((cx - fx).powi(2) + (cy - fy).powi(2)).sqrt();
            let alpha = (1.0 - distance / reach).max(0.0).powf(2.2) * 0.16;
            if alpha < 0.008 {
                continue;
            }
            for (dx, dy) in [(0.0, 0.0), (1.0, 0.0), (0.0, 1.0), (1.0, 1.0)] {
                let x = cx - t - g / 2.0 + dx * (t + g);
                let y = cy - t - g / 2.0 + dy * (t + g);
                let alpha = alpha * (0.6 + 0.4 * rng.random());
                out += &format!(r##"<rect x="{x:.1}" y="{y:.1}" width="{t:.1}" height="{t:.1}" rx="{:.1}" fill="#FFFFFF" fill-opacity="{alpha:.3}"/>"##, 5.0 * s);
            }
            if lit.is_none() && distance < cell {
                lit = Some((cx + g / 2.0, cy - t - g / 2.0));
            }
        }
    }
    if let Some((x, y)) = lit {
        out += &format!(r#"<circle cx="{:.1}" cy="{:.1}" r="{:.1}" fill="url(#glow)"/>"#, x + t / 2.0, y + t / 2.0, t * 5.0);
        out += &format!(r#"<rect x="{x:.1}" y="{y:.1}" width="{t:.1}" height="{t:.1}" rx="{:.1}" fill="{LIME}"/>"#, 5.0 * s);
    }
    out
}

fn mark(w: f64, h: f64, centre: bool) -> String {
    let s = w.min(h) / 1440.0;
    let (x0, y0, x1, y1) = logo::bbox(&logo::NORMAL);
    let size = if centre { 220.0 } else { 46.0 } * s;
    let k = size / (y1 - y0);
    let (tx, ty, opacity) = if centre {
        (w / 2.0 - (x1 + x0) / 2.0 * k, h * 0.44 - size / 2.0, "0.1")
    } else {
        (w - 64.0 * s - (x1 - x0) * k, h - 64.0 * s - size, "0.55")
    };
    format!(r#"<g opacity="{opacity}" transform="translate({:.1} {:.1}) scale({k:.5})">{}</g>"#,
            tx - x0 * k, ty - y0 * k, logo::mark_group(Scheme::Dark, false))
}

fn output_sizes() -> Vec<String> {
    let asked = Command::new("swaymsg").args(["-t", "get_outputs"]).output().ok().filter(|o| o.status.success());
    let outputs: Value = asked.and_then(|o| serde_json::from_slice(&o.stdout).ok()).unwrap_or_default();
    let mut sizes: Vec<String> = outputs.as_array().into_iter().flatten().filter_map(|o| {
        let (w, h) = (o["current_mode"]["width"].as_u64()?, o["current_mode"]["height"].as_u64()?);
        let turned = matches!(o["transform"].as_str(), Some("90" | "270" | "flipped-90" | "flipped-270"));
        (w > 0).then(|| if turned { format!("{h}x{w}") } else { format!("{w}x{h}") })
    }).collect();
    sizes.sort();
    sizes.dedup();
    if sizes.is_empty() { vec![DEFAULT.into()] } else { sizes }
}

pub fn build(out: &Path, sizes: Option<&str>, all: bool) -> Result {
    tools::need(&["rsvg-convert"])?;
    let sizes = match sizes {
        _ if all => ALL.map(String::from).to_vec(),
        Some(sizes) => sizes.split(',').map(str::to_lowercase).collect(),
        None => output_sizes(),
    };
    tools::make_dir(out)?;
    let mut count = 0;
    for size in &sizes {
        let parsed = size.split_once('x').and_then(|(w, h)| Some((w.parse::<u32>().ok()?, h.parse::<u32>().ok()?)));
        let (w, h) = parsed.filter(|(w, h)| *w > 0 && *h > 0).ok_or(size).about("not a size like 2560x1440")?;
        let (w, h) = (f64::from(w), f64::from(h));
        for (name, picture, centre) in [("void", void(w, h), false), ("geometry", geometry(w, h), false), ("minimal", background(w, h, 0.5, 0.42), true)] {
            for branded in [false, true] {
                let body = if branded { picture.clone() + &mark(w, h, centre) } else { picture.clone() };
                let svg = format!(r#"<svg xmlns="http://www.w3.org/2000/svg" width="{w}" height="{h}" viewBox="0 0 {w} {h}">{body}</svg>"#);
                let file = out.join(format!("dmon-{name}{}-{size}.png", if branded { "" } else { "-clean" }));
                tools::run("rsvg-convert", &["-o", &text(&file)], svg.as_bytes())?;
                count += 1;
            }
        }
    }
    println!("{count} wallpapers in {} ({})", out.display(), sizes.join(", "));
    Ok(())
}
