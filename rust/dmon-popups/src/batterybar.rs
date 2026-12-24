//! The battery level bar: it fills when the panel opens, and while charging a
//! light runs along it into a restless glowing tip and surges on ahead of it.
use crate::{motion, toast, ui};
use gtk::cairo::{self, Context, LineCap, LinearGradient, RadialGradient};
use gtk::glib;
use gtk::prelude::*;
use std::cell::{Cell, RefCell};
use std::f64::consts::TAU;
use std::rc::Rc;

type Rgb = (f64, f64, f64);

const HEIGHT: i32 = 32;
const THICK: f64 = 6.0;
/// Room beside the bar for the glow, equal to the padding of the card.
pub const INSET: i32 = 12;
/// Seconds for the light to run along the bar once.
const LAP: f64 = 1.9;
/// The part of a lap in which the light reaches the tip; then it surges ahead.
const RUN: f64 = 0.62;
/// How far the surge and the sparks fly past the tip.
const REACH: f64 = 44.0;
const GLOW: (f64, f64) = (9.5, 4.5);
const SPARKS: u32 = 9;

pub struct Bar {
    pub area: gtk::DrawingArea,
    level: Cell<f64>,
    shown: Cell<f64>,
    charging: Cell<bool>,
    seconds: Cell<f64>,
    last_frame: Cell<Option<i64>>,
    tick: RefCell<Option<gtk::TickCallbackId>>,
}

fn mix(a: Rgb, b: Rgb, part: f64) -> Rgb {
    let one = |a: f64, b: f64| a + (b - a) * part;
    (one(a.0, b.0), one(a.1, b.1), one(a.2, b.2))
}

/// Uneven like a spark, but without jumps between frames; 0 to 1.
fn flicker(t: f64) -> f64 {
    let wave = 0.40 * (t * 9.1).sin() + 0.34 * (t * 23.7 + 1.3).sin() + 0.26 * (t * 41.3 + 4.1).sin();
    0.5 + 0.5 * wave
}

impl Bar {
    pub fn new() -> Rc<Self> {
        let area = gtk::DrawingArea::new();
        area.set_size_request(-1, HEIGHT);
        area.set_no_show_all(true);
        ui::accessible_name(&area, "Battery level");
        let bar = Rc::new(Self {
            area, level: Cell::default(), shown: Cell::default(), charging: Cell::default(),
            seconds: Cell::default(), last_frame: Cell::default(), tick: RefCell::default(),
        });
        let weak = Rc::downgrade(&bar);
        bar.area.connect_draw(move |_, cr| {
            if let Some(bar) = weak.upgrade()
                && let Err(error) = bar.draw(cr)
            {
                eprintln!("battery bar: {error}");
            }
            glib::Propagation::Proceed
        });
        bar
    }

    /// Fill from empty the next time a level arrives.
    pub fn restart(&self) {
        self.stop();
        self.shown.set(0.0);
        self.seconds.set(0.0);
    }

    pub fn stop(&self) {
        if let Some(tick) = self.tick.take() {
            tick.remove();
        }
    }

    pub fn set(self: &Rc<Self>, level: f64, charging: bool) {
        self.level.set(level.clamp(0.0, 1.0));
        let moves = motion::motion_enabled();
        self.charging.set(charging && moves);
        self.area.queue_draw();
        if !moves {
            self.stop();
            self.shown.set(self.level.get());
        } else if self.tick.borrow().is_none() && (charging || self.shown.get() != self.level.get()) {
            self.last_frame.set(None);
            let weak = Rc::downgrade(self);
            let tick = self.area.add_tick_callback(move |_, clock| {
                let Some(bar) = weak.upgrade() else { return glib::ControlFlow::Break };
                if bar.frame(clock.frame_time()) {
                    return glib::ControlFlow::Continue;
                }
                bar.tick.take();
                glib::ControlFlow::Break
            });
            self.tick.replace(Some(tick));
        }
    }

