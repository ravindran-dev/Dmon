//! Which mode is shown, what the controls say and how the window is laid out.
use super::*;
use crate::camera;
use crate::v4l2;
use crate::view::{Dot, ShutterState};
use crate::widgets::set_class;

struct Layout {
    wide: bool,
    compact: bool,
    rail: i32,
    studio: i32,
    studio_open: bool,
    filmstrip: bool,
}

fn layout(width: i32, height: i32, fullscreen: bool, compact: bool) -> Layout {
    let compact = compact || width < 680;
    Layout {
        wide: width >= 1050 && !fullscreen,
        compact,
        rail: if compact { 52 } else { 60 },
        studio: if width >= 1600 { 336 } else if width >= 1250 { 304 } else { 280 },
        studio_open: width >= 1200 && !fullscreen,
        filmstrip: !fullscreen && height >= 560,
    }
}

fn clock(seconds: u64) -> String {
    format!("{:02}:{:02}", seconds / 60, seconds % 60)
}

impl App {
    pub fn quietly(&self, work: impl FnOnce()) {
        let before = self.syncing.replace(true);
        work();
        self.syncing.set(before);
    }

    pub fn mics_selected(&self) -> bool {
        let index = self.studio.mics.index();
        index > 0 && index <= self.microphones.borrow().len()
    }

    pub fn frame_rate(&self) -> f64 {
        self.studio.rates.text().strip_suffix(" fps").and_then(|v| v.parse().ok()).unwrap_or(0.0)
    }

    pub fn ready(&self) -> bool {
        self.camera.borrow().ready()
    }

    fn sync_nav(&self) {
        self.quietly(|| {
            for (i, item) in self.ui.nav.iter().enumerate() {
                item.button.set_active(i == self.current.get());
            }
        });
    }

    pub fn set_mode(self: &Rc<Self>, next: usize) {
        let timing = self.timer.borrow().is_some();
        let previous = self.current.get();
        if next != previous && (self.camera.borrow().video_busy() || self.processing.get() || (self.burst_left.get() > 0 && !timing)) {
            self.status("Finish the current capture before changing mode.", false);
            self.sync_nav();
            return;
        }
        if timing {
            self.stop_timer();
            self.burst_left.set(0);
        }
        if next != previous {
            self.revision.set(self.revision.get() + 1);
            self.corners.set(None);
            self.ui.view.scene.borrow_mut().corners = None;
        }
        self.current.set(next);
        if next <= BARCODE {
            self.last_camera_mode.set(next);
        }
        // scanning modes put their results in the inspector, so open it for them in small windows
        if next != previous {
            let results = next == BARCODE || next == DOCUMENT;
            if results && !self.studio_open.get() {
                self.studio_auto.set(true);
                self.set_studio(true);
            } else if !results && self.studio_auto.get() {
                self.studio_auto.set(false);
                self.set_studio(false);
            }
        }
        self.sync_nav();
        self.ui.pages.set_visible_child_name(match next {
            MEDIA => "gallery",
            SETTINGS => "settings",
            _ => "camera",
        });
        if next >= MEDIA {
            self.enable_camera(false);
            if next == MEDIA {
                self.gallery.refresh();
            }
        } else if self.wanted.get() {
            self.enable_camera(true);
        }
        let s = &self.studio;
        s.video_controls.set_visible(next == VIDEO);
        s.photo_controls.set_visible(next == PHOTO || next == PORTRAIT);
        s.document_controls.set_visible(next == DOCUMENT);
        s.code_controls.set_visible(next == BARCODE);
        s.portrait_controls.set_visible(next == PORTRAIT);
        s.mode_heading.set_text(match next {
            VIDEO => "VIDEO",
            DOCUMENT => "SCANNED DOCUMENT",
            BARCODE => "CODE SCANNER",
            PORTRAIT => "PORTRAIT",
            _ => "CAPTURE",
        });
        {
            let mut scene = self.ui.view.scene.borrow_mut();
            scene.reticle = next == BARCODE;
            scene.scanning = next == DOCUMENT;
            scene.aspect = if next == PHOTO || next == PORTRAIT { self.aspect_ratio() } else { 0.0 };
        }
        self.update_quick_controls();
        if next == PORTRAIT {
            self.status("Keep the subject near the centre when using portrait effects.", false);
        } else {
            self.status("", false);
        }
        self.apply_layout();
        self.update_state();
    }

