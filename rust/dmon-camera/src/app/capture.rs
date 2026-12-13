//! Taking pictures and video, live analysis, and scanned documents.
use super::*;
use crate::camera::Recording;
use crate::imaging::{self, Adjustments};
use crate::system::{self, Pulse, which};
use crate::widgets::{self, Choice, Dialog, column, label, named, row, toggle};
use crate::gallery::Picture;
use std::path::{Path, PathBuf};
use std::process::Command;

struct Portrait {
    blur: i32,
    foreground: i32,
    background: Option<Image>,
}

/// Turn a scanned page upright when Tesseract is confident about it.
fn auto_orient(image: Image) -> Image {
    let Some(tesseract) = which("tesseract") else { return image };
    let Some((folder, file)) = staged_page(&image) else { return image };
    let output = system::output(Command::new(tesseract).arg(&file).args(["stdout", "-l", "osd", "--psm", "0"]), Duration::from_secs(12));
    let _ = std::fs::remove_dir_all(folder);
    let text = output.map(|o| String::from_utf8_lossy(&o).into_owned()).unwrap_or_default();
    let value = |key: &str| text.lines().find_map(|l| l.strip_prefix(key)?.trim().parse::<f64>().ok());
    match (value("Rotate:"), value("Orientation confidence:")) {
        (Some(turn), Some(confidence)) if confidence >= 5.0 => image.rotated(turn as i32),
        _ => image,
    }
}

/// A private folder holding one page for a local tool to read.
fn staged_page(image: &Image) -> Option<(PathBuf, PathBuf)> {
    use std::os::unix::fs::DirBuilderExt;
    let folder = std::env::temp_dir().join(format!("dmon-camera-{}", imaging::random_hex(8)));
    std::fs::DirBuilder::new().mode(0o700).create(&folder).ok()?;
    let file = folder.join("page.png");
    if imaging::save(image, &file, 90).is_err() {
        let _ = std::fs::remove_dir_all(folder);
        return None;
    }
    Some((folder, file))
}

impl App {
    pub fn stop_timer(&self) {
        if let Some(source) = self.timer.borrow_mut().take() {
            source.remove();
        }
    }

    pub fn capture(self: &Rc<Self>) {
        if self.camera.borrow().recording() {
            self.camera.borrow_mut().stop_recording();
            self.update_state();
            return;
        }
        if !self.ready() || self.camera.borrow().video_busy() || self.processing.get() {
            return;
        }
        if self.timer.borrow().is_some() {
            self.stop_timer();
            self.burst_left.set(0);
            self.status("Timer cancelled", false);
            self.update_state();
            return;
        }
        let current = self.current.get();
        if current == VIDEO {
            self.record();
            return;
        }
        if current > DOCUMENT {
            return;
        }
        self.burst_left.set(if current == DOCUMENT { 1 } else { self.studio.burst.value() });
        self.countdown.set(if current == DOCUMENT { 0 } else { [0, 3, 5, 10][self.studio.timer.index().min(3)] });
        if self.countdown.get() == 0 {
            self.snap();
        } else {
            self.status(&format!("Capturing in {} s", self.countdown.get()), false);
            let app = self.clone();
            let source = glib::timeout_add_local(Duration::from_secs(1), move || {
                app.countdown.set(app.countdown.get() - 1);
                if app.countdown.get() > 0 {
                    app.status(&format!("Capturing in {} s", app.countdown.get()), false);
                    app.update_state();
                    return glib::ControlFlow::Continue;
                }
                app.timer.replace(None);
                app.status("", false);
                app.snap();
                app.update_state();
                glib::ControlFlow::Break
            });
            self.timer.replace(Some(source));
        }
        self.update_state();
    }

    fn record(self: &Rc<Self>) {
        let encoding = self.usable.borrow().get(self.studio.encoders.index()).cloned();
        let Some(encoding) = encoding else { return self.status("No suitable video encoder found.", true) };
        let microphone = self
            .studio
            .mics
            .index()
            .checked_sub(1)
            .and_then(|i| self.microphones.borrow().get(i).map(|m| m.0.clone()));
        let Some(target) = self.new_path(VIDEO, encoding.suffix) else {
            return self.status("Video destination is unavailable or low on space.", true);
        };
        let options = Recording {
            target,
            encoding,
            microphone,
            muted: self.studio.mute.button.is_active(),
            quality: self.studio.quality.index(),
            kilobits: self.studio.bitrate.value() as i64,
            fps: self.frame_rate(),
            hardware: self.prefs.flag("hardwareEncoding", true),
        };
        let result = self.camera.borrow_mut().record(options);
        if let Err(error) = result {
            self.status(&error, true);
        }
        self.update_state();
    }

