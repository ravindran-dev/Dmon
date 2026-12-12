//! Dmon logo geometry: the single source for every logo asset.
//!
//! The mark is a lowercase "d" built from four parts, traced from the reference
//! artwork and redrawn as clean geometry:
//!
//!   bowl  - a thick ring, opened at the top right by a vertical cut
//!   stem  - the right-hand upright, tangent to the bowl, with a slanted top
//!   tab   - the lime parallelogram floating above the stem (the "spark")
//!   tiles - a 2x2 grid of rounded tiles inside the bowl (tiled windows);
//!           the top-right tile is lime
//!
//! All coordinates are in "mark units" with the bowl centre at (0, 0) and +y
//! pointing down. Everything here returns plain SVG text.

/// The parts that differ between the mark and its 16-32 px version.
pub struct Shape {
    /// bowl outer radius
    r: f64,
    /// stroke weight (bowl ring == stem width)
    t: f64,
    /// the cut between bowl end / stem / tab
    gap: f64,
    /// vertical edge height of the tab
    tab: f64,
}

pub const NORMAL: Shape = Shape { r: 270.0, t: 108.0, gap: 36.0, tab: 128.0 };
/// Heavier stroke, no inner grey tiles.
pub const SMALL: Shape = Shape { r: 270.0, t: 128.0, gap: 44.0, tab: 140.0 };

/// rise of every slanted edge (tab + stem top)
const SLOPE: f64 = 0.5;
/// how far the tab overhangs the stem on the right
const TAB_OVER: f64 = 52.0;
/// rounding of the tab's top-left / bottom-right corners
const TAB_ROUND: f64 = 24.0;
pub const TILE: f64 = 104.0;
pub const TILE_GAP: f64 = 24.0;
pub const TILE_R: f64 = 18.0;
/// top-left of the 2x2 grid
pub const TILE_ORIGIN: (f64, f64) = (-108.0, -108.0);

// Palette (Dmon Void): brand constants, not theme tokens.
pub const WHITE: &str = "#F4F6F8";
pub const INK: &str = "#090B0E";
pub const LIME: &str = "#B8F53D";
/// lime that keeps >= 3:1 on white
const LIME_DEEP: &str = "#5E8A00";
/// tile grey on dark
pub const SLATE: &str = "#4A5463";
/// tile grey on light
const SLATE_LIGHT: &str = "#A4ADB8";

/// A number with at most two decimals.
pub fn n(value: f64) -> String {
    let text = format!("{value:.2}");
    let text = text.trim_end_matches('0').trim_end_matches('.');
    if text == "-0" { "0".into() } else { text.into() }
}

/// Bowl + stem as one closed outline.
pub fn body_path(shape: &Shape) -> String {
    let (big, small) = (shape.r, shape.r - shape.t);
    let cut = small - shape.gap;
    let outer = -(big * big - cut * cut).sqrt();
    let inner = -(small * small - cut * cut).sqrt();
    let top_right = -big - 13.0;
    let top_left = top_right + shape.t * SLOPE;
    format!(
        "M{} {}A{b} {b} 0 1 0 {b} 0V{}L{s} {}V0A{s} {s} 0 1 1 {} {}Z",
        n(cut), n(outer), n(top_right), n(top_left), n(cut), n(inner), b = n(big), s = n(small)
    )
}

/// Closed polygon with a quadratic rounding at every corner.
fn rounded_polygon(corners: [((f64, f64), f64); 4]) -> String {
    let toward = |a: (f64, f64), b: (f64, f64), distance: f64| {
        let (dx, dy) = (b.0 - a.0, b.1 - a.1);
        let length = dx.hypot(dy);
        (a.0 + dx / length * distance, a.1 + dy / length * distance)
    };
    let mut path = String::new();
    for (i, (p, radius)) in corners.into_iter().enumerate() {
        let a = toward(p, corners[(i + 3) % 4].0, radius);
        let b = toward(p, corners[(i + 1) % 4].0, radius);
        path += if i == 0 { "M" } else { "L" };
        path += &format!("{} {}Q{} {} {} {}", n(a.0), n(a.1), n(p.0), n(p.1), n(b.0), n(b.1));
    }
    path + "Z"
}