    pub fn update_state(self: &Rc<Self>) {
        let ui = &self.ui;
        let (ready, recording, video_busy, paused, seconds, name, has_devices, node, formats) = {
            let c = self.camera.borrow();
            (c.ready(), c.recording(), c.video_busy(), c.paused(), c.duration().as_secs(), c.name(),
             !c.devices.is_empty(), c.selected.clone().unwrap_or_default(), c.formats.len())
        };
        let current = self.current.get();
        let timing = self.timer.borrow().is_some();
        let busy = video_busy || self.processing.get() || timing;
        let video = current == VIDEO;
        let wanted = self.wanted.get();
        let denied = node.starts_with("/dev/")
            && std::fs::File::open(&node).is_err_and(|e| e.kind() == std::io::ErrorKind::PermissionDenied);
        let failure = self.failure.borrow().clone();
        let live = ready;
        ui.standby.set_visible(!live);
        if !live {
            ui.view.clear();
        }
        if live && !self.was_live.get() {
            ui.view.reveal.play(&ui.view.area, 320);
        }
        if self.was_live.replace(live) != live {
            ui.view.scene.borrow_mut().live = live;
            ui.view.area.queue_draw();
            self.wake();
        }
        let mut title = "Ready when you are.".to_string();
        let mut detail = "Start your camera to capture your perspective.".to_string();
        let mut note = "Camera is off. Nothing is being captured.";
        let mut pill = "Standby".to_string();
        let mut dot = Dot::Standby;
        let (mut starting, mut fault) = (false, false);
        if live {
            self.failure.borrow_mut().clear();
            pill = "Camera active".into();
            dot = Dot::Active;
        } else if !failure.is_empty() {
            title = "Camera unavailable".into();
            detail = failure;
            note = "";
            pill = "Camera error".into();
            dot = Dot::Error;
            fault = true;
        } else if !has_devices {
            title = "No camera connected".into();
            detail = "Connect a compatible camera to begin.".into();
            note = "";
            pill = "Disconnected".into();
            dot = Dot::Disconnected;
            fault = true;
        } else if wanted {
            title = "Starting camera…".into();
            detail = format!("Waiting for the first frame from {name}.");
            note = "The camera is being opened.";
            pill = "Initializing".into();
            dot = Dot::Starting;
            starting = true;
        }
        if denied && !live {
            title = "Camera access denied".into();
            detail = format!("You do not have permission to open {node}. Check your video group membership.");
            pill = "Access denied".into();
            dot = Dot::Error;
            fault = true;
        }
        if recording {
            pill = format!("{} {}", if paused { "Paused" } else { "Recording" }, clock(seconds));
            dot = Dot::Recording;
        }
        ui.dot.set(dot);
        ui.activity.set_text(&pill);
        ui.activity.set_tooltip_text((!name.is_empty()).then_some(name.as_str()));
        self.studio.connection.set_text(if !has_devices {
            "No device found"
        } else if denied {
            "Permission denied"
        } else if live {
            "Connected · streaming"
        } else {
            "Connected · off"
        });
        ui.standby_title.set_text(&title);
        ui.standby_detail.set_text(&detail);
        ui.privacy.set_text(note);
        ui.privacy.set_visible(!note.is_empty());
        ui.aperture.present(starting, fault);
        ui.start_face.set_text(if !self.failure.borrow().is_empty() && !live { "Try again" } else { "Enable Camera" });
        ui.start.set_visible(!wanted && has_devices && !live);
        ui.start.set_sensitive(current <= BARCODE && !wanted && has_devices);
        ui.power.set_visible(wanted && current <= BARCODE && !recording && !video_busy);
        let shutter_text = if timing {
            format!("Cancel · {} s", self.countdown.get())
        } else if recording {
            "Stop recording".into()
        } else if video {
            "Record".into()
        } else if current == DOCUMENT {
            "Scan page".into()
        } else {
            "Capture photo".into()
        };
        crate::widgets::named(&ui.shutter.button, &shutter_text);
        ui.shutter.button.set_tooltip_text(Some(&shutter_text));
        ui.shutter.set(ShutterState { video, recording, counting: timing });
        ui.switch_mode.set_sensitive(!busy);
        ui.switch_icon.set(if video { "camera-photo" } else { "camera-video" });
        let label = if video { "Switch to photo" } else { "Switch to video" };
        crate::widgets::named(&ui.switch_mode, label);
        ui.switch_mode.set_tooltip_text(Some(label));
        let rates = self.studio.rates.items().len() > 1;
        ui.size_tool.button.set_sensitive(!busy && formats > 0);
        ui.rate_tool.button.set_sensitive(!video_busy && rates);
        if self.was_recording.replace(recording) != recording {
            if recording {
                self.tray.replace(crate::tray::Tray::show(&ui.window, "Dmon Camera is recording"));
                if self.prefs.flag("notifications", true) {
                    crate::system::notify("Video recording started");
                }
            } else {
                self.tray.replace(None);
            }
        }
        ui.shutter.button.set_visible(current != BARCODE);
        let can = recording || timing || (ready && !busy && (!video || !self.usable.borrow().is_empty()));
        ui.shutter.button.set_sensitive(can);
        ui.pause.set_visible(recording);
        ui.storage.set_visible(recording && ui.window.allocated_width() >= 900);
        self.studio.meter.set_visible(recording && self.mics_selected() && !paused);
        ui.pause_face.set_text(if paused { "Resume" } else { "Pause" });
        if let Some(icon) = &ui.pause_face.icon {
            icon.set(if paused { "play" } else { "pause" });
        }
        self.studio.devices.widget.set_sensitive(!busy && has_devices);
        ui.latest.set_sensitive(!busy);
        self.gallery.strip.set_sensitive(!busy);
        self.studio.formats.widget.set_sensitive(!busy && formats > 0);
        self.studio.mics.widget.set_sensitive(!video_busy);
        self.studio.encoders.widget.set_sensitive(!video_busy);
        self.studio.rates.widget.set_sensitive(!video_busy && rates);
        self.studio.rate_row.set_visible(video);
        self.update_quick_controls();
        if self.closing.get() && !busy {
            let window = ui.window.clone();
            glib::idle_add_local_once(move || window.close());
        }
    }

