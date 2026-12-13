//! The custom-drawn parts of the camera page: viewfinder, shutter, aperture and dot.
use crate::imaging::{Image, Point};
use crate::theme::{self, set};
use crate::widgets::rounded;
use gtk::cairo::{Context, Filter, LinearGradient, RadialGradient};
use gtk::prelude::*;
use std::cell::{Cell, RefCell};
use std::f64::consts::PI;
use std::rc::Rc;
use std::time::Instant;

/// A one-shot animation: progress runs 0..1 while frames are redrawn.
#[derive(Clone, Default)]
pub struct Animation(Rc<Cell<Option<(Instant, u32)>>>);

impl Animation {
    pub fn play(&self, area: &gtk::DrawingArea, milliseconds: u32) {
        let duration = theme::animation(milliseconds);
        if duration == 0 {
            return;
        }
        self.0.set(Some((Instant::now(), duration)));
        let state = self.0.clone();
        area.add_tick_callback(move |area, _| {
            area.queue_draw();
            match state.get() {
                Some((start, d)) if start.elapsed().as_millis() < d as u128 => glib::ControlFlow::Continue,
                _ => {
                    state.set(None);
                    glib::ControlFlow::Break
                }
            }
        });
    }

    /// Eased progress, or `None` when not running.
    pub fn progress(&self) -> Option<f64> {
        let (start, duration) = self.0.get()?;
        let t = (start.elapsed().as_millis() as f64 / duration as f64).min(1.0);
        Some(1.0 - (1.0 - t).powi(3))
    }
}

pub struct Scene {
    pub picture: Option<gtk::cairo::ImageSurface>,
    pub grid: bool,
    pub fill: bool,
    pub mirror: bool,
    pub framing: bool,
    pub scanning: bool,
    pub reticle: bool,
    pub distraction_free: bool,
    pub live: bool,
    pub rotation: i32,
    pub aspect: f64,
    pub corners: Option<[Point; 4]>,
    pub histogram: Vec<u32>,
}

impl Default for Scene {
    fn default() -> Self {
        Scene {
            picture: None,
            grid: false,
            fill: true,
            mirror: false,
            framing: true,
            scanning: false,
            reticle: false,
            distraction_free: false,
            live: false,
            rotation: 0,
            aspect: 0.0,
            corners: None,
            histogram: Vec::new(),
        }
    }
}

#[derive(Clone)]
pub struct Viewfinder {
    pub area: gtk::DrawingArea,
    pub scene: Rc<RefCell<Scene>>,
    pub flash: Animation,
    pub reveal: Animation,
}

impl Viewfinder {
    pub fn new() -> Viewfinder {
        let area = gtk::DrawingArea::new();
        area.set_size_request(260, 160);
        crate::widgets::named(&area, "Live camera viewfinder");
        let view = Viewfinder { area, scene: Default::default(), flash: Default::default(), reveal: Default::default() };
        let v = view.clone();
        view.area.connect_draw(move |area, cr| {
            v.draw(cr, area.allocated_width() as f64, area.allocated_height() as f64);
            glib::Propagation::Stop
        });
        view
    }

    pub fn show(&self, image: &Image) {
        self.scene.borrow_mut().picture = image.surface().ok();
        self.area.queue_draw();
    }

    pub fn clear(&self) {
        self.scene.borrow_mut().picture = None;
        self.area.queue_draw();
    }

