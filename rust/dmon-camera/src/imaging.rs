//! Pixels: adjustments, portrait effect, document scanning, codes and export.
//! Buffers are BGRA, the byte order cairo's ARGB32 and ffmpeg's `bgra` share.
use std::io::Write;
use std::path::{Path, PathBuf};

#[derive(Clone, PartialEq, Debug)]
pub struct Image {
    pub width: usize,
    pub height: usize,
    pub data: Vec<u8>,
}

#[derive(Clone, Default, Debug)]
pub struct Adjustments {
    /// Width over height to crop to, or 0 for the source's own.
    pub aspect: f64,
    pub rotation: i32,
    pub mirror: bool,
    pub brightness: i32,
    pub contrast: i32,
    pub saturation: i32,
    pub intensity: i32,
    pub zoom: i32,
    pub filter: String,
}

pub type Point = (f64, f64);

fn luma(p: &[u8]) -> u8 {
    ((p[2] as u32 * 11 + p[1] as u32 * 16 + p[0] as u32 * 5) / 32) as u8
}

impl Image {
    pub fn new(width: usize, height: usize) -> Self {
        Image { width, height, data: [0, 0, 0, 255].repeat(width * height) }
    }

    pub fn from_bgra(width: usize, height: usize, data: Vec<u8>) -> Self {
        assert_eq!(data.len(), width * height * 4);
        Image { width, height, data }
    }

    pub fn pixel(&self, x: usize, y: usize) -> &[u8] {
        &self.data[(y * self.width + x) * 4..][..4]
    }

    pub fn put(&mut self, x: usize, y: usize, value: [u8; 4]) {
        self.data[(y * self.width + x) * 4..][..4].copy_from_slice(&value);
    }

    fn map(width: usize, height: usize, mut at: impl FnMut(usize, usize) -> [u8; 4]) -> Image {
        let mut data = Vec::with_capacity(width * height * 4);
        for y in 0..height {
            for x in 0..width {
                data.extend_from_slice(&at(x, y));
            }
        }
        Image { width, height, data }
    }

    fn quad(&self, x: usize, y: usize) -> [u8; 4] {
        self.pixel(x, y).try_into().unwrap()
    }

    /// Clockwise quarter turns.
    pub fn rotated(&self, degrees: i32) -> Image {
        let (w, h) = (self.width, self.height);
        match degrees.rem_euclid(360) {
            90 => Image::map(h, w, |x, y| self.quad(y, h - 1 - x)),
            180 => Image::map(w, h, |x, y| self.quad(w - 1 - x, h - 1 - y)),
            270 => Image::map(h, w, |x, y| self.quad(w - 1 - y, x)),
            _ => self.clone(),
        }
    }

    pub fn mirrored(&self) -> Image {
        Image::map(self.width, self.height, |x, y| self.quad(self.width - 1 - x, y))
    }

    pub fn cropped(&self, x: usize, y: usize, width: usize, height: usize) -> Image {
        let x = x.min(self.width.saturating_sub(1));
        let y = y.min(self.height.saturating_sub(1));
        let width = width.clamp(1, self.width - x);
        let height = height.clamp(1, self.height - y);
        let mut data = Vec::with_capacity(width * height * 4);
        for row in y..y + height {
            data.extend_from_slice(&self.data[(row * self.width + x) * 4..][..width * 4]);
        }
        Image { width, height, data }
    }

    fn sample(&self, x: f64, y: f64) -> [u8; 4] {
        let x = x.clamp(0.0, (self.width - 1) as f64);
        let y = y.clamp(0.0, (self.height - 1) as f64);
        let (x0, y0) = (x as usize, y as usize);
        let (x1, y1) = ((x0 + 1).min(self.width - 1), (y0 + 1).min(self.height - 1));
        let (fx, fy) = (x - x0 as f64, y - y0 as f64);
        std::array::from_fn(|c| {
            let top = self.pixel(x0, y0)[c] as f64 * (1.0 - fx) + self.pixel(x1, y0)[c] as f64 * fx;
            let bottom = self.pixel(x0, y1)[c] as f64 * (1.0 - fx) + self.pixel(x1, y1)[c] as f64 * fx;
            (top * (1.0 - fy) + bottom * fy).round() as u8
        })
    }

