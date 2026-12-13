//! The studio inspector beside (or over) the viewfinder.
use super::*;
use crate::imaging::{self, Adjustments};
use crate::v4l2;
use crate::widgets::{button, caption, class, column, icon_button, label, named, row, toggle};

fn section(into: &gtk::Box, title: &str) -> gtk::Box {
    let section = column(8);
    class(&section, "section");
    section.pack_start(&caption(title), false, false, 0);
    into.pack_start(&section, false, false, 0);
    section
}

/// A labelled field, with the label beside it or above it.
fn field(into: &gtk::Box, title: &str, control: &impl IsA<gtk::Widget>, above: bool) -> gtk::Box {
    let line = if above { column(3) } else { row(8) };
    let name = label(title, "");
    name.set_line_wrap(true);
    name.set_max_width_chars(14);
    if above {
        line.pack_start(&name, false, false, 0);
        line.pack_start(control, false, false, 0);
    } else {
        name.set_size_request(96, -1);
        line.pack_start(&name, false, false, 0);
        line.pack_start(control, true, true, 0);
    }
    into.pack_start(&line, false, false, 0);
    line
}

/// Let a part of the inspector be shown and hidden on its own.
fn optional(widget: &impl IsA<gtk::Widget>) {
    widget.show_all();
    widget.set_no_show_all(true);
}

fn tile(title: &str, icon: &'static str) -> Toggle {
    let (button, face) = toggle(title, Some((icon, 17)), "tile", false);
    button.set_focus_on_click(false);
    Toggle { button, face }
}

fn list(name: &str, height: i32) -> (gtk::ScrolledWindow, gtk::ListBox) {
    let list = gtk::ListBox::new();
    named(&list, name);
    let scroll = gtk::ScrolledWindow::new(None::<&gtk::Adjustment>, None::<&gtk::Adjustment>);
    class(&scroll, "well");
    scroll.set_policy(gtk::PolicyType::Never, gtk::PolicyType::Automatic);
    scroll.set_size_request(-1, height);
    scroll.add(&list);
    (scroll, list)
}

