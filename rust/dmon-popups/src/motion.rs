//! Place popups before mapping and reveal them with frame-clock motion.
#[path = "attached_drawer.rs"]
mod attached_drawer;

use attached_drawer::{BAR_CORNER_R, FILLET_R, Style};
#[cfg(test)]
use attached_drawer::fillet_radii;
use crate::{anchor, sway, util};
use gtk::gdk;
use gtk::glib;
use gtk::prelude::*;
use gtk_layer_shell::{Edge, LayerShell};
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;
use std::time::{Duration, Instant};

const OPEN_DURATION_MS: u64 = 180;
const RIGHT_ENTRY_OFFSET: i32 = 48;
pub const SLIDE_IN_RIGHT: &str = "slide-in-right";
const SLIDE_DURATION_MS: u64 = 220;
const HANDOFF_WINDOW_MS: u64 = 2500;
const BAR_GAP: i32 = 0;

#[derive(Clone, Copy)]
struct ClosingPanel {
    center_x: f64,
    when: Instant,
}

struct BarAttachment {
    bar: Extent,
    panel: gtk::Widget,
    style: Style,
}

thread_local! {
    static BAR_HOOKS: RefCell<HashMap<usize, Rc<RefCell<BarAttachment>>>> = RefCell::default();
    static LAST_CLOSING: RefCell<Option<ClosingPanel>> = const { RefCell::new(None) };
}

/// Record the horizontal center of the outgoing bar-attached popup so the next
/// popup can slide smoothly across Waybar instead of closing and reopening.
pub fn record_closing(window: &gtk::Window) {
    let key = window.as_ptr() as usize;
    let found = BAR_HOOKS.with(|map| map.borrow().get(&key).cloned());
    let Some(state) = found else {
        LAST_CLOSING.set(None);
        return;
    };
    let att = state.borrow();
    let alloc = att.panel.allocation();
    if alloc.width() <= 1 {
        LAST_CLOSING.set(None);
        return;
    }
    let center_x = att
        .panel
        .translate_coordinates(window, 0, 0)
        .map(|(px, _)| f64::from(px) + f64::from(alloc.width()) / 2.0);
    LAST_CLOSING.set(center_x.map(|center_x| ClosingPanel { center_x, when: Instant::now() }));
}

pub fn clear_closing() {
    LAST_CLOSING.set(None);
}

fn take_handoff_margin(width: i32, panel_width: i32, edge: i32, target: i32) -> Option<i32> {
    let closing = LAST_CLOSING.take()?;
    if closing.when.elapsed() > Duration::from_millis(HANDOFF_WINDOW_MS) {
        return None;
    }
    let start = margin_end(width, closing.center_x, panel_width, edge);
    ((start - target).abs() >= 2).then_some(start)
}

fn attach_bar_fillets(window: &gtk::Window, panel: &gtk::Widget, bar: Extent) {
    panel.style_context().add_class("bar-attached");
    let key = window.as_ptr() as usize;
    let existing = BAR_HOOKS.with(|map| map.borrow().get(&key).cloned());
    if let Some(state) = existing {
        let mut s = state.borrow_mut();
        s.bar = bar;
        s.panel = panel.clone();
        window.queue_draw();
        return;
    }
    let state = Rc::new(RefCell::new(BarAttachment { bar, panel: panel.clone(), style: Style::new(window) }));
    BAR_HOOKS.with(|map| {
        map.borrow_mut().insert(key, state.clone());
    });
    window.connect_destroy(move |_| {
        BAR_HOOKS.with(|map| {
            map.borrow_mut().remove(&key);
        });
    });
    let draw_state = state.clone();
    window.connect_draw(move |window, cr| {
        let state = draw_state.borrow();
        state.style.draw(window, &state.panel, cr, state.bar);
        glib::Propagation::Proceed
    });
    panel.connect_size_allocate({
        let win_weak = window.downgrade();
        move |_, _| {
            if let Some(window) = win_weak.upgrade() {
                window.queue_draw();
            }
        }
    });
}

/// Leave with the sway session.
pub fn watch_session() {
    if sway::session_gone() {
        return; // another compositor: its own end closes our display
    }
    glib::timeout_add_seconds_local(5, || {
        if sway::session_gone() {
            std::process::exit(0);
        }
        glib::ControlFlow::Continue
    });
}

pub fn motion_enabled() -> bool {
    if gtk::Settings::default().is_some_and(|s| !s.is_gtk_enable_animations()) {
        return false;
    }
    std::fs::read_to_string(util::config_home().join("dmon/config.toml"))
        .ok()
        .and_then(|t| t.parse::<toml::Table>().ok())
        .and_then(|t| t.get("appearance")?.get("motion")?.as_str().map(|m| m == "full"))
        .unwrap_or(true)
}

