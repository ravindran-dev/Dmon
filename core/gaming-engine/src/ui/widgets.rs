use super::icons;
use crate::platform;
use gdk_pixbuf::{Colorspace, InterpType, Pixbuf};
use gtk::{cairo, glib, pango, prelude::*};
use std::cell::Cell;
use std::collections::BTreeMap;
use std::path::Path;
use std::rc::Rc;

pub type Row = gtk::Box;
pub fn col(gap: i32) -> Row {
    Row::new(gtk::Orientation::Vertical, gap)
}
pub fn row(gap: i32) -> Row {
    Row::new(gtk::Orientation::Horizontal, gap)
}
pub fn style<W: IsA<gtk::Widget>>(widget: W, classes: &str) -> W {
    for class in classes.split_whitespace() {
        widget.style_context().add_class(class)
    }
    widget
}
pub fn add<W: IsA<gtk::Widget>>(container: &Row, widget: &W) {
    container.pack_start(widget, false, false, 0);
}
pub fn fill<W: IsA<gtk::Widget>>(container: &Row, widget: &W) {
    container.pack_start(widget, true, true, 0);
}
pub fn clear<C: IsA<gtk::Container>>(container: &C) {
    for child in container.children() {
        container.remove(&child)
    }
}
pub fn label(text: &str, classes: &str) -> gtk::Label {
    let text = text.replace('\0', "");
    let label = gtk::Label::new(Some(&text));
    label.set_xalign(0.);
    style(label, classes)
}
pub fn wrapped(text: &str, classes: &str) -> gtk::Label {
    let label = label(text, classes);
    label.set_line_wrap(true);
    label.set_line_wrap_mode(pango::WrapMode::WordChar);
    label
}
pub fn clipped(text: &str, classes: &str, width: i32) -> gtk::Label {
    let label = label(text, classes);
    label.set_max_width_chars(width);
    label.set_ellipsize(pango::EllipsizeMode::End);
    label
}
pub fn glyph(name: &str, size: i32) -> gtk::Widget {
    let name = if name == "input-gaming-symbolic" {
        "applications-games-symbolic"
    } else {
        name
    };
    if let Some((paths, circles)) = icons::paths(name) {
        let area = style(gtk::DrawingArea::new(), "line-icon");
        area.set_size_request(size, size);
        area.set_halign(gtk::Align::Center);
        area.set_valign(gtk::Align::Center);
        area.connect_draw(move |widget, cr| {
            let color = widget.style_context().color(widget.state_flags());
            cr.set_source_rgba(color.red(), color.green(), color.blue(), color.alpha());
            let a = widget.allocation();
            let size = a.width().min(a.height()) as f64;
            cr.translate(
                (a.width() as f64 - size) / 2.,
                (a.height() as f64 - size) / 2.,
            );
            cr.scale(size / 20., size / 20.);
            cr.set_line_width(1.5);
            cr.set_line_cap(cairo::LineCap::Round);
            cr.set_line_join(cairo::LineJoin::Round);
            for line in paths {
                let mut points = line.as_chunks::<2>().0.iter();
                if let Some(point) = points.next() {
                    cr.move_to(point[0], point[1]);
                }
                for point in points {
                    cr.line_to(point[0], point[1]);
                }
            }
            for (x, y, radius) in circles {
                cr.new_sub_path();
                cr.arc(*x, *y, *radius, 0., std::f64::consts::TAU);
            }
            let _ = cr.stroke();
            glib::Propagation::Proceed
        });
        area.upcast()
    } else {
        let image = gtk::Image::from_icon_name(Some(name), gtk::IconSize::Menu);
        image.set_pixel_size(size);
        image.upcast()
    }
}
pub fn button(title: &str, classes: &str, icon: &str, action: impl Fn() + 'static) -> gtk::Button {
    let button = style(gtk::Button::new(), classes);
    button.set_tooltip_text(Some(title));
    if let Some(object) = button.accessible() {
        object.set_name(title);
    }
    if icon.is_empty() {
        button.set_label(title)
    } else if classes
        .split_whitespace()
        .any(|s| matches!(s, "tool-icon" | "favorite"))
    {
        button.add(&glyph(icon, 16));
    } else {
        let content = row(7);
        add(&content, &glyph(icon, 16));
        fill(&content, &label(title, ""));
        button.add(&content);
    }
    button.connect_clicked(move |_| action());
    button
}
pub fn scroll<W: IsA<gtk::Widget>>(widget: &W) -> gtk::ScrolledWindow {
    let scroller = gtk::ScrolledWindow::new(gtk::Adjustment::NONE, gtk::Adjustment::NONE);
    scroller.set_policy(gtk::PolicyType::Never, gtk::PolicyType::Automatic);
    scroller.add(widget);
    scroller
}
pub fn plate(name: &str, size: i32) -> Row {
    let box_ = style(col(0), "icon-plate");
    box_.set_valign(gtk::Align::Center);
    add(&box_, &glyph(name, size));
    box_
}
pub fn panel<W: IsA<gtk::Widget>>(
    title: &str,
    icon: &str,
    content: &W,
    side: bool,
    action: Option<&gtk::Button>,
) -> Row {
    let panel = style(col(7), "panel");
    let header = style(row(8), "panel-head");
    if side {
        add(&header, &style(plate(icon, 16), "sidebar-emblem"));
    } else {
        add(&header, &style(glyph(icon, 16), "section-icon"));
    }
    fill(&header, &label(title, "section"));
    if let Some(button) = action {
        add(&header, button);
    }
    add(&panel, &header);
    add(&panel, content);
    panel
}
pub fn status(caption: &str) -> Row {
    let line = style(row(7), "sidebar-status");
    let dot = style(row(0), "sidebar-status-dot");
    dot.set_size_request(6, 6);
    dot.set_valign(gtk::Align::Center);
    add(&line, &dot);
    fill(&line, &wrapped(caption, "muted small-copy"));
    line
}
pub fn empty(icon: &str, title: &str, detail: &str) -> Row {
    let line = style(row(12), "empty-state");
    add(&line, &style(glyph(icon, 19), "empty-icon"));
    let copy = col(3);
    add(&copy, &label(title, "strong"));
    add(&copy, &wrapped(detail, "muted"));
    fill(&line, &copy);
    line
}