    /// False once nothing moves any more.
    fn frame(&self, time: i64) -> bool {
        let step = self.last_frame.replace(Some(time)).map_or(1.0 / 60.0, |last| (time - last) as f64 / 1e6).clamp(0.0, 0.08);
        self.seconds.set(self.seconds.get() + step);
        let (level, shown) = (self.level.get(), self.shown.get());
        let next = shown + (level - shown) * (1.0 - (-6.0 * step).exp());
        self.shown.set(if (level - next).abs() < 0.001 { level } else { next });
        self.area.queue_draw();
        self.charging.get() || self.shown.get() != level
    }

    fn draw(&self, cr: &Context) -> Result<(), cairo::Error> {
        let accent = toast::colour(&self.area, "accent", (0.8, 0.8, 0.8));
        let trough = toast::colour(&self.area, "elevated", (0.2, 0.2, 0.2));
        let size = (f64::from(self.area.allocated_width()), f64::from(self.area.allocated_height()));
        paint(cr, size, self.shown.get(), self.charging.get().then(|| self.seconds.get()), accent, trough)
    }
}

/// `charging` is the time of the animation, None for a bar at rest.
fn paint(cr: &Context, (w, h): (f64, f64), level: f64, charging: Option<f64>, accent: Rgb, trough: Rgb) -> Result<(), cairo::Error> {
    let (y, start) = (h / 2.0, f64::from(INSET) + THICK / 2.0);
    let end = w - start;
    if end <= start {
        return Ok(());
    }
    cr.set_line_cap(LineCap::Round);
    let line = |to: f64, width: f64| {
        cr.set_line_width(width);
        cr.move_to(start, y);
        cr.line_to(to, y);
        cr.stroke()
    };
    cr.set_source_rgb(trough.0, trough.1, trough.2);
    line(end, THICK)?;
    if level <= 0.0 {
        return Ok(());
    }
    let tip = start + (end - start) * level;
    let Some(t) = charging else {
        cr.set_source_rgb(accent.0, accent.1, accent.2);
        return line(tip, THICK);
    };

    let glow = flicker(t);
    for (width, strength) in [(THICK + 10.0, 0.05), (THICK + 5.0, 0.09)] {
        cr.set_source_rgba(accent.0, accent.1, accent.2, strength * (0.5 + glow));
        line(tip, width)?;
    }

    // a little darker than at rest, so the light shows on a white accent too
    let base = mix(accent, trough, 0.38);
    // on a light theme white would look faded, there the full accent is the light
    let brightness = |c: Rgb| 0.3 * c.0 + 0.59 * c.1 + 0.11 * c.2;
    let light = if brightness(trough) > brightness(accent) { accent } else { mix(accent, (1.0, 1.0, 1.0), 0.45) };
    let lap = (t / LAP).fract();
    let band = 46.0;
    let at = start - band + (tip - start + 2.0 * band) * (lap / RUN).min(1.0);
    let run = LinearGradient::new(at - band, y, at + band, y);
    run.add_color_stop_rgb(0.0, base.0, base.1, base.2);
    run.add_color_stop_rgb(0.6, light.0, light.1, light.2);
    run.add_color_stop_rgb(1.0, base.0, base.1, base.2);
    cr.set_source(&run)?;
    line(tip, THICK)?;

    // the tail of the tip
    let tail = LinearGradient::new(tip - 60.0, y, tip, y);
    tail.add_color_stop_rgba(0.0, accent.0, accent.1, accent.2, 0.0);
    tail.add_color_stop_rgba(1.0, light.0, light.1, light.2, 0.95);
    cr.set_source(&tail)?;
    line(tip, THICK)?;

    // the surge into the empty part
    let surge = ((lap - RUN * 0.85) / (1.0 - RUN * 0.85)).clamp(0.0, 1.0);
    let front = (tip + REACH * (1.0 - (1.0 - surge).powi(3))).min(end);
    if surge > 0.0 && front > tip + 1.0 {
        let fade = 1.0 - surge;
        let wave = LinearGradient::new(tip, y, front, y);
        wave.add_color_stop_rgba(0.0, accent.0, accent.1, accent.2, 0.15 * fade);
        wave.add_color_stop_rgba(1.0, light.0, light.1, light.2, 0.9 * fade);
        cr.set_source(&wave)?;
        cr.set_line_width(THICK);
        cr.move_to(tip, y);
        cr.line_to(front, y);
        cr.stroke()?;
    }

    let room = ((w - 3.0 - tip) / REACH).min(1.0); // a full bar keeps them inside the card
    for (x, rise, size, strength) in sparks(t) {
        cr.set_source_rgba(accent.0, accent.1, accent.2, strength);
        cr.arc(tip + x * room, y + rise, size, 0.0, TAU);
        cr.fill()?;
    }

    let radius = GLOW.0 + GLOW.1 * glow;
    let (x, y) = (tip + 1.0 * (flicker(t + 7.0) - 0.5), y + 1.6 * (flicker(t + 3.0) - 0.5));
    let halo = RadialGradient::new(x, y, 0.0, x, y, radius);
    halo.add_color_stop_rgba(0.0, accent.0, accent.1, accent.2, 0.75 + 0.25 * glow);
    halo.add_color_stop_rgba(0.4, accent.0, accent.1, accent.2, 0.25 + 0.30 * glow);
    halo.add_color_stop_rgba(1.0, accent.0, accent.1, accent.2, 0.0);
    cr.set_source(&halo)?;
    cr.arc(x, y, radius, 0.0, TAU);
    cr.fill()?;
    cr.set_source_rgb(light.0, light.1, light.2);
    cr.arc(x, y, 3.4 + 0.9 * glow, 0.0, TAU);
    cr.fill()
}