    /// Area-averaged when shrinking, bilinear when growing.
    pub fn scaled(&self, width: usize, height: usize) -> Image {
        let (width, height) = (width.max(1), height.max(1));
        if (width, height) == (self.width, self.height) {
            return self.clone();
        }
        let (sx, sy) = (self.width as f64 / width as f64, self.height as f64 / height as f64);
        if sx <= 1.0 || sy <= 1.0 {
            return Image::map(width, height, |x, y| self.sample((x as f64 + 0.5) * sx - 0.5, (y as f64 + 0.5) * sy - 0.5));
        }
        Image::map(width, height, |x, y| {
            let x0 = x * self.width / width;
            let x1 = ((x + 1) * self.width / width).max(x0 + 1);
            let y0 = y * self.height / height;
            let y1 = ((y + 1) * self.height / height).max(y0 + 1);
            let mut sum = [0u32; 4];
            for row in y0..y1 {
                for p in self.data[(row * self.width + x0) * 4..(row * self.width + x1) * 4].chunks_exact(4) {
                    for c in 0..4 {
                        sum[c] += p[c] as u32;
                    }
                }
            }
            let count = ((x1 - x0) * (y1 - y0)) as u32;
            std::array::from_fn(|c| ((sum[c] + count / 2) / count) as u8)
        })
    }

    pub fn fitted(&self, width: usize, height: usize) -> Image {
        let ratio = (width as f64 / self.width as f64).min(height as f64 / self.height as f64);
        self.scaled((self.width as f64 * ratio).round() as usize, (self.height as f64 * ratio).round() as usize)
    }

    /// Scaled to cover the box, then cropped to its centre.
    pub fn covering(&self, width: usize, height: usize) -> Image {
        let ratio = (width as f64 / self.width as f64).max(height as f64 / self.height as f64);
        let big = self.scaled(
            (self.width as f64 * ratio).ceil() as usize,
            (self.height as f64 * ratio).ceil() as usize,
        );
        big.cropped(big.width.saturating_sub(width) / 2, big.height.saturating_sub(height) / 2, width, height)
    }

    pub fn gray(&self) -> Vec<u8> {
        self.data.chunks_exact(4).map(luma).collect()
    }

    pub fn surface(&self) -> Result<gtk::cairo::ImageSurface, gtk::cairo::Error> {
        // ARGB32 rows of this width need no padding, and alpha is always opaque here
        gtk::cairo::ImageSurface::create_for_data(
            self.data.clone(),
            gtk::cairo::Format::ARgb32,
            self.width as i32,
            self.height as i32,
            self.width as i32 * 4,
        )
    }

    /// Decode a file, honouring EXIF orientation; transparency is flattened on white.
    pub fn load(path: &Path) -> Result<Image, String> {
        use image::ImageDecoder;
        let reader = image::ImageReader::open(path)
            .and_then(|r| r.with_guessed_format())
            .map_err(|e| e.to_string())?;
        let mut decoder = reader.into_decoder().map_err(|e| e.to_string())?;
        let (w, h) = decoder.dimensions();
        if w as u64 * h as u64 > 80_000_000 {
            return Err("The image is too large.".into());
        }
        let orientation = decoder.orientation().map_err(|e| e.to_string())?;
        let mut decoded = image::DynamicImage::from_decoder(decoder).map_err(|e| e.to_string())?;
        decoded.apply_orientation(orientation);
        let rgba = decoded.to_rgba8();
        let (w, h) = (rgba.width() as usize, rgba.height() as usize);
        let mut data = rgba.into_raw();
        for p in data.chunks_exact_mut(4) {
            let a = p[3] as u32;
            for c in 0..3 {
                p[c] = ((p[c] as u32 * a + 255 * (255 - a)) / 255) as u8;
            }
            p[3] = 255;
            p.swap(0, 2);
        }
        Ok(Image { width: w, height: h, data })
    }

