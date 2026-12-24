//! Dmon logo: the roaring lion, the single source for every logo asset.
//!
//! The lion is Ravi's artwork (assets/brand/source/dmon-lion.png). trace.rs cuts
//! it out into ../assets/lion.png and traces flat shapes into ../assets/lion.svg:
//! layers with the centre of the lion's box at (0, 0) and +y pointing down.
//!
//!   silhouette, white, lime  the lion in three flat colours, painted in order
//!   light / dark             one-colour versions for dark / light backgrounds
//!   small-*                  the same, simplified for 16-32 px
//!
//! Everything here returns plain SVG text.

const LION: &str = include_str!("../assets/lion.svg");

// Palette (Dmon Void): brand constants, not theme tokens.
pub const WHITE: &str = "#F4F6F8";
pub const INK: &str = "#090B0E";
pub const LIME: &str = "#B8F53D";
/// lime that keeps >= 3:1 on white
const LIME_DEEP: &str = "#5E8A00";
/// grey on dark
pub const SLATE: &str = "#4A5463";
/// grey on light
const SLATE_LIGHT: &str = "#A4ADB8";

// The lion's own colours where it is drawn flat. They differ from the palette on
// purpose: the lion is shown as drawn, so nothing that repaints the palette
// touches it.
pub const LION_INK: &str = "#040506";
pub const LION_WHITE: &str = "#E9EAEB";
pub const LION_LIME: &str = "#B7F907";

/// A number with at most two decimals.
pub fn n(value: f64) -> String {
    let text = format!("{value:.2}");
    let text = text.trim_end_matches('0').trim_end_matches('.');
    if text == "-0" { "0".into() } else { text.into() }
}

/// Path data of one traced layer, such as "lime" or "small-light".
pub fn layer(name: &str) -> &'static str {
    let key = format!("id=\"{name}\"");
    let at = LION.find(&key).unwrap_or_else(|| panic!("lion.svg has no layer {name}"));
    let rest = &LION[at..];
    let start = rest.find(" d=\"").expect("layer path data") + 4;
    let length = rest[start..].find('"').expect("closed path data");
    &rest[start..start + length]
}

fn base64(data: &[u8]) -> String {
    const LETTERS: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(data.len().div_ceil(3) * 4);
    for part in data.chunks(3) {
        let bits = part.iter().fold(0u32, |bits, byte| bits << 8 | u32::from(*byte)) << (8 * (3 - part.len()));
        for i in 0..4 {
            out.push(if i <= part.len() { LETTERS[(bits >> (18 - 6 * i) & 63) as usize] as char } else { '=' });
        }
    }
    out
}

/// The lion in full colour, as drawn.
fn picture() -> String {
    let (x0, y0, x1, y1) = bbox();
    format!(
        r#"<image x="{}" y="{}" width="{}" height="{}" preserveAspectRatio="none" href="data:image/png;base64,{}"/>"#,
        n(x0), n(y0), n(x1 - x0), n(y1 - y0), base64(include_bytes!("../assets/lion.png"))
    )
}

/// The lion with its lime switched off: what the animations start from.
pub fn body() -> String {
    format!("{}<path fill=\"{LION_INK}\" d=\"{}\"/>", picture(), layer("lime"))
}

/// Its lime alone, shown over `body`.
pub fn mane() -> String {
    format!(r#"<clipPath id="lime"><path d="{}"/></clipPath><g clip-path="url(#lime)">{}</g>"#, layer("lime"), picture())
}

fn prefix(small: bool) -> &'static str {
    if small { "small-" } else { "" }
}

/// x0, y0, x1, y1 of the lion
pub fn bbox() -> (f64, f64, f64, f64) {
    let key = "data-box=\"";
    let at = LION.find(key).expect("lion.svg box") + key.len();
    let text = &LION[at..at + LION[at..].find('"').expect("closed box")];
    let mut half = text.split(' ').map(|v| v.parse::<f64>().expect("box number"));
    let (w, h) = (half.next().expect("box width"), half.next().expect("box height"));
    (-w, -h, w, h)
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
    /// Wordmark colour and accent (tagline dashes) beside the lion.
    fn word(self) -> (&'static str, &'static str) {
        match self {
            Scheme::Dark => (WHITE, LIME),
            Scheme::Light => (INK, LIME_DEEP),
            Scheme::White => ("#FFFFFF", "#FFFFFF"),
            Scheme::Black => ("#000000", "#000000"),
            Scheme::Accent => (LIME, LIME),
            Scheme::Symbolic => ("currentColor", "currentColor"),
        }
    }
}