    /// Offer the controls this webcam really has.
    pub fn update_hardware(self: &Rc<Self>) {
        let node = self.camera.borrow().selected.clone().unwrap_or_default();
        let ready = self.ready();
        let read = |id| v4l2::control(&node, id);
        for (line, slider, id) in &self.studio.camera_sliders {
            let found = read(*id);
            line.set_visible(found.is_some());
            if let Some(c) = found {
                slider.configure(c.minimum, c.maximum, c.step, c.current, c.default);
            }
        }
        let [focus, exposure, white, zoom] = [
            read(v4l2::FOCUS),
            read(v4l2::EXPOSURE_BIAS),
            read(v4l2::WHITE_BALANCE),
            read(v4l2::ZOOM),
        ];
        let numbers = &self.studio.numbers;
        numbers[0].0.set_visible(ready && focus.is_some());
        if let Some(c) = &focus {
            numbers[0].1.set_silent((c.current - c.minimum) * 100 / (c.maximum - c.minimum).max(1));
        }
        numbers[1].0.set_visible(ready && exposure.is_some());
        if let Some(c) = &exposure {
            numbers[1].1.set_silent(c.current / 100);
        }
        numbers[2].0.set_visible(ready && white.is_some());
        if let Some(c) = &white {
            let automatic = read(v4l2::AUTO_WHITE_BALANCE).is_some_and(|a| a.current != 0);
            numbers[2].1.set_range(0, c.maximum.max(10000), 100);
            numbers[2].1.set_silent(if automatic { 0 } else { c.current });
        }
        numbers[3].0.set_visible(ready && zoom.is_some());
        if let Some(c) = &zoom {
            let base = c.minimum.max(1);
            numbers[3].1.set_range(100, c.maximum * 100 / base, 1);
            numbers[3].1.set_silent(c.current * 100 / base);
        }
        self.update_quick_controls();
    }