    fn rgb(&self) -> Vec<u8> {
        self.data.chunks_exact(4).flat_map(|p| [p[2], p[1], p[0]]).collect()
    }
}

pub fn adjust(image: &Image, o: &Adjustments) -> Image {
    let mut image = if o.rotation != 0 { image.rotated(o.rotation) } else { image.clone() };
    if o.mirror {
        image = image.mirrored();
    }
    let zoom = o.zoom.max(100) as usize;
    let aspect = if o.aspect > 0.0 { o.aspect } else { image.width as f64 / image.height.max(1) as f64 };
    if o.aspect > 0.0 || zoom > 100 {
        let (w, h) = (image.width, image.height);
        let width = (w.min((h as f64 * aspect).round() as usize) * 100 / zoom).max(1);
        let height = (h.min((w as f64 / aspect).round() as usize) * 100 / zoom).max(1);
        image = image.cropped((w - width) / 2, (h - height) / 2, width, height);
        if zoom > 100 {
            image = image.scaled(w.min((h as f64 * aspect).round() as usize), h.min((w as f64 / aspect).round() as usize));
        }
    }
    if o.brightness == 0 && o.contrast == 0 && o.saturation == 0 && o.filter.is_empty() {
        return image;
    }
    let soften = o.filter == "Denoise" || o.filter == "Sharpen";
    let smoothed = soften.then(|| image.scaled(image.width / 2, image.height / 2).scaled(image.width, image.height));
    let strength = o.intensity as f64 / 100.0;
    let contrast = 1.0 + o.contrast as f64 / 100.0;
    let saturation = 1.0 + o.saturation as f64 / 100.0;
    // the curve of "Low light" is the only expensive part, so tabulate it
    let curve: Vec<f64> = (0..256).map(|v| 255.0 * (v as f64 / 255.0).powf(0.68)).collect();
    for (i, p) in image.data.chunks_exact_mut(4).enumerate() {
        let light = luma(p) as f64;
        for (c, warmth) in [(2, 18.0), (1, 4.0), (0, -18.0)] {
            let value = p[c] as f64;
            let blurred = smoothed.as_ref().map_or(value, |s| s.data[i * 4 + c] as f64);
            let mut next = (light + (value - light) * saturation - 128.0) * contrast + 128.0 + o.brightness as f64;
            match o.filter.as_str() {
                "Monochrome" => next = light,
                "Warm" => next += warmth,
                "Low light" => next = curve[next.clamp(0.0, 255.0) as usize],
                "Auto exposure" => next += 32.0 * (1.0 - light / 255.0),
                "Denoise" => next = blurred,
                "Sharpen" => next += (value - blurred) * 1.2,
                _ => {}
            }
            p[c] = (value + (next - value) * strength).round().clamp(0.0, 255.0) as u8;
        }
    }
    image
}