    pub fn snap(self: &Rc<Self>) {
        let frame = self.camera.borrow().frame.clone();
        let Some(frame) = frame else { return };
        if self.camera.borrow().video_busy() || self.burst_left.get() <= 0 {
            return;
        }
        self.burst_left.set(self.burst_left.get() - 1);
        self.ui.shutter.animate_capture();
        self.ui.view.flash.play(&self.ui.view.area, 175);
        let current = self.current.get();
        if current == DOCUMENT {
            self.find_page(frame);
            return;
        }
        let extension = match self.studio.format.index() {
            1 => "png",
            2 => "webp",
            _ => "jpg",
        };
        let Some(target) = self.new_path(PHOTO, extension) else {
            self.burst_left.set(0);
            return self.status("The photo folder is unavailable.", true);
        };
        let s = &self.studio;
        let filter = self.filter.get();
        let options = Adjustments {
            aspect: self.ui.view.scene.borrow().aspect,
            mirror: self.prefs.flag("saveMirror", false),
            brightness: s.brightness.value(),
            contrast: s.contrast.value(),
            saturation: s.saturation.value(),
            intensity: s.intensity.value(),
            zoom: s.zoom.value(),
            filter: if filter > 0 { inspector::FILTERS[filter].to_string() } else { String::new() },
            ..Default::default()
        };
        let portrait = (current == PORTRAIT).then(|| Portrait {
            blur: s.blur.value(),
            foreground: s.foreground.value(),
            background: self.background.borrow().clone(),
        });
        let quality = s.jpeg_quality.value() as u8;
        let pulse = Pulse::new("Processing photo");
        self.processing.set(true);
        self.update_state();
        let app = self.clone();
        let output = target.clone();
        widgets::background(
            move || {
                let mut picture = imaging::adjust(&frame, &options);
                let mut compare = None;
                let mut fallback = false;
                if let Some(p) = portrait {
                    let before = picture.fitted(500, 380);
                    if p.blur != 0 || p.foreground != 0 || p.background.is_some() {
                        match imaging::portrait(&picture, p.blur, p.foreground, p.background.as_ref()) {
                            Some(result) => picture = result,
                            None => fallback = true,
                        }
                    }
                    compare = Some((before, picture.fitted(500, 380)));
                }
                (imaging::save(&picture, &output, quality), compare, fallback)
            },
            move |(saved, compare, fallback)| {
                app.processing.set(false);
                match saved {
                    Ok(()) => {
                        pulse.finish(true, "");
                        app.added(&target);
                        if let Some(compare) = compare {
                            app.comparison.replace(Some(compare));
                            app.studio.compare.set_sensitive(true);
                            if fallback {
                                app.status("Saved standard photo. The subject could not be segmented reliably.", false);
                            }
                        }
                    }
                    Err(error) => {
                        pulse.finish(false, &error);
                        app.burst_left.set(0);
                        app.status(&error, true);
                    }
                }
                app.update_state();
            },
        );
    }

    fn find_page(self: &Rc<Self>, frame: std::sync::Arc<Image>) {
        let pulse = Pulse::new("Detecting document");
        self.processing.set(true);
        self.update_state();
        let app = self.clone();
        let picture = frame.clone();
        widgets::background(
            move || imaging::find_document(&picture),
            move |detected| {
                pulse.finish(true, if detected.is_none() { "Adjust document corners" } else { "Document detected" });
                app.document(&frame, detected);
                app.processing.set(false);
                app.update_state();
            },
        );
    }

