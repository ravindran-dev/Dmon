//! The animation of a theme change: the wallpaper switcher's growing circle, for
//! the whole desktop. A picture of the old desktop lies on top while the colours
//! change; then a circle opens in it and shows the new one.
//!
//! `dmon theme set` starts this, waits for the line "ready", changes the theme
//! and closes our standard input, which opens the circle.
use crate::capture::{Capture, Target};
use crate::{motion, overlay, sway};
use gtk::cairo::{Context, Error, Filter, Format, ImageSurface, Operator, RadialGradient, RectangleInt, Region};
use gtk::glib;
use gtk::prelude::*;
use gtk_layer_shell::LayerShell;
use std::cell::Cell;
use std::io::Write;
use std::process::Command;
use std::rc::Rc;
use std::time::Duration;

/// Like the wallpaper's own animation (dmon-daemon, wallpaper.rs).
const SWEEP_MS: f64 = 2000.0;
const CURVE: [f64; 4] = [0.43, 1.19, 1.0, 0.4];
/// Width of the circle's soft edge.
const EDGE: f64 = 28.0;
/// Never leave a still picture on the screen: open after this in any case.
const PATIENCE: Duration = Duration::from_secs(5);
const BAND: i32 = 24;

/// A cubic Bézier curve from (0, 0) to (1, 1), as CSS and awww use it.
fn ease(t: f64) -> f64 {
    let [x1, y1, x2, y2] = CURVE;
    let at = |s: f64, a: f64, b: f64| 3.0 * (1.0 - s).powi(2) * s * a + 3.0 * (1.0 - s) * s * s * b + s.powi(3);
    let (mut low, mut high) = (0.0, 1.0);
    for _ in 0..24 {
        let middle = (low + high) / 2.0;
        if at(middle, x1, x2) < t { low = middle } else { high = middle }
    }
    at((low + high) / 2.0, y1, y2)
}

/// Distance from the centre to the farthest corner.
fn reach((x, y): (f64, f64), (w, h): (f64, f64)) -> f64 {
    x.max(w - x).hypot(y.max(h - y))
}

/// What changes when the circle goes from one radius to the next: a ring, in
/// bands of rectangles, so that a frame does not redraw the whole screen.
fn ring((x, y): (f64, f64), (w, h): (i32, i32), from: f64, to: f64) -> Region {
    let (inner, outer) = (from.min(to) - EDGE - 2.0, from.max(to) + 2.0);
    let region = Region::create();
    let mut top = 0;
    while top < h {
        let height = BAND.min(h - top);
        let (near, far) = (f64::from(top) - y, f64::from(top + height) - y);
        let closest = if near <= 0.0 && far >= 0.0 { 0.0 } else { near.abs().min(far.abs()) };
        let farthest = near.abs().max(far.abs());
        if closest < outer {
            let wide = (outer * outer - closest * closest).sqrt();
            // inside this the whole band is open already
            let hole = if inner > farthest { (inner * inner - farthest * farthest).sqrt() } else { 0.0 };
            let add = |left: f64, right: f64| {
                let (left, right) = (left.floor().max(0.0) as i32, right.ceil().min(f64::from(w)) as i32);
                if right > left {
                    let _ = region.union_rectangle(&RectangleInt::new(left, top, right - left, height));
                }
            };
            if hole > 0.0 {
                add(x - wide, x - hole);
                add(x + hole, x + wide);
            } else {
                add(x - wide, x + wide);
            }
        }
        top += height;
    }
    region
}

/// The old desktop, except where the circle is open.
fn draw(cr: &Context, picture: &ImageSurface, size: (f64, f64), centre: (f64, f64), radius: f64) -> Result<(), Error> {
    cr.set_operator(Operator::Source);
    cr.save()?;
    cr.scale(size.0 / f64::from(picture.width()), size.1 / f64::from(picture.height()));
    cr.set_source_surface(picture, 0.0, 0.0)?;
    cr.source().set_filter(Filter::Bilinear);
    cr.paint()?;
    cr.restore()?;
    if radius > 0.0 {
        let hole = RadialGradient::new(centre.0, centre.1, (radius - EDGE).max(0.0), centre.0, centre.1, radius);
        hole.add_color_stop_rgba(0.0, 0.0, 0.0, 0.0, 1.0);
        hole.add_color_stop_rgba(1.0, 0.0, 0.0, 0.0, 0.0);
        cr.set_operator(Operator::DestOut);
        cr.set_source(&hole)?;
        cr.paint()?;
    }
    Ok(())
}