    pub fn set_control(self: &Rc<Self>, id: u32, value: i32) {
        let node = self.camera.borrow().selected.clone().unwrap_or_default();
        if let Err(error) = v4l2::set_control(&node, id, value) {
            self.status(error, true);
            self.update_hardware();
        }
    }

    /// The inspector's manual focus, exposure, white balance and zoom fields.
    pub fn set_number(self: &Rc<Self>, index: usize, value: i32) {
        let node = self.camera.borrow().selected.clone().unwrap_or_default();
        let read = |id| v4l2::control(&node, id);
        match index {
            0 => {
                if let Some(c) = read(v4l2::FOCUS) {
                    let _ = v4l2::set_control(&node, v4l2::AUTO_FOCUS, 0);
                    self.set_control(v4l2::FOCUS, c.minimum + (c.maximum - c.minimum) * value / 100);
                }
            }
            // the driver counts in thousandths of an EV
            1 => self.set_control(v4l2::EXPOSURE_BIAS, value * 100),
            2 => {
                let _ = v4l2::set_control(&node, v4l2::AUTO_WHITE_BALANCE, i32::from(value == 0));
                if value != 0 {
                    self.set_control(v4l2::WHITE_BALANCE, value);
                }
            }
            _ => {
                if let Some(c) = read(v4l2::ZOOM) {
                    self.set_control(v4l2::ZOOM, c.minimum.max(1) * value / 100);
                }
            }
        }
    }

    pub fn refresh_devices(self: &Rc<Self>) {
        let found = camera::devices();
        let saved = self.prefs.text("camera", "");
        let selected = found.iter().position(|d| d.0 == saved).unwrap_or(0);
        self.studio.devices.set_items(found.iter().map(|d| d.1.clone()).collect(), selected);
        let node = found.get(selected).map(|d| d.0.clone());
        self.camera.borrow_mut().devices = found;
        let mut restarted = Ok(());
        if let Some(node) = node {
            let mut camera = self.camera.borrow_mut();
            restarted = camera.select(&node);
            let (width, height, fps) = (self.prefs.int("formatWidth", 0), self.prefs.int("formatHeight", 0), self.prefs.number("formatFps", 0.0));
            let format = camera.formats.iter().find(|f| f.width as i64 == width && f.height as i64 == height && (f.fps - fps).abs() < 0.1).cloned();
            if format.is_some() {
                restarted = restarted.and(camera.select_format(format));
            }
        }
        self.refresh_formats();
        self.update_hardware();
        self.update_state();
        if let Err(reason) = restarted {
            self.camera_failed(reason);
        }
    }

    pub fn refresh_formats(self: &Rc<Self>) {
        let (formats, chosen, effective) = {
            let c = self.camera.borrow();
            (c.formats.clone(), c.chosen.clone(), c.format())
        };
        let mut items: Vec<String> = formats
            .iter()
            .map(|f| format!("{} × {} · {} fps · {}", f.width, f.height, (f.fps * 100.0).round() / 100.0, if f.mjpeg { "Jpeg" } else { "YUYV" }))
            .collect();
        items.push("Camera default".into());
        let selected = chosen.and_then(|c| formats.iter().position(|f| *f == c)).unwrap_or(items.len() - 1);
        self.studio.formats.set_items(items, selected);
        let mut rates = vec!["Camera default".to_string()];
        if let Some(active) = effective {
            for fps in [15.0, 24.0, 25.0, 30.0, 50.0, 60.0, 120.0] {
                if fps <= active.fps + 0.05 {
                    rates.push(format!("{fps} fps"));
                }
            }
        }
        let wanted = format!("{} fps", self.prefs.number("fps", 0.0));
        let selected = rates.iter().position(|r| *r == wanted).unwrap_or(0);
        self.studio.rates.set_items(rates, selected);
    }

    pub fn refresh_microphones(self: &Rc<Self>) {
        let (found, default) = camera::microphones();
        let mut items = vec!["No microphone".to_string()];
        items.extend(found.iter().map(|m| m.1.clone()));
        let preferred = self.prefs.text("microphone", &default);
        let selected = found.iter().position(|m| m.0 == preferred).map_or(0, |i| i + 1);
        self.microphones.replace(found);
        self.studio.mics.set_items(items, selected);
        self.refresh_encodings();
    }