/// Where waybar sits on the output, in logical pixels.
#[derive(Clone, Copy)]
pub struct Extent {
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
}

fn placement(window: &gtk::Window) -> (i32, Option<Extent>) {
    let display = WidgetExt::display(window);
    let output = anchor::active_output();
    let rect = |k: &str| output.as_ref().and_then(|o| o["rect"][k].as_i64()).map(|v| v as i32);
    let monitor = window
        .monitor()
        .or_else(|| {
            display.monitor_at_point(rect("x")? + rect("width")? / 2, rect("y")? + rect("height")? / 2)
        })
        .or_else(|| display.primary_monitor())
        .or_else(|| display.monitor(0));
    let Some(monitor) = monitor else { return (1920, None) };
    window.set_monitor(&monitor);
    let geometry = monitor.geometry();
    let mut extent = None;
    if rect("x") == Some(geometry.x()) && rect("y") == Some(geometry.y()) {
        extent = output
            .as_ref()
            .and_then(|o| o["layer_shell_surfaces"].as_array())
            .into_iter()
            .flatten()
            .find(|l| l["namespace"] == "waybar" && l["layer"] == "top")
            .map(|l| {
                let v = |k: &str| l["extent"][k].as_f64().unwrap_or(0.0);
                Extent { x: v("x"), y: v("y"), width: v("width"), height: v("height") }
            });
    }
    (geometry.width(), extent)
}

fn margin_end(width: i32, center: f64, panel_width: i32, edge: i32) -> i32 {
    let edge = edge.min(((width - panel_width).div_euclid(2)).max(0));
    let wanted = (width as f64 - center - panel_width as f64 / 2.0).round_ties_even() as i32;
    wanted.min(width - panel_width - edge).max(edge)
}

/// Clicks on the bar pass through the popup's full-screen click catcher.
fn leave_bar_clickable(window: &gtk::Window, bar_height: i32) {
    fn update(widget: &gtk::Window, bar_height: i32) {
        let Some(surface) = widget.window() else { return };
        let (width, height) = (widget.allocated_width(), widget.allocated_height());
        if height > bar_height && width > 1 {
            let area = gtk::cairo::RectangleInt::new(0, bar_height, width, height - bar_height);
            let region = gtk::cairo::Region::create_rectangle(&area);
            surface.input_shape_combine_region(&region, 0, 0);
        }
    }
    window.connect_size_allocate(move |w, _| update(w, bar_height));
    window.connect_map(move |w| update(w, bar_height));
}

/// Clear the root window to alpha 0 and realise CSS before mapping.
pub fn ensure_transparent(window: &gtk::Window, panel: &impl IsA<gtk::Widget>) {
    clear_background(window, true);
    panel.set_opacity(0.0);
    if !window.is_realized() {
        window.realize();
    }
}

pub fn clear_background(window: &gtk::Window, prefer_dark: bool) {
    if let Some(settings) = gtk::Settings::default() {
        settings.set_gtk_application_prefer_dark_theme(prefer_dark);
    }
    window.connect_draw(|_, cr| {
        let _ = cr.save();
        cr.set_operator(gtk::cairo::Operator::Clear);
        let _ = cr.paint();
        let _ = cr.restore();
        glib::Propagation::Proceed
    });
    let clear = gdk::RGBA::new(0.0, 0.0, 0.0, 0.0);
    // SAFETY: deprecated GTK3 call (not bound by gtk-rs) on a live widget.
    unsafe {
        use gtk::glib::translate::{ToGlibPtr, IntoGlib};
        gtk::ffi::gtk_widget_override_background_color(
            window.upcast_ref::<gtk::Widget>().to_glib_none().0,
            gtk::StateFlags::NORMAL.into_glib(),
            clear.as_ptr(),
        );
    }
    window.set_opacity(1.0);
}

fn reveal(panel: &gtk::Widget, top: i32) {
    if !motion_enabled() {
        panel.set_margin_top(top);
        panel.set_opacity(1.0);
        return;
    }
    // Start at the bar's lower edge and settle into the gap below it.
    let slide = if panel.valign() == gtk::Align::Start { BAR_GAP.min(top) } else { 0 };
    panel.set_margin_top(top - slide);
    panel.set_opacity(0.0);
    let duration_us = (OPEN_DURATION_MS * 1000) as f64;
    let start = Cell::new(None);
    let done = Rc::new(Cell::new(false));
    let finished = done.clone();
    let tick = panel.add_tick_callback(move |widget, clock| {
        let now = clock.frame_time();
        let begin = start.get().unwrap_or(now);
        start.set(Some(begin));
        let t = ((now - begin) as f64 / duration_us).min(1.0);
        let remaining = 1.0 - t;
        widget.set_opacity(1.0 - remaining.powi(2));
        let margin = top - (slide as f64 * remaining.powi(3)).round_ties_even() as i32;
        if widget.margin_top() != margin {
            widget.set_margin_top(margin);
        }
        if let Some(parent) = widget.toplevel() {
            parent.queue_draw();
        }
        if t < 1.0 {
            return glib::ControlFlow::Continue;
        }
        finished.set(true);
        glib::ControlFlow::Break
    });
    let tick = RefCell::new(Some(tick));
    let panel = panel.clone();
    glib::timeout_add_local_once(Duration::from_millis(OPEN_DURATION_MS + 250), move || {
        if !done.get() && panel.is_mapped() {
            if let Some(id) = tick.take() {
                id.remove();
            }
            panel.set_margin_top(top);
            panel.set_opacity(1.0);
        }
    });
}