pub type Colors = BTreeMap<String, String>;
pub fn colors() -> Colors {
    theme_colors(&platform::read_json(platform::config().join("dmon/theme/tokens.json")))
}
fn theme_colors(theme: &serde_json::Value) -> Colors {
    let mut result: Colors = icons::VOID
        .iter()
        .map(|(k, v)| (k.to_string(), v.to_string()))
        .collect();
    // tokens written before the inks existed: the plain colour
    for name in ["accent", "success", "warning", "error"] {
        if let Some(plain) = theme["colors"][name].as_str().filter(|value| rgb(value).is_some()) {
            result.insert(format!("{name}_ink"), plain.to_owned());
        } else if let Some(plain) = result.get(name).cloned() {
            result.insert(format!("{name}_ink"), plain);
        }
    }
    if let Some(colors) = theme["colors"].as_object() {
        for (key, value) in colors {
            if !key.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_') {
                continue;
            }
            if let Some(value) = value.as_str().filter(|value| rgb(value).is_some()) {
                result.insert(key.clone(), value.to_owned());
            }
        }
    }
    result
}
pub fn rgb(value: &str) -> Option<(f64, f64, f64)> {
    let value = value.strip_prefix('#')?;
    if value.len() != 6 || !value.is_ascii() {
        return None;
    }
    let number = u32::from_str_radix(value, 16).ok()?;
    Some((
        ((number >> 16) & 255) as f64 / 255.,
        ((number >> 8) & 255) as f64 / 255.,
        (number & 255) as f64 / 255.,
    ))
}
pub fn palette(name: &str) -> (f64, f64, f64) {
    colors().get(name).and_then(|s| rgb(s)).unwrap_or_default()
}
pub fn css(provider: &gtk::CssProvider) {
    let theme = platform::read_json(platform::config().join("dmon/theme/tokens.json"));
    if let Some(settings) = gtk::Settings::default() {
        settings.set_gtk_application_prefer_dark_theme(theme["mode"].as_str() != Some("light"));
    }
    let mut css = theme_colors(&theme)
        .iter()
        .map(|(key, value)| format!("@define-color {key} {value};\n"))
        .collect::<String>();
    css.push_str(&platform::read(platform::assets().join("dashboard.css")));
    if let Err(e) = provider.load_from_data(css.as_bytes()) {
        eprintln!("Could not apply Gaming Hub theme: {e}");
    }
}
fn set_rgb(cr: &cairo::Context, color: (f64, f64, f64)) {
    cr.set_source_rgb(color.0, color.1, color.2);
}
pub fn meter(fraction: f64) -> (gtk::DrawingArea, Rc<Cell<f64>>) {
    let area = gtk::DrawingArea::new();
    area.set_height_request(5);
    let stored = Rc::new(Cell::new(fraction));
    let value = stored.clone();
    area.connect_draw(move |widget, cr| {
        let a = widget.allocation();
        let circle = f64::from(a.height()) / 2.;
        let end = f64::from(a.width()) - circle;
        if end <= circle {
            return glib::Propagation::Proceed;
        }
        cr.set_line_width(circle * 2.);
        cr.set_line_cap(cairo::LineCap::Round);
        for (color, ratio) in [("border", 1.), ("accent", value.get().clamp(0., 1.))] {
            if ratio <= 0. {
                continue;
            }
            set_rgb(cr, palette(color));
            cr.move_to(circle, circle);
            cr.line_to(circle + (end - circle) * ratio, circle);
            let _ = cr.stroke();
        }
        glib::Propagation::Proceed
    });
    (area, stored)
}
fn rounded(cr: &cairo::Context, w: f64, h: f64, r: f64) {
    cr.new_sub_path();
    let p = std::f64::consts::FRAC_PI_2;
    for (x, y, start) in [
        (w - r, r, -p),
        (w - r, h - r, 0.),
        (r, h - r, p),
        (r, r, p * 2.),
    ] {
        cr.arc(x, y, r, start, start + p);
    }
    cr.close_path();
}
pub fn artwork(
    height: i32,
    hero: bool,
    path: Option<&Path>,
    emblem: Option<Pixbuf>,
) -> (gtk::DrawingArea, Rc<std::cell::RefCell<Option<Pixbuf>>>) {
    let widget = gtk::DrawingArea::new();
    widget.set_height_request(height);
    let pix = Rc::new(std::cell::RefCell::new(
        path.and_then(|path| read_art(path, hero)),
    ));
    let state = pix.clone();
    widget.connect_draw(move |widget, cr| {
        let a = widget.allocation();
        let (w, h) = (a.width() as f64, a.height() as f64);
        if w <= 1. || h <= 1. {
            return glib::Propagation::Proceed;
        }
        let r = if hero { 16. } else { 9. };
        let _ = cr.save();
        rounded(cr, w, h, r);
        cr.clip();
        set_rgb(cr, palette("surface"));
        let _ = cr.paint();
        if let Some(image) = state.borrow().as_ref() {
            let iw = image.width() as f64;
            let ih = image.height() as f64;
            let scale = (w / iw).max(h / ih);
            let _ = cr.save();
            cr.translate((w - iw * scale) / 2., (h - ih * scale) / 2.);
            cr.scale(scale, scale);
            cr.set_source_pixbuf(image, 0., 0.);
            let _ = cr.paint();
            let _ = cr.restore();
        } else {
            let gradient = cairo::LinearGradient::new(0., 0., w, h);
            for (offset, color) in [(0., "elevated"), (1., "bg0")] {
                let (r, g, b) = palette(color);
                gradient.add_color_stop_rgb(offset, r, g, b);
            }
            let _ = cr.set_source(&gradient);
            let _ = cr.paint();
            if let Some(image) = &emblem {
                let x = w * if hero { 0.84 } else { 0.5 };
                if hero {
                    let glow = cairo::RadialGradient::new(x, h / 2., 4., x, h / 2., (h * 0.75).max(30.));
                    let (r, g, b) = palette("accent");
                    glow.add_color_stop_rgba(0., r, g, b, 0.24);
                    glow.add_color_stop_rgba(1., r, g, b, 0.);
                    let _ = cr.set_source(&glow);
                    let _ = cr.paint();
                }
                cr.set_source_pixbuf(
                    image,
                    x - image.width() as f64 / 2.,
                    (h - image.height() as f64) / 2.,
                );
                let _ = cr.paint();
            }
        }
        if hero {
            let gradient = cairo::LinearGradient::new(0., 0., w, 0.);
            let (r, g, b) = palette("bg0");
            let solid = (230. / w).clamp(0.34, 0.68);
            let blend = (340. / w).clamp(0.58, 0.88);
            for (offset, opacity) in [(0., 0.99), (solid, 0.93), (blend, 0.28), (1., 0.02)] {
                gradient.add_color_stop_rgba(offset, r, g, b, opacity);
            }
            let _ = cr.set_source(&gradient);
            let _ = cr.paint();
        }
        let _ = cr.restore();
        if hero && w > 32. && h > 32. {
            cr.translate(0.5, 0.5);
            rounded(cr, w - 1., h - 1., 15.);
            let (r, g, b) = palette("accent");
            cr.set_source_rgba(r, g, b, 0.46);
            cr.set_line_width(1.);
            let _ = cr.stroke();
        }
        glib::Propagation::Proceed
    });
    (widget, pix)
}
pub fn read_art(path: &Path, hero: bool) -> Option<Pixbuf> {
    Pixbuf::from_file_at_scale(
        path,
        if hero { 1500 } else { 360 },
        if hero { 850 } else { 480 },
        true,
    )
    .ok()
}