pub fn build(_ui: &Ui, prefs: &Rc<Settings>) -> Studio {
    let panel = column(8);
    class(&panel, "studio");
    named(&panel, "captureControlsPanel");
    let top = row(8);
    top.set_margin_start(16);
    top.set_margin_end(8);
    top.set_margin_top(12);
    top.pack_start(&label("Studio", "title"), true, true, 0);
    let (close, _) = icon_button("Close controls", "close", "quiet");
    top.pack_start(&close, false, false, 0);
    panel.pack_start(&top, false, false, 0);
    let scroll = gtk::ScrolledWindow::new(None::<&gtk::Adjustment>, None::<&gtk::Adjustment>);
    scroll.set_policy(gtk::PolicyType::Never, gtk::PolicyType::Automatic);
    scroll.set_margin_bottom(12);
    let content = column(10);
    content.set_margin_start(11);
    content.set_margin_end(15);
    content.set_margin_bottom(4);
    scroll.add(&content);
    panel.pack_start(&scroll, true, true, 0);

    // camera
    let camera = section(&content, "Camera");
    let connection = label("", "privacy");
    camera.pack_start(&connection, false, false, 0);
    let devices = Choice::new("Device", &[]);
    field(&camera, "Device", &devices.widget, true);
    let formats = Choice::new("Resolution", &[]);
    field(&camera, "Resolution", &formats.widget, true);
    let rates = Choice::new("Frame rate cap", &[]);
    let rate_row = field(&camera, "Frame rate cap", &rates.widget, true);
    optional(&rate_row);

    let mode_section = section(&content, "Capture");
    let mode_heading = mode_section.children()[0].clone().downcast::<gtk::Label>().expect("caption");

    // filters
    let filter_section = section(&content, "Filters");
    let grid_box = gtk::Grid::new();
    grid_box.set_row_spacing(6);
    grid_box.set_column_spacing(6);
    grid_box.set_column_homogeneous(true);
    filter_section.pack_start(&grid_box, false, false, 0);
    let mut filter_tiles = Vec::new();
    for (i, title) in ["Original", "Auto", "Low light", "Denoise", "Sharpen", "Warm", "Mono"].into_iter().enumerate() {
        let button = gtk::ToggleButton::new();
        class(&button, "filter");
        button.set_focus_on_click(false);
        button.set_tooltip_text(Some(FILTERS[i]));
        named(&button, FILTERS[i]);
        let inside = column(3);
        let picture = gtk::Image::new();
        picture.set_size_request(68, 46);
        inside.pack_start(&picture, false, false, 0);
        inside.pack_start(&gtk::Label::new(Some(title)), false, false, 0);
        button.add(&inside);
        grid_box.attach(&button, i as i32 % 3, i as i32 / 3, 1, 1);
        filter_tiles.push((button, picture));
    }
    optional(&filter_section);

    // adjustments
    let adjust_section = section(&content, "Adjustments");
    let hardware = column(8);
    adjust_section.pack_start(&hardware, false, false, 0);
    let mut numbers = Vec::new();
    for (title, low, high, value, step, special) in [
        ("Manual focus (%)", 0, 100, 50, 1, None),
        ("Exposure EV × 10", -30, 30, 0, 1, None),
        ("White balance (K)", 0, 10000, 0, 100, Some("Auto")),
        ("Camera zoom (%)", 100, 400, 100, 1, None),
    ] {
        let number = Number::new(title, low, high, value, step, special);
        let line = field(&hardware, title, number.widget(), false);
        optional(&line);
        line.hide();
        numbers.push((line, number));
    }
    let mut camera_sliders = Vec::new();
    for (title, id) in [("Camera brightness", v4l2::BRIGHTNESS), ("Camera contrast", v4l2::CONTRAST), ("Camera saturation", v4l2::SATURATION)] {
        let slider = Slider::new(title, 0, 100, 0);
        let line = field(&hardware, title, &slider.root, true);
        optional(&line);
        line.hide();
        camera_sliders.push((line, slider, id));
    }
    let software = column(6);
    adjust_section.pack_start(&software, false, false, 0);
    let slider = |title: &str, low, high, value| {
        let slider = Slider::new(title, low, high, value);
        field(&software, title, &slider.root, true);
        slider
    };
    let zoom = slider("Digital zoom (%)", 100, 300, 100);
    let brightness = slider("Brightness", -100, 100, 0);
    let contrast = slider("Contrast", -100, 100, 0);
    let saturation = slider("Saturation", -100, 100, 0);
    let intensity = slider("Intensity (%)", 0, 100, 100);
    optional(&software);
    optional(&adjust_section);

    // view
    let advanced_section = section(&content, "View");
    let disclosure = gtk::ToggleButton::with_label("Advanced");
    class(&disclosure, "disclosure");
    disclosure.set_halign(gtk::Align::Start);
    advanced_section.pack_start(&disclosure, false, false, 0);
    let tiles = gtk::Grid::new();
    tiles.set_row_spacing(6);
    tiles.set_column_spacing(6);
    tiles.set_column_homogeneous(true);
    advanced_section.pack_start(&tiles, false, false, 0);
    let grid = tile("Grid", "grid");
    let mirror = tile("Mirror", "mirror");
    let fill = tile("Fill", "fill");
    let framing = tile("Guides", "framing");
    let histogram = tile("Histogram", "histogram");
    for (slot, item) in [&grid, &mirror, &fill, &framing, &histogram].into_iter().enumerate() {
        tiles.attach(&item.button, slot as i32 % 2, slot as i32 / 2, if slot == 4 { 2 } else { 1 }, 1);
    }
    let advanced = column(6);
    let rotation = Choice::new("Preview rotation", &["0°", "90°", "180°", "270°"]);
    field(&advanced, "Preview rotation", &rotation.widget, false);
    optional(&advanced);
    advanced.hide();
    advanced_section.pack_start(&advanced, false, false, 0);
    disclosure.connect_toggled(move |button| advanced.set_visible(button.is_active()));

    // photo and portrait
    let photo_controls = column(5);
    let format = Choice::new("Format", &["JPEG", "PNG", "WebP"]);
    let saved_format = prefs.text("imageFormat", "JPEG");
    format.set_index(["JPEG", "PNG", "WebP"].iter().position(|f| *f == saved_format).unwrap_or(0));
    field(&photo_controls, "Format", &format.widget, false);
    let jpeg_quality = Number::new("Quality", 1, 100, prefs.int("imageQuality", 95) as i32, 1, None);
    field(&photo_controls, "Quality", jpeg_quality.widget(), false);
    let aspect = Choice::new("Aspect ratio", &["Native", "4:3", "16:9", "1:1", "3:2"]);
    field(&photo_controls, "Aspect ratio", &aspect.widget, false);
    let timer = Choice::new("Timer", &["Off", "3 seconds", "5 seconds", "10 seconds"]);
    timer.set_index(prefs.int("timer", 0).clamp(0, 3) as usize);
    field(&photo_controls, "Timer", &timer.widget, false);
    let burst = Number::new("Burst", 1, 10, 1, 1, None);
    field(&photo_controls, "Burst", burst.widget(), false);
    mode_section.pack_start(&photo_controls, false, false, 0);
    optional(&photo_controls);

    let portrait_controls = column(6);
    portrait_controls.set_margin_top(4);
    let blur = Number::new("Background blur", 0, 100, 0, 1, None);
    field(&portrait_controls, "Background blur", blur.widget(), false);
    let foreground = Number::new("Foreground light", 0, 100, 0, 1, None);
    field(&portrait_controls, "Foreground light", foreground.widget(), false);
    let (background_choose, _) = button("Choose background…", Some("gallery"), "");
    let (background_clear, _) = button("Clear background", None, "");
    let (compare, _) = button("Compare last portrait", None, "");
    compare.set_sensitive(false);
    for item in [&background_choose, &background_clear, &compare] {
        portrait_controls.pack_start(item, false, false, 0);
    }
    mode_section.pack_start(&portrait_controls, false, false, 0);
    optional(&portrait_controls);

    // video
    let video_controls = column(6);
    let mics = Choice::new("Microphone", &[]);
    field(&video_controls, "Microphone", &mics.widget, false);
    let encoders = Choice::new("Video encoding", &[]);
    field(&video_controls, "Video encoding", &encoders.widget, false);
    let quality = Choice::new("Video quality", &["Very low", "Low", "Normal", "High", "Very high"]);
    quality.set_index(prefs.int("videoQuality", 3).clamp(0, 4) as usize);
    field(&video_controls, "Video quality", &quality.widget, false);
    let bitrate = Number::new("Video bitrate (kbps)", 0, 100000, prefs.int("bitrate", 0) as i32, 500, Some("Automatic"));
    field(&video_controls, "Video bitrate (kbps)", bitrate.widget(), false);
    let mute = tile("Mute microphone", "mute");
    video_controls.pack_start(&mute.button, false, false, 0);
    let meter = gtk::ProgressBar::new();
    named(&meter, "Microphone level");
    video_controls.pack_start(&meter, false, false, 0);
    optional(&meter);
    meter.hide();
    mode_section.pack_start(&video_controls, false, false, 0);
    optional(&video_controls);

    // documents
    let document_controls = column(6);
    document_controls.pack_start(&label("Scanned pages", "muted"), false, false, 0);
    let (pages_scroll, page_list) = list("Scanned pages", 120);
    document_controls.pack_start(&pages_scroll, false, false, 0);
    let actions = row(6);
    actions.set_homogeneous(true);
    let (page_up, _) = button("Up", None, "");
    let (page_down, _) = button("Down", None, "");
    let (page_remove, _) = button("Remove", None, "");
    for item in [&page_up, &page_down, &page_remove] {
        actions.pack_start(item, true, true, 0);
    }
    document_controls.pack_start(&actions, false, false, 0);
    let (export_pdf, _) = button("Export PDF", Some("scanner"), "");
    let (export_page, _) = button("Export page", None, "");
    let (ocr, _) = button("Recognize page text", Some("barcode"), "");
    document_controls.pack_start(&export_pdf, false, false, 0);
    document_controls.pack_start(&export_page, false, false, 0);
    document_controls.pack_start(&ocr, false, false, 0);
    if crate::system::which("tesseract").is_none() {
        ocr.set_no_show_all(true);
    }
    mode_section.pack_start(&document_controls, false, false, 0);
    optional(&document_controls);

    // codes
    let code_controls = column(6);
    code_controls.pack_start(&label("Scan history", "muted"), false, false, 0);
    let (history_scroll, history_list) = list("Decoded QR and barcode history", 130);
    code_controls.pack_start(&history_scroll, false, false, 0);
    let decoded = gtk::TextView::new();
    decoded.set_editable(false);
    decoded.set_wrap_mode(gtk::WrapMode::WordChar);
    named(&decoded, "Decoded content");
    let decoded_scroll = gtk::ScrolledWindow::new(None::<&gtk::Adjustment>, None::<&gtk::Adjustment>);
    class(&decoded_scroll, "well");
    decoded_scroll.set_policy(gtk::PolicyType::Never, gtk::PolicyType::Automatic);
    decoded_scroll.set_size_request(-1, 96);
    decoded_scroll.add(&decoded);
    code_controls.pack_start(&decoded_scroll, false, false, 0);
    let (copy_code, _) = button("Copy result", Some("copy"), "");
    let (open_link, _) = button("Open link", Some("open"), "");
    open_link.set_sensitive(false);
    code_controls.pack_start(&copy_code, false, false, 0);
    code_controls.pack_start(&open_link, false, false, 0);
    mode_section.pack_start(&code_controls, false, false, 0);
    optional(&code_controls);

    panel.show_all();
    panel.set_no_show_all(true);
    panel.hide();
    panel.set_size_request(280, -1);

    Studio {
        panel, close, connection, devices, formats, rate_row, rates, mode_heading, filter_section, filter_tiles,
        adjust_section, numbers, camera_sliders, software, zoom, brightness, contrast, saturation, intensity,
        rotation, grid, mirror, fill, framing, histogram, photo_controls, format, jpeg_quality, aspect, timer, burst,
        portrait_controls, blur, foreground, background_choose, background_clear, compare, video_controls, mics,
        encoders, quality, bitrate, mute, meter, document_controls, page_list, page_up, page_down, page_remove,
        export_pdf, export_page, ocr, code_controls, history_list, decoded, copy_code, open_link,
    }
}