fn reveal_attached(
    panel: &gtk::Widget,
    top: i32,
    target_margin_end: i32,
    from_margin_end: Option<i32>,
    sliding: Rc<Cell<bool>>,
) {
    let Some(start_margin) = from_margin_end.filter(|_| motion_enabled()) else {
        sliding.set(false);
        panel.set_margin_end(target_margin_end);
        reveal(panel, top);
        return;
    };
    sliding.set(true);
    panel.set_margin_top(top);
    panel.set_margin_end(start_margin);
    panel.set_opacity(0.45);
    let duration_us = (SLIDE_DURATION_MS * 1000) as f64;
    let delta = (target_margin_end - start_margin) as f64;
    let start = Cell::new(None);
    let done = Rc::new(Cell::new(false));
    let finished = done.clone();
    let slide_flag = sliding.clone();
    let tick = panel.add_tick_callback(move |widget, clock| {
        let now = clock.frame_time();
        let begin = start.get().unwrap_or(now);
        start.set(Some(begin));
        let t = ((now - begin) as f64 / duration_us).min(1.0);
        let remaining = 1.0 - t;
        let eased = 1.0 - remaining.powi(3);
        let margin = start_margin + (delta * eased).round_ties_even() as i32;
        if widget.margin_end() != margin {
            widget.set_margin_end(margin);
        }
        let fade_t = (t * 2.2).min(1.0);
        widget.set_opacity(0.45 + 0.55 * fade_t);
        if let Some(parent) = widget.toplevel() {
            parent.queue_draw();
        }
        if t < 1.0 {
            return glib::ControlFlow::Continue;
        }
        finished.set(true);
        slide_flag.set(false);
        widget.set_margin_end(target_margin_end);
        widget.set_opacity(1.0);
        if let Some(parent) = widget.toplevel() {
            parent.queue_draw();
        }
        glib::ControlFlow::Break
    });
    let tick = RefCell::new(Some(tick));
    let panel = panel.clone();
    glib::timeout_add_local_once(Duration::from_millis(SLIDE_DURATION_MS + 250), move || {
        if !done.get() && panel.is_mapped() {
            if let Some(id) = tick.take() {
                id.remove();
            }
            sliding.set(false);
            panel.set_margin_end(target_margin_end);
            panel.set_opacity(1.0);
            if let Some(parent) = panel.toplevel() {
                parent.queue_draw();
            }
        }
    });
}

/// Show a panel centred under its bar button, sliding horizontally when
/// switching directly from another bar-attached popup.
pub fn show_at_button(
    window: &gtk::Window,
    panel: &impl IsA<gtk::Widget>,
    key: &'static str,
    bar_height: i32,
    fallback_gap: i32,
) {
    // Keep attached popups inside Waybar's flat bottom edge so both concave ears fit cleanly.
    let (width, extent) = placement(window);
    let bar_inset = (BAR_CORNER_R + FILLET_R) as i32;
    let edge = extent.map_or(10 + bar_inset, |e| {
        ((width as f64 - (e.x + e.width)).max(e.x).round() as i32) + bar_inset
    });
    let panel: gtk::Widget = panel.clone().upcast();
    window.set_exclusive_zone(-1);
    ensure_transparent(window, &panel);
    panel.show_all();
    let center = anchor::button_center_x(key, width, extent);
    let natural = panel.preferred_width().1;
    let panel_width = natural - panel.margin_start() - panel.margin_end();
    let target_margin = match center {
        None => fallback_gap.max(edge).min((width - panel_width).max(0)),
        Some(center) => margin_end(width, center, panel_width, edge),
    };
    let sliding = Rc::new(Cell::new(false));
    if let Some(center) = center {
        let window = window.clone();
        let sliding = sliding.clone();
        panel.connect_size_allocate(move |widget, allocation| {
            if sliding.get() || allocation.width() <= 1 {
                return;
            }
            let current = if window.is_mapped() { window.allocated_width() } else { width };
            let center = center + (current - width) as f64;
            let margin = margin_end(current, center, allocation.width(), edge);
            if widget.margin_end() != margin {
                widget.set_margin_end(margin);
            }
        });
    }
    let top = extent.map_or(bar_height, |e| (e.y + e.height) as i32 + BAR_GAP);
    let start = panel.style_context().has_class(SLIDE_IN_RIGHT)
        .then_some((target_margin + RIGHT_ENTRY_OFFSET).min((width - panel_width).max(target_margin)))
        .filter(|start| *start != target_margin);
    let from_margin = take_handoff_margin(width, panel_width, edge, target_margin).or(start);
    if let Some(bar) = extent {
        attach_bar_fillets(window, &panel, bar);
    }
    leave_bar_clickable(window, top);
    reveal_attached(&panel, top, target_margin, from_margin, sliding);
    window.show();
}