/// Separate a centred subject by colour, then blur, relight or replace what is behind it.
/// Returns `None` when the subject cannot be told apart reliably.
pub fn portrait(image: &Image, blur: i32, foreground: i32, background: Option<&Image>) -> Option<Image> {
    let small = image.fitted(144, 144);
    let (w, h) = (small.width, small.height);
    if w < 24 || h < 24 {
        return None;
    }
    let bin = |p: &[u8]| (p[2] as usize >> 5) * 64 + (p[1] as usize >> 5) * 8 + (p[0] as usize >> 5);
    let ellipse = |x: usize, y: usize| {
        let dx = (x as f64 / w as f64 - 0.5) / 0.42;
        let dy = (y as f64 / h as f64 - 0.48) / 0.58;
        dx * dx + dy * dy
    };
    let (mut subject, mut edges) = (vec![0.0f64; 512], vec![0.0f64; 512]);
    let (mut inside, mut outside) = (0.0, 0.0);
    for y in 0..h {
        for x in 0..w {
            let radius = ellipse(x, y);
            if radius < 0.18 {
                subject[bin(small.pixel(x, y))] += 1.0;
                inside += 1.0;
            } else if radius > 1.35 {
                edges[bin(small.pixel(x, y))] += 1.0;
                outside += 1.0;
            }
        }
    }
    if inside < 40.0 || outside < 40.0 {
        return None;
    }
    let mut mask = Vec::with_capacity(w * h);
    let (mut core, mut solid) = (0usize, 0usize);
    for y in 0..h {
        for x in 0..w {
            let index = bin(small.pixel(x, y));
            let radius = ellipse(x, y);
            let colour = (((subject[index] + 0.2) / (inside + 102.4)) / ((edges[index] + 0.2) / (outside + 102.4))).ln();
            let alpha = ((colour + 0.75 - radius * 1.5) * 95.0 + 110.0).round().clamp(0.0, 255.0) as u8;
            let alpha = if radius > 1.6 { 0 } else { alpha };
            solid += (alpha > 190) as usize;
            core += (radius < 0.18 && colour > 0.95) as usize;
            mask.extend_from_slice(&[alpha, alpha, alpha, 255]);
        }
    }
    let area = (w * h) as f64;
    if (core as f64) < inside * 0.38 || (solid as f64) < area * 0.05 || solid as f64 > area * 0.82 {
        return None;
    }
    let mask = Image::from_bgra(w, h, mask).scaled(w / 2, h / 2).scaled(image.width, image.height);
    let back = match background {
        Some(replacement) => replacement.covering(image.width, image.height),
        None => {
            let reduction = 1 + blur as usize / 4;
            image.scaled(image.width / reduction, image.height / reduction).scaled(image.width, image.height)
        }
    };
    let mut result = image.clone();
    for ((out, behind), alpha) in result.data.chunks_exact_mut(4).zip(back.data.chunks_exact(4)).zip(mask.data.chunks_exact(4)) {
        let opacity = alpha[0] as u32;
        for c in 0..3 {
            let front = out[c] as u32;
            let lit = (front + (255 - front) * foreground as u32 / 400).min(255);
            out[c] = ((lit * opacity + behind[c] as u32 * (255 - opacity)) / 255) as u8;
        }
    }
    Some(result)
}

/// Otsu's threshold.
fn threshold(gray: &[u8]) -> u8 {
    let mut counts = [0i64; 256];
    for &v in gray {
        counts[v as usize] += 1;
    }
    let total = gray.len() as i64;
    let sum: i64 = (0..256).map(|i| i as i64 * counts[i]).sum();
    let (mut low_count, mut low_sum, mut best, mut level) = (0i64, 0i64, 0.0f64, 128u8);
    for i in 0..255 {
        low_count += counts[i];
        low_sum += i as i64 * counts[i];
        if low_count == 0 || low_count == total {
            continue;
        }
        let high = total - low_count;
        let separation = low_sum as f64 / low_count as f64 - (sum - low_sum) as f64 / high as f64;
        let score = low_count as f64 * high as f64 * separation * separation;
        if score > best {
            best = score;
            level = i as u8;
        }
    }
    level
}