struct Screen {
    picture: ImageSurface,
    place: (i32, i32),
}

fn picture(capture: &mut Option<Capture>, output: &str) -> Option<ImageSurface> {
    let direct = capture.as_mut().and_then(|capture| {
        let mut stream = capture.stream(&Target::Screen(output.into()), false).ok()?;
        let shot = stream.next(Duration::from_millis(500)).ok()??;
        shot.scaled((0, 0, shot.size.0, shot.size.1), 1.0)?.surface()
    });
    // some displays have only picture formats that Dmon's own capture cannot read
    direct.or_else(|| {
        let shot = Command::new("timeout").args(["1", "grim", "-t", "ppm", "-o", output, "-"]).output().ok()?;
        plain_picture(&shot.stdout)
    })
}

/// A binary PPM file, as grim writes it.
fn plain_picture(file: &[u8]) -> Option<ImageSurface> {
    let mut parts = file.splitn(4, |b| b.is_ascii_whitespace());
    let mut word = || std::str::from_utf8(parts.next()?).ok();
    if word()? != "P6" {
        return None;
    }
    let (width, height): (i32, i32) = (word()?.parse().ok()?, word()?.parse().ok()?);
    let pixels = parts.next()?.strip_prefix(b"255\n")?;
    let size = usize::try_from(width).ok()?.checked_mul(usize::try_from(height).ok()?)?;
    if size == 0 || pixels.len() != size.checked_mul(3)? {
        return None;
    }
    let data: Vec<u8> = pixels.chunks_exact(3).flat_map(|p| [p[2], p[1], p[0], 255]).collect();
    ImageSurface::create_for_data(data, Format::ARgb32, width, height, width.checked_mul(4)?).ok()
}

/// A picture of every display. None when one is turned: its picture is not.
fn screens() -> Option<Vec<Screen>> {
    let mut capture = Capture::connect().ok();
    let outputs = sway::outputs();
    let shown = outputs.iter().filter(|o| o["active"] == true);
    let screens: Option<Vec<Screen>> = shown
        .map(|output| {
            if output["transform"].as_str().is_some_and(|t| t != "normal") {
                return None;
            }
            let place = (output["rect"]["x"].as_i64()? as i32, output["rect"]["y"].as_i64()? as i32);
            Some(Screen { picture: picture(&mut capture, output["name"].as_str()?)?, place })
        })
        .collect();
    screens.filter(|s| !s.is_empty())
}

struct Cover {
    area: gtk::DrawingArea,
    centre: Cell<(f64, f64)>,
    radius: Cell<f64>,
}

impl Cover {
    fn new(screen: Screen, monitor: &gtk::gdk::Monitor, drawn: impl Fn() + 'static) -> Rc<Self> {
        let window = overlay::window("dmon-sweep", "");
        window.set_monitor(monitor);
        motion::full_screen(&window);
        overlay::click_through(&window);
        let area = gtk::DrawingArea::new();
        window.add(&area);
        let cover = Rc::new(Self { area, centre: Cell::default(), radius: Cell::new(0.0) });
        let c = cover.clone();
        cover.area.connect_draw(move |area, cr| {
            let size = (f64::from(area.allocated_width()), f64::from(area.allocated_height()));
            let _ = draw(cr, &screen.picture, size, c.centre.get(), c.radius.get());
            drawn();
            glib::Propagation::Stop
        });
        window.show_all();
        cover
    }

    /// Open the circle from a random point, then call `done`.
    fn open(self: &Rc<Self>, done: impl Fn() + 'static) {
        let (w, h) = (self.area.allocated_width(), self.area.allocated_height());
        let size = (f64::from(w), f64::from(h));
        let centre = (glib::random_double() * size.0, glib::random_double() * size.1);
        self.centre.set(centre);
        let whole = reach(centre, size) + EDGE;
        let begin = Cell::new(None::<i64>);
        let cover = self.clone();
        self.area.add_tick_callback(move |area, clock| {
            let now = clock.frame_time();
            let start = begin.get().unwrap_or(now);
            begin.set(Some(start));
            let t = ((now - start) as f64 / 1000.0 / SWEEP_MS).min(1.0);
            let radius = whole * ease(t);
            let before = cover.radius.replace(radius);
            area.queue_draw_region(&ring(centre, (w, h), before, radius));
            if t < 1.0 {
                return glib::ControlFlow::Continue;
            }
            done();
            glib::ControlFlow::Break
        });
    }
}