    fn draw(&self, cr: &Context, width: f64, height: f64) {
        let s = self.scene.borrow();
        let radius = theme::radius() * 1.5;
        set(cr, "bg0", 1.0);
        let _ = cr.paint();
        let _ = cr.save();
        rounded(cr, 0.0, 0.0, width, height, radius);
        cr.clip();
        let Some(picture) = s.picture.as_ref() else {
            let _ = cr.restore();
            return;
        };
        let (pw, ph) = (picture.width() as f64, picture.height() as f64);
        let turned = s.rotation % 180 != 0;
        let (bw, bh) = if turned { (ph, pw) } else { (pw, ph) };
        let scale = if s.fill { (width / bw).max(height / bh) } else { (width / bw).min(height / bh) };
        let _ = cr.save();
        cr.translate(width / 2.0, height / 2.0);
        cr.scale(scale, scale);
        cr.rotate(s.rotation as f64 * PI / 180.0);
        if s.mirror {
            cr.scale(-1.0, 1.0);
        }
        let _ = cr.set_source_surface(picture, -pw / 2.0, -ph / 2.0);
        cr.source().set_filter(Filter::Bilinear);
        let _ = cr.paint();
        let _ = cr.restore();

        // the part of the screen the picture covers
        let (vw, vh) = ((bw * scale).min(width), (bh * scale).min(height));
        let (vx, vy) = ((width - vw) / 2.0, (height - vh) / 2.0);
        let (mut gx, mut gy, mut gw, mut gh) = (vx, vy, vw, vh);
        if s.aspect > 0.0 {
            gw = vw.min(vh * s.aspect);
            gh = vh.min(vw / s.aspect);
            gx = vx + (vw - gw) / 2.0;
            gy = vy + (vh - gh) / 2.0;
            set(cr, "shadow", 0.5);
            cr.set_fill_rule(gtk::cairo::FillRule::EvenOdd);
            cr.rectangle(vx, vy, vw, vh);
            cr.rectangle(gx, gy, gw, gh);
            let _ = cr.fill();
        }
        cr.set_line_width(1.0);
        if s.grid && !s.distraction_free {
            set(cr, "overlay", 0.65);
            for i in 1..=2 {
                let x = (gx + gw * i as f64 / 3.0).round() + 0.5;
                let y = (gy + gh * i as f64 / 3.0).round() + 0.5;
                cr.move_to(x, gy);
                cr.line_to(x, gy + gh);
                cr.move_to(gx, y);
                cr.line_to(gx + gw, y);
            }
            let _ = cr.stroke();
        }
        if s.framing && !s.scanning && !s.reticle && !s.distraction_free {
            let (x, y, w, h) = (gx + gw * 0.24, gy + gh * 0.20, gw * 0.52, gh * 0.60);
            let length = (h / 5.0).min(24.0);
            for (px, py, dx, dy) in [(x, y, 1.0, 1.0), (x + w, y, -1.0, 1.0), (x, y + h, 1.0, -1.0), (x + w, y + h, -1.0, -1.0)] {
                cr.move_to(px + length * dx, py);
                cr.line_to(px, py);
                cr.line_to(px, py + length * dy);
            }
            let (cx, cy) = (x + w / 2.0, y + h / 2.0);
            cr.move_to(cx - 9.0, cy);
            cr.line_to(cx + 9.0, cy);
            cr.move_to(cx, cy - 9.0);
            cr.line_to(cx, cy + 9.0);
            set(cr, "shadow", 0.65);
            cr.set_line_width(3.0);
            let _ = cr.stroke_preserve();
            set(cr, "overlay", 0.65);
            cr.set_line_width(1.25);
            let _ = cr.stroke();
        }
        if s.reticle {
            let side = vw.min(vh) * 0.55;
            let (x, y) = (vx + (vw - side) / 2.0, vy + (vh - side) / 2.0);
            let arm = side / 6.0;
            set(cr, "accent", 1.0);
            cr.set_line_width(3.0);
            cr.set_line_cap(gtk::cairo::LineCap::Round);
            for (px, py, dx, dy) in [(x, y, 1.0, 1.0), (x + side, y, -1.0, 1.0), (x, y + side, 1.0, -1.0), (x + side, y + side, -1.0, -1.0)] {
                cr.move_to(px + arm * dx, py);
                cr.line_to(px, py);
                cr.line_to(px, py + arm * dy);
            }
            let _ = cr.stroke();
        }
        if s.scanning {
            if let Some(corners) = s.corners {
                for (i, (u, v)) in corners.iter().enumerate() {
                    let (mut x, mut y) = ((u - 0.5) * pw, (v - 0.5) * ph);
                    if s.mirror {
                        x = -x;
                    }
                    for _ in 0..(s.rotation / 90) {
                        (x, y) = (-y, x);
                    }
                    let (x, y) = (width / 2.0 + x * scale, height / 2.0 + y * scale);
                    if i == 0 { cr.move_to(x, y) } else { cr.line_to(x, y) }
                }
                cr.close_path();
                set(cr, "accent", 1.0);
                cr.set_line_width(2.0);
                let _ = cr.stroke();
            } else {
                set(cr, "overlay", 0.65);
                cr.set_dash(&[4.0, 3.0], 0.0);
                cr.rectangle(gx + 30.5, gy + 25.5, (gw - 60.0).max(0.0), (gh - 50.0).max(0.0));
                let _ = cr.stroke();
                cr.set_dash(&[], 0.0);
            }
        }
        if !s.histogram.is_empty() && !s.distraction_free {
            let (x, y, w, h) = (vx + 12.0, vy + vh - 68.0, 126.0, 54.0);
            set(cr, "bg1", 0.86);
            rounded(cr, x, y, w, h, 4.0);
            let _ = cr.fill();
            set(cr, "accent", 1.0);
            cr.set_line_width(1.5);
            let top = s.histogram.iter().copied().max().unwrap_or(0);
            if top > 0 {
                for (bin, &count) in s.histogram.iter().enumerate() {
                    let px = x + 6.0 + bin as f64 * (w - 12.0) / (s.histogram.len() - 1).max(1) as f64;
                    let size = (h - 12.0) * (count as f64 / top as f64).sqrt();
                    cr.move_to(px, y + h - 6.0);
                    cr.line_to(px, y + h - 6.0 - size);
                }
                let _ = cr.stroke();
            }
        }
        if let Some(t) = self.flash.progress() {
            set(cr, "accent", 0.7 * (1.0 - t));
            cr.set_line_width(3.0);
            rounded(cr, 3.0, 3.0, width - 6.0, height - 6.0, theme::radius());
            let _ = cr.stroke();
        }
        if let Some(part) = self.reveal.progress() {
            // a short iris opening over the first live frames
            let reach = width.hypot(height) / 2.0;
            set(cr, "bg0", 1.0);
            cr.set_fill_rule(gtk::cairo::FillRule::EvenOdd);
            cr.rectangle(0.0, 0.0, width, height);
            for i in 0..=8 {
                let angle = (i as f64 * 45.0 + part * 60.0) * PI / 180.0;
                let (x, y) = (width / 2.0 + angle.cos() * reach * 1.1 * part, height / 2.0 + angle.sin() * reach * 1.1 * part);
                if i == 0 { cr.move_to(x, y) } else { cr.line_to(x, y) }
            }
            let _ = cr.fill();
        }
        let _ = cr.restore();
        set(cr, if s.live { "accent" } else { "border" }, if s.live { 0.72 } else { 1.0 });
        cr.set_line_width(1.5);
        rounded(cr, 0.75, 0.75, width - 1.5, height - 1.5, radius);
        let _ = cr.stroke();
    }
}