    pub fn refresh_encodings(self: &Rc<Self>) {
        let usable = self.encodings.clone();
        let saved = self.prefs.text("encoding", "");
        let selected = usable.iter().position(|e| e.label == saved).unwrap_or(0);
        self.studio.encoders.set_items(usable.iter().map(|e| e.label.clone()).collect(), selected);
        self.usable.replace(usable);
        self.update_state();
    }

    pub fn toggle_camera(self: &Rc<Self>) {
        let wanted = !self.wanted.get();
        self.wanted.set(wanted);
        if wanted {
            self.failure.borrow_mut().clear();
        } else {
            self.stop_timer();
            self.burst_left.set(0);
        }
        self.enable_camera(wanted);
        self.update_state();
    }

    pub fn toggle_fullscreen(&self) {
        if self.fullscreen.get() {
            self.ui.window.unfullscreen();
        } else {
            self.ui.window.fullscreen();
        }
    }

    pub fn window_state(self: &Rc<Self>, state: gtk::gdk::WindowState) {
        let full = state.contains(gtk::gdk::WindowState::FULLSCREEN);
        let changed = self.fullscreen.replace(full) != full;
        let minimized = state.contains(gtk::gdk::WindowState::ICONIFIED);
        self.minimized.set(minimized);
        if minimized && self.wanted.get() && self.current.get() <= BARCODE && !self.suspended.get() {
            self.camera.borrow_mut().stop_recording();
            if self.prefs.flag("suspend", true) {
                self.suspended.set(true);
                self.enable_camera(false);
                self.update_state();
            }
        } else if !minimized && self.suspended.replace(false) && self.wanted.get() && self.current.get() <= BARCODE {
            self.enable_camera(true);
            self.update_state();
        }
        if changed {
            self.resized();
        }
    }

    pub fn close_requested(self: &Rc<Self>) -> glib::Propagation {
        self.wanted.set(false);
        self.closing.set(true);
        self.burst_left.set(0);
        self.stop_timer();
        self.enable_camera(false);
        if self.camera.borrow().video_busy() || self.processing.get() {
            self.update_state();
            return glib::Propagation::Stop;
        }
        glib::Propagation::Proceed
    }

    pub fn choose_studio(self: &Rc<Self>, open: bool) {
        self.studio_chosen.set(true);
        self.studio_auto.set(false);
        self.set_studio(open);
    }

    pub fn set_studio(self: &Rc<Self>, open: bool) {
        let changed = self.studio_open.replace(open) != open;
        self.quietly(|| self.ui.studio_toggle.set_active(open));
        self.apply_layout();
        if changed && open && self.wide.get() {
            self.slide_studio();
        }
    }

    /// The docked inspector grows into place.
    fn slide_studio(&self) {
        let duration = crate::theme::animation(190);
        if duration == 0 {
            return;
        }
        let panel = self.studio.panel.clone();
        let target = panel.width_request();
        let start = Instant::now();
        glib::timeout_add_local(Duration::from_millis(16), move || {
            let t = (start.elapsed().as_millis() as f64 / duration as f64).min(1.0);
            let eased = 1.0 - (1.0 - t).powi(3);
            panel.set_size_request((target as f64 * (1.0 + 2.0 * eased) / 3.0) as i32, -1);
            if t < 1.0 { glib::ControlFlow::Continue } else { glib::ControlFlow::Break }
        });
    }

    pub fn resized(self: &Rc<Self>) {
        // until the user chooses, the inspector follows the window size
        if !self.studio_chosen.get() {
            let (width, height) = self.ui.window.size();
            let open = self.studio_auto.get() || layout(width, height, self.fullscreen.get(), false).studio_open;
            self.studio_open.set(open);
            self.quietly(|| self.ui.studio_toggle.set_active(open));
        }
        self.apply_layout();
    }

