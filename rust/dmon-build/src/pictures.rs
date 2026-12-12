//! Pictures composed with cairo.
use crate::tools::{About, Result};
use cairo::{Context, Format, ImageSurface, LinearGradient};
use std::fs::File;
use std::io::BufWriter;
use std::path::Path;

pub fn load(path: &Path) -> Result<ImageSurface> {
    let mut file = File::open(path).about(path.display())?;
    ImageSurface::create_from_png(&mut file).about(path.display())
}

pub fn save(surface: &ImageSurface, path: &Path) -> Result {
    let mut file = BufWriter::new(File::create(path).about(path.display())?);
    surface.write_to_png(&mut file).about(path.display())
}

/// Bake the Dmon Lofi greeter's edge gradients into the lock wallpaper.
pub fn lock_wallpaper(source: &Path, destination: &Path) -> Result {
    let wallpaper = load(source)?;
    let (width, height) = (1920.0, 1080.0);
    let byte = |v: u8| f64::from(v) / 255.0;
    let draw = || {
        let backdrop = ImageSurface::create(Format::Rgb24, 1920, 1080)?;
        let cr = Context::new(&backdrop)?;
        cr.set_source_rgb(byte(11), byte(10), byte(15));
        cr.paint()?;

        let (w, h) = (f64::from(wallpaper.width()), f64::from(wallpaper.height()));
        let scale = (width / w).max(height / h);
        cr.save()?;
        cr.translate((width - w * scale) / 2.0, (height - h * scale) / 2.0);
        cr.scale(scale, scale);
        cr.set_source_surface(&wallpaper, 0.0, 0.0)?;
        cr.paint()?;
        cr.restore()?;

        let left = LinearGradient::new(0.0, 0.0, width, 0.0);
        let bottom = LinearGradient::new(0.0, 0.0, 0.0, height);
        for (gradient, at, alpha) in [(&left, 0.0, 0x8C), (&left, 0.45, 0x1A), (&left, 1.0, 0), (&bottom, 0.6, 0), (&bottom, 1.0, 0x8C)] {
            gradient.add_color_stop_rgba(at, byte(7), byte(6), byte(10), byte(alpha));
        }
        for gradient in [left, bottom] {
            cr.set_source(&gradient)?;
            cr.paint()?;
        }
        Ok::<_, cairo::Error>(backdrop)
    };
    save(&draw().about("drawing the lock wallpaper")?, destination)
}