pub fn main() -> i32 {
    if !overlay::start() || !motion::motion_enabled() {
        return 1;
    }
    let Some(screens) = screens() else { return 1 };
    let Some(display) = gtk::gdk::Display::default() else { return 1 };
    let count = screens.len();
    let left = Rc::new(Cell::new(count));
    let mut covers = Vec::new();
    for screen in screens {
        let place = screen.place;
        let monitor = (0..display.n_monitors()).filter_map(|i| display.monitor(i));
        let Some(monitor) = monitor.into_iter().find(|m| (m.geometry().x(), m.geometry().y()) == place) else { return 1 };
        let (first, left) = (Cell::new(true), left.clone());
        covers.push(Cover::new(screen, &monitor, move || {
            if first.replace(false) {
                left.set(left.get() - 1);
                if left.get() == 0 {
                    // the frame just drawn reaches the screen a moment later
                    glib::timeout_add_local_once(Duration::from_millis(24), covered);
                }
            }
        }));
    }
    let opened = Rc::new(Cell::new(false));
    let open = Rc::new(move || {
        if opened.replace(true) {
            return;
        }
        let left = Rc::new(Cell::new(covers.len()));
        for cover in &covers {
            let left = left.clone();
            cover.open(move || {
                left.set(left.get() - 1);
                if left.get() == 0 {
                    gtk::main_quit();
                }
            });
        }
    });
    let late = open.clone();
    glib::timeout_add_local_once(PATIENCE, move || late());
    glib::source::unix_fd_add_local(0, glib::IOCondition::IN | glib::IOCondition::HUP, move |_, _| {
        open();
        glib::ControlFlow::Break
    });
    gtk::main();
    0
}

/// The old picture covers the screen: an earlier sweep may go, the theme may change.
fn covered() {
    // kept until the process ends
    std::mem::forget(overlay::replace_previous("dmon-sweep.pid", "theme-sweep"));
    let mut out = std::io::stdout();
    let _ = out.write_all(b"ready\n").and_then(|()| out.flush());
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_curve_runs_from_start_to_end() {
        assert!(ease(0.0) < 0.001 && ease(1.0) > 0.999);
        let steps: Vec<f64> = (0..=50).map(|i| ease(f64::from(i) / 50.0)).collect();
        assert!(steps.windows(2).all(|w| w[1] >= w[0]), "{steps:?}");
    }

    #[test]
    fn a_ppm_picture_is_read_and_a_broken_one_is_not() {
        let good = [b"P6\n2 1\n255\n".as_slice(), &[1, 2, 3, 10, 13, 32]].concat();
        let mut picture = plain_picture(&good).unwrap();
        assert_eq!((picture.width(), picture.height()), (2, 1));
        assert_eq!(picture.data().unwrap()[..8], [3, 2, 1, 255, 32, 13, 10, 255]);
        for bad in [&good[..good.len() - 1], b"", b"P6\n0 0\n255\n", b"P5\n2 1\n255\n123456"] {
            assert!(plain_picture(bad).is_none());
        }
    }

    #[test]
    fn the_circle_reaches_the_farthest_corner() {
        assert_eq!(reach((0.0, 0.0), (300.0, 400.0)), 500.0);
        assert_eq!(reach((300.0, 400.0), (300.0, 400.0)), 500.0);
    }

    #[test]
    fn a_frame_redraws_every_pixel_that_changes_and_little_else() {
        let (centre, size) = ((130.0, 90.0), (400, 300));
        let (from, to) = (100.0, 112.0);
        let region = ring(centre, size, from, to);
        let mut redrawn = 0;
        for y in 0..size.1 {
            for x in 0..size.0 {
                let inside = region.contains_point(x, y);
                redrawn += i32::from(inside);
                let far = (f64::from(x) + 0.5 - centre.0).hypot(f64::from(y) + 0.5 - centre.1);
                assert!(inside || far <= from - EDGE || far >= to, "{x},{y} is left out");
            }
        }
        assert!(redrawn < size.0 * size.1 / 2, "{redrawn}");
    }
}
