//! Prepares the logo artwork: ../assets/lion.png is the lion cut out with a clean
//! edge, for wherever it is shown in full colour, and ../assets/lion.svg has the
//! flat shapes traced from it, for one colour and for small sizes.
//!
//! The picture is read as smooth fields (how opaque, how white, how lime) and
//! each layer is the outline of one field at one level, so edges land between
//! pixels where the artwork's own soft edges put them. Corners stay sharp and
//! everything between them becomes a few curves.
//!
//! Layers, in drawing units with (0, 0) at the centre of the lion's box:
//!   silhouette         everything that is not see-through
//!   white, lime        its greys and its limes
//!   light / dark       one colour, for dark / light backgrounds
//!   small-*            the same without slivers, for 16-32 px
use crate::tools::{self, About, Result};
use std::path::Path;

/// The longer side of the lion in drawing units, whatever the artwork's size:
/// the lockups, wallpapers and the boot animation are laid out around it.
const SIZE: f64 = 1155.0;
/// The level (0-255) at which a shade counts as white or lime.
const FLAT: f64 = 105.0;
/// The artwork glows outwards and the glow ends raggedly. Its opacity between
/// these two becomes the soft edge of the cut-out; what is fainter goes.
const EDGE: (f64, f64) = (165.0, 238.0);

type Point = (f64, f64);

fn add(a: Point, b: Point) -> Point {
    (a.0 + b.0, a.1 + b.1)
}
fn sub(a: Point, b: Point) -> Point {
    (a.0 - b.0, a.1 - b.1)
}
fn mul(a: Point, k: f64) -> Point {
    (a.0 * k, a.1 * k)
}
fn dot(a: Point, b: Point) -> f64 {
    a.0 * b.0 + a.1 * b.1
}
fn unit(a: Point) -> Point {
    let length = dot(a, a).sqrt();
    if length < 1e-9 { (0.0, 0.0) } else { mul(a, 1.0 / length) }
}

/// One number per pixel.
#[derive(Clone)]
struct Field {
    w: usize,
    h: usize,
    data: Vec<f64>,
}

impl Field {
    /// Outside the picture there is nothing.
    fn at(&self, x: isize, y: isize) -> f64 {
        let inside = x >= 0 && y >= 0 && (x as usize) < self.w && (y as usize) < self.h;
        if inside { self.data[y as usize * self.w + x as usize] } else { 0.0 }
    }

    fn with(&self, other: &Field, f: impl Fn(f64, f64) -> f64) -> Field {
        let data = self.data.iter().zip(&other.data).map(|(a, b)| f(*a, *b)).collect();
        Field { data, ..*self }
    }

    fn blurred(&self, sigma: f64) -> Field {
        let reach = (sigma * 3.0).ceil() as isize;
        let weights: Vec<f64> = (-reach..=reach).map(|i| (-(i * i) as f64 / (2.0 * sigma * sigma)).exp()).collect();
        let total: f64 = weights.iter().sum();
        let pass = |from: &Field, dx: isize, dy: isize| {
            let one = |i: usize| {
                let (x, y) = ((i % from.w) as isize, (i / from.w) as isize);
                let sum: f64 = weights.iter().zip(-reach..).map(|(w, k)| w * from.at(x + dx * k, y + dy * k)).sum();
                sum / total
            };
            Field { w: from.w, h: from.h, data: (0..from.data.len()).map(one).collect() }
        };
        pass(&pass(self, 1, 0), 0, 1)
    }

