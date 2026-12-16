//! NVIDIA power policy and Exam Mode, opened by the bar's GPU module.
use crate::host::{Handle, Popup};
use crate::ui::{self, boxed, set_class, text};
use crate::{gpu, motion, util};
use gtk::gdk::keys::constants as key;
use gtk::gio;
use gtk::glib;
use gtk::prelude::*;
use gtk_layer_shell::KeyboardMode;
use std::cell::{Cell, RefCell};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::Duration;

const BAR_HEIGHT: i32 = 34 + 8 + 6;
const GAP: i32 = 10;
const WRAP: Option<i32> = Some(38);
const MODE_GAP: f64 = 4.0;

#[derive(Clone, Debug, PartialEq, Default)]
struct Gpu {
    present: bool,
    helper: bool,
    state: String,
    policy: String,
    telemetry: Option<String>,
    audio: String,
    clients: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Default)]
struct Exam {
    active: bool,
    log: String,
}

fn read_gpu() -> Gpu {
    let helper = Path::new(gpu::HELPER).is_file();
    let Some(device) = gpu::nvidia_gpu() else {
        return Gpu { helper, state: "missing".into(), policy: "unknown".into(), ..Gpu::default() };
    };
    let read = |p: PathBuf| util::read_trim(p);
    let state = gpu::or_unknown(read(device.join("power/runtime_status")));
    let policy = gpu::or_unknown(read(device.join("power/control")));
    let active = state == "active";
    let mut clients = Vec::new();
    if policy == "auto" && active {
        for process in std::fs::read_dir("/proc").into_iter().flatten().flatten() {
            let pid = process.file_name().to_string_lossy().into_owned();
            if pid.bytes().all(|b| b.is_ascii_digit()) && gpu::gpu_client(&process.path(), &device) {
                let name = read(process.path().join("comm"));
                clients.push(if name.is_empty() { pid } else { name });
                if clients.len() >= 3 {
                    break;
                }
            }
        }
    }
    Gpu {
        present: true,
        helper,
        telemetry: if policy == "on" && active { gpu::telemetry(&device) } else { None },
        audio: read(gpu::audio_function(&device).join("power/runtime_status")),
        clients,
        state,
        policy,
    }
}

fn read_exam() -> Exam {
    let state = util::env_path("XDG_STATE_HOME").unwrap_or_else(|| util::home().join(".local/state"));
    let log = std::fs::read(state.join("dmon/exam-focus.log")).unwrap_or_default();
    let log = String::from_utf8_lossy(&log);
    let lines: Vec<&str> = log.lines().collect();
    Exam {
        active: util::runtime_dir().join("dmon-exam").is_file(),
        log: lines[lines.len().saturating_sub(5)..].join("\n"),
    }
}

fn set_exam(on: bool) -> Result<Exam, String> {
    let script = util::config_home().join("sway/exam-mode.sh");
    if !script.is_file() {
        return Err(format!("Exam mode script not found at {}", script.display()));
    }
    let command = format!(
        "PATH=\"$HOME/.local/bin:$PATH\" exec bash \"$1\" {} 2>&1",
        if on { "on" } else { "off" }
    );
    let (ok, out) = util::run(&["sh", "-c", &command, "sh", &script.to_string_lossy()], Duration::from_secs(8));
    if ok {
        return Ok(read_exam());
    }
    Err(if out.trim().is_empty() { "Failed to toggle exam mode".into() } else { out.trim().to_string() })
}

/// False when the GPU already settled in the wanted state.
fn needs_change(policy: &str, state: &str, target: &str) -> bool {
    !(policy == target && state == if target == "on" { "active" } else { "suspended" })
}

fn apply_policy(target: &str) -> Result<Gpu, String> {
    let device = gpu::nvidia_gpu().ok_or("NVIDIA GPU with a loaded driver was not detected.")?;
    gpu::set_policy(&device, target)?;
    if target == "auto" {
        if util::read_trim(device.join("power/runtime_status")) != "suspended" {
            gpu::release_idle_image_runtime(&device);
        }
        gpu::wait_for_runtime(&device, "suspended", Duration::from_secs(8));
    } else {
        gpu::wait_for_runtime(&device, "active", Duration::from_secs(5));
    }
    Ok(read_gpu())
}