pub fn tab_path(shape: &Shape) -> String {
    let (x0, x1) = (shape.r - shape.t, shape.r + TAB_OVER);
    let top_left = -shape.r - 13.0 + shape.t * SLOPE;
    let left = top_left - shape.gap;
    let right = left - (x1 - x0) * SLOPE;
    rounded_polygon([((x0, left - shape.tab), TAB_ROUND), ((x1, right - shape.tab), 6.0), ((x1, right), TAB_ROUND), ((x0, left), 4.0)])
}

/// x, y and whether it is the lime one, row by row.
pub fn tiles() -> [(f64, f64, bool); 4] {
    let (x, y) = TILE_ORIGIN;
    let step = TILE + TILE_GAP;
    [(x, y, false), (x + step, y, true), (x, y + step, false), (x + step, y + step, false)]
}

/// x0, y0, x1, y1
pub fn bbox(shape: &Shape) -> (f64, f64, f64, f64) {
    let top_left = -shape.r - 13.0 + shape.t * SLOPE;
    let right = top_left - shape.gap - (shape.r + TAB_OVER - (shape.r - shape.t)) * SLOPE;
    (-shape.r, right - shape.tab, shape.r + TAB_OVER, shape.r)
}

// ---- wordmark: geometric lowercase built from strokes in the mark's proportions

pub const WM_X: f64 = 200.0;
pub const WM_W: f64 = 56.0;
/// ascender of the "d" above the x-height
pub const WM_ASC: f64 = 92.0;
const WM_TRACK: f64 = 44.0;

/// The stroke path of "dmon" and its width.
pub fn wordmark() -> (String, f64) {
    let (h, w) = (WM_X, WM_W);
    let ro = (h - w) / 2.0; // bowl centre-line radius
    let ring = |cx: f64| {
        format!("M{} {}A{r} {r} 0 1 0 {} {}A{r} {r} 0 0 0 {} {}", n(cx), n(w / 2.0), n(cx), n(h - w / 2.0), n(cx), n(w / 2.0), r = n(ro))
    };
    let arch = |x: f64, r: f64| {
        format!("M{} {}V{}A{r} {r} 0 0 1 {} {}V{}", n(x), n(h), n(w / 2.0 + r), n(x + 2.0 * r), n(w / 2.0 + r), n(h), r = n(r))
    };
    // d: bowl + stem reaching the ascender
    let cx = w / 2.0 + ro;
    let stem = cx + ro;
    let mut d = ring(cx) + &format!("M{} {}V{}", n(stem), n(-WM_ASC), n(h));
    // m: stem + two arches
    let x = stem + w / 2.0 + WM_TRACK + w / 2.0;
    let small = ro * 0.9;
    d += &format!("M{} {}V0", n(x), n(h));
    for k in [0.0, 1.0] {
        d += &arch(x + k * 2.0 * small, small);
    }
    // o
    let x = x + 4.0 * small + w / 2.0 + WM_TRACK;
    let cx = x + w / 2.0 + ro;
    d += &ring(cx);
    // n
    let x = cx + ro + w / 2.0 + WM_TRACK + w / 2.0;
    d += &format!("M{} {}V0", n(x), n(h));
    d += &arch(x, ro);
    (d, x + 2.0 * ro + w / 2.0)
}

// ---- SVG output

#[derive(Clone, Copy, PartialEq)]
pub enum Scheme {
    Dark,
    Light,
    White,
    Black,
    Accent,
    Symbolic,
}