    /// The closed outlines of everything above `level`, that side always on the
    /// same hand: holes run the other way round.
    fn outlines(&self, level: f64) -> Vec<Vec<Point>> {
        // Every crossing lies on one pixel edge, so an edge names a point.
        type Edge = (isize, isize, bool);
        let mut next = std::collections::BTreeMap::<Edge, Edge>::new();
        let cross = |(x, y, down): Edge| {
            let (a, b) = (self.at(x, y), if down { self.at(x, y + 1) } else { self.at(x + 1, y) });
            let t = if (b - a).abs() < 1e-9 { 0.5 } else { ((level - a) / (b - a)).clamp(0.0, 1.0) };
            // a pixel's value belongs to its middle
            let (x, y) = (x as f64 + 0.5, y as f64 + 0.5);
            if down { (x, y + t) } else { (x + t, y) }
        };
        for y in -1..self.h as isize {
            for x in -1..self.w as isize {
                let corners = [self.at(x, y), self.at(x + 1, y), self.at(x + 1, y + 1), self.at(x, y + 1)];
                let on = corners.map(|v| v > level);
                let sides: [Edge; 4] = [(x, y, false), (x + 1, y, true), (x, y + 1, false), (x, y, true)];
                // clockwise round the cell: where the inside begins, and where it ends
                let enters: Vec<usize> = (0..4).filter(|i| !on[*i] && on[(i + 1) % 4]).collect();
                let leaves: Vec<usize> = (0..4).filter(|i| on[*i] && !on[(i + 1) % 4]).collect();
                let joined = corners.iter().sum::<f64>() / 4.0 > level;
                for start in &enters {
                    // two separate corners: joined through the middle or not
                    let after = |n: &usize| (n + 4 - start) % 4;
                    let end = if enters.len() == 2 && joined { leaves.iter().max_by_key(|n| after(n)) } else { leaves.iter().min_by_key(|n| after(n)) };
                    if let Some(end) = end {
                        next.insert(sides[*start], sides[*end]);
                    }
                }
            }
        }
        let mut found = Vec::new();
        while let Some((&first, _)) = next.first_key_value() {
            let (mut outline, mut edge) = (Vec::new(), first);
            while let Some(to) = next.remove(&edge) {
                outline.push(cross(edge));
                edge = to;
            }
            found.push(outline);
        }
        found
    }
}

fn area(outline: &[Point]) -> f64 {
    let turned = outline.iter().zip(outline.iter().cycle().skip(1));
    turned.map(|(a, b)| a.0 * b.1 - b.0 * a.1).sum::<f64>().abs() / 2.0
}

/// Where the outline turns sharply, looking `REACH` points each way.
fn corners(outline: &[Point]) -> Vec<usize> {
    const REACH: usize = 5;
    let n = outline.len();
    if n < 4 * REACH {
        return Vec::new();
    }
    let turn: Vec<f64> = (0..n).map(|i| {
        let here = outline[i];
        dot(unit(sub(here, outline[(i + n - REACH) % n])), unit(sub(outline[(i + REACH) % n], here)))
    }).collect();
    let sharpest = |i: &usize| {
        (1..=REACH).all(|k| turn[*i] < turn[(i + k) % n] && turn[*i] <= turn[(i + n - k) % n])
    };
    (0..n).filter(|i| turn[*i] < 0.68).filter(sharpest).collect()
}