fn poke_waybar() {
    ui::spawn(&["pkill", "-u", &util::uid().to_string(), "-RTMIN+11", "-x", "waybar"]);
}

/// "transitional" states read "Suspending", "Resuming", …
fn titled(state: &str) -> String {
    let mut chars = state.chars();
    chars.next().map_or(String::new(), |c| c.to_uppercase().chain(chars).collect())
}

fn detail(g: &Gpu) -> String {
    let mut lines = Vec::new();
    if g.policy == "on" {
        lines.push(format!("Always awake · {}", g.telemetry.as_ref().unwrap_or(&g.state)));
    } else if g.state == "suspended" {
        lines.push("Auto sleep · Suspended (0 W)".into());
    } else {
        let open = if g.clients.is_empty() { String::new() } else { format!(" (open in {})", g.clients.join(", ")) };
        lines.push(format!("Auto sleep · {}{open}", g.state));
    }
    if !g.audio.is_empty() {
        lines.push(format!("HDMI audio {}", g.audio));
    }
    if !g.helper {
        lines.push("Helper missing: run nvidia/install-gpu-control.sh".into());
    }
    lines.join(" · ")
}

struct View {
    handle: Handle,
    gpu: RefCell<Option<Gpu>>,
    exam: RefCell<Option<Exam>>,
    requested_gpu: Cell<Option<&'static str>>,
    busy_exam: Cell<bool>,
    syncing: Cell<bool>,
    subtitle: gtk::Label,
    gpu_card: gtk::Box,
    gpu_detail: gtk::Label,
    gpu_pill: gtk::Label,
    gpu_error: gtk::Label,
    mode: Rc<ModeSelector>,
    exam_card: gtk::Box,
    exam_detail: gtk::Label,
    exam_pill: gtk::Label,
    exam_error: gtk::Label,
    exam_switch: gtk::Switch,
    log_button: gtk::Button,
    log: gtk::Revealer,
    log_text: gtk::Label,
}

impl View {
    fn refresh(self: &Rc<Self>) {
        if self.requested_gpu.get().is_some() || self.busy_exam.get() {
            return;
        }
        let view = self.clone();
        glib::spawn_future_local(async move {
            let Ok((gpu, exam)) = gio::spawn_blocking(|| (read_gpu(), read_exam())).await else { return };
            if !view.handle.is_open() || view.requested_gpu.get().is_some() || view.busy_exam.get() {
                return; // a change started meanwhile: its own result is newer
            }
            let changed = view.gpu.borrow().as_ref().is_some_and(|g| (&g.state, &g.policy) != (&gpu.state, &gpu.policy));
            view.gpu.replace(Some(gpu));
            view.exam.replace(Some(exam));
            view.render();
            if changed {
                poke_waybar();
            }
        });
    }

    fn render(&self) {
        if let Some(gpu) = self.gpu.borrow().as_ref() {
            self.render_gpu(gpu);
        }
        if let Some(exam) = self.exam.borrow().as_ref() {
            self.render_exam(exam);
        }
        let mut bits = Vec::new();
        if let Some(g) = self.gpu.borrow().as_ref() {
            bits.push(match (g.present, g.policy.as_str(), g.state.as_str()) {
                (false, ..) => "no dGPU".to_string(),
                (_, "on", _) => g.telemetry.clone().unwrap_or_else(|| "awake".into()),
                (_, _, "suspended") => "sleeping".into(),
                _ => g.state.clone(),
            });
        }
        if self.exam.borrow().as_ref().is_some_and(|e| e.active) {
            bits.push("exam on".into());
        }
        self.subtitle.set_text(&bits.join(" · "));
    }