impl Scheme {
    /// Body, tiles (none: monochrome, the grid is outlined), tab and accent tile.
    fn colours(self) -> (&'static str, Option<&'static str>, &'static str) {
        match self {
            Scheme::Dark => (WHITE, Some(SLATE), LIME),
            Scheme::Light => (INK, Some(SLATE_LIGHT), LIME_DEEP),
            Scheme::White => ("#FFFFFF", None, "#FFFFFF"),
            Scheme::Black => ("#000000", None, "#000000"),
            Scheme::Accent => (LIME, None, LIME),
            Scheme::Symbolic => ("currentColor", None, "currentColor"),
        }
    }
}

fn shape(small: bool) -> &'static Shape {
    if small { &SMALL } else { &NORMAL }
}

pub fn mark_group(scheme: Scheme, small: bool) -> String {
    let (body, grey, accent) = scheme.colours();
    let mut parts = vec![
        format!(r#"<path fill="{body}" d="{}"/>"#, body_path(shape(small))),
        format!(r#"<path fill="{accent}" d="{}"/>"#, tab_path(shape(small))),
    ];
    if small {
        // one bold tile centred in the bowl
        parts.push(format!(r#"<rect x="-78" y="-78" width="156" height="156" rx="26" fill="{accent}"/>"#));
        return parts.join("\n  ");
    }
    for (x, y, lit) in tiles() {
        parts.push(match if lit { Some(accent) } else { grey } {
            Some(fill) => format!(r#"<rect x="{}" y="{}" width="{t}" height="{t}" rx="{}" fill="{fill}"/>"#, n(x), n(y), n(TILE_R), t = n(TILE)),
            None => format!(
                r#"<rect x="{}" y="{}" width="{t}" height="{t}" rx="{}" fill="none" stroke="{body}" stroke-width="20"/>"#,
                n(x + 14.0), n(y + 14.0), n(TILE_R - 6.0), t = n(TILE - 28.0)
            ),
        });
    }
    parts.join("\n  ")
}

/// x, y, width, height
pub type View = (f64, f64, f64, f64);

pub fn svg((x, y, w, h): View, inner: &str, title: &str) -> String {
    format!(
        "<svg xmlns=\"http://www.w3.org/2000/svg\" viewBox=\"{} {} {} {}\" role=\"img\" aria-label=\"{title}\">\n  \
         <title>{title}</title>\n  {inner}\n</svg>\n",
        n(x), n(y), n(w), n(h)
    )
}

/// A square around the mark, `scale` times its longer side.
pub fn square(small: bool, scale: f64) -> View {
    let (x0, y0, x1, y1) = bbox(shape(small));
    let s = (x1 - x0).max(y1 - y0) * scale;
    ((x0 + x1) / 2.0 - s / 2.0, (y0 + y1) / 2.0 - s / 2.0, s, s)
}

pub fn mark(scheme: Scheme, small: bool, pad: f64) -> String {
    svg(square(small, 1.0 + 2.0 * pad), &mark_group(scheme, small), "Dmon")
}

/// The mark without any space around it.
pub fn tight_mark() -> String {
    let (x0, y0, x1, y1) = bbox(&NORMAL);
    svg((x0, y0, x1 - x0, y1 - y0), &mark_group(Scheme::Dark, false), "Dmon")
}

/// Rounded-square app tile, Void background, the full mark inside.
pub fn app_icon() -> String {
    let view @ (x, y, s, _) = square(false, 1.42);
    let radius = s * 0.225;
    let inner = format!(
        "<defs><linearGradient id=\"g\" x1=\"0\" y1=\"0\" x2=\"0\" y2=\"1\"><stop offset=\"0\" stop-color=\"#151a20\"/>\
         <stop offset=\"1\" stop-color=\"#090B0E\"/></linearGradient></defs>\n  \
         <rect x=\"{}\" y=\"{}\" width=\"{}\" height=\"{}\" rx=\"{}\" fill=\"url(#g)\"/>\n  \
         <rect x=\"{}\" y=\"{}\" width=\"{}\" height=\"{}\" rx=\"{}\" fill=\"none\" stroke=\"#FFFFFF\" stroke-opacity=\".08\" \
         stroke-width=\"6\"/>\n  {}",
        n(x), n(y), n(s), n(s), n(radius), n(x + 3.0), n(y + 3.0), n(s - 6.0), n(s - 6.0), n(radius - 3.0),
        mark_group(Scheme::Dark, false)
    );
    svg(view, &inner, "Dmon")
}

pub fn wordmark_svg(colour: &str) -> String {
    let pad = 24.0;
    let (d, width) = wordmark();
    let inner = format!(
        r#"<path d="{d}" fill="none" stroke="{colour}" stroke-width="{}" stroke-linecap="butt" stroke-linejoin="round"/>"#,
        n(WM_W)
    );
    svg((-pad, -WM_ASC - pad, width + 2.0 * pad, WM_X + WM_ASC + 2.0 * pad), &inner, "dmon")
}

fn placed_word(scheme: Scheme, x: f64, y: f64, scale: f64) -> String {
    format!(
        r#"<g transform="translate({} {}) scale({scale:.4})"><path d="{}" fill="none" stroke="{}" stroke-width="{}"/></g>"#,
        n(x), n(y), wordmark().0, scheme.colours().0, n(WM_W)
    )
}

pub fn horizontal(scheme: Scheme) -> String {
    let (x0, y0, x1, y1) = bbox(&NORMAL);
    let (mw, mh) = (x1 - x0, y1 - y0);
    let width = wordmark().1;
    // baseline on the bowl bottom
    let k = (mh * 0.44) / (WM_X + WM_ASC);
    let tx = x1 + mw * 0.22;
    let word = placed_word(scheme, tx, y1 - WM_X * k, k);
    let pad = mh * 0.12;
    let view = (x0 - pad, y0 - pad, (tx + width * k) - x0 + 2.0 * pad, mh + 2.0 * pad);
    svg(view, &(mark_group(scheme, false) + "\n  " + &word), "Dmon")
}

pub fn vertical(scheme: Scheme, tagline: bool) -> String {
    let (x0, y0, x1, y1) = bbox(&NORMAL);
    let (mw, mh) = (x1 - x0, y1 - y0);
    let width = wordmark().1;
    let middle = (x0 + x1) / 2.0;
    let k = (mw * 1.15) / width;
    let ty = y1 + mh * 0.20 + WM_ASC * k;
    let mut word = placed_word(scheme, middle - width * k / 2.0, ty, k);
    let mut bottom = ty + WM_X * k;
    let mut half = (mw / 2.0).max(width * k / 2.0);
    if tagline {
        let text = "OWN YOUR SPACE.";
        let letters = text.len() as f64;
        let y = bottom + mh * 0.22;
        let (size, spacing) = (mh * 0.065, mh * 0.032);
        let text_width = letters * size * 0.6 + (letters - 1.0) * spacing;
        let (dash_w, dash_h, gap) = (mh * 0.09, mh * 0.012, mh * 0.06);
        let dash_y = y - size * 0.36 - dash_h / 2.0;
        let colour = if scheme == Scheme::Dark { SLATE_LIGHT } else { SLATE };
        word += &format!(
            r#"<text x="{}" y="{}" text-anchor="middle" font-family="JetBrains Mono, monospace" font-size="{}" letter-spacing="{}" fill="{colour}">{text}</text>"#,
            n(middle + spacing / 2.0), n(y), n(size), n(spacing)
        );
        for x in [middle - text_width / 2.0 - gap - dash_w, middle + text_width / 2.0 + gap] {
            word += &format!(r#"<rect x="{}" y="{}" width="{}" height="{}" fill="{}"/>"#, n(x), n(dash_y), n(dash_w), n(dash_h), scheme.colours().2);
        }
        bottom = y + mh * 0.02;
        half = half.max(text_width / 2.0 + gap + dash_w);
    }
    let pad = mh * 0.14;
    let view = (middle - half - pad, y0 - pad, (middle + half) - (middle - half) + 2.0 * pad, bottom - y0 + 2.0 * pad);
    svg(view, &(mark_group(scheme, false) + "\n  " + &word), "Dmon")
}