    /// Let the user correct the page's corners before it is flattened.
    fn document(self: &Rc<Self>, image: &std::sync::Arc<Image>, detected: Option<[Point; 4]>) {
        let dialog = Dialog::new(&self.ui.window, "Adjust corners", "Drag the four points to the edges of the page.");
        let layout = row(12);
        dialog.body.pack_start(&layout, true, true, 0);
        let points = Rc::new(Cell::new(detected.unwrap_or([(0.05, 0.05), (0.95, 0.05), (0.95, 0.95), (0.05, 0.95)])));
        let editor = gtk::DrawingArea::new();
        editor.set_size_request(440, 320);
        editor.set_can_focus(true);
        named(&editor, "Document corners. Press Tab to reach the numerical corner controls.");
        layout.pack_start(&editor, true, true, 0);
        let surface = image.surface().ok();
        let (iw, ih) = (image.width as f64, image.height as f64);
        let fit = move |area: &gtk::DrawingArea| {
            let (w, h) = (area.allocated_width() as f64, area.allocated_height() as f64);
            let scale = ((w - 12.0) / iw).min((h - 12.0) / ih);
            ((w - iw * scale) / 2.0, (h - ih * scale) / 2.0, scale)
        };
        let p = points.clone();
        editor.connect_draw(move |area, cr| {
            let (x, y, scale) = fit(area);
            if let Some(surface) = &surface {
                let _ = cr.save();
                cr.translate(x, y);
                cr.scale(scale, scale);
                let _ = cr.set_source_surface(surface, 0.0, 0.0);
                let _ = cr.paint();
                let _ = cr.restore();
            }
            let at: Vec<(f64, f64)> = p.get().iter().map(|c| (x + c.0 * iw * scale, y + c.1 * ih * scale)).collect();
            crate::theme::set(cr, "accent", 1.0);
            cr.set_line_width(2.0);
            for (i, c) in at.iter().enumerate() {
                if i == 0 { cr.move_to(c.0, c.1) } else { cr.line_to(c.0, c.1) }
            }
            cr.close_path();
            let _ = cr.stroke();
            for c in at {
                cr.new_sub_path();
                cr.arc(c.0, c.1, 6.0, 0.0, 2.0 * std::f64::consts::PI);
            }
            let _ = cr.fill();
            glib::Propagation::Stop
        });

        let form = column(6);
        layout.pack_start(&form, false, false, 0);
        let field = |title: &str, control: &gtk::Widget| {
            let line = row(8);
            let name = label(title, "");
            name.set_size_request(130, -1);
            line.pack_start(&name, false, false, 0);
            line.pack_start(control, true, true, 0);
            form.pack_start(&line, false, false, 0);
        };
        let mut axes = Vec::new();
        for i in 0..8 {
            let value = points.get()[i / 2];
            let value = if i % 2 == 1 { value.1 } else { value.0 };
            let axis = crate::widgets::Number::new(
                &format!("Corner {} {}", i / 2 + 1, if i % 2 == 1 { "Y" } else { "X" }),
                0, 100, (value * 100.0).round() as i32, 1, None,
            );
            field(&format!("Corner {} {} (%)", i / 2 + 1, if i % 2 == 1 { "Y" } else { "X" }), axis.widget().upcast_ref());
            let (p, area) = (points.clone(), editor.clone());
            axis.connect(move |value| {
                let mut all = p.get();
                let point = &mut all[i / 2];
                *(if i % 2 == 1 { &mut point.1 } else { &mut point.0 }) = value as f64 / 100.0;
                p.set(all);
                area.queue_draw();
            });
            axes.push(axis);
        }
        let axes = Rc::new(axes);
        let drag: Rc<Cell<Option<usize>>> = Default::default();
        editor.add_events(
            gtk::gdk::EventMask::BUTTON_PRESS_MASK | gtk::gdk::EventMask::BUTTON_RELEASE_MASK | gtk::gdk::EventMask::BUTTON1_MOTION_MASK,
        );
        let (p, d) = (points.clone(), drag.clone());
        editor.connect_button_press_event(move |area, event| {
            let (x, y, scale) = fit(area);
            let (mx, my) = event.position();
            let near = p
                .get()
                .iter()
                .enumerate()
                .map(|(i, c)| (i, (x + c.0 * iw * scale - mx).hypot(y + c.1 * ih * scale - my)))
                .filter(|c| c.1 < 30.0)
                .min_by(|a, b| a.1.total_cmp(&b.1));
            d.set(near.map(|c| c.0));
            glib::Propagation::Stop
        });
        let (p, d, a) = (points.clone(), drag.clone(), axes.clone());
        editor.connect_motion_notify_event(move |area, event| {
            if let Some(i) = d.get() {
                let (x, y, scale) = fit(area);
                let (mx, my) = event.position();
                let mut all = p.get();
                all[i] = (((mx - x) / (iw * scale)).clamp(0.0, 1.0), ((my - y) / (ih * scale)).clamp(0.0, 1.0));
                p.set(all);
                a[i * 2].set_silent((all[i].0 * 100.0).round() as i32);
                a[i * 2 + 1].set_silent((all[i].1 * 100.0).round() as i32);
                area.queue_draw();
            }
            glib::Propagation::Stop
        });
        editor.connect_button_release_event(move |_, _| {
            drag.set(None);
            glib::Propagation::Stop
        });

        let style = Choice::new("Rendering", &["Colour", "Grayscale", "High contrast"]);
        field("Rendering", style.widget.upcast_ref());
        let turn = Choice::new("Rotation", &["0°", "90°", "180°", "270°"]);
        field("Rotation", turn.widget.upcast_ref());
        let (orient, _) = toggle("Auto-orient text page", None, "", false);
        if which("tesseract").is_some() {
            form.pack_start(&orient, false, false, 0);
        }
        let t = turn.widget.clone();
        orient.connect_toggled(move |b| t.set_sensitive(!b.is_active()));
        let cancel = dialog.action("Cancel", None, "quiet");
        let accept = dialog.action("Add page", Some("check"), "primary");
        dialog.rejects(&cancel);
        dialog.accepts(&accept);
        if !dialog.run() {
            return;
        }
        let pulse = Pulse::new("Correcting document perspective");
        let app = self.clone();
        let image = image.clone();
        let (corners, render, angle, upright) = (points.get(), style.index(), turn.index() as i32 * 90, orient.is_active());
        widgets::background(
            move || imaging::scan(&image, &corners, render, angle).map(|page| if upright { auto_orient(page) } else { page }),
            move |page| match page {
                Some(page) => {
                    pulse.finish(true, "");
                    app.pages_scanned.borrow_mut().push(page);
                    let last = app.pages_scanned.borrow().len() - 1;
                    app.fill_pages(Some(last));
                    app.status("Document page added", false);
                    app.update_context();
                }
                None => {
                    pulse.finish(false, "");
                    app.status("The selected corners do not form a document.", true);
                }
            },
        );
    }