/// Curves through `points`, never further off than `error` (Schneider's method).
fn fit(points: &[Point], start: Point, end: Point, error: f64, out: &mut Vec<[Point; 3]>) {
    let (first, last) = (points[0], points[points.len() - 1]);
    let straight = {
        let d = sub(last, first);
        dot(d, d).sqrt() / 3.0
    };
    if points.len() <= 2 {
        return out.push([add(first, mul(start, straight)), add(last, mul(end, straight)), last]);
    }
    let mut at = vec![0.0];
    for pair in points.windows(2) {
        let d = sub(pair[1], pair[0]);
        at.push(at[at.len() - 1] + dot(d, d).sqrt());
    }
    let total = at[at.len() - 1].max(1e-9);
    at.iter_mut().for_each(|t| *t /= total);
    let mut worst = (0.0, points.len() / 2);
    for _ in 0..5 {
        let (mut c, mut x) = ([[0.0; 2]; 2], [0.0; 2]);
        for (p, t) in points.iter().zip(&at) {
            let (t, u) = (*t, 1.0 - *t);
            let (b0, b1, b2, b3) = (u * u * u, 3.0 * t * u * u, 3.0 * t * t * u, t * t * t);
            let (a1, a2) = (mul(start, b1), mul(end, b2));
            let rest = sub(*p, add(mul(first, b0 + b1), mul(last, b2 + b3)));
            c[0][0] += dot(a1, a1);
            c[0][1] += dot(a1, a2);
            c[1][1] += dot(a2, a2);
            x[0] += dot(a1, rest);
            x[1] += dot(a2, rest);
        }
        let det = c[0][0] * c[1][1] - c[0][1] * c[0][1];
        let (mut a, mut b) = if det.abs() < 1e-12 { (0.0, 0.0) } else {
            ((x[0] * c[1][1] - x[1] * c[0][1]) / det, (c[0][0] * x[1] - c[0][1] * x[0]) / det)
        };
        // handles that point backwards or shoot past the end make loops
        if a < straight * 0.05 || b < straight * 0.05 || a > total * 1.2 || b > total * 1.2 {
            (a, b) = (straight, straight);
        }
        let curve = [first, add(first, mul(start, a)), add(last, mul(end, b)), last];
        let on = |t: f64| {
            let u = 1.0 - t;
            [u * u * u, 3.0 * t * u * u, 3.0 * t * t * u, t * t * t].iter().zip(curve).fold((0.0, 0.0), |s, (k, p)| add(s, mul(p, *k)))
        };
        worst = (0.0, points.len() / 2);
        for (i, (p, t)) in points.iter().zip(&at).enumerate() {
            let d = sub(*p, on(*t));
            if dot(d, d) > worst.0 {
                worst = (dot(d, d), i);
            }
        }
        if worst.0 <= error * error {
            return out.push([curve[1], curve[2], last]);
        }
        // move each point's place on the curve closer to it (Newton's method)
        for (p, t) in points.iter().zip(&mut at) {
            let u = 1.0 - *t;
            let d1 = [3.0 * u * u, 6.0 * *t * u, 3.0 * *t * *t].iter().enumerate()
                .fold((0.0, 0.0), |s, (i, k)| add(s, mul(sub(curve[i + 1], curve[i]), *k)));
            let bend = |i: usize| add(sub(curve[i + 2], mul(curve[i + 1], 2.0)), curve[i]);
            let d2 = add(mul(bend(0), 6.0 * u), mul(bend(1), 6.0 * *t));
            let off = sub(on(*t), *p);
            let slope = dot(d1, d1) + dot(off, d2);
            if slope.abs() > 1e-9 {
                *t = (*t - dot(off, d1) / slope).clamp(0.0, 1.0);
            }
        }
    }
    let middle = worst.1.clamp(1, points.len() - 2);
    let through = unit(sub(points[(middle + 2).min(points.len() - 1)], points[middle.saturating_sub(2)]));
    fit(&points[..=middle], start, mul(through, -1.0), error, out);
    fit(&points[middle..], through, end, error, out);
}

fn curves(outline: &[Point], error: f64) -> (Point, Vec<[Point; 3]>) {
    let n = outline.len();
    let mut stops = corners(outline);
    let round = stops.is_empty();
    if round {
        stops.push(0);
    }
    let mut out = Vec::new();
    for (k, &from) in stops.iter().enumerate() {
        let to = stops[(k + 1) % stops.len()];
        let count = if to > from { to - from } else { to + n - from };
        let part: Vec<Point> = (0..=count).map(|i| outline[(from + i) % n]).collect();
        let look = 3.min(count);
        let (start, end) = if round {
            let through = unit(sub(outline[(from + 2) % n], outline[(from + n - 2) % n]));
            (through, mul(through, -1.0))
        } else {
            (unit(sub(part[look], part[0])), unit(sub(part[count - look], part[count])))
        };
        fit(&part, start, end, error, &mut out);
    }
    (outline[stops[0]], out)
}

/// How picture coordinates become drawing units.
struct Place {
    centre: Point,
    scale: f64,
}

impl Place {
    fn path(&self, field: &Field, level: f64, smallest: f64, error: f64) -> String {
        let place = |p: Point| {
            let p = mul(sub(p, self.centre), self.scale);
            // no "-0", and no comma where the sign already separates
            let one = |v: f64| Some(format!("{v:.1}").trim_end_matches(".0").to_string()).filter(|t| t != "-0").unwrap_or("0".into());
            format!("{} {}", one(p.0), one(p.1))
        };
        let mut d = String::new();
        for outline in field.outlines(level).iter().filter(|o| area(o) >= smallest) {
            let (start, parts) = curves(outline, error);
            d += &format!("M{}", place(start));
            for part in parts {
                d += &format!("C{}", part.map(place).join(" "));
            }
            d.push('Z');
        }
        d
    }
}