    fn render_gpu(&self, g: &Gpu) {
        for class in ["awake", "sleep", "transition"] {
            set_class(&self.gpu_pill, class, false);
        }
        if !g.present {
            set_class(&self.gpu_card, "is-active", false);
            self.gpu_pill.set_text("N/A");
            self.gpu_detail.set_text("NVIDIA GPU with a loaded driver was not detected.");
            self.mode.update(None, false, false);
            return;
        }
        let (on, asleep) = (g.policy == "on", g.state == "suspended");
        let requested = self.requested_gpu.get();
        let selected = match requested.unwrap_or(&g.policy) {
            "on" => Some(false),
            "auto" => Some(true),
            _ => None,
        };
        self.mode.update(selected, selected == Some(true) && (requested.is_some() || !asleep), requested.is_none() && g.helper);
        let active = g.state == "active";
        let (pill, class) = if requested.is_some() {
            ("Switching…".to_string(), "transition")
        } else {
            set_class(&self.gpu_card, "is-active", on);
            match (on, asleep) {
                (true, _) => (if active { "Awake".into() } else { titled(&g.state) }, "awake"),
                (_, true) => ("Sleeping".into(), "sleep"),
                _ => (if active { "Idling".into() } else { titled(&g.state) }, "transition"),
            }
        };
        self.gpu_pill.set_text(&pill);
        set_class(&self.gpu_pill, class, true);
        self.gpu_detail.set_text(&detail(g));
    }

    fn render_exam(&self, e: &Exam) {
        set_class(&self.exam_card, "is-active", e.active);
        set_class(&self.exam_pill, "exam-on", e.active);
        self.exam_pill.set_text(if e.active { "ON" } else { "OFF" });
        self.exam_detail.set_text(if e.active {
            "Focus-steal blocked · Alerts muted · Auto-lock off"
        } else {
            "Block focus-steal · Mute alerts · Pause auto-lock"
        });
        self.syncing.set(true);
        self.exam_switch.set_active(e.active);
        self.exam_switch.set_state(e.active);
        self.syncing.set(false);
        self.exam_switch.set_sensitive(!self.busy_exam.get());
        self.log_button.set_visible(!e.log.is_empty());
        if e.log.is_empty() {
            self.log.set_reveal_child(false);
        } else {
            self.log_text.set_text(&e.log);
        }
    }

    fn set_gpu(self: &Rc<Self>, target: &'static str) {
        let wanted = self.gpu.borrow().as_ref().is_some_and(|g| g.present && needs_change(&g.policy, &g.state, target));
        if !wanted || self.requested_gpu.get().is_some() {
            return;
        }
        self.requested_gpu.set(Some(target));
        self.gpu_error.hide();
        self.render();
        let view = self.clone();
        glib::spawn_future_local(async move {
            let result = gio::spawn_blocking(move || apply_policy(target)).await;
            view.requested_gpu.set(None);
            poke_waybar();
            if !view.handle.is_open() {
                return;
            }
            match result.unwrap_or_else(|_| Err("The GPU could not be switched.".into())) {
                Ok(gpu) => {
                    view.gpu.replace(Some(gpu));
                }
                Err(message) => {
                    view.gpu_error.set_text(&message);
                    view.gpu_error.show();
                }
            }
            view.render();
        });
    }

    fn toggle_exam(self: &Rc<Self>, on: bool) {
        if self.busy_exam.replace(true) {
            return;
        }
        self.exam_error.hide();
        self.exam_switch.set_sensitive(false);
        let view = self.clone();
        glib::spawn_future_local(async move {
            let result = gio::spawn_blocking(move || set_exam(on)).await;
            view.busy_exam.set(false);
            if !view.handle.is_open() {
                return;
            }
            match result.unwrap_or_else(|_| Err("Failed to toggle exam mode".into())) {
                Ok(exam) => {
                    view.exam.replace(Some(exam));
                }
                Err(message) => {
                    view.exam_error.set_text(&message);
                    view.exam_error.show();
                }
            }
            view.render();
        });
    }
}

fn mode_button(title: &str, tip: &str) -> gtk::Button {
    let button = gtk::Button::with_label(title);
    button.set_can_focus(false);
    button.style_context().add_class("gpu-mode-btn");
    button.set_tooltip_text(Some(tip));
    button
}

struct ModeSelector {
    indicator: gtk::DrawingArea,
    awake: gtk::Button,
    sleep: gtk::Button,
    drag: gtk::GestureDrag,
    drag_origin: Cell<Option<f64>>,
    position: Rc<Cell<Option<f64>>>,
    target: Cell<Option<f64>>,
    animation: RefCell<Option<gtk::TickCallbackId>>,
}