/// Sparks thrown forward from the tip: (ahead, up or down, size, strength).
fn sparks(t: f64) -> impl Iterator<Item = (f64, f64, f64, f64)> {
    (0..SPARKS).map(move |i| {
        let turn = t / 0.9 + f64::from(i) / f64::from(SPARKS);
        let (age, seed) = (turn.fract(), turn.floor() * 7.31 + f64::from(i) * 2.17);
        let chance = |salt: f64| ((seed * salt).sin() * 43_758.545).rem_euclid(1.0);
        let (far, side) = (chance(12.9898), 2.0 * chance(78.233) - 1.0);
        let flown = 1.0 - (1.0 - age).powi(2);
        (4.0 + (14.0 + (REACH - 18.0) * far) * flown, side * 11.0 * flown, 1.6 - 0.8 * age, 0.95 * (1.0 - age))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_glow_is_restless_but_never_jumps_or_leaves_its_room() {
        let values: Vec<f64> = (0..6000).map(|i| flicker(f64::from(i) / 60.0)).collect();
        assert!(values.iter().all(|v| (0.0..=1.0).contains(v)));
        assert!(values.windows(2).all(|v| (v[0] - v[1]).abs() < 0.2));
        assert!(values.iter().any(|v| *v < 0.2) && values.iter().any(|v| *v > 0.8));
        let radius = GLOW.0 + GLOW.1;
        assert!(radius + 0.8 <= f64::from(HEIGHT) / 2.0 && radius + 0.5 <= f64::from(INSET) + THICK / 2.0);
        for i in 0..6000 {
            for (x, rise, size, strength) in sparks(f64::from(i) / 60.0) {
                assert!((0.0..=REACH).contains(&x) && rise.abs() + size < f64::from(HEIGHT) / 2.0);
                assert!(size > 0.0 && (0.0..=1.0).contains(&strength));
            }
        }
    }

    #[test]
    fn only_a_charging_bar_moves() {
        let picture = |level, charging| {
            let mut surface = cairo::ImageSurface::create(cairo::Format::ARgb32, 300, HEIGHT).unwrap();
            let cr = Context::new(&surface).unwrap();
            paint(&cr, (300.0, f64::from(HEIGHT)), level, charging, (0.9, 0.9, 0.9), (0.2, 0.2, 0.2)).unwrap();
            drop(cr);
            surface.data().unwrap().to_vec()
        };
        assert_ne!(picture(0.5, Some(0.2)), picture(0.5, Some(0.5)));
        assert_ne!(picture(0.5, None), picture(0.5, Some(0.2)));
        assert_ne!(picture(0.5, None), picture(0.6, None));
        assert!(picture(0.0, None) == picture(0.0, Some(0.4)));
    }
}