/// The flat shapes and the cut-out picture.
fn traced(source: &Path) -> Result<(String, Vec<u8>)> {
    let file = std::fs::File::open(source).about(source.display())?;
    let mut decoder = png::Decoder::new(std::io::BufReader::new(file));
    decoder.set_transformations(png::Transformations::normalize_to_color8() | png::Transformations::ALPHA);
    let mut reader = decoder.read_info().about(source.display())?;
    let mut data = vec![0; reader.output_buffer_size()];
    let info = reader.next_frame(&mut data).about(source.display())?;
    let (w, h) = (info.width as usize, info.height as usize);
    if info.color_type != png::ColorType::Rgba {
        return Err(format!("{}: a colour picture with a see-through background is needed", source.display()));
    }
    let pixels: Vec<[f64; 4]> = data[..w * h * 4].chunks_exact(4).map(|p| [p[0], p[1], p[2], p[3]].map(f64::from)).collect();
    let field = |f: &dyn Fn(&[f64; 4]) -> f64| Field { w, h, data: pixels.iter().map(f).collect() };
    let cut = |alpha: f64| ((alpha - EDGE.0) / (EDGE.1 - EDGE.0)).clamp(0.0, 1.0) * 255.0;
    let solid = field(&|p| cut(p[3])).blurred(0.6);
    let inside = |p: &[f64; 4], v: f64| if p[3] > 127.0 { v } else { 0.0 };
    // lime has no blue, so only greys are bright in every channel
    let grey = field(&|p| inside(p, p[0].min(p[1]).min(p[2]))).blurred(0.7);
    let lime = field(&|p| inside(p, p[1] - p[2])).blurred(0.7);

    let points = || solid.outlines(127.5).into_iter().filter(|o| area(o) > 400.0).flatten();
    let edge = |pick: fn(&Point) -> f64, better: fn(f64, f64) -> f64| points().map(|p| pick(&p)).reduce(better);
    let (Some(x0), Some(x1), Some(y0), Some(y1)) = (edge(|p| p.0, f64::min), edge(|p| p.0, f64::max), edge(|p| p.1, f64::min), edge(|p| p.1, f64::max)) else {
        return Err(format!("{}: nothing to trace", source.display()));
    };
    let place = Place { centre: ((x0 + x1) / 2.0, (y0 + y1) / 2.0), scale: SIZE / (x1 - x0).max(y1 - y0) };

    let layer = |name: &str, d: String| format!("<path id=\"{name}\" d=\"{d}\"/>");
    let mut layers = Vec::new();
    // about half a pixel at 24 px: thinner slivers fade away, small gaps close
    let soft = (x1 - x0).max(y1 - y0) / 24.0 / 6.0;
    for (prefix, sigma, smallest, error) in [("", 0.0, 12.0, 0.6), ("small-", soft, 160.0, 1.4)] {
        let smooth = |f: &Field| if sigma > 0.0 { f.blurred(sigma) } else { f.clone() };
        let (solid, grey, lime) = (smooth(&solid), smooth(&grey), smooth(&lime));
        let mut flat = |name: &str, field: &Field, level: f64| {
            layers.push(layer(&format!("{prefix}{name}"), place.path(field, level, smallest, error)));
        };
        flat("silhouette", &solid, 127.5);
        flat("white", &grey, FLAT);
        flat("lime", &lime, FLAT);
        flat("light", &grey.with(&lime, f64::max), FLAT);
        flat("dark", &solid.with(&grey, |s, g| if s > 127.5 { s.min(127.5 + FLAT - g) } else { s }), 127.5);
    }
    let one = crate::logo::n;
    let (hw, hh) = ((x1 - x0) / 2.0 * place.scale, (y1 - y0) / 2.0 * place.scale);
    let svg = format!(
        "<svg xmlns=\"http://www.w3.org/2000/svg\" viewBox=\"{} {} {} {}\" data-box=\"{} {}\">\n  \
         <!-- GENERATED by `rust/dmon-build/run.sh trace-logo` from assets/brand/source/dmon-lion.png -->\n  {}\n</svg>\n",
        one(-hw), one(-hh), one(2.0 * hw), one(2.0 * hh), one(hw), one(hh), layers.join("\n  ")
    );
    // the picture covers exactly the box of the shapes
    let (left, top) = (x0.floor() as usize, y0.floor() as usize);
    let (wide, high) = (x1.ceil() as usize - left, y1.ceil() as usize - top);
    let main = points_mask(&solid);
    let mut data = Vec::with_capacity(wide * high * 4);
    for y in top..top + high {
        for x in left..left + wide {
            let i = y * w + x;
            let alpha = if main[i] { cut(pixels[i][3]) } else { 0.0 };
            data.extend(if alpha > 0.0 { [pixels[i][0], pixels[i][1], pixels[i][2], alpha].map(|v| v.round() as u8) } else { [0; 4] });
        }
    }
    let mut picture = Vec::new();
    let mut encoder = png::Encoder::new(&mut picture, wide as u32, high as u32);
    encoder.set_color(png::ColorType::Rgba);
    encoder.set_compression(png::Compression::Best);
    encoder.write_header().and_then(|mut to| to.write_image_data(&data)).about("the cut-out")?;
    Ok((svg, picture))
}