    pub fn apply_layout(self: &Rc<Self>) {
        let ui = &self.ui;
        let full = self.fullscreen.get();
        let (width, height) = ui.window.size();
        let metrics = layout(width, height, full, self.prefs.flag("compactDensity", false));
        let current = self.current.get();
        ui.view.scene.borrow_mut().distraction_free = full;
        ui.tagline.set_visible(width >= 700);
        let expanded = ui.rail_toggle.is_active() && !metrics.compact && width >= 1100;
        let item_width = if expanded { 174 } else { metrics.rail - 10 };
        for item in &ui.nav {
            item.button.set_size_request(item_width, -1);
            item.face.set_text(if expanded { item.title } else { "" });
            set_class(&item.button, "expanded", expanded);
            if let Some(content) = item.button.child() {
                content.set_halign(if expanded { gtk::Align::Start } else { gtk::Align::Center });
            }
        }
        ui.storage_card.set_visible(expanded && height >= 640);
        let margin = if full { 0 } else { 10 };
        ui.camera_page.set_margin_start(margin);
        ui.camera_page.set_margin_end(margin);
        ui.camera_page.set_margin_top(margin);
        ui.camera_page.set_margin_bottom(margin);
        ui.rail.set_visible(!full);
        ui.rail_toggle.set_visible(width >= 1100 && !metrics.compact);
        ui.masthead.set_visible(!full || current >= MEDIA);
        let panel = &self.studio.panel;
        if metrics.wide != self.wide.get() || panel.parent().is_none() {
            self.wide.set(metrics.wide);
        }
        let parent: gtk::Container = if metrics.wide { ui.camera_page.clone().upcast() } else { ui.overlay.clone().upcast() };
        if panel.parent().as_ref() != Some(parent.upcast_ref()) {
            if let Some(old) = panel.parent().and_then(|p| p.downcast::<gtk::Container>().ok()) {
                old.remove(panel);
            }
            if metrics.wide {
                panel.set_halign(gtk::Align::Fill);
                panel.set_valign(gtk::Align::Fill);
                panel.set_margin_top(0);
                panel.set_margin_end(0);
                panel.set_margin_bottom(0);
                ui.camera_page.pack_start(panel, false, false, 0);
            } else {
                panel.set_halign(gtk::Align::End);
                panel.set_valign(gtk::Align::Fill);
                panel.set_margin_top(12);
                panel.set_margin_end(12);
                panel.set_margin_bottom(12);
                ui.overlay.add_overlay(panel);
            }
        }
        if metrics.wide {
            panel.set_size_request(metrics.studio, -1);
        }
        let details = current <= BARCODE && !full && self.studio_open.get();
        ui.studio_toggle.set_visible(current <= BARCODE);
        panel.set_visible(details);
        let count = self.gallery.count();
        ui.tally.set_text(&match count {
            0 => String::new(),
            1 => "1 capture".into(),
            n => format!("{n} captures"),
        });
        ui.tally.set_visible(count > 0 && width >= 1000);
        ui.latest.set_visible(count > 0);
        ui.film_toggle.set_visible(count > 0 && metrics.filmstrip);
        ui.filmstrip.set_visible(count > 0 && metrics.filmstrip && ui.film_toggle.is_active());
        ui.dock.set_visible(!full || self.camera.borrow().recording());
        self.update_quick_controls();
        self.place_notice();
    }

    /// Fit what floats over the viewfinder to the room it has.
    pub fn place_stage(self: &Rc<Self>) {
        let ui = &self.ui;
        let (width, height) = (ui.overlay.allocated_width(), ui.overlay.allocated_height());
        let docked = self.studio.panel.parent().as_ref() != Some(ui.overlay.upcast_ref());
        let panel = if !docked && self.studio.panel.is_visible() { (width / 2 - 20).clamp(236, 304) } else { 0 };
        if !docked && panel > 0 && self.studio.panel.width_request() != panel {
            self.studio.panel.set_size_request(panel, -1);
        }
        let right = if panel > 0 { panel + 12 } else { 0 };
        if ui.toolbar.margin_end() != right {
            ui.toolbar.set_margin_end(right);
        }
        // the words and the button come first; the drawing takes what height is left
        let side = (height - 270).min(232);
        ui.aperture.area.set_visible(side >= 96);
        if side >= 96 && ui.aperture.area.width_request() != side {
            ui.aperture.area.set_size_request(side, side);
        }
        let inner = &ui.standby_inner;
        let end = 12 + if panel > 0 { panel + 24 } else { 0 };
        if inner.margin_end() != end || inner.margin_bottom() != 66 {
            inner.set_margin_start(12);
            inner.set_margin_end(end);
            inner.set_margin_top(34);
            inner.set_margin_bottom(66);
        }
        self.label_tools();
    }