impl ModeSelector {
    fn new() -> (gtk::Box, Rc<Self>) {
        use gtk::Orientation::{Horizontal, Vertical};
        let track = boxed(Vertical, 0, &["gpu-segment"]);
        let overlay = gtk::Overlay::new();
        track.pack_start(&overlay, false, false, 0);
        let indicator = gtk::DrawingArea::new();
        indicator.set_height_request(32);
        indicator.style_context().add_class("gpu-mode-indicator");
        overlay.add(&indicator);

        let buttons = boxed(Horizontal, MODE_GAP as i32, &[]);
        buttons.set_homogeneous(true);
        let awake = mode_button("\u{F0425}  Awake", "Keep the NVIDIA GPU awake [A/W]");
        let sleep = mode_button("\u{F0904}  Sleep", "Allow automatic runtime sleep [S]");
        buttons.pack_start(&awake, true, true, 0);
        buttons.pack_start(&sleep, true, true, 0);
        overlay.add_overlay(&buttons);

        let position = Rc::new(Cell::new(None::<f64>));
        let drawn = position.clone();
        indicator.connect_draw(move |area, cr| {
            if let Some(position) = drawn.get() {
                let width = f64::from(area.allocated_width());
                let half = (width - MODE_GAP).max(0.0) / 2.0;
                let x = position * (width - half);
                let height = f64::from(area.allocated_height());
                let style = area.style_context();
                gtk::render_background(&style, cr, x, 0.0, half, height);
                gtk::render_frame(&style, cr, x, 0.0, half, height);
            }
            glib::Propagation::Stop
        });
        let drag = gtk::GestureDrag::new(&overlay);
        drag.set_propagation_phase(gtk::PropagationPhase::Capture);
        let selector = Rc::new(Self {
            indicator, awake, sleep, drag, position, drag_origin: Cell::default(),
            target: Cell::default(), animation: RefCell::default(),
        });
        selector.update(None, false, false);
        (track, selector)
    }

    fn update(self: &Rc<Self>, sleep: Option<bool>, pending: bool, enabled: bool) {
        self.awake.set_sensitive(enabled);
        self.sleep.set_sensitive(enabled);
        set_class(&self.awake, "selected", sleep == Some(false));
        set_class(&self.sleep, "selected", sleep == Some(true));
        set_class(&self.sleep, "pending", pending);
        set_class(&self.indicator, "pending", pending);
        let target = sleep.map(|sleep| if sleep { 1.0 } else { 0.0 });
        if self.target.replace(target) != target && self.drag_origin.get().is_none() {
            self.snap();
        }
    }

    fn cancel_animation(&self) {
        if let Some(animation) = self.animation.take() {
            animation.remove();
        }
    }

    fn snap(self: &Rc<Self>) {
        let target = self.target.get();
        self.cancel_animation();
        if target == self.position.get() {
            return;
        }
        if let (Some(from), Some(to)) = (self.position.get(), target)
            && self.indicator.is_mapped() && motion::motion_enabled()
        {
            let view = Rc::downgrade(self);
            let began = Cell::new(None);
            let animation = self.indicator.add_tick_callback(move |area, clock| {
                let Some(view) = view.upgrade() else { return glib::ControlFlow::Break };
                let time = clock.frame_time();
                let start = began.get().unwrap_or(time);
                began.set(Some(start));
                let t = ((time - start) as f64 / 180_000.0).min(1.0);
                view.position.set(Some(from + (to - from) * (1.0 - (1.0 - t).powi(3))));
                area.queue_draw();
                if t < 1.0 {
                    glib::ControlFlow::Continue
                } else {
                    view.animation.take();
                    glib::ControlFlow::Break
                }
            });
            self.animation.replace(Some(animation));
        } else {
            self.position.set(target);
            self.indicator.queue_draw();
        }
    }

