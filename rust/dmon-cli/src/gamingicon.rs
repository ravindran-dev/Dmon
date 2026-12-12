//! The Gaming Hub's launcher icon in the theme's accent colour.
use gdk_pixbuf::{Colorspace, InterpType, Pixbuf};
use std::path::Path;

/// Cut the gamepad out of the lime artwork and recolour it.
fn recolored(source: &Path, (r, g, b): (u8, u8, u8)) -> Result<Pixbuf, String> {
    let image = Pixbuf::from_file(source).map_err(|e| e.to_string())?;
    let image = image.add_alpha(false, 0, 0, 0).map_err(|e| e.to_string())?;
    let (width, height, stride) = (image.width() as usize, image.height() as usize, image.rowstride() as usize);
    let bytes = image.read_pixel_bytes();
    let mut mask = vec![0u8; width * height];
    let (mut left, mut top, mut right, mut bottom) = (width, height, 0, 0);
    for y in 0..height {
        for x in 0..width {
            let at = y * stride + x * 4;
            let [red, green, blue, alpha] = [0, 1, 2, 3].map(|i| i32::from(bytes[at + i]));
            if green < red - 10 || green - blue <= 42 {
                continue;
            }
            let strength = (f64::from(green - blue - 42) / 113.0).min(1.0);
            let opacity = (f64::from(alpha) * strength).round_ties_even() as u8;
            if opacity > 0 {
                mask[y * width + x] = opacity;
                (left, top) = (left.min(x), top.min(y));
                (right, bottom) = (right.max(x + 1), bottom.max(y + 1));
            }
        }
    }
    if left >= right || top >= bottom {
        return Err("The source artwork contains no gamepad mask.".into());
    }
    let (w, h) = ((right - left) as i32, (bottom - top) as i32);
    let rgba: Vec<u8> =
        (top..bottom).flat_map(|y| mask[y * width + left..y * width + right].iter().flat_map(|&a| [r, g, b, a])).collect();
    let sprite = Pixbuf::from_bytes(&glib::Bytes::from_owned(rgba), Colorspace::Rgb, true, 8, w, h, 4 * w);
    let scale = 208.0 / f64::from(w.max(h));
    let fit = |v: i32| (f64::from(v) * scale).round_ties_even() as i32;
    let no_memory = || "out of memory".to_string();
    let sprite = sprite.scale_simple(fit(w), fit(h), InterpType::Bilinear).ok_or_else(no_memory)?;
    let canvas = Pixbuf::new(Colorspace::Rgb, true, 8, 256, 256).ok_or_else(no_memory)?;
    canvas.fill(0);
    sprite.copy_area(0, 0, fit(w), fit(h), &canvas, (256 - fit(w)) / 2, (256 - fit(h)) / 2);
    Ok(canvas)
}

/// Returns whether the icon changed.
pub fn render(source: &Path, destination: &Path, accent: (u8, u8, u8)) -> Result<bool, String> {
    let png = recolored(source, accent)?.save_to_bufferv("png", &[]).map_err(|e| e.to_string())?;
    if std::fs::read(destination).is_ok_and(|old| old == png) {
        return Ok(false);
    }
    let save = || -> std::io::Result<()> {
        std::fs::create_dir_all(destination.parent().unwrap_or(Path::new(".")))?;
        let staged = destination.with_extension(format!("{}.tmp", std::process::id()));
        std::fs::write(&staged, &png)?;
        std::fs::rename(staged, destination)
    };
    save().map_err(|e| e.to_string()).map(|()| true)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn draws_the_gamepad_in_the_accent_once() {
        let dir = tempfile::tempdir().unwrap();
        let out = dir.path().join("a/icon.png");
        let source = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets/gaming/gamepad-master.png");
        assert!(render(&source, &out, (1, 2, 3)).unwrap());
        assert!(!render(&source, &out, (1, 2, 3)).unwrap());
        let icon = Pixbuf::from_file(&out).unwrap();
        assert_eq!((icon.width(), icon.height()), (256, 256));
    }
}