    /// Names beside the icons whenever the viewfinder can hold them.
    fn label_tools(&self) {
        let ui = &self.ui;
        let resolution = {
            let c = self.camera.borrow();
            c.frame.as_ref().map(|f| format!("{}p", f.height))
        };
        let timer = self.studio.timer.index();
        let rate = self.frame_rate();
        let words = [
            (&ui.timer_tool.button, &ui.timer_tool.face, ["Timer", "3s", "5s", "10s"][timer.min(3)].to_string()),
            (&ui.aspect_tool.button, &ui.aspect_tool.face,
             if self.studio.aspect.index() > 0 { self.studio.aspect.text() } else { "Ratio".into() }),
            (ui.grid_tool.button.upcast_ref(), &ui.grid_tool.face, "Grid".into()),
            (ui.mirror_tool.button.upcast_ref(), &ui.mirror_tool.face, "Mirror".into()),
            (&ui.size_tool.button, &ui.size_tool.face, resolution.unwrap_or_else(|| "Size".into())),
            (&ui.rate_tool.button, &ui.rate_tool.face, if rate > 0.0 { format!("{rate} fps") } else { "Rate".into() }),
        ];
        let docked = self.studio.panel.parent().as_ref() != Some(ui.overlay.upcast_ref());
        let overlaid = if !docked && self.studio.panel.is_visible() { self.studio.panel.width_request() } else { 0 };
        let room = ui.overlay.allocated_width() - 28 - overlaid;
        // Qt's labelled tool buttons are roomier than its icon-only ones
        let show = |named: bool| {
            for (button, face, text) in &words {
                face.set_text(if named { text } else { "" });
                if let Some(content) = button.child().and_then(|c| c.downcast::<gtk::Box>().ok()) {
                    content.set_spacing(if named { 4 } else { 0 });
                    content.set_margin_start(if named { 7 } else { 1 });
                    content.set_margin_end(if named { 7 } else { 1 });
                }
            }
        };
        show(true);
        if ui.tools.preferred_width().1 > room {
            show(false);
        }
    }

    pub fn update_quick_controls(self: &Rc<Self>) {
        let ui = &self.ui;
        let s = &self.studio;
        let current = self.current.get();
        let still = current == PHOTO || current == PORTRAIT;
        let full = self.fullscreen.get();
        let has_formats = !self.camera.borrow().formats.is_empty();
        ui.timer_tool.button.set_visible(still && !full);
        ui.aspect_tool.button.set_visible(still && !full);
        ui.grid_tool.button.set_visible(!full);
        ui.mirror_tool.button.set_visible(!full);
        ui.size_tool.button.set_visible(!full && has_formats);
        ui.rate_tool.button.set_visible(!full && current == VIDEO && s.rates.items().len() > 1);
        self.quietly(|| {
            ui.grid_tool.button.set_active(s.grid.button.is_active());
            ui.mirror_tool.button.set_active(s.mirror.button.is_active());
            for (i, (button, _)) in s.filter_tiles.iter().enumerate() {
                button.set_active(i == self.filter.get());
            }
        });
        s.filter_section.set_visible(still);
        s.software.set_visible(still);
        let hardware = s.numbers.iter().any(|n| n.0.get_visible()) || s.camera_sliders.iter().any(|n| n.0.get_visible());
        s.adjust_section.set_visible(still || hardware);
        self.update_context();
        self.label_tools();
    }

