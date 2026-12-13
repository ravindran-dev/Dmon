//! Construction of the window's frame, stage and dock.
use super::*;
use crate::widgets::{button, class, column, face, icon_button, label, named, row, toggle, wrapped};

fn tool(title: &str, icon: &'static str) -> Tool {
    let button = gtk::Button::new();
    let face = face(&button, "", Some((icon, 18)), false);
    class(&button, "float");
    button.set_tooltip_text(Some(title));
    button.set_focus_on_click(false);
    named(&button, title);
    Tool { button, face }
}

fn float_toggle(title: &str, icon: &'static str) -> Toggle {
    let (button, face) = toggle("", Some((icon, 18)), "float", false);
    button.set_tooltip_text(Some(title));
    button.set_focus_on_click(false);
    named(&button, title);
    Toggle { button, face }
}

pub fn build(prefs: &Rc<Settings>) -> (Ui, Rc<Gallery>) {
    let window = gtk::Window::new(gtk::WindowType::Toplevel);
    window.set_title("Dmon Camera");
    window.set_default_size(1280, 780);
    window.set_size_request(600, 480);
    window.set_icon(widgets::picture(include_bytes!("../../../../apps/dmon-camera/assets/icons/dmon-camera-256.png"), 128).as_ref());
    let overlay_root = gtk::Overlay::new();
    let root = column(0);
    class(&root, "root");
    // the compositor decides the window's size; contents never force it larger
    let holder = gtk::ScrolledWindow::new(None::<&gtk::Adjustment>, None::<&gtk::Adjustment>);
    holder.set_policy(gtk::PolicyType::External, gtk::PolicyType::External);
    holder.add(&root);
    overlay_root.add(&holder);
    window.add(&overlay_root);
    let notice = label("", "notice");
    notice.set_xalign(0.5);
    notice.set_line_wrap(true);
    notice.set_halign(gtk::Align::Center);
    notice.set_valign(gtk::Align::End);
    notice.set_no_show_all(true);
    overlay_root.add_overlay(&notice);
    overlay_root.set_overlay_pass_through(&notice, true);

    // header
    let masthead = row(10);
    masthead.set_size_request(-1, 54);
    masthead.set_margin_start(20);
    masthead.set_margin_end(12);
    masthead.set_margin_top(6);
    let mark = widgets::brand_mark(34);
    masthead.pack_start(&mark, false, false, 0);
    let words = column(0);
    words.set_valign(gtk::Align::Center);
    words.set_margin_start(4);
    words.pack_start(&label("Dmon Camera", "brand"), false, false, 0);
    let tagline = label("Capture · Record · Scan", "privacy");
    tagline.set_no_show_all(true);
    words.pack_start(&tagline, false, false, 0);
    masthead.pack_start(&words, false, false, 0);
    let pill = row(7);
    class(&pill, "status-pill");
    pill.set_valign(gtk::Align::Center);
    pill.set_margin_start(14);
    let dot = StatusDot::new();
    let activity = label("", "muted");
    pill.pack_start(&dot.area, false, false, 0);
    pill.pack_start(&activity, false, false, 0);
    masthead.pack_start(&pill, false, false, 0);
    let (close, _) = icon_button("Close window", "close", "close");
    close.set_valign(gtk::Align::Center);
    masthead.pack_end(&close, false, false, 0);
    let (studio_toggle, _) = toggle("Studio", Some(("settings", 18)), "chip", false);
    studio_toggle.set_tooltip_text(Some("Show or hide the studio inspector"));
    studio_toggle.set_valign(gtk::Align::Center);
    studio_toggle.show_all();
    studio_toggle.set_no_show_all(true);
    masthead.pack_end(&studio_toggle, false, false, 0);
    root.pack_start(&masthead, false, false, 0);

    // rail
    let body = row(0);
    root.pack_start(&body, true, true, 0);
    let rail = column(4);
    rail.set_margin_start(10);
    rail.set_margin_top(10);
    rail.set_margin_bottom(10);
    let entries: [(&str, &str); 7] = [
        ("Photo", "camera-photo"), ("Video", "camera-video"), ("Portrait", "portrait"), ("Documents", "scanner"),
        ("QR", "barcode"), ("Gallery", "gallery"), ("Settings", "settings"),
    ];
    let mut nav = Vec::new();
    for (title, icon) in entries {
        let (button, face) = toggle("", Some((icon, 22)), "rail", false);
        button.set_tooltip_text(Some(if title == "QR" { "QR scanner" } else { title }));
        button.set_focus_on_click(false);
        named(&button, title);
        nav.push(RailItem { button, face, title });
    }
    for item in &nav[..5] {
        rail.pack_start(&item.button, false, false, 0);
    }
    let rail_toggle = gtk::ToggleButton::new();
    face(&rail_toggle, "", Some(("sidebar", 18)), false);
    class(&rail_toggle, "quiet");
    rail_toggle.set_tooltip_text(Some("Expand navigation"));
    named(&rail_toggle, "Expand navigation");
    rail_toggle.set_focus_on_click(false);
    rail_toggle.set_active(prefs.flag("railExpanded", true));
    rail_toggle.show_all();
    rail_toggle.set_no_show_all(true);
    let storage_card = column(6);
    class(&storage_card, "section");
    storage_card.set_margin_top(8);
    storage_card.set_margin_bottom(8);
    let storage_text = label("", "");
    let storage_meter = gtk::ProgressBar::new();
    named(&storage_meter, "Storage used");
    storage_card.pack_start(&widgets::caption("Storage"), false, false, 0);
    storage_card.pack_start(&storage_text, false, false, 0);
    storage_card.pack_start(&storage_meter, false, false, 0);
    storage_card.show_all();
    storage_card.set_no_show_all(true);
    rail.pack_end(&rail_toggle, false, false, 0);
    rail.pack_end(&storage_card, false, false, 0);
    rail.pack_end(&nav[6].button, false, false, 0);
    rail.pack_end(&nav[5].button, false, false, 0);
    let rail_events = gtk::EventBox::new();
    rail_events.set_visible_window(false);
    rail_events.add(&rail);
    body.pack_start(&rail_events, false, false, 0);

    let pages = gtk::Stack::new();
    pages.set_hhomogeneous(false);
    pages.set_vhomogeneous(false);
    body.pack_start(&pages, true, true, 0);
    let camera_page = row(10);
    let workspace = column(8);
    camera_page.pack_start(&workspace, true, true, 0);
    pages.add_named(&camera_page, "camera");

    // stage
    let stage = gtk::EventBox::new();
    let overlay = gtk::Overlay::new();
    stage.add(&overlay);
    let view = Viewfinder::new();
    overlay.add(&view.area);
    let standby = column(0);
    class(&standby, "standby");
    let standby_inner = column(8);
    standby_inner.set_valign(gtk::Align::Center);
    let aperture = Aperture::new();
    aperture.area.set_no_show_all(true);
    aperture.area.set_margin_bottom(6);
    let standby_title = wrapped("", "standby-title");
    let standby_detail = wrapped("", "muted");
    let start = gtk::Button::new();
    let start_face = face(&start, "Enable Camera", Some(("camera-photo", 18)), false);
    class(&start, "primary");
    start.set_halign(gtk::Align::Center);
    start.show_all();
    start.set_no_show_all(true);
    let privacy = wrapped("", "privacy");
    privacy.set_no_show_all(true);
    standby_inner.pack_start(&aperture.area, false, false, 0);
    standby_inner.pack_start(&standby_title, false, false, 0);
    standby_inner.pack_start(&standby_detail, false, false, 0);
    standby_inner.pack_start(&start, false, false, 0);
    standby_inner.pack_start(&privacy, false, false, 0);
    standby.pack_start(&standby_inner, true, true, 0);
    standby.set_no_show_all(true);
    standby_inner.show_all();
    overlay.add_overlay(&standby);
    // exactly the viewfinder's size: wrapped text must not make the panel taller than the stage
    let panel = standby.clone();
    overlay.connect_get_child_position(move |overlay, child| {
        (child == panel.upcast_ref::<gtk::Widget>())
            .then(|| gtk::gdk::Rectangle::new(0, 0, overlay.allocated_width(), overlay.allocated_height()))
    });

    let toolbar = gtk::EventBox::new();
    toolbar.set_visible_window(false);
    let tools = row(4);
    class(&tools, "floating");
    let timer_tool = tool("Capture timer", "timer");
    let aspect_tool = tool("Photo aspect ratio", "aspect");
    let grid_tool = float_toggle("Composition grid", "grid");
    let mirror_tool = float_toggle("Mirror preview", "mirror");
    let size_tool = tool("Resolution", "resolution");
    let rate_tool = tool("Frame rate", "camera-video");
    let (power, _) = icon_button("Stop camera", "stop", "float");
    let (full, _) = icon_button("Fullscreen (F11)", "fullscreen", "float");
    for widget in [
        timer_tool.button.upcast_ref::<gtk::Widget>(), aspect_tool.button.upcast_ref(), grid_tool.button.upcast_ref(),
        mirror_tool.button.upcast_ref(), size_tool.button.upcast_ref(), rate_tool.button.upcast_ref(),
        power.upcast_ref(), full.upcast_ref(),
    ] {
        widget.show_all();
        widget.set_no_show_all(true);
        tools.pack_start(widget, false, false, 0);
    }
    toolbar.add(&tools);
    toolbar.set_halign(gtk::Align::Center);
    toolbar.set_valign(gtk::Align::End);
    toolbar.set_margin_bottom(12);
    overlay.add_overlay(&toolbar);
    let chip = label("", "chip-label");
    chip.set_halign(gtk::Align::Start);
    chip.set_valign(gtk::Align::Start);
    chip.set_margin_start(14);
    chip.set_margin_top(14);
    chip.set_ellipsize(gtk::pango::EllipsizeMode::End);
    chip.set_no_show_all(true);
    overlay.add_overlay(&chip);
    overlay.set_overlay_pass_through(&chip, true);
    workspace.pack_start(&stage, true, true, 0);

    let gallery = Gallery::new(prefs.clone(), window.clone());
    pages.add_named(&gallery.root, "gallery");
    let filmstrip = row(8);
    class(&filmstrip, "filmstrip");
    gallery.strip.set_margin_start(10);
    gallery.strip.set_margin_top(4);
    gallery.strip.set_margin_bottom(4);
    filmstrip.pack_start(&gallery.strip, true, true, 0);
    let (open_gallery, _) = button("Open gallery", Some("gallery"), "quiet");
    open_gallery.set_valign(gtk::Align::Center);
    open_gallery.set_margin_end(10);
    filmstrip.pack_start(&open_gallery, false, false, 0);
    filmstrip.show_all();
    filmstrip.hide();
    filmstrip.set_no_show_all(true);
    workspace.pack_start(&filmstrip, false, false, 0);

    // dock
    let dock = row(12);
    class(&dock, "dock");
    dock.set_size_request(-1, 132);
    dock.set_no_show_all(true);
    let left = row(10);
    left.set_margin_start(18);
    let centre = column(6);
    centre.set_margin_top(6);
    let right = row(10);
    right.set_margin_end(18);
    dock.pack_start(&left, false, false, 0);
    dock.set_center_widget(Some(&centre));
    dock.pack_end(&right, false, false, 0);
    let latest = gtk::Button::new();
    let latest_picture = gtk::Image::new();
    latest.add(&latest_picture);
    class(&latest, "thumbnail");
    latest.set_size_request(58, 58);
    latest.set_valign(gtk::Align::Center);
    latest.set_tooltip_text(Some("Preview the latest capture"));
    named(&latest, "Latest capture");
    latest_picture.show();
    latest.set_no_show_all(true);
    left.pack_start(&latest, false, false, 0);
    let film_toggle = gtk::ToggleButton::new();
    face(&film_toggle, "", Some(("filmstrip", 18)), false);
    class(&film_toggle, "quiet");
    film_toggle.set_valign(gtk::Align::Center);
    film_toggle.set_tooltip_text(Some("Show recent captures"));
    named(&film_toggle, "Show recent captures");
    film_toggle.set_active(prefs.flag("filmstrip", false));
    film_toggle.show_all();
    film_toggle.set_no_show_all(true);
    left.pack_start(&film_toggle, false, false, 0);
    let tally = label("", "muted");
    tally.set_no_show_all(true);
    left.pack_start(&tally, false, false, 0);

    let mode_strip = row(4);
    mode_strip.set_size_request(-1, 28);
    mode_strip.set_halign(gtk::Align::Center);
    let segments: Vec<(gtk::ToggleButton, Face)> = (0..3)
        .map(|_| {
            let (button, face) = toggle("", None, "segment", false);
            face.label.show();
            button.show_all();
            button.set_no_show_all(true);
            button.set_focus_on_click(false);
            mode_strip.pack_start(&button, false, false, 0);
            (button, face)
        })
        .collect();
    let mode_note = label("", "muted");
    mode_note.set_no_show_all(true);
    mode_strip.pack_start(&mode_note, false, false, 0);
    centre.pack_start(&mode_strip, false, false, 0);
    let shutter = Shutter::new();
    shutter.button.show_all();
    shutter.button.set_no_show_all(true);
    centre.pack_start(&shutter.button, false, false, 0);

    let (switch_camera, _) = icon_button("Switch camera", "switch-camera", "round");
    let (switch_mode, switch_face) = icon_button("Switch to video", "camera-video", "round");
    let switch_icon = switch_face.icon.clone().expect("icon button");
    let (context, context_face) = button("Copy", Some("copy"), "quiet");
    let (pause, pause_face) = button("Pause", Some("pause"), "quiet");
    let storage = label("", "muted");
    for widget in [switch_camera.upcast_ref::<gtk::Widget>(), switch_mode.upcast_ref(), context.upcast_ref(), pause.upcast_ref(), storage.upcast_ref()] {
        widget.set_valign(gtk::Align::Center);
        widget.show_all();
        widget.set_no_show_all(true);
        widget.hide();
        right.pack_end(widget, false, false, 0);
    }
    left.show_all();
    centre.show_all();
    right.show();
    workspace.pack_start(&dock, false, false, 0);

    for side in [&camera_page] {
        side.set_margin_start(10);
        side.set_margin_end(10);
        side.set_margin_top(10);
        side.set_margin_bottom(10);
    }

    let ui = Ui {
        window, notice, masthead, mark, tagline, dot, activity, studio_toggle, close, rail, nav, storage_card,
        storage_text, storage_meter, rail_toggle, pages, camera_page, stage, overlay, view, standby, standby_inner,
        aperture, standby_title, standby_detail, start, start_face, privacy, toolbar, tools, timer_tool, aspect_tool,
        grid_tool, mirror_tool, size_tool, rate_tool, power, full, chip, filmstrip, open_gallery, dock, latest,
        latest_picture, film_toggle, tally, segments, mode_note, shutter, storage, pause, pause_face, context,
        context_face, switch_mode, switch_icon, switch_camera,
    };
    (ui, gallery)
}