    pub fn fill_pages(&self, select: Option<usize>) {
        let list = &self.studio.page_list;
        for child in list.children() {
            // SAFETY: the list owns its rows.
            unsafe { child.destroy() };
        }
        for (i, page) in self.pages_scanned.borrow().iter().enumerate() {
            let line = row(8);
            line.pack_start(&gtk::Image::from_pixbuf(Some(&crate::gallery::pixbuf(&page.fitted(68, 56)))), false, false, 0);
            line.pack_start(&label(&format!("Page {}", i + 1), ""), false, false, 0);
            list.add(&line);
        }
        list.show_all();
        if let Some(row) = select.and_then(|i| list.row_at_index(i as i32)) {
            list.select_row(Some(&row));
        }
    }

    pub fn page_row(&self) -> Option<usize> {
        self.studio.page_list.selected_row().map(|r| r.index() as usize)
    }

    pub fn move_page(&self, delta: isize) {
        let Some(from) = self.page_row() else { return };
        let Some(to) = from.checked_add_signed(delta).filter(|t| *t < self.pages_scanned.borrow().len()) else { return };
        self.pages_scanned.borrow_mut().swap(from, to);
        self.fill_pages(Some(to));
    }

    pub fn remove_page(&self) {
        let Some(row) = self.page_row() else { return };
        if row >= self.pages_scanned.borrow().len() {
            return;
        }
        self.pages_scanned.borrow_mut().remove(row);
        let left = self.pages_scanned.borrow().len();
        self.fill_pages((left > 0).then(|| row.min(left.saturating_sub(1))));
        self.update_context();
    }