    fn connect(self: &Rc<Self>, view: &Rc<View>) {
        for (button, target) in [(&self.awake, "on"), (&self.sleep, "auto")] {
            let view = Rc::downgrade(view);
            button.connect_clicked(move |_| {
                if let Some(view) = view.upgrade() {
                    view.set_gpu(target);
                }
            });
        }
        let selector = Rc::downgrade(self);
        self.drag.connect_drag_update(move |drag, x, y| {
            let Some(selector) = selector.upgrade() else { return };
            if !selector.awake.is_sensitive() || selector.position.get().is_none() {
                return;
            }
            if selector.drag_origin.get().is_none() {
                if x.abs() < 8.0 || x.abs() <= y.abs() || !drag.set_state(gtk::EventSequenceState::Claimed) {
                    return;
                }
                selector.cancel_animation();
                selector.drag_origin.set(selector.position.get());
            }
            if let Some(origin) = selector.drag_origin.get() {
                let distance = (f64::from(selector.indicator.allocated_width()) + MODE_GAP) / 2.0;
                selector.position.set(Some((origin + x / distance).clamp(0.0, 1.0)));
                selector.indicator.queue_draw();
            }
        });
        let weak = Rc::downgrade(view);
        self.drag.connect_drag_end(move |_, _, _| {
            let Some(view) = weak.upgrade() else { return };
            if view.mode.drag_origin.take().is_some() {
                let target = if view.mode.position.get().is_some_and(|p| p >= 0.5) { "auto" } else { "on" };
                view.set_gpu(target);
                view.mode.snap();
            }
        });
        let selector = Rc::downgrade(self);
        self.drag.connect_cancel(move |_, _| {
            if let Some(selector) = selector.upgrade() {
                selector.drag_origin.take();
                selector.snap();
            }
        });
    }
}

fn error_label() -> gtk::Label {
    let l = text("", &["gpu-error"], 0.0, WRAP);
    l.set_no_show_all(true);
    l
}