pub fn connect(app: &Rc<App>) {
    let ui = &app.ui;
    let a = app.clone();
    ui.close.connect_clicked(move |_| a.ui.window.close());
    let a = app.clone();
    ui.studio_toggle.connect_toggled(move |button| {
        if !a.syncing.get() {
            a.choose_studio(button.is_active());
        }
    });
    for (mode, item) in ui.nav.iter().enumerate() {
        let a = app.clone();
        item.button.connect_toggled(move |_| {
            if !a.syncing.get() {
                a.set_mode(mode);
            }
        });
    }
    let a = app.clone();
    ui.rail_toggle.connect_toggled(move |button| {
        a.prefs.set("railExpanded", button.is_active());
        a.apply_layout();
    });
    let a = app.clone();
    ui.film_toggle.connect_toggled(move |button| {
        a.prefs.set("filmstrip", button.is_active());
        a.apply_layout();
    });
    for button in [&ui.power, &ui.start] {
        let a = app.clone();
        button.connect_clicked(move |_| a.toggle_camera());
    }
    let a = app.clone();
    ui.full.connect_clicked(move |_| a.toggle_fullscreen());
    let a = app.clone();
    ui.open_gallery.connect_clicked(move |_| a.set_mode(MEDIA));
    let a = app.clone();
    ui.latest.connect_clicked(move |_| {
        if let Some(path) = a.gallery.latest() {
            a.gallery.open(&path);
        }
    });
    for (index, (button, _)) in ui.segments.iter().enumerate() {
        let a = app.clone();
        button.connect_clicked(move |_| {
            if a.syncing.get() {
                return;
            }
            match a.current.get() {
                PHOTO => a.studio.burst.set([1, 3, 10][index]),
                PORTRAIT => a.studio.blur.set([0, 35, 70][index]),
                VIDEO => a.studio.mute.button.set_active(index == 1),
                _ => {}
            }
            a.update_context();
        });
    }
    let a = app.clone();
    ui.shutter.button.connect_clicked(move |_| a.capture());
    let a = app.clone();
    ui.pause.connect_clicked(move |_| {
        a.camera.borrow_mut().toggle_pause();
        a.update_state();
    });
    let a = app.clone();
    ui.context.connect_clicked(move |_| {
        if a.current.get() == DOCUMENT { a.export_pages(true) } else { a.copy_result() }
    });
    let a = app.clone();
    ui.switch_mode.connect_clicked(move |_| a.set_mode(if a.current.get() == VIDEO { PHOTO } else { VIDEO }));
    let a = app.clone();
    ui.switch_camera.connect_clicked(move |_| {
        let count = a.studio.devices.items().len();
        if count > 1 {
            a.studio.devices.set_index((a.studio.devices.index() + 1) % count);
        }
    });

    let a = app.clone();
    ui.view.area.add_events(gtk::gdk::EventMask::POINTER_MOTION_MASK | gtk::gdk::EventMask::BUTTON_PRESS_MASK);
    ui.view.area.connect_motion_notify_event(move |_, _| {
        a.wake();
        glib::Propagation::Proceed
    });
    let a = app.clone();
    ui.overlay.connect_size_allocate(move |_, _| {
        let a = a.clone();
        glib::idle_add_local_once(move || a.place_stage());
    });
    let a = app.clone();
    ui.window.connect_size_allocate(move |window, _| {
        let size = window.size();
        if a.window_size.get() != size {
            a.window_size.set(size);
            let a = a.clone();
            glib::idle_add_local_once(move || a.resized());
        }
    });
    let a = app.clone();
    ui.window.connect_window_state_event(move |_, event| {
        let a = a.clone();
        let state = event.new_window_state();
        glib::idle_add_local_once(move || a.window_state(state));
        glib::Propagation::Proceed
    });
    let a = app.clone();
    ui.window.connect_delete_event(move |_, _| a.close_requested());
    let a = app.clone();
    a.clone().gallery.on_status.replace(Some(Box::new(move |message, error| a.status(message, error))));
    let a = app.clone();
    app.gallery.on_refreshed.replace(Some(Box::new(move || a.gallery_refreshed())));
}