    pub fn export_pages(self: &Rc<Self>, pdf: bool) {
        let row = self.page_row();
        if self.pages_scanned.borrow().is_empty() || (!pdf && row.is_none()) {
            return self.status("Add a document page first.", true);
        }
        let extension = if pdf { "pdf" } else { "png" };
        let start = self.new_path(DOCUMENT, extension).unwrap_or_else(|| self.directory(DOCUMENT));
        let filter: (&str, &[&str]) = if pdf { ("PDF", &["*.pdf"]) } else { ("PNG or JPEG", &["*.png", "*.jpg", "*.jpeg"]) };
        let Some(target) = widgets::choose(&self.ui.window, "Export document", gtk::FileChooserAction::Save, &start, Some(filter)) else {
            return;
        };
        if target.exists() {
            return self.status("Choose a new filename to preserve existing files.", true);
        }
        let pulse = Pulse::new(if pdf { "Generating PDF" } else { "Exporting document page" });
        let pages = self.pages_scanned.borrow().clone();
        let app = self.clone();
        let output = target.clone();
        widgets::background(
            move || match row {
                Some(row) if !pdf => imaging::save(&pages[row], &output, 95),
                _ => imaging::save_pdf(&pages, &output),
            },
            move |result| match result {
                Ok(()) => {
                    pulse.finish(true, "");
                    app.added(&target);
                }
                Err(error) => {
                    pulse.finish(false, &error);
                    app.status(&error, true);
                }
            },
        );
    }

    pub fn recognize_page(self: &Rc<Self>) {
        let page = self.page_row().and_then(|r| self.pages_scanned.borrow().get(r).cloned());
        let Some(page) = page else { return self.status("Select a document page first.", true) };
        let pulse = Pulse::new("Recognizing document text");
        let app = self.clone();
        widgets::background(
            move || -> Result<String, String> {
                let tesseract = which("tesseract").ok_or("Local OCR failed. Check that Tesseract has a language pack installed.")?;
                let (folder, file) = staged_page(&page).ok_or("Could not stage the document for local OCR.")?;
                let output = system::output(Command::new(tesseract).arg(&file).arg("stdout"), Duration::from_secs(45));
                let _ = std::fs::remove_dir_all(folder);
                let output = output.ok_or("Local OCR failed. Check that Tesseract has a language pack installed.")?;
                let text = String::from_utf8_lossy(&output).trim().to_string();
                if text.is_empty() { Err("No text recognized on this page.".into()) } else { Ok(text) }
            },
            move |result| {
                let text = match result {
                    Ok(text) => text,
                    Err(error) => {
                        pulse.finish(false, &error);
                        return app.status(&error, true);
                    }
                };
                pulse.finish(true, "");
                let dialog = Dialog::new(&app.ui.window, "Recognized text", "Read on this computer.");
                let view = gtk::TextView::new();
                view.set_wrap_mode(gtk::WrapMode::WordChar);
                named(&view, "Recognized text");
                view.buffer().expect("text buffer").set_text(&text);
                let scroll = gtk::ScrolledWindow::new(None::<&gtk::Adjustment>, None::<&gtk::Adjustment>);
                widgets::class(&scroll, "well");
                scroll.add(&view);
                dialog.body.pack_start(&scroll, true, true, 0);
                let copy = dialog.action("Copy text", Some("copy"), "primary");
                copy.connect_clicked(move |_| {
                    if let Some(buffer) = view.buffer() {
                        let (start, end) = buffer.bounds();
                        let text = buffer.text(&start, &end, false).unwrap_or_default();
                        gtk::Clipboard::get(&gtk::gdk::SELECTION_CLIPBOARD).set_text(&text);
                    }
                });
                dialog.window.set_default_size(580, 420);
                dialog.run();
            },
        );
    }

    pub fn compare_portrait(self: &Rc<Self>) {
        let Some((before, after)) = self.comparison.borrow().clone() else { return };
        let dialog = Dialog::new(&self.ui.window, "Compare portrait", "");
        let preview = Picture::new(500, 380);
        preview.set(Some(&after));
        dialog.body.pack_start(&preview.area, true, true, 0);
        let (show, face) = toggle("Show before effects", Some(("reset", 18)), "quiet", false);
        dialog.actions.pack_start(&show, false, false, 0);
        show.connect_toggled(move |button| {
            preview.set(Some(if button.is_active() { &before } else { &after }));
            face.set_text(if button.is_active() { "Show after effects" } else { "Show before effects" });
        });
        dialog.run();
    }

    pub fn choose_background(self: &Rc<Self>) {
        let start = crate::gallery::user_dir("XDG_PICTURES_DIR", "Pictures");
        let filter: (&str, &[&str]) = ("Images", &["*.jpg", "*.jpeg", "*.png", "*.webp"]);
        let Some(source) = widgets::choose(&self.ui.window, "Choose a local background", gtk::FileChooserAction::Open, &start, Some(filter))
        else {
            return;
        };
        match Image::load(&source) {
            Ok(image) => {
                let image = if image.width > 2400 || image.height > 2400 { image.fitted(2400, 2400) } else { image };
                self.background.replace(Some(image));
                self.status("Portrait background selected", false);
            }
            Err(error) => self.status(&error, true),
        }
    }