pub fn build(handle: Handle) -> Popup {
    use gtk::Orientation::{Horizontal, Vertical};
    let window = ui::overlay("wifi-popup", "gpu", KeyboardMode::OnDemand);
    window.style_context().add_class("wifi-popup");
    let root = boxed(Vertical, 0, &["wifi-popup-panel", "gpu-panel"]);
    root.set_halign(gtk::Align::End);
    root.set_valign(gtk::Align::Start);
    root.set_margin_end(GAP);
    window.add(&root);

    let head = boxed(Horizontal, 8, &["gpu-header"]);
    head.pack_start(&text("GPU & Exam", &["title"], 0.0, None), false, false, 0);
    let subtitle = text("", &["subtitle"], 1.0, None);
    subtitle.set_hexpand(true);
    head.pack_end(&subtitle, true, true, 0);
    root.pack_start(&head, false, false, 0);
    root.pack_start(&boxed(Horizontal, 0, &["wifi-separator"]), false, false, 0);
    let body = boxed(Vertical, 10, &["gpu-body"]);

    // ---- NVIDIA GPU ----
    let gpu_card = boxed(Vertical, 8, &["gpu-card"]);
    let top = boxed(Horizontal, 8, &[]);
    top.pack_start(&text("\u{F08AE}", &["gpu-card-icon"], 0.0, None), false, false, 0);
    let titles = boxed(Vertical, 1, &[]);
    titles.pack_start(&text("NVIDIA GPU", &["gpu-card-title"], 0.0, None), false, false, 0);
    let gpu_detail = text("Checking status…", &["gpu-card-detail"], 0.0, WRAP);
    titles.pack_start(&gpu_detail, false, false, 0);
    top.pack_start(&titles, true, true, 0);
    let gpu_pill = text("…", &["gpu-pill"], 0.5, None);
    gpu_pill.set_valign(gtk::Align::Start);
    top.pack_end(&gpu_pill, false, false, 0);
    gpu_card.pack_start(&top, false, false, 0);
    let (segment, mode) = ModeSelector::new();
    gpu_card.pack_start(&segment, false, false, 0);
    let gpu_error = error_label();
    gpu_card.pack_start(&gpu_error, false, false, 0);
    body.pack_start(&gpu_card, false, false, 0);

    // ---- Exam Mode ----
    let exam_card = boxed(Vertical, 6, &["gpu-card"]);
    let top = boxed(Horizontal, 8, &[]);
    top.pack_start(&text("\u{F0516}", &["gpu-card-icon"], 0.0, None), false, false, 0);
    let titles = boxed(Vertical, 1, &[]);
    let row = boxed(Horizontal, 6, &[]);
    row.pack_start(&text("Exam Mode", &["gpu-card-title"], 0.0, None), false, false, 0);
    let exam_pill = text("OFF", &["gpu-pill"], 0.5, None);
    row.pack_start(&exam_pill, false, false, 0);
    titles.pack_start(&row, false, false, 0);
    let exam_detail = text("Block focus-steal · Mute alerts · Pause auto-lock", &["gpu-card-detail"], 0.0, WRAP);
    titles.pack_start(&exam_detail, false, false, 0);
    top.pack_start(&titles, true, true, 0);
    let exam_switch = gtk::Switch::new();
    exam_switch.set_can_focus(false);
    exam_switch.set_valign(gtk::Align::Center);
    exam_switch.set_tooltip_text(Some("Toggle Exam Mode [E]"));
    top.pack_end(&exam_switch, false, false, 0);
    exam_card.pack_start(&top, false, false, 0);
    let exam_error = error_label();
    exam_card.pack_start(&exam_error, false, false, 0);
    let log_button = gtk::Button::with_label("Show recent focus log ▾");
    log_button.set_can_focus(false);
    log_button.set_no_show_all(true);
    log_button.set_halign(gtk::Align::Start);
    log_button.style_context().add_class("gpu-log-btn");
    exam_card.pack_start(&log_button, false, false, 0);
    let log = gtk::Revealer::new();
    log.set_transition_type(gtk::RevealerTransitionType::SlideDown);
    log.set_transition_duration(140);
    let log_text = text("", &["gpu-log-text"], 0.0, Some(44));
    log.add(&log_text);
    exam_card.pack_start(&log, false, false, 0);
    body.pack_start(&exam_card, false, false, 0);
    root.pack_start(&body, false, false, 0);

    let view = Rc::new(View {
        handle,
        gpu: RefCell::default(),
        exam: RefCell::default(),
        requested_gpu: Cell::default(),
        busy_exam: Cell::new(false),
        syncing: Cell::new(false),
        subtitle,
        gpu_card,
        gpu_detail,
        gpu_pill,
        gpu_error,
        mode: mode.clone(),
        exam_card,
        exam_detail,
        exam_pill,
        exam_error,
        exam_switch: exam_switch.clone(),
        log_button: log_button.clone(),
        log: log.clone(),
        log_text,
    });
    mode.connect(&view);
    let v = view.clone();
    exam_switch.connect_state_set(move |_, on| {
        if v.syncing.get() || v.busy_exam.get() {
            return glib::Propagation::Proceed;
        }
        v.toggle_exam(on);
        glib::Propagation::Stop
    });
    log_button.connect_clicked(move |button| {
        let shown = !log.reveals_child();
        log.set_reveal_child(shown);
        button.set_label(if shown { "Hide recent focus log ▴" } else { "Show recent focus log ▾" });
    });
    ui::close_on_outside_click(&window, &root, handle);
    let v = view.clone();
    window.connect_key_press_event(move |_, event| {
        match event.keyval().to_lower() {
            key::Escape => ui::close_later(handle),
            key::a | key::w => v.set_gpu("on"),
            key::s => v.set_gpu("auto"),
            key::e => {
                let on = v.exam.borrow().as_ref().is_some_and(|e| e.active);
                v.toggle_exam(!on);
            }
            _ => return glib::Propagation::Proceed,
        }
        glib::Propagation::Stop
    });
    view.refresh();
    let poll = glib::timeout_add_seconds_local(2, move || {
        view.refresh();
        glib::ControlFlow::Continue
    });

    let (shown, panel) = (window.clone(), root.clone());
    Popup {
        window,
        show: Box::new(move || motion::show_at_button(&shown, &panel, "gpu", BAR_HEIGHT, GAP)),
        cleanup: Box::new(move || poll.remove()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn settled_states_are_left_alone() {
        assert!(!needs_change("on", "active", "on"));
        assert!(!needs_change("auto", "suspended", "auto"));
        assert!(needs_change("auto", "active", "auto"));
        assert!(needs_change("on", "active", "auto"));
    }

    #[test]
    fn describes_what_keeps_the_gpu_busy() {
        let g = Gpu {
            present: true, helper: false, state: "active".into(), policy: "auto".into(), audio: "suspended".into(),
            clients: vec!["blender".into(), "steam".into()], telemetry: None,
        };
        assert_eq!(
            detail(&g),
            "Auto sleep · active (open in blender, steam) · HDMI audio suspended · Helper missing: run nvidia/install-gpu-control.sh"
        );
        assert_eq!(titled("suspending"), "Suspending");
    }
}