#[derive(Clone, Copy, Default, PartialEq)]
pub struct ShutterState {
    pub video: bool,
    pub recording: bool,
    pub counting: bool,
}

#[derive(Clone)]
pub struct Shutter {
    pub button: gtk::Button,
    area: gtk::DrawingArea,
    state: Rc<Cell<ShutterState>>,
    press: Animation,
    morph: Animation,
    from: Rc<Cell<f64>>,
}

impl Shutter {
    pub fn new() -> Shutter {
        let button = gtk::Button::new();
        crate::widgets::class(&button, "shutter");
        button.set_focus_on_click(false);
        let area = gtk::DrawingArea::new();
        area.set_size_request(92, 92);
        button.add(&area);
        button.set_halign(gtk::Align::Center);
        let shutter = Shutter {
            button,
            area,
            state: Default::default(),
            press: Default::default(),
            morph: Default::default(),
            from: Default::default(),
        };
        let s = shutter.clone();
        shutter.area.connect_draw(move |_, cr| {
            s.draw(cr);
            glib::Propagation::Stop
        });
        let a = shutter.area.clone();
        shutter.button.connect_state_flags_changed(move |_, _| a.queue_draw());
        shutter
    }

    fn shape(&self) -> f64 {
        let state = self.state.get();
        let target = if state.recording || state.counting { 1.0 } else { 0.0 };
        match self.morph.progress() {
            Some(t) => self.from.get() + (target - self.from.get()) * t,
            None => target,
        }
    }

    pub fn set(&self, next: ShutterState) {
        let old = self.state.get();
        if (next.recording || next.counting) != (old.recording || old.counting) {
            self.from.set(self.shape());
            self.state.set(next);
            self.morph.play(&self.area, 180);
        }
        self.state.set(next);
        self.area.queue_draw();
    }

    pub fn animate_capture(&self) {
        self.press.play(&self.area, 155);
    }