/// The four corners of the largest page-like bright region, clockwise from top left, as fractions.
pub fn find_document(image: &Image) -> Option<[Point; 4]> {
    let small = image.fitted(360, 360);
    let gray = small.gray();
    let (w, h) = (small.width as i64, small.height as i64);
    let area = w * h;
    if w < 20 || h < 20 {
        return None;
    }
    let cutoff = threshold(&gray);
    let mut seen = vec![false; area as usize];
    let mut queue: Vec<i64> = Vec::with_capacity(area as usize);
    let mut best = None;
    let mut best_area = area / 12;
    for start in 0..area {
        if seen[start as usize] || gray[start as usize] <= cutoff {
            continue;
        }
        queue.clear();
        queue.push(start);
        seen[start as usize] = true;
        let mut extrema = [(start % w, start / w); 4];
        let (mut edge, mut head) = (0, 0);
        while head < queue.len() {
            let at = queue[head];
            head += 1;
            let (x, y) = (at % w, at / w);
            if x == 0 || y == 0 || x == w - 1 || y == h - 1 {
                edge += 1;
            }
            if x + y < extrema[0].0 + extrema[0].1 { extrema[0] = (x, y); }
            if x - y > extrema[1].0 - extrema[1].1 { extrema[1] = (x, y); }
            if x + y > extrema[2].0 + extrema[2].1 { extrema[2] = (x, y); }
            if x - y < extrema[3].0 - extrema[3].1 { extrema[3] = (x, y); }
            for next in [(x > 0).then(|| at - 1), (x < w - 1).then(|| at + 1), (y > 0).then(|| at - w), (y < h - 1).then(|| at + w)] {
                let Some(next) = next else { continue };
                if !seen[next as usize] && gray[next as usize] > cutoff {
                    seen[next as usize] = true;
                    queue.push(next);
                }
            }
        }
        let size = queue.len() as i64;
        if size <= best_area || size as f64 > area as f64 * 0.94 || edge as f64 > (w + h) as f64 * 0.55 {
            continue;
        }
        let corners = extrema.map(|(x, y)| (x as f64 / (w - 1) as f64, y as f64 / (h - 1) as f64));
        let mut twice = 0.0;
        let mut convex = true;
        for k in 0..4 {
            let (a, b, c) = (corners[k], corners[(k + 1) % 4], corners[(k + 2) % 4]);
            convex &= (b.0 - a.0) * (c.1 - b.1) - (b.1 - a.1) * (c.0 - b.0) > 0.008;
            twice += a.0 * b.1 - a.1 * b.0;
        }
        let box_area = twice * area as f64 / 2.0;
        if convex && size as f64 > box_area * 0.65 && (size as f64) < box_area * 1.25 {
            best_area = size;
            best = Some(corners);
        }
    }
    best
}

/// Projective map taking the unit square's corners onto `quad` (Heckbert's method).
fn square_to_quad(q: &[Point; 4]) -> Option<[f64; 9]> {
    let [(x0, y0), (x1, y1), (x2, y2), (x3, y3)] = *q;
    let (dx1, dx2, dx3) = (x1 - x2, x3 - x2, x0 - x1 + x2 - x3);
    let (dy1, dy2, dy3) = (y1 - y2, y3 - y2, y0 - y1 + y2 - y3);
    let determinant = dx1 * dy2 - dx2 * dy1;
    if determinant.abs() < 1e-9 {
        return None;
    }
    let g = (dx3 * dy2 - dx2 * dy3) / determinant;
    let h = (dx1 * dy3 - dx3 * dy1) / determinant;
    Some([x1 - x0 + g * x1, x3 - x0 + h * x3, x0, y1 - y0 + g * y1, y3 - y0 + h * y3, y0, g, h, 1.0])
}

/// Flatten the page inside `corners`. Rendering: 0 colour, 1 grayscale, 2 black and white.
pub fn scan(image: &Image, corners: &[Point; 4], rendering: usize, rotation: i32) -> Option<Image> {
    if corners.iter().any(|&(x, y)| !(0.0..=1.0).contains(&x) || !(0.0..=1.0).contains(&y)) {
        return None;
    }
    let source = corners.map(|(x, y)| (x * image.width as f64, y * image.height as f64));
    for i in 0..4 {
        let (a, b, c) = (source[i], source[(i + 1) % 4], source[(i + 2) % 4]);
        if (b.0 - a.0) * (c.1 - b.1) - (b.1 - a.1) * (c.0 - b.0) < 1.0 {
            return None;
        }
    }
    let length = |a: usize, b: usize| (source[a].0 - source[b].0).hypot(source[a].1 - source[b].1);
    let w = (length(0, 1).max(length(2, 3)).round() as usize).clamp(1, 4096);
    let h = (length(0, 3).max(length(1, 2)).round() as usize).clamp(1, 4096);
    let m = square_to_quad(&source)?;
    let mut page = Image::map(w, h, |x, y| {
        let (u, v) = ((x as f64 + 0.5) / w as f64, (y as f64 + 0.5) / h as f64);
        let z = m[6] * u + m[7] * v + 1.0;
        image.sample((m[0] * u + m[1] * v + m[2]) / z - 0.5, (m[3] * u + m[4] * v + m[5]) / z - 0.5)
    });
    if rendering > 0 {
        let gray = page.gray();
        let level = threshold(&gray);
        for (p, v) in page.data.chunks_exact_mut(4).zip(gray) {
            let v = if rendering == 2 { if v > level { 255 } else { 0 } } else { v };
            p[..3].fill(v);
        }
    }
    Some(if rotation != 0 { page.rotated(rotation) } else { page })
}