    pub fn added(self: &Rc<Self>, path: &Path) {
        if self.burst_left.get() > 0 && !self.closing.get() {
            let app = self.clone();
            glib::timeout_add_local_once(Duration::from_millis(150), move || app.snap());
            return;
        }
        let current = self.current.get();
        self.fly.set(current <= DOCUMENT);
        self.gallery.refresh();
        let message = format!("Saved {}", crate::gallery::name(path));
        self.status(&message, false);
        let app = self.clone();
        let shown = message.clone();
        glib::timeout_add_local_once(Duration::from_secs(3), move || {
            if app.ui.notice.text() == shown {
                app.status("", false);
            }
        });
        if self.prefs.flag("notifications", true)
            && (path.extension().is_some_and(|e| e == "pdf") || current == VIDEO || !self.ui.window.is_active())
        {
            system::notify(&message);
        }
    }

    /// Look at a live frame for a page, a code or its brightness, a few times a second.
    pub fn analyse(self: &Rc<Self>, frame: std::sync::Arc<Image>) {
        let current = self.current.get();
        let (scan, codes) = (current == DOCUMENT, current == BARCODE);
        let measure = self.studio.histogram.button.is_active();
        if (!scan && !codes && !measure)
            || self.analyzing.get()
            || self.analysed.get().elapsed() < Duration::from_millis(350)
            || self.minimized.get()
        {
            return;
        }
        self.analyzing.set(true);
        self.analysed.set(Instant::now());
        let revision = self.revision.get();
        let app = self.clone();
        widgets::background(
            move || {
                let corners = scan.then(|| imaging::find_document(&frame)).flatten();
                let decoded = if codes { imaging::decode(&frame) } else { Vec::new() };
                let mut luminance = Vec::new();
                if measure {
                    luminance.resize(32, 0u32);
                    for value in frame.fitted(160, 100).gray() {
                        luminance[value as usize / 8] += 1;
                    }
                }
                (corners, decoded, luminance)
            },
            move |(corners, decoded, luminance)| {
                app.analyzing.set(false);
                if revision != app.revision.get() || !app.ready() {
                    return;
                }
                {
                    let mut scene = app.ui.view.scene.borrow_mut();
                    scene.histogram = luminance;
                    if scan {
                        scene.corners = corners;
                    }
                }
                app.ui.view.area.queue_draw();
                for code in decoded {
                    app.add_code(code);
                }
            },
        );
    }

    fn add_code(self: &Rc<Self>, code: String) {
        let code: String = code.chars().take(65536).collect();
        if self.codes.borrow().contains(&code) {
            return;
        }
        {
            let mut codes = self.codes.borrow_mut();
            codes.insert(0, code);
            codes.truncate(100);
        }
        self.fill_history(Some(0));
        self.status("Code detected", false);
    }

    pub fn fill_history(self: &Rc<Self>, select: Option<usize>) {
        let list = &self.studio.history_list;
        for child in list.children() {
            // SAFETY: the list owns its rows.
            unsafe { child.destroy() };
        }
        for code in self.codes.borrow().iter() {
            let line = label(code.lines().next().unwrap_or(""), "");
            line.set_ellipsize(gtk::pango::EllipsizeMode::End);
            line.set_max_width_chars(20);
            list.add(&line);
        }
        list.show_all();
        if let Some(row) = select.and_then(|i| list.row_at_index(i as i32)) {
            list.select_row(Some(&row));
        }
        self.history_selected();
    }

    pub fn selected_code(&self) -> Option<(usize, String)> {
        let row = self.studio.history_list.selected_row()?.index() as usize;
        Some((row, self.codes.borrow().get(row)?.clone()))
    }

    /// A web address safe to offer: http or https, a host, and no user name in it.
    pub fn selected_link(&self) -> Option<String> {
        let (_, code) = self.selected_code()?;
        let rest = code.strip_prefix("https://").or_else(|| code.strip_prefix("http://"))?;
        let host = rest.split(['/', '?', '#']).next()?;
        (!host.is_empty() && !host.contains('@') && !code.chars().any(|c| c.is_whitespace() || c.is_control())).then_some(code)
    }