pub const FILTERS: [&str; 7] = ["None", "Auto exposure", "Low light", "Denoise", "Sharpen", "Warm", "Monochrome"];
const ASPECTS: [f64; 5] = [0.0, 4.0 / 3.0, 16.0 / 9.0, 1.0, 3.0 / 2.0];

impl App {
    pub fn aspect_ratio(&self) -> f64 {
        ASPECTS[self.studio.aspect.index().min(4)]
    }

    /// Show each filter on the latest capture, or on a neutral scene before one exists.
    pub fn refresh_filters(&self) {
        let source = self.gallery.latest_picture().unwrap_or_else(sample).covering(68, 46);
        for (i, (_, picture)) in self.studio.filter_tiles.iter().enumerate() {
            let preview = Adjustments {
                intensity: 100,
                zoom: 100,
                filter: if i > 0 { FILTERS[i].to_string() } else { String::new() },
                ..Default::default()
            };
            picture.set_from_pixbuf(Some(&crate::gallery::pixbuf(&imaging::adjust(&source, &preview))));
        }
    }

    pub fn reset_adjustments(self: &Rc<Self>) {
        let s = &self.studio;
        for slider in [&s.zoom, &s.brightness, &s.contrast, &s.saturation, &s.intensity] {
            slider.reset();
        }
        self.choose_filter(0);
    }