    /// The capture dock and viewfinder chip say what this mode will do next.
    pub fn update_context(&self) {
        let ui = &self.ui;
        let (recording, video_busy, live, size, devices) = {
            let c = self.camera.borrow();
            (c.recording(), c.video_busy(), c.ready(), c.frame.as_ref().map(|f| (f.width, f.height)), c.devices.len())
        };
        let current = self.current.get();
        let timing = self.timer.borrow().is_some();
        let pages = self.pages_scanned.borrow().len();
        let mut labels: &[&str] = &[];
        let mut note = String::new();
        let mut chosen = None;
        if recording {
            note = ui.activity.text().to_string();
        } else if timing {
            note = format!("Capturing in {} s", self.countdown.get());
        } else if self.processing.get() {
            note = "Processing capture…".into();
        } else if current == PHOTO {
            labels = &["Single", "Burst 3", "Burst 10"];
            chosen = [1, 3, 10].iter().position(|v| *v == self.studio.burst.value());
        } else if current == PORTRAIT {
            labels = &["Natural", "Soft blur", "Strong blur"];
            chosen = [0, 35, 70].iter().position(|v| *v == self.studio.blur.value());
        } else if current == VIDEO {
            if self.mics_selected() {
                labels = &["Sound on", "Muted"];
                chosen = Some(usize::from(self.studio.mute.button.is_active()));
            } else {
                note = "No microphone".into();
            }
        } else if current == DOCUMENT {
            note = match pages {
                0 => "Fit the whole page in the frame".into(),
                1 => "1 page(s) ready".into(),
                n => format!("{n} page(s) ready"),
            };
        } else if current == BARCODE {
            note = "Point the camera at a code".into();
        }
        self.quietly(|| {
            for (i, (button, face)) in ui.segments.iter().enumerate() {
                button.set_visible(i < labels.len());
                if let Some(text) = labels.get(i) {
                    face.label.set_text(text);
                }
                button.set_active(chosen == Some(i));
            }
        });
        ui.mode_note.set_text(&note);
        ui.mode_note.set_visible(!note.is_empty());

        ui.shutter.button.set_visible(current != BARCODE);
        let busy = video_busy || self.processing.get() || timing;
        ui.switch_mode.set_visible(!busy && (current == PHOTO || current == VIDEO));
        ui.switch_camera.set_visible(devices > 1 && !busy);
        let document = current == DOCUMENT && pages > 0;
        let code = current == BARCODE && self.studio.history_list.selected_row().is_some();
        ui.context.set_visible(document || code);
        ui.context_face.set_text(if document { "Export PDF" } else { "Copy result" });
        if let Some(icon) = &ui.context_face.icon {
            icon.set(if document { "scanner" } else { "copy" });
        }

        let mut facts: Vec<String> = Vec::new();
        if live {
            if let Some((w, h)) = size {
                facts.push(format!("{w} × {h}"));
            }
            let fps = self.frame_rate();
            if fps > 0.0 {
                facts.push(format!("{fps} fps"));
            }
        }
        let free = self.free_space.borrow();
        if !free.is_empty() && !ui.storage_card.get_visible() {
            facts.push(free.clone()); // else the sidebar shows it
        }
        if live {
            facts.insert(0, "● LIVE".into());
        }
        ui.chip.set_text(&facts.join("  ·  "));
        ui.chip.set_visible(!facts.is_empty());
    }

    pub fn view_toggled(self: &Rc<Self>) {
        let s = &self.studio;
        {
            let mut scene = self.ui.view.scene.borrow_mut();
            scene.grid = s.grid.button.is_active();
            scene.mirror = s.mirror.button.is_active();
            scene.fill = s.fill.button.is_active();
            scene.framing = s.framing.button.is_active();
            if !s.histogram.button.is_active() {
                scene.histogram.clear();
                self.revision.set(self.revision.get() + 1);
            }
        }
        self.prefs.set("grid", s.grid.button.is_active());
        self.prefs.set("mirror", s.mirror.button.is_active());
        self.prefs.set("fillPreview", s.fill.button.is_active());
        self.prefs.set("framingGuides", s.framing.button.is_active());
        self.ui.view.area.queue_draw();
        self.update_quick_controls();
    }
}

impl App {
    /// Repaint everything that does not follow the stylesheet by itself.
    pub fn theme_changed(&self) {
        crate::widgets::paint_mark(&self.ui.mark, 34);
        self.prefs_ui.theme_name.set_text(&crate::theme::current(|t| t.name.clone()));
    }
}