/// The lion. Dark and Light show it in full colour, as drawn; the one-colour
/// schemes use the layer that keeps its features on their background.
pub fn mark_group(scheme: Scheme, small: bool) -> String {
    let p = prefix(small);
    let one = |name: &str, fill: &str| format!(r#"<path fill="{fill}" d="{}"/>"#, layer(&format!("{p}{name}")));
    match scheme {
        Scheme::Dark | Scheme::Light if !small => picture(),
        Scheme::Dark | Scheme::Light => [("silhouette", LION_INK), ("white", LION_WHITE), ("lime", LION_LIME)]
            .map(|(name, fill)| one(name, fill))
            .join("\n  "),
        Scheme::White => one("light", "#FFFFFF"),
        Scheme::Black => one("dark", "#000000"),
        Scheme::Accent => one("light", LION_LIME),
        Scheme::Symbolic => one("light", "currentColor"),
    }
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

/// A square around the lion, `scale` times its longer side.
pub fn square(scale: f64) -> View {
    let (x0, y0, x1, y1) = bbox();
    let s = (x1 - x0).max(y1 - y0) * scale;
    ((x0 + x1) / 2.0 - s / 2.0, (y0 + y1) / 2.0 - s / 2.0, s, s)
}

pub fn mark(scheme: Scheme, small: bool, pad: f64) -> String {
    svg(square(1.0 + 2.0 * pad), &mark_group(scheme, small), "Dmon")
}

/// The mark without any space around it.
pub fn tight_mark() -> String {
    let (x0, y0, x1, y1) = bbox();
    svg((x0, y0, x1 - x0, y1 - y0), &mark_group(Scheme::Dark, false), "Dmon")
}

/// Rounded-square app tile, Void background, the lion inside.
pub fn app_icon() -> String {
    let view @ (x, y, s, _) = square(1.3);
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
        n(x), n(y), wordmark().0, scheme.word().0, n(WM_W)
    )
}

pub fn horizontal(scheme: Scheme) -> String {
    let (x0, y0, x1, y1) = bbox();
    let (mw, mh) = (x1 - x0, y1 - y0);
    let width = wordmark().1;
    // the word's full height centred on the lion
    let k = (mh * 0.40) / (WM_X + WM_ASC);
    let tx = x1 + mw * 0.16;
    let word = placed_word(scheme, tx, (y0 + y1) / 2.0 - (WM_X - WM_ASC) * k / 2.0, k);
    let pad = mh * 0.12;
    let view = (x0 - pad, y0 - pad, (tx + width * k) - x0 + 2.0 * pad, mh + 2.0 * pad);
    svg(view, &(mark_group(scheme, false) + "\n  " + &word), "Dmon")
}

pub fn vertical(scheme: Scheme, tagline: bool) -> String {
    let (x0, y0, x1, y1) = bbox();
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
            word += &format!(r#"<rect x="{}" y="{}" width="{}" height="{}" fill="{}"/>"#, n(x), n(dash_y), n(dash_w), n(dash_h), scheme.word().1);
        }
        bottom = y + mh * 0.02;
        half = half.max(text_width / 2.0 + gap + dash_w);
    }
    let pad = mh * 0.14;
    let view = (middle - half - pad, y0 - pad, (middle + half) - (middle - half) + 2.0 * pad, bottom - y0 + 2.0 * pad);
    svg(view, &(mark_group(scheme, false) + "\n  " + &word), "Dmon")
}

/// The lion's box cut into quarters (top left, top right, bottom left, bottom
/// right) as x, y, width, height. The boot splash and the animated mark bring
/// the lime mane in from the centre a quarter at a time.
pub fn quarters() -> [View; 4] {
    let (x0, y0, x1, y1) = bbox();
    let (w, h) = (x1 - x0 + 40.0, y1 - y0 + 40.0);
    [(-w, -h, w, h), (0.0, -h, w, h), (-w, 0.0, w, h), (0.0, 0.0, w, h)]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn base64_matches_the_standard() {
        assert_eq!(["", "f", "fo", "foo", "foob"].map(|t| base64(t.as_bytes())), ["", "Zg==", "Zm8=", "Zm9v", "Zm9vYg=="]);
    }

    #[test]
    fn every_layer_is_traced() {
        for name in ["silhouette", "white", "lime", "light", "dark"] {
            for name in [name.to_string(), format!("small-{name}")] {
                let d = layer(&name);
                assert!(d.starts_with('M') && d.ends_with('Z') && d.len() > 500, "{name}");
            }
        }
        let (x0, y0, x1, y1) = bbox();
        assert!(x0 < 0.0 && y0 < 0.0 && (x1 + x0).abs() < 1e-9 && (y1 + y0).abs() < 1e-9);
    }

    #[test]
    fn the_lion_keeps_its_own_colours() {
        // themes repaint the palette's white and lime; the lion must not use them
        for small in [false, true] {
            let mark = mark_group(Scheme::Dark, small);
            assert!(!mark.contains(WHITE) && !mark.contains(LIME), "small: {small}");
            assert_eq!(mark.contains("<image "), !small);
        }
        for colour in [LION_INK, LION_WHITE, LION_LIME] {
            assert!(mark_group(Scheme::Dark, true).contains(&format!("fill=\"{colour}\"")), "{colour}");
        }
    }
}