    pub fn choose_filter(self: &Rc<Self>, index: usize) {
        self.filter.set(index);
        self.update_quick_controls();
    }
}

/// A scene with a warm subject, so each effect reads before the first capture.
fn sample() -> crate::imaging::Image {
    let (w, h) = (144, 96);
    let mut image = crate::imaging::Image::new(w, h);
    for y in 0..h {
        for x in 0..w {
            let t = (x as f64 / w as f64 + y as f64 / h as f64) / 2.0;
            let sky = |a: f64, b: f64| (a + (b - a) * t) as u8;
            let mut colour = [sky(168.0, 64.0), sky(143.0, 52.0), sky(111.0, 43.0), 255];
            let inside = |cx: f64, cy: f64, rx: f64, ry: f64| ((x as f64 - cx) / rx).powi(2) + ((y as f64 - cy) / ry).powi(2) <= 1.0;
            if inside(72.0, 40.0, 20.0, 21.0) {
                colour = [0x7a, 0xa2, 0xd9, 255];
            }
            if inside(72.0, 99.0, 46.0, 37.0) {
                colour = [0x4f, 0x6b, 0x4c, 255];
            }
            image.put(x, y, colour);
        }
    }
    image
}

pub fn connect(app: &Rc<App>) {
    let s = &app.studio;
    let a = app.clone();
    s.close.connect_clicked(move |_| a.choose_studio(false));
    for (i, (button, _)) in s.filter_tiles.iter().enumerate() {
        let a = app.clone();
        button.connect_clicked(move |_| {
            if !a.syncing.get() {
                a.choose_filter(i);
            }
        });
    }
    // view toggles are remembered and drive the viewfinder
    s.grid.button.set_active(app.prefs.flag("grid", false));
    s.mirror.button.set_active(app.prefs.flag("mirror", false));
    s.fill.button.set_active(app.prefs.flag("fillPreview", true));
    s.framing.button.set_active(app.prefs.flag("framingGuides", true));
    for button in [&s.grid.button, &s.mirror.button, &s.fill.button, &s.framing.button, &s.histogram.button] {
        let a = app.clone();
        button.connect_toggled(move |_| a.view_toggled());
    }
    let a = app.clone();
    s.rotation.connect(move |index| {
        a.ui.view.scene.borrow_mut().rotation = index as i32 * 90;
        a.ui.view.area.queue_draw();
    });
    for (tool, model) in [(&app.ui.grid_tool, &s.grid), (&app.ui.mirror_tool, &s.mirror)] {
        let (a, model) = (app.clone(), model.button.clone());
        tool.button.connect_toggled(move |button| {
            if !a.syncing.get() {
                model.set_active(button.is_active());
            }
        });
    }
    let choices = [
        (&app.ui.timer_tool, s.timer.clone()),
        (&app.ui.aspect_tool, s.aspect.clone()),
        (&app.ui.size_tool, s.formats.clone()),
        (&app.ui.rate_tool, s.rates.clone()),
    ];
    for (tool, source) in choices {
        tool.button.connect_clicked(move |_| {
            let menu = crate::widgets::Menu::new();
            for (i, item) in source.items().into_iter().enumerate() {
                let source = source.clone();
                let chosen = i == source.index();
                menu.item(chosen.then_some("check"), &item, "", true, move || source.set_index(i));
            }
            menu.popup();
        });
    }

    let numbers: Vec<Number> = s.numbers.iter().map(|n| n.1.clone()).collect();
    for (index, number) in numbers.iter().enumerate() {
        let a = app.clone();
        number.connect(move |value| a.set_number(index, value));
    }
    for (_, slider, id) in &s.camera_sliders {
        let (a, id) = (app.clone(), *id);
        slider.connect(move |value| a.set_control(id, value));
    }

    let a = app.clone();
    s.format.connect(move |i| a.prefs.set("imageFormat", ["JPEG", "PNG", "WebP"][i.min(2)]));
    let a = app.clone();
    s.jpeg_quality.connect(move |v| a.prefs.set("imageQuality", v));
    let a = app.clone();
    s.timer.connect(move |i| {
        a.prefs.set("timer", i);
        a.update_quick_controls();
    });
    let a = app.clone();
    s.aspect.connect(move |_| {
        let ratio = if matches!(a.current.get(), PHOTO | PORTRAIT) { a.aspect_ratio() } else { 0.0 };
        a.ui.view.scene.borrow_mut().aspect = ratio;
        a.ui.view.area.queue_draw();
        a.update_quick_controls();
    });
    let a = app.clone();
    s.burst.connect(move |_| a.update_context());
    let a = app.clone();
    s.blur.connect(move |_| a.update_context());

    let a = app.clone();
    s.background_choose.connect_clicked(move |_| a.choose_background());
    let a = app.clone();
    s.background_clear.connect_clicked(move |_| {
        a.background.replace(None);
        a.status("Portrait background cleared", false);
    });
    let a = app.clone();
    s.compare.connect_clicked(move |_| a.compare_portrait());

    let a = app.clone();
    s.mute.button.connect_toggled(move |button| {
        a.camera.borrow_mut().mute(button.is_active());
        a.update_state();
    });
    let a = app.clone();
    s.mics.connect(move |i| {
        let node = i.checked_sub(1).and_then(|i| a.microphones.borrow().get(i).map(|m| m.0.clone())).unwrap_or_default();
        a.prefs.set("microphone", node);
        a.refresh_encodings();
    });
    let a = app.clone();
    s.encoders.connect(move |_| a.prefs.set("encoding", a.studio.encoders.text()));
    let a = app.clone();
    s.quality.connect(move |i| a.prefs.set("videoQuality", i));
    let a = app.clone();
    s.bitrate.connect(move |v| a.prefs.set("bitrate", v));

    let a = app.clone();
    s.page_up.connect_clicked(move |_| a.move_page(-1));
    let a = app.clone();
    s.page_down.connect_clicked(move |_| a.move_page(1));
    let a = app.clone();
    s.page_remove.connect_clicked(move |_| a.remove_page());
    let a = app.clone();
    s.export_pdf.connect_clicked(move |_| a.export_pages(true));
    let a = app.clone();
    s.export_page.connect_clicked(move |_| a.export_pages(false));
    let a = app.clone();
    s.ocr.connect_clicked(move |_| a.recognize_page());

    let a = app.clone();
    s.history_list.connect_row_selected(move |_, _| a.history_selected());
    let a = app.clone();
    s.copy_code.connect_clicked(move |_| a.copy_result());
    let a = app.clone();
    s.open_link.connect_clicked(move |_| a.open_link());

    let a = app.clone();
    s.devices.connect(move |i| {
        let node = a.camera.borrow().devices.get(i).map(|d| d.0.clone());
        if let Some(node) = node {
            a.prefs.set("camera", &node);
            let restarted = a.camera.borrow_mut().select(&node);
            a.refresh_formats();
            a.update_hardware();
            a.update_state();
            if let Err(reason) = restarted {
                a.camera_failed(reason);
            }
        }
    });
    let a = app.clone();
    s.formats.connect(move |i| {
        let format = a.camera.borrow().formats.get(i).cloned();
        match &format {
            Some(f) => {
                a.prefs.set("formatWidth", f.width);
                a.prefs.set("formatHeight", f.height);
                a.prefs.set("formatFps", f.fps);
            }
            None => {
                for key in ["formatWidth", "formatHeight", "formatFps"] {
                    a.prefs.remove(key);
                }
            }
        }
        let restarted = a.camera.borrow_mut().select_format(format);
        a.refresh_formats();
        a.update_state();
        if let Err(reason) = restarted {
            a.camera_failed(reason);
        }
    });
    let a = app.clone();
    s.rates.connect(move |_| {
        a.prefs.set("fps", a.frame_rate());
        a.update_state();
    });
}
