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

const OPEN_MS: f64 = 280.0;
const CARD_MS: f64 = 260.0;
const CLOSE_MS: f64 = 130.0;
const PAGE_MS: f64 = 200.0;
/// How far a drawer is rolled up when it starts to open, at most.
const DRAWER_TRAVEL: f64 = 170.0;
const CARD_RISE: f64 = 26.0;
/// A stalled frame slows the motion down instead of making it jump.
const MAX_STEP_MS: f64 = 34.0;
/// Room around a panel for its shadow and the curves that join it to the bar.
const BLEED: i32 = 34;
const RIGHT_ENTRY_OFFSET: i32 = 48;
pub const SLIDE_IN_RIGHT: &str = "slide-in-right";
const SLIDE_MS: f64 = 300.0;
const HANDOFF_WINDOW_MS: u64 = 2500;
const BAR_GAP: i32 = 0;
const LIQUID_BAR_GAP: i32 = 8;

fn liquid_panels() -> bool {
    let path = util::config_home().join("sway/panel-styles/mode");
    std::fs::read_to_string(path).is_ok_and(|s| s.trim() == "liquid")
}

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

/// Where a window's panel is drawn, relative to its place in the layout.
/// Moving the drawing keeps GTK from laying the popup out again every frame.
struct Shift {
    panel: gtk::Widget,
    x: Cell<f64>,
    y: Cell<f64>,
    /// Bottom of the bar, for a drawer that comes out from under it.
    under: Cell<Option<f64>>,
    /// True for popups anchored to the bar, so the next one slides from here.
    bar_popup: Cell<bool>,
    /// Counts animations, so that a newer one ends an older one.
    run: Cell<u32>,
}

thread_local! {
    static SHIFTS: RefCell<HashMap<usize, Rc<Shift>>> = RefCell::default();
    static BAR_HOOKS: RefCell<HashMap<usize, Rc<RefCell<BarAttachment>>>> = RefCell::default();
    static LAST_CLOSING: RefCell<Option<ClosingPanel>> = const { RefCell::new(None) };
}