/// Text of every QR code and barcode in the picture.
pub fn decode(image: &Image) -> Vec<String> {
    let small = if image.width > 1280 || image.height > 1280 { image.fitted(1280, 1280) } else { image.clone() };
    let mut found = Vec::new();
    if let Ok(results) = rxing::helpers::detect_multiple_in_luma(small.gray(), small.width as u32, small.height as u32) {
        for result in results.iter().take(8) {
            let text = result.getText().to_string();
            if !text.is_empty() && !found.contains(&text) {
                found.push(text);
            }
        }
    }
    found
}

pub fn random_hex(bytes: usize) -> String {
    use std::io::Read;
    let mut data = vec![0u8; bytes];
    if std::fs::File::open("/dev/urandom").and_then(|mut f| f.read_exact(&mut data)).is_err() {
        let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default();
        data = now.as_nanos().to_le_bytes().into_iter().cycle().take(bytes).collect();
    }
    data.iter().map(|b| format!("{b:02x}")).collect()
}

/// A temporary file beside the target that is removed unless published.
pub struct Staged {
    pub path: PathBuf,
}

impl Staged {
    pub fn beside(target: &Path) -> Staged {
        let extension = target.extension().and_then(|e| e.to_str()).unwrap_or("tmp");
        let folder = target.parent().unwrap_or(Path::new("."));
        Staged { path: folder.join(format!(".dmon-write-{}.{extension}", random_hex(6))) }
    }

    /// Give the finished file its name without ever replacing an existing one.
    pub fn publish(&self, target: &Path) -> Result<(), String> {
        std::fs::hard_link(&self.path, target).or_else(|e| {
            // filesystems without hard links: rename, after checking the name is free
            if e.kind() == std::io::ErrorKind::AlreadyExists || target.exists() {
                Err("The destination file already exists.".to_string())
            } else {
                std::fs::rename(&self.path, target).map_err(|_| "Could not publish the exported file.".to_string())
            }
        })
    }
}

impl Drop for Staged {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.path);
    }
}

pub fn save(image: &Image, path: &Path, quality: u8) -> Result<(), String> {
    let staged = Staged::beside(path);
    let extension = path.extension().and_then(|e| e.to_str()).unwrap_or("").to_ascii_lowercase();
    let file = std::fs::OpenOptions::new().write(true).create_new(true).open(&staged.path).map_err(|e| e.to_string())?;
    if extension == "webp" {
        webp(image, file, quality)?;
        return staged.publish(path);
    }
    let mut out = std::io::BufWriter::new(file);
    let (w, h) = (image.width as u32, image.height as u32);
    let color = image::ExtendedColorType::Rgb8;
    use image::ImageEncoder;
    match extension.as_str() {
        "jpg" | "jpeg" => image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, quality.clamp(1, 100))
            .write_image(&image.rgb(), w, h, color),
        "png" => image::codecs::png::PngEncoder::new(&mut out).write_image(&image.rgb(), w, h, color),
        _ => return Err("That file type is not supported.".into()),
    }
    .map_err(|e| e.to_string())?;
    out.flush().map_err(|e| e.to_string())?;
    staged.publish(path)
}