    pub fn history_selected(self: &Rc<Self>) {
        if let Some(buffer) = self.studio.decoded.buffer() {
            buffer.set_text(&self.selected_code().map(|c| c.1).unwrap_or_default());
        }
        self.studio.open_link.set_sensitive(self.selected_link().is_some());
        self.update_context();
    }

    pub fn open_link(self: &Rc<Self>) {
        let Some(url) = self.selected_link() else { return };
        if widgets::ask_confirm(&self.ui.window, "Open scanned link?", &url, "Open link", false) {
            let _ = gtk::gio::AppInfo::launch_default_for_uri(&url, gtk::gio::AppLaunchContext::NONE);
        }
    }

    pub fn copy_result(self: &Rc<Self>) {
        if let Some((_, code)) = self.selected_code() {
            gtk::Clipboard::get(&gtk::gdk::SELECTION_CLIPBOARD).set_text(&code);
            self.status("Result copied", false);
        }
    }

    pub fn gallery_refreshed(self: &Rc<Self>) {
        if let Some(picture) = self.gallery.latest_picture() {
            // fill the button with a rounded crop, whatever the capture's aspect
            let thumb = rounded_thumb(&picture);
            self.ui.latest_picture.set_from_surface(thumb.as_deref());
            if self.fly.replace(false) {
                if let Some(thumb) = thumb {
                    self.fly_to_gallery(thumb);
                }
            }
        }
        self.fly.set(false);
        self.apply_layout();
        self.refresh_filters();
    }

    fn fly_to_gallery(self: &Rc<Self>, picture: gtk::cairo::ImageSurface) {
        let duration = crate::theme::animation(380);
        if duration == 0 || !self.ui.window.is_visible() || self.current.get() > BARCODE {
            return;
        }
        let Some(overlay) = self.ui.window.child().and_then(|p| p.downcast::<gtk::Overlay>().ok()) else { return };
        let origin = self.ui.stage.translate_coordinates(&self.ui.window, self.ui.stage.allocated_width() / 2, self.ui.stage.allocated_height() / 2);
        let target = self.ui.latest.translate_coordinates(&self.ui.window, 2, 2);
        let (Some(origin), Some(target)) = (origin, target) else { return };
        let ghost = gtk::DrawingArea::new();
        overlay.add_overlay(&ghost);
        overlay.set_overlay_pass_through(&ghost, true);
        let start = Instant::now();
        let from = (origin.0 as f64 - 110.0, origin.1 as f64 - 110.0, 220.0);
        let to = (target.0 as f64, target.1 as f64, 54.0);
        ghost.connect_draw(move |_, cr| {
            let t = (start.elapsed().as_millis() as f64 / duration as f64).min(1.0);
            let t = if t < 0.5 { 4.0 * t * t * t } else { 1.0 - (-2.0 * t + 2.0).powi(3) / 2.0 };
            let mix = |a: f64, b: f64| a + (b - a) * t;
            let size = mix(from.2, to.2);
            cr.translate(mix(from.0, to.0), mix(from.1, to.1));
            cr.scale(size / picture.width() as f64, size / picture.height() as f64);
            let _ = cr.set_source_surface(&picture, 0.0, 0.0);
            let _ = cr.paint();
            glib::Propagation::Stop
        });
        ghost.show();
        ghost.add_tick_callback(move |ghost, _| {
            ghost.queue_draw();
            if start.elapsed().as_millis() < duration as u128 {
                return glib::ControlFlow::Continue;
            }
            // SAFETY: the ghost was only ever held by the overlay.
            unsafe { ghost.destroy() };
            glib::ControlFlow::Break
        });
    }
}

fn rounded_thumb(picture: &Image) -> Option<gtk::cairo::ImageSurface> {
    let square = picture.covering(54, 54).surface().ok()?;
    let out = gtk::cairo::ImageSurface::create(gtk::cairo::Format::ARgb32, 54, 54).ok()?;
    let cr = gtk::cairo::Context::new(&out).ok()?;
    widgets::rounded(&cr, 0.0, 0.0, 54.0, 54.0, 12.0);
    cr.clip();
    cr.set_source_surface(&square, 0.0, 0.0).ok()?;
    cr.paint().ok()?;
    drop(cr);
    Some(out)
}