    fn draw(&self, cr: &Context) {
        let (w, h) = (self.area.allocated_width() as f64, self.area.allocated_height() as f64);
        let (cx, cy) = (w / 2.0, h / 2.0);
        let flags = self.button.state_flags();
        let on = self.button.is_sensitive();
        let hover = flags.contains(gtk::StateFlags::PRELIGHT);
        let state = self.state.get();
        let red = state.video || state.recording;
        if self.button.has_focus() {
            set(cr, "accent", 1.0);
            cr.set_line_width(1.0);
            cr.set_dash(&[4.0, 3.0], 0.0);
            cr.arc(cx, cy, 44.0, 0.0, 2.0 * PI);
            let _ = cr.stroke();
            cr.set_dash(&[], 0.0);
        }
        set(cr, if !on { "faint" } else if hover { "accent" } else { "fg" }, 1.0);
        cr.set_line_width(3.5);
        cr.arc(cx, cy, 37.0, 0.0, 2.0 * PI);
        let _ = cr.stroke();
        let squeeze = if flags.contains(gtk::StateFlags::ACTIVE) { 1.0 } else { self.press.progress().map_or(0.0, |t| 1.0 - t) };
        let part = self.shape();
        let half = (30.0 - 5.0 * squeeze) * (1.0 - part) + 14.0 * part;
        let corner = half * (1.0 - part) + 6.0 * part;
        set(cr, if !on { "elevated" } else if red { "error" } else if hover { "accent_hover" } else { "accent" }, 1.0);
        rounded(cr, cx - half, cy - half, half * 2.0, half * 2.0, corner);
        let _ = cr.fill();
        // the tilted tile of the Dmon mark, breaking the ring
        let _ = cr.save();
        cr.translate(cx + 28.0, cy - 28.0);
        cr.rotate((14.0 - 14.0 * part) * PI / 180.0);
        rounded(cr, -7.0, -7.0, 14.0, 14.0, 4.0);
        set(cr, "bg1", 1.0);
        cr.set_line_width(3.0);
        let _ = cr.stroke_preserve();
        set(cr, if !on { "faint" } else if red { "error" } else { "accent" }, 1.0);
        let _ = cr.fill();
        let _ = cr.restore();
    }
}

/// The standby illustration: optical rings, aperture blades, brackets and one accent arc.
#[derive(Clone)]
pub struct Aperture {
    pub area: gtk::DrawingArea,
    /// (starting, failed)
    state: Rc<Cell<(bool, bool)>>,
    since: Rc<Cell<Instant>>,
}

impl Aperture {
    pub fn new() -> Aperture {
        let area = gtk::DrawingArea::new();
        area.set_size_request(232, 232);
        area.set_halign(gtk::Align::Center);
        crate::widgets::named(&area, "Camera aperture");
        let aperture = Aperture { area, state: Default::default(), since: Rc::new(Cell::new(Instant::now())) };
        let a = aperture.clone();
        aperture.area.connect_draw(move |area, cr| {
            a.draw(cr, area.allocated_width() as f64, area.allocated_height() as f64);
            glib::Propagation::Stop
        });
        aperture
    }

    pub fn present(&self, starting: bool, failed: bool) {
        if self.state.replace((starting, failed)) == (starting, failed) {
            return;
        }
        if starting && theme::animation(5200) > 0 {
            self.since.set(Instant::now());
            let state = self.state.clone();
            self.area.add_tick_callback(move |area, _| {
                area.queue_draw();
                if state.get().0 { glib::ControlFlow::Continue } else { glib::ControlFlow::Break }
            });
        }
        self.area.queue_draw();
    }