/// Lossy WebP at the chosen quality (100 is lossless, as with Qt), encoded by ffmpeg's libwebp.
fn webp(image: &Image, file: std::fs::File, quality: u8) -> Result<(), String> {
    use std::process::{Command, Stdio};
    let failed = |_| "Could not write the WebP image.".to_string();
    let size = format!("{}x{}", image.width, image.height);
    let quality = quality.clamp(1, 100).to_string();
    let mut child = Command::new("ffmpeg")
        .args(["-v", "error", "-f", "rawvideo", "-pix_fmt", "rgb24", "-video_size", &size, "-i", "pipe:0"])
        .args(["-frames:v", "1", "-c:v", "libwebp", "-quality", &quality])
        .args(["-lossless", if quality == "100" { "1" } else { "0" }, "-f", "image2pipe", "pipe:1"])
        .stdin(Stdio::piped())
        .stdout(Stdio::from(file))
        .stderr(Stdio::null())
        .spawn()
        .map_err(failed)?;
    // taking stdin closes it once the pixels are written
    let sent = child.stdin.take().map(|mut input| input.write_all(&image.rgb()));
    let done = child.wait().map_err(failed)?;
    if done.success() && matches!(sent, Some(Ok(()))) { Ok(()) } else { Err("Could not write the WebP image.".into()) }
}

pub fn save_pdf(pages: &[Image], path: &Path) -> Result<(), String> {
    if pages.is_empty() {
        return Err("Add at least one page.".into());
    }
    let staged = Staged::beside(path);
    let failed = |_| "Could not write the PDF pages.".to_string();
    {
        // A4 portrait in points
        let (w, h) = (595.0, 842.0);
        let surface = gtk::cairo::PdfSurface::new(w, h, &staged.path).map_err(failed)?;
        let _ = surface.set_metadata(gtk::cairo::PdfMetadata::Title, "Dmon Camera scan");
        let cr = gtk::cairo::Context::new(&surface).map_err(failed)?;
        for page in pages {
            let scale = (w / page.width as f64).min(h / page.height as f64);
            cr.save().map_err(failed)?;
            cr.translate((w - page.width as f64 * scale) / 2.0, (h - page.height as f64 * scale) / 2.0);
            cr.scale(scale, scale);
            cr.set_source_surface(&page.surface().map_err(failed)?, 0.0, 0.0).map_err(failed)?;
            cr.paint().map_err(failed)?;
            cr.restore().map_err(failed)?;
            cr.show_page().map_err(failed)?;
        }
        surface.finish();
        surface.status().map_err(failed)?;
    }
    staged.publish(path)
}

/// Translate the Qt date pattern users may have saved and stamp the current time.
pub fn stamp(pattern: &str) -> String {
    let mut format = String::new();
    let chars: Vec<char> = pattern.chars().collect();
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        let run = chars[i..].iter().take_while(|&&x| x == c).count();
        let token = match (c, run.min(4)) {
            ('y', 4) => Some(("%Y", 4)),
            ('y', 2 | 3) => Some(("%y", 2)),
            ('M', 4) => Some(("%B", 4)),
            ('M', 3) => Some(("%b", 3)),
            ('M', 2) => Some(("%m", 2)),
            ('M', 1) => Some(("%-m", 1)),
            ('d', 2..) => Some(("%d", 2)),
            ('d', 1) => Some(("%-d", 1)),
            ('H' | 'h', 2..) => Some(("%H", 2)),
            ('H' | 'h', 1) => Some(("%-H", 1)),
            ('m', 2..) => Some(("%M", 2)),
            ('m', 1) => Some(("%-M", 1)),
            ('s', 2..) => Some(("%S", 2)),
            ('s', 1) => Some(("%-S", 1)),
            _ => None,
        };
        match token {
            Some((code, used)) => {
                format.push_str(code);
                i += used;
            }
            None => {
                if c == '%' { format.push('%'); }
                format.push(c);
                i += 1;
            }
        }
    }
    let text = glib::DateTime::now_local()
        .and_then(|now| now.format(&format))
        .map(|s| s.to_string())
        .unwrap_or_default();
    text.chars().take(90).map(|c| if c.is_alphanumeric() || c == '_' || c == '-' { c } else { '-' }).collect()
}