/// Show a centred panel attached flush below the bar, sliding horizontally when
/// switching directly from another bar-attached popup.
pub fn show_below_bar(window: &gtk::Window, panel: &impl IsA<gtk::Widget>) {
    let panel: gtk::Widget = panel.clone().upcast();
    window.set_exclusive_zone(-1);
    let (width, extent) = placement(window);
    let bar_inset = (BAR_CORNER_R + FILLET_R) as i32;
    let edge = extent.map_or(10 + bar_inset, |e| {
        ((width as f64 - (e.x + e.width)).max(e.x).round() as i32) + bar_inset
    });
    ensure_transparent(window, &panel);
    panel.show_all();
    let natural = panel.preferred_width().1;
    let panel_width = natural - panel.margin_start() - panel.margin_end();
    panel.set_halign(gtk::Align::End);
    let target_margin = ((width - panel_width).div_euclid(2)).max(edge);
    let sliding = Rc::new(Cell::new(false));
    {
        let window = window.clone();
        let sliding = sliding.clone();
        panel.connect_size_allocate(move |widget, allocation| {
            if sliding.get() || allocation.width() <= 1 {
                return;
            }
            let current = if window.is_mapped() { window.allocated_width() } else { width };
            let margin = ((current - allocation.width()).div_euclid(2)).max(edge);
            if widget.margin_end() != margin {
                widget.set_margin_end(margin);
            }
        });
    }
    let bar_bottom = extent.map_or(42, |e| (e.y + e.height) as i32);
    let from_margin = take_handoff_margin(width, panel_width, edge, target_margin);
    if let Some(bar) = extent {
        attach_bar_fillets(window, &panel, bar);
    }
    leave_bar_clickable(window, bar_bottom);
    reveal_attached(&panel, bar_bottom + BAR_GAP, target_margin, from_margin, sliding);
    window.show();
}

/// Show a panel in the middle of the screen.
pub fn show_centered(window: &gtk::Window, panel: &impl IsA<gtk::Widget>) {
    clear_closing();
    let panel: gtk::Widget = panel.clone().upcast();
    panel.style_context().remove_class("bar-attached");
    window.set_exclusive_zone(-1);
    let (_, extent) = placement(window);
    ensure_transparent(window, &panel);
    panel.show_all();
    leave_bar_clickable(window, extent.map_or(42, |e| (e.y + e.height) as i32));
    reveal(&panel, 0);
    window.show();
}

pub fn full_screen(window: &gtk::Window) {
    for edge in [Edge::Top, Edge::Right, Edge::Bottom, Edge::Left] {
        window.set_anchor(edge, true);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fillet_ears_stay_within_waybar_flat_edge() {
        assert_eq!(fillet_radii(400.0, 760.0, 10.0, 1910.0, 16.0), (16.0, 16.0));
        assert_eq!(fillet_radii(24.0, 384.0, 10.0, 1910.0, 16.0), (0.0, 16.0));
        assert_eq!(fillet_radii(1550.0, 1880.0, 10.0, 1910.0, 16.0), (16.0, 16.0));
        assert_eq!(fillet_radii(1550.0, 1886.0, 10.0, 1910.0, 16.0), (16.0, 10.0));
        assert_eq!(fillet_radii(1550.0, 1910.0, 10.0, 1910.0, 16.0), (16.0, 0.0));
    }

    #[test]
    fn popup_handoff_slides_within_window_and_respects_expiry() {
        LAST_CLOSING.set(Some(ClosingPanel { center_x: 1500.0, when: Instant::now() }));
        assert_eq!(take_handoff_margin(1920, 320, 40, 800), Some(260));
        assert_eq!(take_handoff_margin(1920, 320, 40, 800), None);
        LAST_CLOSING.set(Some(ClosingPanel {
            center_x: 1500.0,
            when: Instant::now() - Duration::from_millis(HANDOFF_WINDOW_MS + 50),
        }));
        assert_eq!(take_handoff_margin(1920, 320, 40, 800), None);
    }
}
