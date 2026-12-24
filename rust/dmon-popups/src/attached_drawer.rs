//! Paint a single edge from Waybar around an attached drawer.
use super::Extent;
use crate::theme;
use gtk::cairo::{Context, LinearGradient};
use gtk::gio;
use gtk::prelude::*;
use std::cell::Cell;
use std::f64::consts::PI;
use std::rc::Rc;

pub const FILLET_R: f64 = 16.0;
pub const BAR_CORNER_R: f64 = 14.0;
// Match the inset stroke and glow in waybar/style.css.
const EDGE_ALPHA: f64 = 0.56;
const GLOW_ALPHA: f64 = 0.13;

type Rgb = (f64, f64, f64);

#[derive(Clone, Copy)]
struct Palette {
    surface: Rgb,
    edge: Rgb,
}

impl Palette {
    fn read() -> Self {
        let colors = theme::tokens();
        let id = std::fs::read_to_string(theme::tokens_path()).ok()
            .and_then(|text| serde_json::from_str::<serde_json::Value>(&text).ok())
            .and_then(|data| data["id"].as_str().map(str::to_owned));
        let surface = theme::rgb(&colors, "bg1");
        let edge = match id.as_deref() {
            Some("mono") => (228.0 / 255.0, 228.0 / 255.0, 230.0 / 255.0),
            Some("frost") => (20.0 / 255.0, 20.0 / 255.0, 20.0 / 255.0),
            Some("amoled") => (1.0, 228.0 / 255.0, 87.0 / 255.0),
            _ => {
                let accent = theme::rgb(&colors, "accent");
                let fg = theme::rgb(&colors, "fg");
                (accent.0 * 0.74 + fg.0 * 0.26, accent.1 * 0.74 + fg.1 * 0.26, accent.2 * 0.74 + fg.2 * 0.26)
            }
        };
        Self { surface, edge }
    }
}

pub struct Style {
    palette: Rc<Cell<Palette>>,
    _theme_watch: Option<gio::FileMonitor>,
}

impl Style {
    pub fn new(window: &gtk::Window) -> Self {
        let palette = Rc::new(Cell::new(Palette::read()));
        let path = theme::tokens_path();
        let watch = gio::File::for_path(&path)
            .monitor_file(gio::FileMonitorFlags::WATCH_MOVES, gio::Cancellable::NONE).ok();
        if let Some(watch) = &watch {
            let palette = palette.clone();
            let window = window.downgrade();
            watch.connect_changed(move |_, _, _, _| {
                if let Some(window) = window.upgrade() {
                    palette.set(Palette::read());
                    window.queue_draw();
                }
            });
        }
        Self { palette, _theme_watch: watch }
    }

    pub fn draw(&self, window: &gtk::Window, panel: &gtk::Widget, cr: &Context, bar: Extent, shift: (f64, f64)) {
        let opacity = panel.opacity();
        let alloc = panel.allocation();
        if opacity <= 0.01 || alloc.width() <= 1 || alloc.height() <= 1 {
            return;
        }
        let Some((x, y)) = panel.translate_coordinates(window, 0, 0) else { return };
        let join_y = bar.y + bar.height - 0.5;
        let bottom = f64::from(y + alloc.height()) - 0.5 + shift.1;
        if bottom <= join_y {
            return;
        }
        let left = f64::from(x) + 0.5 + shift.0;
        let right = f64::from(x + alloc.width()) - 0.5 + shift.0;
        let h = bottom - join_y;
        let radius = (FILLET_R * opacity).min(h / 2.0);
        let (ear_left, ear_right) = fillet_radii(left, right, bar.x, bar.x + bar.width, radius);
        let shape = Outline {
            left, right, join_y, bottom, ear_left, ear_right, round: 22.0_f64.min(h / 2.0).min((right - left) / 2.0),
        };
        let palette = self.palette.get();
        let _ = cr.save();

        // Soften the shadow below the bar without painting into its controls.
        let _ = cr.save();
        cr.rectangle(0.0, join_y + 0.5, f64::from(window.allocated_width()), h + 16.0);
        cr.clip();
        for (spread, alpha) in [(7.0, 0.034), (3.0, 0.07)] {
            let shadow = Outline {
                left: shape.left - spread, right: shape.right + spread, bottom: shape.bottom + spread + 1.0,
                round: shape.round + spread / 2.0, ..shape
            };
            shadow.trace(cr);
            cr.close_path();
            cr.set_source_rgba(0.0, 0.0, 0.0, alpha * opacity);
            let _ = cr.fill();
        }
        let _ = cr.restore();

        // Cover the bar's inward glow only at the mouth of the drawer. The short fade
        // leaves the bar's controls and its remaining outline visible during a slide.
        let (red, green, blue) = palette.surface;
        let mouth_left = left - ear_left;
        let mouth_right = right + ear_right;
        let fade = LinearGradient::new(0.0, join_y - 4.5, 0.0, join_y);
        fade.add_color_stop_rgba(0.0, red, green, blue, 0.0);
        fade.add_color_stop_rgba(0.86, red, green, blue, opacity);
        let _ = cr.set_source(&fade);
        cr.rectangle(mouth_left, join_y - 4.5, mouth_right - mouth_left, 5.0);
        let _ = cr.fill();

        shape.trace(cr);
        cr.close_path();
        cr.set_source_rgba(red, green, blue, opacity);
        let _ = cr.fill();

        shape.trace(cr);
        let (red, green, blue) = palette.edge;
        cr.set_source_rgba(red, green, blue, GLOW_ALPHA * opacity);
        cr.set_line_width(3.25);
        let _ = cr.stroke_preserve();
        cr.set_source_rgba(red, green, blue, EDGE_ALPHA * opacity);
        cr.set_line_width(1.0);
        let _ = cr.stroke();
        let _ = cr.restore();
    }
}

pub fn fillet_radii(left: f64, right: f64, bar_left: f64, bar_right: f64, radius: f64) -> (f64, f64) {
    let room_left = (left - bar_left - BAR_CORNER_R).max(0.0);
    let room_right = (bar_right - BAR_CORNER_R - right).max(0.0);
    (radius.min(room_left), radius.min(room_right))
}

struct Outline {
    left: f64,
    right: f64,
    join_y: f64,
    bottom: f64,
    ear_left: f64,
    ear_right: f64,
    round: f64,
}

impl Outline {
    fn trace(&self, cr: &Context) {
        let Self { left, right, join_y: top, bottom, ear_left, ear_right, round } = *self;
        cr.new_sub_path();
        cr.move_to(right + ear_right, top);
        if ear_right > 0.0 {
            cr.arc_negative(right + ear_right, top + ear_right, ear_right, -PI / 2.0, -PI);
        }
        cr.arc(right - round, bottom - round, round, 0.0, PI / 2.0);
        cr.arc(left + round, bottom - round, round, PI / 2.0, PI);
        if ear_left > 0.0 {
            cr.arc_negative(left - ear_left, top + ear_left, ear_left, 0.0, -PI / 2.0);
        } else {
            cr.line_to(left, top);
        }
    }
}