    fn draw(&self, cr: &Context, width: f64, height: f64) {
        let (busy, fault) = self.state.get();
        let duration = theme::animation(5200);
        let spin = if busy && duration > 0 {
            (self.since.get().elapsed().as_millis() % duration as u128) as f64 / duration as f64 * 360.0
        } else {
            0.0
        };
        cr.translate(width / 2.0, height / 2.0);
        cr.scale(width / 232.0, height / 232.0);
        set(cr, "fg", 0.26);
        cr.set_line_width(1.6);
        cr.set_line_cap(gtk::cairo::LineCap::Round);
        for x in [-1.0, 1.0] {
            for y in [-1.0, 1.0] {
                cr.move_to(x * 110.0, y * 90.0);
                cr.line_to(x * 110.0, y * 110.0);
                cr.line_to(x * 90.0, y * 110.0);
            }
        }
        let _ = cr.stroke();
        let depth = RadialGradient::new(-24.0, -30.0, 0.0, -24.0, -30.0, 130.0);
        let stop = |g: &gtk::cairo::Gradient, at: f64, token: &str| {
            let (r, gr, b) = theme::color(token);
            g.add_color_stop_rgb(at, r, gr, b);
        };
        stop(&depth, 0.0, "elevated");
        stop(&depth, 1.0, "bg1");
        let _ = cr.set_source(&depth);
        cr.arc(0.0, 0.0, 90.0, 0.0, 2.0 * PI);
        let _ = cr.fill_preserve();
        set(cr, "border", 1.0);
        cr.set_line_width(1.0);
        let _ = cr.stroke();
        set(cr, "fg", 0.10);
        cr.arc(0.0, 0.0, 81.0, 0.0, 2.0 * PI);
        let _ = cr.stroke();
        for tick in 0..72 {
            let angle = tick as f64 * 5.0 * PI / 180.0;
            let inner = if tick % 6 != 0 { 73.0 } else { 70.0 };
            cr.move_to(angle.cos() * inner, angle.sin() * inner);
            cr.line_to(angle.cos() * 76.0, angle.sin() * 76.0);
        }
        let _ = cr.stroke();
        // eight blades meeting around a small iris
        let _ = cr.save();
        cr.rotate(spin * PI / 180.0);
        cr.arc(0.0, 0.0, 63.0, 0.0, 2.0 * PI);
        cr.clip();
        set(cr, "bg0", 1.0);
        let _ = cr.paint();
        let polar = |r: f64, degrees: f64| (r * (degrees * PI / 180.0).cos(), r * (degrees * PI / 180.0).sin());
        let iris = if busy { 30.0 } else { 22.0 };
        for blade in 0..8 {
            let at = blade as f64 * 45.0;
            let (from, to) = (polar(iris, at), polar(70.0, at + 70.0));
            let shade = LinearGradient::new(from.0, from.1, to.0, to.1);
            stop(&shade, 0.0, "surface");
            stop(&shade, 1.0, "elevated");
            cr.move_to(from.0, from.1);
            for p in [polar(iris, at + 45.0), polar(70.0, at + 100.0), polar(70.0, at + 45.0)] {
                cr.line_to(p.0, p.1);
            }
            cr.close_path();
            let _ = cr.set_source(&shade);
            let _ = cr.fill_preserve();
            set(cr, "fg", 0.20);
            let _ = cr.stroke();
        }
        let _ = cr.restore();
        set(cr, "border", 1.0);
        cr.set_line_width(2.0);
        cr.arc(0.0, 0.0, 63.0, 0.0, 2.0 * PI);
        let _ = cr.stroke();
        set(cr, if fault { "error" } else { "accent" }, 1.0);
        cr.set_line_width(3.0);
        let start = 35.0 - spin * 3.0;
        cr.arc_negative(0.0, 0.0, 90.0, -start * PI / 180.0, -(start + 74.0) * PI / 180.0);
        let _ = cr.stroke();
        if fault {
            cr.move_to(-46.0, 46.0);
            cr.line_to(46.0, -46.0);
            let _ = cr.stroke();
        }
    }
}

#[derive(Clone, Copy, Default, PartialEq)]
pub enum Dot {
    #[default]
    Standby,
    Starting,
    Active,
    Recording,
    Disconnected,
    Error,
}

#[derive(Clone)]
pub struct StatusDot {
    pub area: gtk::DrawingArea,
    state: Rc<Cell<Dot>>,
}

impl StatusDot {
    pub fn new() -> StatusDot {
        let area = gtk::DrawingArea::new();
        area.set_size_request(12, 12);
        area.set_valign(gtk::Align::Center);
        let state: Rc<Cell<Dot>> = Default::default();
        let shown = state.clone();
        area.connect_draw(move |_, cr| {
            let dot = shown.get();
            let token = match dot {
                Dot::Standby => "fg3",
                Dot::Starting => "warning",
                Dot::Active => "success",
                Dot::Recording | Dot::Error => "error",
                Dot::Disconnected => "faint",
            };
            set(cr, token, 1.0);
            cr.set_line_width(1.5);
            // shape as well as colour, so monochrome themes stay readable
            if dot == Dot::Recording {
                rounded(cr, 2.5, 2.5, 7.0, 7.0, 1.5);
            } else {
                cr.arc(6.0, 6.0, 3.6, 0.0, 2.0 * PI);
            }
            if matches!(dot, Dot::Active | Dot::Recording | Dot::Error) {
                let _ = cr.fill_preserve();
            }
            let _ = cr.stroke();
            glib::Propagation::Stop
        });
        StatusDot { area, state }
    }

    pub fn set(&self, dot: Dot) {
        if self.state.replace(dot) != dot {
            self.area.queue_draw();
        }
    }
}