/// A fresh, never-reused name inside `directory`, creating the folder if needed.
pub fn storage_path(directory: &Path, pattern: &str, extension: &str) -> Option<PathBuf> {
    if !directory.is_absolute() || std::fs::create_dir_all(directory).is_err() {
        return None;
    }
    Some(directory.join(format!("Dmon-{}-{}.{extension}", stamp(pattern), random_hex(6))))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn page() -> Image {
        let mut image = Image::new(320, 240);
        for y in 30..210 {
            for x in 60..260 {
                image.put(x, y, [235, 235, 235, 255]);
            }
        }
        image
    }

    #[test]
    fn finds_and_flattens_a_page() {
        let corners = find_document(&page()).expect("page");
        assert!((corners[0].0 - 60.0 / 320.0).abs() < 0.02);
        assert!((corners[2].1 - 209.0 / 240.0).abs() < 0.02);
        let flat = scan(&page(), &corners, 2, 90).unwrap();
        assert!(flat.height > flat.width);
        assert!(flat.data.chunks_exact(4).all(|p| p[0] == 0 || p[0] == 255));
        assert!(scan(&page(), &[(0.0, 0.0); 4], 0, 0).is_none());
    }

    #[test]
    fn crops_turns_and_filters() {
        let mut image = Image::new(160, 120);
        image.put(0, 0, [0, 0, 255, 255]);
        assert_eq!(image.rotated(90).pixel(119, 0), [0, 0, 255, 255]);
        assert_eq!(image.rotated(90).rotated(270), image);
        assert_eq!(image.mirrored().pixel(159, 0), [0, 0, 255, 255]);
        let square = adjust(&image, &Adjustments { aspect: 1.0, intensity: 100, ..Default::default() });
        assert_eq!((square.width, square.height), (120, 120));
        let mono = adjust(&page(), &Adjustments { filter: "Monochrome".into(), intensity: 100, ..Default::default() });
        assert_eq!(mono.pixel(100, 100)[0], mono.pixel(100, 100)[2]);
        assert!(portrait(&Image::new(200, 200), 50, 0, None).is_none());
    }

    #[test]
    fn webp_follows_the_quality_setting() {
        let dir = std::env::temp_dir().join(format!("dmon-webp-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let mut noise = Image { width: 64, height: 64, data: vec![255; 64 * 64 * 4] };
        for (i, byte) in noise.data.iter_mut().enumerate() {
            *byte = (i * 7919 % 251) as u8;
        }
        let size = |name: &str, quality| {
            let path = dir.join(name);
            save(&noise, &path, quality).unwrap();
            let bytes = std::fs::read(&path).unwrap();
            assert_eq!(&bytes[8..12], b"WEBP");
            bytes.len()
        };
        assert!(size("low.webp", 20) < size("high.webp", 95));
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn saves_without_overwriting() {
        let folder = std::env::temp_dir().join(format!("dmon-camera-img-{}", random_hex(4)));
        for extension in ["jpg", "png", "webp"] {
            let path = storage_path(&folder, "yyyy/MM dd", extension).unwrap();
            save(&page(), &path, 90).unwrap();
            assert_eq!(Image::load(&path).unwrap().width, 320);
            assert!(save(&page(), &path, 90).is_err());
        }
        let pdf = folder.join("a.pdf");
        save_pdf(&[page(), page().rotated(90)], &pdf).unwrap();
        assert!(std::fs::read(&pdf).unwrap().starts_with(b"%PDF"));
        assert_eq!(std::fs::read_dir(&folder).unwrap().count(), 4, "no staging files left");
        let _ = std::fs::remove_dir_all(folder);
    }

    #[test]
    fn reads_a_qr_code() {
        use rxing::Writer;
        let matrix = rxing::qrcode::QRCodeWriter
            .encode("https://example.org/dmon", &rxing::BarcodeFormat::QR_CODE, 240, 240)
            .unwrap();
        let mut image = Image::new(240, 240);
        for y in 0..240 {
            for x in 0..240 {
                let v = if matrix.get(x as u32, y as u32) { 0 } else { 255 };
                image.put(x, y, [v, v, v, 255]);
            }
        }
        assert_eq!(decode(&image), ["https://example.org/dmon"]);
    }
}