/// Record the horizontal center of the outgoing bar-attached popup so the next
/// popup can slide smoothly across Waybar instead of closing and reopening.
pub fn record_closing(window: &gtk::Window) {
    let Some(shift) = shift_of(window).filter(|s| s.bar_popup.get()) else {
        LAST_CLOSING.set(None);
        return;
    };
    let alloc = shift.panel.allocation();
    if alloc.width() <= 1 {
        LAST_CLOSING.set(None);
        return;
    }
    let center_x = shift
        .panel
        .translate_coordinates(window, 0, 0)
        .map(|(px, _)| f64::from(px) + f64::from(alloc.width()) / 2.0 + shift.x.get());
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
        let (x, y) = shift_of(window).map_or((0.0, 0.0), |s| (s.x.get(), s.y.get()));
        state.style.draw(window, &state.panel, cr, state.bar, (x, y));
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

/// Written by `dmon-daemon power-mode` for as long as power-saver is on.
fn power_saver() -> bool {
    util::runtime_dir().join("graphite-saver").exists()
}

/// Stop CSS transitions and stack animations too while saving power.
pub fn follow_power_mode() {
    let Some(settings) = gtk::Settings::default() else { return };
    if power_saver() {
        settings.set_gtk_enable_animations(false);
    } else {
        settings.reset_property("gtk-enable-animations");
    }
}

/// Off in power-saver, and when the desktop or `dmon motion` asks for less.
pub fn motion_enabled() -> bool {
    if power_saver() {
        return false;
    }
    if gtk::Settings::default().is_some_and(|s| !s.is_gtk_enable_animations()) {
        return false;
    }
    full_motion()
}

/// The user's own choice (`dmon motion`), whatever the power mode is.
pub fn full_motion() -> bool {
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

/// Fast start, long soft landing.
pub fn settle(t: f64) -> f64 {
    1.0 - (1.0 - t).powi(4)
}

/// Run `frame` with 0..=1 on every frame of `widget`, then `done` once.
/// `alive` ends it early, without `done`.
pub fn animate(
    widget: &gtk::Widget,
    duration_ms: f64,
    alive: impl Fn() -> bool + 'static,
    frame: impl Fn(&gtk::Widget, f64) + 'static,
    done: impl FnOnce() + 'static,
) {
    let frame = Rc::new(frame);
    let alive = Rc::new(alive);
    let done = Rc::new(RefCell::new(Some(Box::new(done) as Box<dyn FnOnce()>)));
    frame(widget, 0.0);
    let (last, progress) = (Cell::new(None::<i64>), Cell::new(0.0_f64));
    let (step, still, end) = (frame.clone(), alive.clone(), done.clone());
    let tick = widget.add_tick_callback(move |widget, clock| {
        if !still() {
            end.take();
        }
        if end.borrow().is_none() {
            return glib::ControlFlow::Break;
        }
        let now = clock.frame_time();
        let elapsed = last.replace(Some(now)).map_or(0.0, |then| (now - then) as f64 / 1000.0);
        let t = (progress.get() + elapsed.clamp(0.0, MAX_STEP_MS) / duration_ms).min(1.0);
        progress.set(t);
        step(widget, t);
        if t < 1.0 {
            return glib::ControlFlow::Continue;
        }
        if let Some(done) = end.take() {
            done();
        }
        glib::ControlFlow::Break
    });
    // The frame clock stops while a surface is hidden: never stay half open.
    drop(tick);
    let widget = widget.downgrade();
    glib::timeout_add_local_once(Duration::from_millis(duration_ms as u64 * 2 + 250), move || {
        let Some(finish) = done.take() else { return };
        if alive() {
            if let Some(widget) = widget.upgrade() {
                frame(&widget, 1.0);
            }
            finish();
        }
    });
}

fn shift_of(window: &gtk::Window) -> Option<Rc<Shift>> {
    SHIFTS.with(|map| map.borrow().get(&(window.as_ptr() as usize)).cloned())
}

impl Shift {
    /// The shift of `window`, created on first use.
    fn attach(window: &gtk::Window, panel: &gtk::Widget) -> Rc<Shift> {
        if let Some(shift) = shift_of(window) {
            return shift;
        }
        let shift = Rc::new(Shift {
            panel: panel.clone(),
            x: Cell::default(),
            y: Cell::default(),
            under: Cell::default(),
            bar_popup: Cell::default(),
            run: Cell::default(),
        });
        let key = window.as_ptr() as usize;
        SHIFTS.with(|map| map.borrow_mut().insert(key, shift.clone()));
        window.connect_destroy(move |_| {
            SHIFTS.with(|map| map.borrow_mut().remove(&key));
        });
        shift
    }

    /// Draw the window's contents where the shift has them. Connect this last.
    fn hook(self: &Rc<Self>, window: &gtk::Window) {
        let shift = self.clone();
        window.connect_draw(move |window, cr| {
            let (x, y) = (shift.x.get(), shift.y.get());
            if x == 0.0 && y == 0.0 {
                return glib::Propagation::Proceed;
            }
            // GTK restores the context after every handler, so the contents
            // have to be drawn from here while it is moved.
            let Some(child) = window.child() else { return glib::Propagation::Proceed };
            let _ = cr.save();
            if let Some(top) = shift.under.get() {
                cr.rectangle(0.0, top, f64::from(window.allocated_width()), f64::from(window.allocated_height()));
                cr.clip();
            }
            cr.translate(x, y);
            window.propagate_draw(&child, cr);
            let _ = cr.restore();
            glib::Propagation::Stop
        });
    }

    fn begin(&self) -> u32 {
        self.run.set(self.run.get() + 1);
        self.run.get()
    }

    /// Redraw only the panel, where it is and where it is about to be.
    fn place(&self, x: f64, y: f64, opacity: f64) {
        self.damage();
        self.x.set(x.round());
        self.y.set(y.round());
        self.panel.set_opacity(opacity.clamp(0.0, 1.0));
        self.damage();
    }

    fn damage(&self) {
        let Some(window) = self.panel.toplevel() else { return };
        let Some((x, y)) = self.panel.translate_coordinates(&window, 0, 0) else { return };
        let size = self.panel.allocation();
        let (x, y) = (x + self.x.get() as i32, y + self.y.get() as i32);
        window.queue_draw_area(x - BLEED, y - BLEED, size.width() + 2 * BLEED, size.height() + 2 * BLEED);
    }

    fn run(
        self: &Rc<Self>,
        duration_ms: f64,
        frame: impl Fn(&Shift, f64) + 'static,
        done: impl FnOnce() + 'static,
    ) {
        let run = self.begin();
        let (view, watched) = (self.clone(), self.clone());
        animate(&self.panel, duration_ms, move || watched.run.get() == run, move |_, t| frame(&view, t), done);
    }
}

/// Show a panel that hangs from the bar: it slides over from the previous
/// popup, or rolls out from under the bar.
fn reveal_attached(shift: &Rc<Shift>, top: i32, from_x: Option<f64>) {
    if !motion_enabled() {
        shift.begin();
        shift.place(0.0, 0.0, 1.0);
        return;
    }
    shift.under.set(Some(f64::from(top)));
    if let Some(from) = from_x {
        shift.run(SLIDE_MS, move |s, t| s.place(from * (1.0 - settle(t)), 0.0, 0.45 + 0.55 * (t * 2.2).min(1.0)), || {});
        return;
    }
    let travel = (f64::from(shift.panel.preferred_height().1) * 0.5).min(DRAWER_TRAVEL);
    shift.run(OPEN_MS, move |s, t| s.place(0.0, -travel * (1.0 - settle(t)), (t * 2.6).min(1.0)), || {});
}

/// Fade a card in while it rises into place.
fn rise(shift: &Rc<Shift>) {
    if !motion_enabled() {
        shift.begin();
        shift.place(0.0, 0.0, 1.0);
        return;
    }
    shift.run(CARD_MS, |s, t| s.place(0.0, CARD_RISE * (1.0 - settle(t)), (t * 2.0).min(1.0)), || {});
}

/// Call after the card's window and contents are shown.
pub fn show_card(window: &gtk::Window, card: &gtk::Revealer) {
    let first = shift_of(window).is_none();
    let shift = Shift::attach(window, card.upcast_ref());
    if first {
        shift.hook(window);
    }
    card.set_reveal_child(true);
    rise(&shift);
}

/// A page that replaces another inside an open popup.
pub fn enter_page(page: &impl IsA<gtk::Widget>) {
    let page: gtk::Widget = page.clone().upcast();
    if !motion_enabled() || !page.is_mapped() {
        page.set_opacity(1.0);
        return;
    }
    // Only one entrance at a time: paging quickly restarts it.
    thread_local!(static PAGES: Cell<u32> = const { Cell::new(0) });
    let run = PAGES.get() + 1;
    PAGES.set(run);
    let settled = page.clone();
    animate(&page, PAGE_MS, move || PAGES.get() == run, |page, t| page.set_opacity(settle(t)), move || settled.set_opacity(1.0));
}

/// Fade a popup out, then call `done` once. The rest of the desktop has the
/// keyboard and the pointer back from the first frame.
pub fn dismiss(window: &gtk::Window, done: impl FnOnce() + 'static) {
    let Some(shift) = shift_of(window).filter(|s| motion_enabled() && s.panel.is_mapped()) else { return done() };
    window.set_keyboard_mode(gtk_layer_shell::KeyboardMode::None);
    if let Some(surface) = window.window() {
        surface.input_shape_combine_region(&gtk::cairo::Region::create(), 0, 0);
    }
    let (x, y, opacity) = (shift.x.get(), shift.y.get(), shift.panel.opacity());
    // a drawer goes back up, a card sinks a little
    let to = if shift.under.get().is_some() {
        -(f64::from(shift.panel.allocated_height()) * 0.25).min(DRAWER_TRAVEL / 2.0)
    } else {
        CARD_RISE / 2.0
    };
    shift.run(CLOSE_MS, move |s, t| s.place(x * (1.0 - t), y + (to - y) * t * t, opacity * (1.0 - t)), done);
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
    // Keep attached popups inside Waybar's flat bottom edge so both concave ears fit cleanly,
    // except the last two popups on the right which continue flush from Waybar's right edge.
    let liquid = liquid_panels();
    let (width, extent) = placement(window);
    let flush_right = matches!(key, "tools" | "power");
    // a little closer to the bar's end: the curve on that side is drawn smaller
    let bar_inset = if liquid || flush_right { 0 } else { (BAR_CORNER_R + FILLET_R) as i32 - 10 };
    let edge = extent.map_or(10 + bar_inset, |e| {
        let right_gap = (width as f64 - (e.x + e.width)).round() as i32;
        if flush_right { right_gap.max(0) } else { right_gap.max(e.x.round() as i32) + bar_inset }
    });
    let panel: gtk::Widget = panel.clone().upcast();
    window.set_exclusive_zone(-1);
    ensure_transparent(window, &panel);
    let shift = Shift::attach(window, &panel);
    shift.bar_popup.set(true);
    panel.show_all();
    let center = anchor::button_center_x(key, width, extent);
    let natural = panel.preferred_width().1;
    let panel_width = natural - panel.margin_start() - panel.margin_end();
    let target_margin = match center {
        None => fallback_gap.max(edge).min((width - panel_width).max(0)),
        Some(center) => margin_end(width, center, panel_width, edge),
    };
    if let Some(center) = center {
        // Measure from the screen, never from the window: it is still narrow in the
        // first layout, which put the first frame in the wrong place.
        panel.connect_size_allocate(move |widget, allocation| {
            if allocation.width() <= 1 {
                return;
            }
            let margin = margin_end(width, center, allocation.width(), edge);
            if widget.margin_end() != margin {
                widget.set_margin_end(margin);
            }
        });
    }
    let gap = if liquid { LIQUID_BAR_GAP } else { BAR_GAP };
    let bar_bottom = extent.map_or(bar_height, |e| (e.y + e.height) as i32);
    let top = bar_bottom + gap;
    let start = panel.style_context().has_class(SLIDE_IN_RIGHT)
        .then_some((target_margin + RIGHT_ENTRY_OFFSET).min((width - panel_width).max(target_margin)))
        .filter(|start| *start != target_margin);
    let from_margin = take_handoff_margin(width, panel_width, edge, target_margin).or(start);
    if liquid {
        panel.style_context().remove_class("bar-attached");
    } else if let Some(bar) = extent {
        attach_bar_fillets(window, &panel, bar);
    }
    shift.hook(window); // after the fillets, which follow the shift themselves
    leave_bar_clickable(window, bar_bottom);
    panel.set_margin_top(top);
    panel.set_margin_end(target_margin);
    reveal_attached(&shift, bar_bottom, from_margin.map(|from| f64::from(target_margin - from)));
    window.show();
}

/// Show a centred panel attached flush below the bar, sliding horizontally when
/// switching directly from another bar-attached popup.
pub fn show_below_bar(window: &gtk::Window, panel: &impl IsA<gtk::Widget>) {
    let liquid = liquid_panels();
    let panel: gtk::Widget = panel.clone().upcast();
    window.set_exclusive_zone(-1);
    let (width, extent) = placement(window);
    let bar_inset = if liquid { 0 } else { (BAR_CORNER_R + FILLET_R) as i32 };
    let edge = extent.map_or(10 + bar_inset, |e| {
        ((width as f64 - (e.x + e.width)).max(e.x).round() as i32) + bar_inset
    });
    ensure_transparent(window, &panel);
    let shift = Shift::attach(window, &panel);
    shift.bar_popup.set(true);
    panel.show_all();
    let natural = panel.preferred_width().1;
    let panel_width = natural - panel.margin_start() - panel.margin_end();
    panel.set_halign(gtk::Align::End);
    let target_margin = ((width - panel_width).div_euclid(2)).max(edge);
    // from the screen's width, as in show_at_button
    panel.connect_size_allocate(move |widget, allocation| {
        let margin = ((width - allocation.width()).div_euclid(2)).max(edge);
        if allocation.width() > 1 && widget.margin_end() != margin {
            widget.set_margin_end(margin);
        }
    });
    let gap = if liquid { LIQUID_BAR_GAP } else { BAR_GAP };
    let bar_bottom = extent.map_or(42, |e| (e.y + e.height) as i32);
    let from_margin = take_handoff_margin(width, panel_width, edge, target_margin);
    if liquid {
        panel.style_context().remove_class("bar-attached");
    } else if let Some(bar) = extent {
        attach_bar_fillets(window, &panel, bar);
    }
    shift.hook(window);
    leave_bar_clickable(window, bar_bottom);
    panel.set_margin_top(bar_bottom + gap);
    panel.set_margin_end(target_margin);
    reveal_attached(&shift, bar_bottom, from_margin.map(|from| f64::from(target_margin - from)));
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
    let shift = Shift::attach(window, &panel);
    shift.bar_popup.set(false);
    shift.hook(window);
    panel.show_all();
    leave_bar_clickable(window, extent.map_or(42, |e| (e.y + e.height) as i32));
    rise(&shift);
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