/// The pixels of the largest connected piece: specks around it are noise.
fn points_mask(solid: &Field) -> Vec<bool> {
    let mut group = vec![0usize; solid.data.len()];
    let (mut groups, mut largest) = (0, (0, 0));
    for start in 0..group.len() {
        if group[start] != 0 || solid.data[start] <= 0.0 {
            continue;
        }
        groups += 1;
        group[start] = groups;
        let (mut pending, mut size) = (vec![start], 0);
        while let Some(i) = pending.pop() {
            size += 1;
            let (x, y) = (i % solid.w, i / solid.w);
            let sides = [(x > 0).then(|| i - 1), (x + 1 < solid.w).then_some(i + 1), (y > 0).then(|| i - solid.w), (y + 1 < solid.h).then_some(i + solid.w)];
            for side in sides.into_iter().flatten() {
                if group[side] == 0 && solid.data[side] > 0.0 {
                    group[side] = groups;
                    pending.push(side);
                }
            }
        }
        largest = largest.max((size, groups));
    }
    group.iter().map(|g| *g != 0 && *g == largest.1).collect()
}

pub fn build() -> Result {
    let repo = tools::repo()?;
    let assets = repo.join("rust/dmon-build/assets");
    let (svg, picture) = traced(&repo.join("assets/brand/source/dmon-lion.png"))?;
    tools::write(&assets.join("lion.svg"), &svg)?;
    // 255 colours are plenty for this artwork and a quarter of the size
    let small = tools::run("magick", &["png:-", "-strip", "-colors", "255", "-define", "png:compression-level=9", "png8:-"], &picture)?;
    tools::write(&assets.join("lion.png"), &small)?;
    println!("lion.svg {} KiB, lion.png {} KiB. Build dmon-build again, then run: brand, plymouth", svg.len() / 1024, small.len() / 1024);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn disc(size: usize, inside: impl Fn(f64) -> bool) -> Field {
        let half = size as f64 / 2.0;
        let data = (0..size * size).map(|i| {
            let (x, y) = ((i % size) as f64 + 0.5 - half, (i / size) as f64 + 0.5 - half);
            if inside(x.hypot(y)) { 255.0 } else { 0.0 }
        });
        Field { w: size, h: size, data: data.collect() }.blurred(0.7)
    }

    #[test]
    fn a_ring_becomes_two_smooth_outlines() {
        let outlines = disc(120, |r| r < 50.0 && r > 20.0).outlines(127.5);
        let mut areas: Vec<f64> = outlines.iter().map(|o| area(o)).collect();
        areas.sort_by(f64::total_cmp);
        assert_eq!(areas.len(), 2);
        assert!((areas[0] - 1257.0).abs() < 30.0 && (areas[1] - 7854.0).abs() < 60.0, "{areas:?}");
        for outline in &outlines {
            assert!(curves(outline, 0.6).1.len() <= 12);
        }
    }

    #[test]
    fn a_square_keeps_its_corners() {
        let data = (0..80 * 80).map(|i| if (20..60).contains(&(i % 80)) && (20..60).contains(&(i / 80)) { 255.0 } else { 0.0 });
        let square = Field { w: 80, h: 80, data: data.collect() };
        let outlines = square.outlines(127.5);
        assert_eq!(outlines.len(), 1);
        assert_eq!(corners(&outlines[0]).len(), 4);
        assert!(curves(&outlines[0], 0.6).1.len() <= 8);
    }

    #[test]
    fn shapes_that_touch_the_edge_are_closed() {
        let full = Field { w: 12, h: 9, data: vec![255.0; 108] };
        assert_eq!(full.outlines(127.5).len(), 1);
    }
}