pub fn themed_logo(size: i32) -> Option<Pixbuf> {
    recolor_logo(
        &platform::assets().join("gamepad-master.png"),
        palette("accent"),
        size,
    )
}

fn recolor_logo(path: &Path, accent: (f64, f64, f64), size: i32) -> Option<Pixbuf> {
    let source = Pixbuf::from_file(path)
        .ok()?
        .add_alpha(false, 0, 0, 0)
        .ok()?;
    let array = source.read_pixel_bytes();
    let data = array.as_ref();
    let (w, h, stride) = (
        source.width() as usize,
        source.height() as usize,
        source.rowstride() as usize,
    );
    let (r, g, b) = accent;
    let color = [
        (r * 255.).round() as u8,
        (g * 255.).round() as u8,
        (b * 255.).round() as u8,
    ];
    let mut mask = vec![0; w * h];
    let (mut left, mut top, mut right, mut bottom) = (w, h, 0, 0);
    for y in 0..h {
        for x in 0..w {
            let i = y * stride + x * 4;
            let [r, g, b, a] = <[u8; 4]>::try_from(&data[i..i + 4]).ok()?;
            let blend = i32::from(g) - i32::from(b) - 42;
            if i32::from(g) < i32::from(r) - 10 || blend <= 0 {
                continue;
            }
            let opacity = (a as f64 * (blend as f64 / 113.).min(1.)).round_ties_even() as u8;
            if opacity == 0 {
                continue;
            }
            mask[y * w + x] = opacity;
            left = left.min(x);
            top = top.min(y);
            right = right.max(x + 1);
            bottom = bottom.max(y + 1);
        }
    }
    if left >= right || top >= bottom {
        return None;
    }
    let (cw, ch) = ((right - left) as i32, (bottom - top) as i32);
    let mut rgba = Vec::with_capacity(cw as usize * ch as usize * 4);
    for y in top..bottom {
        for x in left..right {
            rgba.extend(color);
            rgba.push(mask[y * w + x]);
        }
    }
    let bytes = glib::Bytes::from_owned(rgba);
    let cropped = Pixbuf::from_bytes(&bytes, Colorspace::Rgb, true, 8, cw, ch, cw * 4);
    let scale = 208. / cw.max(ch) as f64;
    let (fw, fh) = (
        (cw as f64 * scale).round_ties_even() as i32,
        (ch as f64 * scale).round_ties_even() as i32,
    );
    let sprite = cropped.scale_simple(fw, fh, InterpType::Bilinear)?;
    let canvas = Pixbuf::new(Colorspace::Rgb, true, 8, 256, 256)?;
    canvas.fill(0);
    sprite.copy_area(0, 0, fw, fh, &canvas, (256 - fw) / 2, (256 - fh) / 2);
    if size == 256 {
        Some(canvas)
    } else {
        canvas.scale_simple(size, size, InterpType::Bilinear)
    }
}
