use crate::audio_levels::{self, Category};
use crate::clock::{self, Alarm, Stopwatch, Timer};
use crate::preferences::{Preferences, Settings, icon};
use chrono::{Local, NaiveTime, Timelike, Utc};
use gtk::{gdk, gio, glib, prelude::*};
use std::cell::RefCell;
use std::collections::VecDeque;
use std::f64::consts::TAU;
use std::path::PathBuf;
use std::rc::Rc;
use std::time::{Duration, Instant};

struct Alert {
    alarm: Option<u64>,
    label: String,
}

#[derive(Default)]
struct State {
    alarms: Vec<Alarm>,
    stopwatch: Stopwatch,
    timer: Timer,
    alerts: VecDeque<Alert>,
    last_ring: Option<Instant>,
}

pub struct ClockApp {
    window: gtk::ApplicationWindow,
    stack: gtk::Stack,
    state: RefCell<State>,
    alarm_path: PathBuf,
    error: gtk::Label,
    alert: gtk::Revealer,
    alert_label: gtk::Label,
    snooze: gtk::Button,
    local_time: gtk::Label,
    flip: crate::preferences::FlipTime,
    local_date: gtk::Label,
    timezone: gtk::Label,
    prefs: Settings,
    sample: Rc<std::cell::Cell<chrono::DateTime<Local>>>,
    world_preview: gtk::Box,
    world_detail: gtk::Box,
    world_key: RefCell<String>,
    compare: gtk::SpinButton,
    next_alarm: gtk::Label,
    quick_alarm: gtk::Button,
    preview_switch: gtk::Switch,
    alarm_summary: gtk::Label,
    activity: gtk::Label,
    dial: gtk::DrawingArea,
    alarms: gtk::ListBox,
    alarms_twelve: std::cell::Cell<bool>,
    stopwatch_time: gtk::Label,
    stopwatch_start: gtk::Button,
    lap: gtk::Button,
    laps: gtk::ListBox,
    timer_time: gtk::Label,
    timer_start: gtk::Button,
    timer_progress: gtk::ProgressBar,
    timer_fields: gtk::Box,
    hours: gtk::SpinButton,
    minutes: gtk::SpinButton,
    seconds: gtk::SpinButton,
    last_status: RefCell<String>,
}

impl ClockApp {
    pub fn new(application: &gtk::Application) -> Rc<Self> {
        crate::theme::install();
        let window = gtk::ApplicationWindow::new(application);
        window.set_title("Dmon Clock");
        window.set_default_size(1120, 690);
        window.set_icon_name(Some("org.dmon.Clock"));
        window.style_context().add_class("dmon-clock");
        window.connect_delete_event(|window, _| {
            window.hide();
            glib::Propagation::Stop
        });

        let prefs = Preferences::load();
        let header = gtk::HeaderBar::new();
        let brand = row(10);
        let loader = gtk::gdk_pixbuf::PixbufLoader::new();
        if loader
            .write(include_bytes!(
                "../../../assets/brand/png/app-icon/dmon-32.png"
            ))
            .is_ok()
            && loader.close().is_ok()
        {
            brand.pack_start(
                &gtk::Image::from_pixbuf(loader.pixbuf().as_ref()),
                false,
                false,
                0,
            );
        }
        brand.pack_start(&label("Dmon Clock", "section-title"), false, false, 0);
        header.pack_start(&brand);
        header.set_show_close_button(true);
        let menu = gio::Menu::new();
        menu.append(Some("Quit Dmon Clock"), Some("app.quit"));
        let menu_button = gtk::MenuButton::new();
        menu_button.set_image(Some(&gtk::Image::from_icon_name(
            Some("open-menu-symbolic"),
            gtk::IconSize::Button,
        )));
        menu_button.set_tooltip_text(Some("App menu"));
        menu_button.set_menu_model(Some(&menu));
        header.pack_end(&menu_button);
        window.set_titlebar(Some(&header));

        let root = column(14);
        margin(&root, 22);
        let shell = row(0);
        window.add(&shell);
        let stack = gtk::Stack::new();
        stack.set_transition_type(gtk::StackTransitionType::Crossfade);
        stack.set_vhomogeneous(false);
        stack.set_transition_duration(180);
        stack.set_hhomogeneous(false);
        let nav = column(6);
        nav.style_context().add_class("rail");
        margin(&nav, 6);
        let sections = [
            ("clock", "Clock", "preferences-system-time-symbolic"),
            ("alarms", "Alarms", "alarm-symbolic"),
            ("timer", "Timer", "appointment-soon-symbolic"),
            ("stopwatch", "Stopwatch", "media-playback-start-symbolic"),
            ("world", "World Clock", "globe-symbolic"),
            ("settings", "Settings", "preferences-system-symbolic"),
        ];
        let mut rail_buttons = Vec::new();
        for (id, title, glyph) in sections {
            let b = icon(glyph, title);
            let stack_ref = stack.clone();
            b.connect_clicked(move |_| stack_ref.set_visible_child_name(id));
            let selected = b.clone();
            stack.connect_visible_child_name_notify(move |stack| {
                let ctx = selected.style_context();
                if stack.visible_child_name().as_deref() == Some(id) {
                    ctx.add_class("selected")
                } else {
                    ctx.remove_class("selected")
                }
            });
            if id == "settings" {
                nav.pack_end(&b, false, false, 0)
            } else {
                nav.pack_start(&b, false, false, 0)
            }
            rail_buttons.push((b, title));
        }
        shell.pack_start(&nav, false, false, 0);
        shell.pack_start(&root, true, true, 0);
        let settings_button = icon("preferences-system-symbolic", "Settings");
        let section = stack.clone();
        settings_button.connect_clicked(move |_| section.set_visible_child_name("settings"));
        header.pack_end(&settings_button);
        let shortcuts = stack.clone();
        window.connect_key_press_event(move |_, event| {
            if event.state().contains(gdk::ModifierType::MOD1_MASK)
                && let Some(n) = event.keyval().to_unicode().and_then(|c| c.to_digit(10))
                && let Some((id, _, _)) = n.checked_sub(1).and_then(|i| sections.get(i as usize))
            {
                shortcuts.set_visible_child_name(id);
                return glib::Propagation::Stop;
            }
            glib::Propagation::Proceed
        });
        let section_title = label("Clock", "muted");
        let responsive_caption = section_title.clone();
        header.set_custom_title(Some(&section_title));
        stack.connect_visible_child_name_notify(move |stack| {
            if let Some((_, title, _)) = sections
                .iter()
                .find(|(id, _, _)| Some(*id) == stack.visible_child_name().as_deref())
            {
                section_title.set_text(title);
            }
        });
        let desk = icon("view-fullscreen-symbolic", "Desk clock");
        header.pack_end(&desk);

        let alert = gtk::Revealer::new();
        let banner = row(8);
        banner.style_context().add_class("alert");
        let alert_label = label("", "section-title");
        alert_label.set_ellipsize(gtk::pango::EllipsizeMode::End);
        let snooze = button("Snooze 5 min", false);
        snooze.set_no_show_all(true);
        let dismiss = button("Dismiss", true);
        banner.pack_start(&alert_label, true, true, 0);
        banner.pack_start(&snooze, false, false, 0);
        banner.pack_start(&dismiss, false, false, 0);
        alert.add(&banner);
        root.pack_start(&alert, false, false, 0);
        let error = label("", "error");
        error.set_line_wrap(true);
        error.set_no_show_all(true);
        root.pack_start(&error, false, false, 0);
        root.pack_start(&stack, true, true, 0);

        let clock_page = row(20);
        let main = column(6);
        let toolbar = row(6);
        toolbar.pack_start(&label("Local time", "section-title"), true, true, 0);
        let faces = gtk::ComboBoxText::new();
        for face in [
            "Dmon Signature",
            "Minimal",
            "Precision",
            "Digital",
            "Hybrid",
            "Classic",
            "Flip Clock",
            "Cyberpunk",
        ] {
            faces.append(Some(face), face);
        }
        faces.set_active_id(Some(&prefs.borrow().face));
        faces.set_tooltip_text(Some("Clock appearance"));
        let pref = prefs.clone();
        faces.connect_changed(move |f| {
            if let Some(v) = f.active_id() {
                let mut p = pref.borrow_mut();
                p.face = v.to_string();
                p.save();
            }
        });
        toolbar.pack_end(&faces, false, false, 0);
        main.pack_start(&toolbar, false, false, 0);
        let dial = gtk::DrawingArea::new();
        dial.set_size_request(140, 130);
        dial.style_context().add_class("clock-dial");
        let sample = Rc::new(std::cell::Cell::new(Local::now()));
        let stamp = sample.clone();
        let pref = prefs.clone();
        let mark = loader.pixbuf();
        let face_cache = RefCell::new(None);
        dial.connect_draw(move |w, c| {
            draw_clock(
                w,
                c,
                stamp.get(),
                &pref.borrow(),
                mark.as_ref(),
                &face_cache,
            );
            glib::Propagation::Proceed
        });
        main.pack_start(&dial, true, true, 0);
        let local = column(2);
        local.set_valign(gtk::Align::Center);
        local.set_halign(gtk::Align::Center);
        let flip = crate::preferences::FlipTime::new();
        local.pack_start(&flip.widget, false, false, 0);
        let local_time = label("", "clock-time");
        let local_date = label("", "muted");
        let timezone = label("", "muted");
        for line in [&local_time, &local_date, &timezone] {
            line.set_xalign(0.5);
            local.pack_start(line, false, false, 0);
        }
        main.pack_start(&local, false, false, 0);
        clock_page.pack_start(&main, true, true, 0);
        let cards = column(12);
        cards.set_size_request(285, -1);
        clock_page.pack_start(&cards, false, false, 0);
        let alarm_card = dashboard_card(&cards, "Next alarm");
        let next_alarm = label("", "card-title");
        next_alarm.set_line_wrap(true);
        let alarm_row = row(6);
        alarm_row.pack_start(&next_alarm, true, true, 0);
        let preview_switch = gtk::Switch::new();
        preview_switch.set_no_show_all(true);
        preview_switch.set_valign(gtk::Align::Start);
        preview_switch.set_tooltip_text(Some("Disable next alarm"));
        alarm_row.add(&preview_switch);
        alarm_card.add(&alarm_row);
        let quick_alarm = button("Add alarm", true);
        alarm_card.pack_start(&quick_alarm, false, false, 0);
        let activity = label("", "muted");
        activity.set_no_show_all(true);
        cards.pack_start(&activity, false, false, 0);
        let world_preview = dashboard_card(&cards, "World clock");
        let weather = dashboard_card(&cards, "Weather");
        let forecast = label("", "muted");
        weather.add(&forecast);
        let weather_frame = weather.parent().unwrap();
        weather_frame.show_all(); // the window's own show_all skips it
        weather_frame.hide();
        weather_frame.set_no_show_all(true);
        let page_scroll =
            gtk::ScrolledWindow::new(None::<&gtk::Adjustment>, None::<&gtk::Adjustment>);
        page_scroll.set_policy(gtk::PolicyType::Never, gtk::PolicyType::Automatic);
        page_scroll.add(&clock_page);
        stack.add_titled(&page_scroll, "clock", "Clock");
        let layout = clock_page.clone();
        let panel = cards.clone();
        let rail = nav.clone();
        let pref = prefs.clone();
        let bar = toolbar.clone();
        let titlebar = header.clone();
        let dial_size = dial.clone();
        let panel_size = cards.clone();
        let arrange = move |win: &gtk::ApplicationWindow| {
            let width = win.allocated_width();
            responsive_caption.set_visible(width >= 720);
            settings_button.set_visible(width >= 620);
            let focus = win
                .window()
                .is_some_and(|w| w.state().contains(gdk::WindowState::FULLSCREEN));
            layout.set_orientation(if width < 830 {
                gtk::Orientation::Vertical
            } else {
                gtk::Orientation::Horizontal
            });
            panel.set_visible(!focus);
            rail.set_visible(!focus);
            bar.set_visible(!focus);
            titlebar.set_visible(!focus);
            dial_size.set_size_request(
                140,
                if width < 830 {
                    (width / 2).clamp(155, 300)
                } else {
                    160
                },
            );
            panel_size.set_size_request(if width >= 1000 { 290 } else { 220 }, -1);
            let expand = pref.borrow().expanded && width >= 1000;
            for (btn, title) in &rail_buttons {
                btn.set_always_show_image(true);
                if btn.label().as_deref() != Some(if expand { title } else { "" }) {
                    btn.set_label(if expand { title } else { "" });
                }
            }
        };
        window.connect_size_allocate(move |w, _| arrange(w));
        let w = window.downgrade();
        let section = stack.clone();
        desk.connect_clicked(move |_| {
            if let Some(w) = w.upgrade() {
                section.set_visible_child_name("clock");
                w.fullscreen();
            }
        });
        window.connect_key_press_event(move |w, e| {
            if e.keyval() == gdk::keys::constants::Escape {
                w.unfullscreen();
            }
            glib::Propagation::Proceed
        });
        let settings = column(14);
        settings.pack_start(&label("Settings", "section-title"), false, false, 0);
        crate::preferences::options(&settings, &prefs);
        let top = gtk::CheckButton::with_label("Compact always-on-top clock");
        let w = window.downgrade();
        top.connect_toggled(move |b| {
            if let Some(w) = w.upgrade() {
                w.set_keep_above(b.is_active());
                if b.is_active() {
                    w.resize(440, 560);
                } else {
                    w.resize(1120, 690);
                }
            }
        });
        settings.add(&top);
        settings.pack_start(&label("Weather location", "card-title"), false, false, 0);
        let city = gtk::Entry::new();
        city.set_placeholder_text(Some("City name · leave blank to hide weather"));
        city.set_text(&prefs.borrow().location);
        settings.add(&city);
        let apply = button("Save location", false);
        apply.set_halign(gtk::Align::Start);
        settings.add(&apply);
        let weather_update = Rc::new({
            let prefs = prefs.clone();
            move || {
                let loc = prefs.borrow().location.clone();
                weather_frame.set_visible(!loc.is_empty());
                if !loc.is_empty() {
                    update_weather(&forecast, &loc, prefs.borrow().twelve);
                }
            }
        });
        let updater = weather_update.clone();
        let pref = prefs.clone();
        apply.connect_clicked(move |_| {
            pref.borrow_mut().location = city.text().trim().to_string();
            pref.borrow().save();
            updater();
        });
        weather_update();
        glib::timeout_add_seconds_local(1800, move || {
            weather_update();
            glib::ControlFlow::Continue
        });
        stack.add_titled(&settings, "settings", "Settings");
        let world_page = column(14);
        world_page.pack_start(&label("World clock", "section-title"), false, false, 0);
        let search = gtk::SearchEntry::new();
        search.set_placeholder_text(Some("Search a city or IANA timezone"));
        world_page.add(&search);
        let picker = gtk::ComboBoxText::new();
        let pick = picker.clone();
        let populate = move |query: &str| {
            pick.remove_all();
            let query = query.to_lowercase().replace(' ', "_");
            for zone in chrono_tz::TZ_VARIANTS
                .iter()
                .filter(|tz| tz.name().to_lowercase().contains(&query))
            {
                pick.append_text(zone.name());
            }
            pick.set_active(Some(0));
        };
        populate("");
        search.connect_search_changed(move |e| populate(&e.text()));
        let add_city = button("Add city", true);
        let controls = row(8);
        controls.pack_start(&picker, true, true, 0);
        controls.add(&add_city);
        world_page.add(&controls);
        let pref = prefs.clone();
        add_city.connect_clicked(move |_| {
            if let Some(tz) = picker.active_text() {
                let mut p = pref.borrow_mut();
                if !p.cities.contains(&tz.to_string()) {
                    p.cities.push(tz.to_string());
                    p.save();
                }
            }
        });
        let compare = gtk::SpinButton::with_range(-24., 24., 1.);
        compare.set_value(0.);
        let compare_row = row(8);
        compare_row.pack_start(
            &label("Compare time · hours from now", "muted"),
            true,
            true,
            0,
        );
        compare_row.add(&compare);
        world_page.add(&compare_row);
        let world_detail = column(8);
        let sc = gtk::ScrolledWindow::new(None::<&gtk::Adjustment>, None::<&gtk::Adjustment>);
        sc.add(&world_detail);
        world_page.pack_start(&sc, true, true, 0);
        stack.add_titled(&world_page, "world", "World Clock");

        let alarm_page = column(12);
        let alarm_header = row(8);
        alarm_header.pack_start(&label("Alarms", "section-title"), true, true, 0);
        let add_alarm = button("Add alarm", true);
        alarm_header.pack_end(&add_alarm, false, false, 0);
        alarm_page.pack_start(&alarm_header, false, false, 0);
        let alarm_summary = label("", "muted");
        alarm_page.add(&alarm_summary);
        let alarms = gtk::ListBox::new();
        let empty = column(12);
        empty.set_valign(gtk::Align::Center);
        empty.set_halign(gtk::Align::Center);
        let bell = gtk::Image::from_icon_name(Some("alarm-symbolic"), gtk::IconSize::Dialog);
        empty.add(&bell);
        empty.add(&label("Set your first alarm", "card-title"));
        let empty_add = button("Add alarm", true);
        empty.add(&empty_add);
        empty.show_all();
        alarms.set_placeholder(Some(&empty));
        alarm_page.pack_start(&scroll_list(&alarms), true, true, 0);
        stack.add_titled(&alarm_page, "alarms", "Alarms");

        let stopwatch_page = column(12);
        let watch_header = row(8);
        watch_header.pack_start(&label("Stopwatch", "section-title"), true, true, 0);
        let export = icon("edit-copy-symbolic", "Copy lap times");
        watch_header.add(&export);
        stopwatch_page.add(&watch_header);
        let stopwatch_time = centered_readout();
        let stopwatch_start = button("Start", true);
        let lap = button("Lap", false);
        let stopwatch_reset = button("Reset", false);
        let watch_card =
            card_with_controls(&stopwatch_time, &[&stopwatch_start, &lap, &stopwatch_reset]);
        stopwatch_page.pack_start(&watch_card, false, false, 0);
        let laps = gtk::ListBox::new();
        let lap_header = row(12);
        lap_header.pack_start(&label("Lap history", "card-title"), true, true, 0);
        lap_header.add(&label("Split   /   Elapsed", "muted"));
        stopwatch_page.add(&lap_header);
        laps.set_placeholder(Some(&label("Your laps will appear here", "muted")));
        stopwatch_page.pack_start(&scroll_list(&laps), true, true, 0);
        stack.add_titled(&stopwatch_page, "stopwatch", "Stopwatch");

        let timer_page = column(12);
        timer_page.add(&label("Timer", "section-title"));
        let timer_time = centered_readout();
        let timer_start = button("Start", true);
        let timer_reset = button("Reset", false);
        let timer_card = card_with_controls(&timer_time, &[&timer_start, &timer_reset]);
        let timer_progress = gtk::ProgressBar::new();
        let ring = gtk::DrawingArea::new();
        ring.set_size_request(190, 190);
        let progress = timer_progress.clone();
        ring.connect_draw(move |w, c| {
            let size = f64::from(w.allocated_width().min(w.allocated_height()));
            let radius = size * 0.44;
            c.translate(
                f64::from(w.allocated_width()) / 2.,
                f64::from(w.allocated_height()) / 2.,
            );
            c.set_line_width(6.);
            c.set_line_cap(gtk::cairo::LineCap::Round);
            for (name, frac) in [("dmon_border", 1.), ("dmon_accent", progress.fraction())] {
                if let Some(col) = w.style_context().lookup_color(name) {
                    c.set_source_rgba(col.red(), col.green(), col.blue(), col.alpha());
                    c.new_path();
                    c.arc(0., 0., radius, -TAU / 4., -TAU / 4. + TAU * frac);
                    let _ = c.stroke();
                }
            }
            glib::Propagation::Proceed
        });
        let overlay = gtk::Overlay::new();
        overlay.add(&ring);
        timer_card.remove(&timer_time);
        timer_time.set_margin_top(0);
        timer_time.style_context().add_class("timer-digits");
        overlay.add_overlay(&timer_time);
        timer_card.pack_start(&overlay, true, true, 0);
        timer_card.reorder_child(&overlay, 0);
        timer_progress.connect_fraction_notify(move |_| ring.queue_draw());
        timer_progress.set_no_show_all(true);
        timer_progress.set_margin_start(32);
        timer_progress.set_margin_end(32);
        timer_progress.set_margin_bottom(16);
        timer_card.pack_end(&timer_progress, false, false, 0);
        timer_page.pack_start(&timer_card, true, true, 0);
        let timer_fields = column(9);
        timer_fields.set_halign(gtk::Align::Center);
        let fields = row(12);
        let (hours, minutes, seconds) = (spin(23), spin(59), spin(59));
        minutes.set_value(5.0);
        for (text, input) in [
            ("Hours", &hours),
            ("Minutes", &minutes),
            ("Seconds", &seconds),
        ] {
            let field = column(4);
            let caption = label(text, "muted");
            caption.set_mnemonic_widget(Some(input));
            field.pack_start(&caption, false, false, 0);
            field.pack_start(input, false, false, 0);
            fields.pack_start(&field, false, false, 0);
        }
        timer_fields.pack_start(&fields, false, false, 0);
        let presets = gtk::FlowBox::new();
        presets.set_selection_mode(gtk::SelectionMode::None);
        presets.set_min_children_per_line(2);
        presets.set_max_children_per_line(6);
        presets.set_halign(gtk::Align::Center);
        let preset_buttons = [
            (1, button("1 min", false)),
            (5, button("5 min", false)),
            (10, button("10 min", false)),
            (15, button("15 min", false)),
            (25, button("25 min", false)),
            (30, button("30 min", false)),
        ];
        for (_, preset) in &preset_buttons {
            presets.add(preset);
        }
        timer_fields.pack_start(&presets, false, false, 0);
        timer_page.pack_start(&timer_fields, false, false, 0);
        stack.add_titled(&timer_page, "timer", "Timer");

        let alarm_path = clock::alarm_path();
        let loaded = clock::load_alarms(&alarm_path);
        let alarms_available = loaded.is_ok();
        let app = Rc::new(Self {
            window,
            stack,
            state: RefCell::new(State::default()),
            alarm_path,
            error,
            alert,
            alert_label,
            snooze,
            flip,
            local_time,
            local_date,
            timezone,
            prefs,
            sample,
            world_preview,
            world_detail,
            world_key: Default::default(),
            compare,
            quick_alarm: quick_alarm.clone(),
            preview_switch: preview_switch.clone(),
            next_alarm,
            alarm_summary,
            activity,
            dial,
            alarms,
            alarms_twelve: Default::default(),
            stopwatch_time,
            stopwatch_start,
            lap,
            laps,
            timer_time,
            timer_start,
            timer_progress,
            timer_fields,
            hours,
            minutes,
            seconds,
            last_status: RefCell::new(String::new()),
        });
        match loaded {
            Ok(alarms) => app.state.borrow_mut().alarms = alarms,
            Err(error) => app.show_error(format!("Could not load alarms: {error}")),
        }
        // a new alarm would replace the file that could not be read
        for add in [&add_alarm, &empty_add, &quick_alarm] {
            add.set_sensitive(alarms_available);
        }
        app.render_alarms();
        app.refresh();
        app.render_stopwatch();

        let weak = Rc::downgrade(&app);
        preview_switch.connect_state_set(move |_, on| {
            if !on && let Some(app) = weak.upgrade() {
                let id = app
                    .state
                    .borrow()
                    .alarms
                    .iter()
                    .flat_map(|a| {
                        [a.next, a.snoozed_until]
                            .into_iter()
                            .flatten()
                            .map(move |t| (t, a.id))
                    })
                    .min()
                    .map(|v| v.1);
                app.change_alarms(|alarms| {
                    if let Some(a) = alarms.iter_mut().find(|a| Some(a.id) == id) {
                        a.set_enabled(false, Utc::now());
                    }
                });
                return glib::Propagation::Stop;
            }
            glib::Propagation::Proceed
        });
        app.on_click(&quick_alarm, |app| {
            let id = app
                .state
                .borrow()
                .alarms
                .iter()
                .filter_map(|a| a.snoozed_until.or(a.next).map(|t| (t, a.id)))
                .min()
                .map(|v| v.1);
            app.edit_alarm(id);
        });
        app.on_click(&empty_add, |app| app.edit_alarm(None));
        app.on_click(&add_alarm, |app| app.edit_alarm(None));
        app.on_click(&dismiss, |app| app.finish_alert(false));
        app.on_click(&app.snooze, |app| app.finish_alert(true));
        app.on_click(&app.stopwatch_start, |app| {
            app.state.borrow_mut().stopwatch.toggle(Instant::now());
            app.render_stopwatch();
        });
        app.on_click(&export, |app| {
            let state = app.state.borrow();
            let mut last = Duration::ZERO;
            let mut text = String::from("Lap\tSplit\tElapsed\n");
            for (i, &t) in state.stopwatch.laps.iter().enumerate() {
                text.push_str(&format!(
                    "{}\t{}\t{}\n",
                    i + 1,
                    clock::stopwatch_text(t - last),
                    clock::stopwatch_text(t)
                ));
                last = t;
            }
            gtk::Clipboard::get(&gdk::SELECTION_CLIPBOARD).set_text(&text);
        });
        app.on_click(&app.lap, |app| app.add_lap());
        app.on_click(&stopwatch_reset, |app| {
            app.state.borrow_mut().stopwatch = Stopwatch::default();
            app.laps.foreach(|child| app.laps.remove(child));
            app.render_stopwatch();
        });
        app.on_click(&app.timer_start, |app| {
            app.state.borrow_mut().timer.toggle(clock::countdown_now());
            if let Some(application) = app.window.application() {
                if app.state.borrow().timer.running() {
                    let n = gio::Notification::new("Countdown started");
                    n.set_body(Some(&app.timer_time.text()));
                    n.set_default_action("app.open");
                    application.send_notification(Some("timer-running"), &n);
                } else {
                    application.withdraw_notification("timer-running");
                }
            }
            app.sync_waybar();
            app.refresh();
        });
        app.on_click(&timer_reset, |app| {
            if let Some(application) = app.window.application() {
                application.withdraw_notification("timer-running");
            }
            app.state.borrow_mut().timer.reset();
            app.sync_waybar();
            app.refresh();
        });
        for input in [&app.hours, &app.minutes, &app.seconds] {
            let weak = Rc::downgrade(&app);
            input.connect_value_changed(move |_| {
                if let Some(app) = weak.upgrade() {
                    app.set_timer();
                }
            });
        }
        for (minutes, preset) in &preset_buttons {
            let minutes = *minutes;
            app.on_click(preset, move |app| {
                app.hours.set_value(0.0);
                app.minutes.set_value(f64::from(minutes));
                app.seconds.set_value(0.0);
                app.set_timer();
            });
        }
        let weak = Rc::downgrade(&app);
        glib::timeout_add_local(Duration::from_millis(200), move || {
            let Some(app) = weak.upgrade() else {
                return glib::ControlFlow::Break;
            };
            app.tick();
            glib::ControlFlow::Continue
        });
        let weak = Rc::downgrade(&app);
        app.window.add_tick_callback(move |_, _| {
            let Some(app) = weak.upgrade() else {
                return glib::ControlFlow::Break;
            };
            if app.window.is_visible()
                && app.stack.visible_child_name().as_deref() == Some("stopwatch")
                && app.state.borrow().stopwatch.running()
            {
                app.render_stopwatch();
            } else if app.dial.is_mapped()
                && app.prefs.borrow().smooth
                && app.prefs.borrow().seconds
                && gtk::Settings::default().is_some_and(|s| s.is_gtk_enable_animations())
            {
                let now = Local::now();
                if now.timestamp() != app.sample.get().timestamp() {
                    app.refresh();
                } else {
                    app.sample.set(now);
                    app.dial.queue_draw();
                }
            }
            glib::ControlFlow::Continue
        });
        app
    }

    fn on_click(self: &Rc<Self>, button: &gtk::Button, action: impl Fn(&Rc<Self>) + 'static) {
        let weak = Rc::downgrade(self);
        button.connect_clicked(move |_| {
            if let Some(app) = weak.upgrade() {
                action(&app);
            }
        });
    }

    pub fn present(&self) {
        self.window.show_all();
        self.window.present();
        self.refresh();
    }

    pub fn start_timer(&self, total_seconds: u64) {
        let secs = total_seconds.clamp(1, 24 * 3600 - 1);
        let h = secs / 3600;
        let m = (secs % 3600) / 60;
        let s = secs % 60;
        self.hours.set_value(h as f64);
        self.minutes.set_value(m as f64);
        self.seconds.set_value(s as f64);
        let mut timer = Timer::new(Duration::from_secs(secs));
        timer.toggle(clock::countdown_now());
        self.state.borrow_mut().timer = timer;
        self.stack.set_visible_child_name("timer");
        self.present();
        self.sync_waybar();
        if let Some(application) = self.window.application() {
            let n = gio::Notification::new("Countdown started");
            n.set_body(Some(&self.timer_time.text()));
            n.set_default_action("app.open");
            application.send_notification(Some("timer-running"), &n);
        }
    }

    pub fn toggle_timer(&self) {
        self.state.borrow_mut().timer.toggle(clock::countdown_now());
        if let Some(application) = self.window.application() {
            if self.state.borrow().timer.running() {
                let n = gio::Notification::new("Countdown started");
                n.set_body(Some(&self.timer_time.text()));
                n.set_default_action("app.open");
                application.send_notification(Some("timer-running"), &n);
            } else {
                application.withdraw_notification("timer-running");
            }
        }
        self.sync_waybar();
        self.refresh();
    }

    pub fn reset_timer(&self) {
        if let Some(application) = self.window.application() {
            application.withdraw_notification("timer-running");
        }
        self.state.borrow_mut().timer.reset();
        self.sync_waybar();
        self.refresh();
    }

    pub fn add_timer_seconds(&self, seconds: u64) {
        self.state.borrow_mut().timer.add_seconds(seconds);
        self.sync_waybar();
        self.refresh();
    }

    pub fn disable_alarm(self: &Rc<Self>, id: u64) {
        self.change_alarms(|alarms| {
            if let Some(alarm) = alarms.iter_mut().find(|a| a.id == id) {
                alarm.set_enabled(false, Utc::now());
            }
        });
    }

    pub fn snooze_alarm(self: &Rc<Self>, id: u64) {
        let now = Utc::now();
        self.change_alarms(|alarms| {
            if let Some(alarm) = alarms.iter_mut().find(|a| a.id == id) {
                alarm.snooze(now);
            }
        });
    }

    pub fn clear_timer_status(&self) {
        self.write_waybar_status(false);
    }

    fn sync_waybar(&self) {
        self.write_waybar_status(true);
    }

    fn write_waybar_status(&self, include_timer: bool) {
        let now_utc = Utc::now();
        let now_unix = now_utc.timestamp().max(0) as u64;
        let state = self.state.borrow();
        let timer = if include_timer && state.timer.running() {
            let remaining = state.timer.remaining(clock::countdown_now());
            let left = remaining.as_secs() + u64::from(remaining.subsec_nanos() > 0);
            (left > 0).then(|| clock::TimerStatus {
                total: state.timer.duration().as_secs().max(1),
                until: now_unix.saturating_add(left),
                running: true,
            })
        } else {
            None
        };
        let twelve = self.prefs.borrow().twelve;
        let mut count = 0usize;
        let mut soonest: Option<(chrono::DateTime<Utc>, bool, &Alarm)> = None;
        for a in &state.alarms {
            let candidates = [
                a.snoozed_until.map(|t| (t, true)),
                a.next.map(|t| (t, false)),
            ];
            let best_for_alarm = candidates
                .into_iter()
                .flatten()
                .filter(|(t, _)| *t > now_utc)
                .min_by_key(|(t, _)| *t);
            if let Some((t, snoozed)) = best_for_alarm {
                count += 1;
                if soonest.as_ref().is_none_or(|(best, _, _)| t < *best) {
                    soonest = Some((t, snoozed, a));
                }
            }
        }
        let alarm = soonest.map(|(t, snoozed, a)| clock::AlarmStatus {
            id: a.id,
            at: t.timestamp().max(0) as u64,
            label: a.label.clone(),
            time_text: t
                .with_timezone(&Local)
                .format(time_of_day(twelve))
                .to_string(),
            snoozed,
            count,
        });
        let status = clock::ClockStatus { timer, alarm };
        let Ok(json) = serde_json::to_string(&status) else {
            return;
        };
        if include_timer && *self.last_status.borrow() == json {
            return;
        }
        if clock::write_status(&clock::status_path(), &json).is_ok() {
            *self.last_status.borrow_mut() = json;
        }
    }

    fn show_error(&self, error: String) {
        self.error.set_text(&error);
        self.error.show();
    }

    fn change_alarms(self: &Rc<Self>, change: impl FnOnce(&mut Vec<Alarm>)) -> bool {
        let mut alarms = self.state.borrow().alarms.clone();
        change(&mut alarms);
        match clock::save_alarms(&self.alarm_path, &alarms) {
            Ok(()) => {
                self.state.borrow_mut().alarms = alarms;
                self.error.hide();
                self.render_alarms();
                true
            }
            Err(error) => {
                self.show_error(format!("Could not save alarms: {error}"));
                self.render_alarms();
                false
            }
        }
    }

    fn update_summary(&self) {
        let state = self.state.borrow();
        let next = state
            .alarms
            .iter()
            .flat_map(|a| {
                [a.next, a.snoozed_until]
                    .into_iter()
                    .flatten()
                    .map(move |t| (t, a))
            })
            .min_by_key(|v| v.0);
        if let Some((t, a)) = next {
            let local = t.with_timezone(&Local);
            let minutes = (t - Utc::now()).num_minutes().max(0);
            let twelve = self.prefs.borrow().twelve;
            let summary = format!(
                "{} · {} · in {}h {}m",
                if a.label.is_empty() {
                    "Alarm"
                } else {
                    &a.label
                },
                local.format("%a %d %b"),
                minutes / 60,
                minutes % 60
            );
            self.next_alarm.set_markup(&format!(
                "<span size='xx-large' weight='bold'>{}</span>\n<span weight='normal'>{}</span>",
                local.format(time_of_day(twelve)),
                glib::markup_escape_text(&summary)
            ));
            self.preview_switch.set_active(true);
            self.preview_switch.show();
            self.quick_alarm.set_label("Edit alarm");
            self.alarm_summary.set_text(&summary);
        } else {
            self.next_alarm.set_text("No upcoming alarms");
            self.preview_switch.hide();
            self.quick_alarm.set_label("Add alarm");
            self.alarm_summary.set_text("No upcoming alarms");
        }
        self.sync_waybar();
    }
    fn render_alarms(self: &Rc<Self>) {
        self.update_summary();
        self.alarms.foreach(|child| self.alarms.remove(child));
        let twelve = self.prefs.borrow().twelve;
        self.alarms_twelve.set(twelve);
        for alarm in &self.state.borrow().alarms {
            let content = row(12);
            margin(&content, 11);
            let details = column(3);
            let time = label(
                &alarm.time.format(time_of_day(twelve)).to_string(),
                "alarm-time",
            );
            let schedule = if alarm.daily {
                "Daily".into()
            } else if alarm.weekdays == 0 {
                "Once".into()
            } else {
                ["Mo", "Tu", "We", "Th", "Fr", "Sa", "Su"]
                    .into_iter()
                    .enumerate()
                    .filter_map(|(i, d)| (alarm.weekdays & (1 << i) != 0).then_some(d))
                    .collect::<Vec<_>>()
                    .join(" ")
            };
            let name = if alarm.label.is_empty() {
                "Alarm"
            } else {
                &alarm.label
            };
            let info = match alarm.snoozed_until.or(alarm.next) {
                Some(next) => format!(
                    "{name} · {schedule} · {}",
                    next.with_timezone(&Local)
                        .format(&format!("%a, {}", time_of_day(twelve)))
                ),
                None => format!("{name} · {schedule}"),
            };
            let info = label(&info, "muted");
            info.set_ellipsize(gtk::pango::EllipsizeMode::End);
            details.pack_start(&time, false, false, 0);
            details.pack_start(&info, false, false, 0);
            content.pack_start(&details, true, true, 0);
            let toggle = gtk::Switch::new();
            toggle.set_tooltip_text(Some("Enable alarm"));
            toggle.set_active(alarm.enabled());
            toggle.set_valign(gtk::Align::Center);
            let id = alarm.id;
            let weak = Rc::downgrade(self);
            toggle.connect_active_notify(move |toggle| {
                if let Some(app) = weak.upgrade() {
                    app.change_alarms(|alarms| {
                        if let Some(alarm) = alarms.iter_mut().find(|alarm| alarm.id == id) {
                            alarm.set_enabled(toggle.is_active(), Utc::now());
                        }
                    });
                }
            });
            content.pack_start(&toggle, false, false, 0);
            let edit = button("Edit", false);
            self.on_click(&edit, move |app| app.edit_alarm(Some(id)));
            content.pack_start(&edit, false, false, 0);
            let delete = button("Delete", false);
            self.on_click(&delete, move |app| {
                if app.change_alarms(|alarms| alarms.retain(|alarm| alarm.id != id)) {
                    app.state
                        .borrow_mut()
                        .alerts
                        .retain(|alert| alert.alarm != Some(id));
                    app.render_alert();
                }
            });
            content.pack_start(&delete, false, false, 0);
            self.alarms.add(&content);
        }
        self.alarms.show_all();
    }

    fn edit_alarm(self: &Rc<Self>, id: Option<u64>) {
        let saved = self
            .state
            .borrow()
            .alarms
            .iter()
            .find(|alarm| Some(alarm.id) == id)
            .cloned();
        let scheduled = saved
            .as_ref()
            .map_or_else(|| Local::now().time(), |alarm| alarm.time);
        let dialog = gtk::Dialog::with_buttons(
            Some(if id.is_some() {
                "Edit alarm"
            } else {
                "Add alarm"
            }),
            Some(&self.window),
            gtk::DialogFlags::MODAL | gtk::DialogFlags::DESTROY_WITH_PARENT,
            &[
                ("Cancel", gtk::ResponseType::Cancel),
                ("Save alarm", gtk::ResponseType::Accept),
            ],
        );
        dialog.style_context().add_class("dmon-clock-dialog");
        if let Some(save) = dialog.widget_for_response(gtk::ResponseType::Accept) {
            save.style_context().add_class("primary");
        }
        dialog.set_default_response(gtk::ResponseType::Accept);
        let body = dialog.content_area();
        margin(&body, 16);
        body.set_spacing(9);
        let time = row(6);
        let (hour, minute) = (spin(23), spin(59));
        hour.set_value(f64::from(scheduled.hour()));
        minute.set_value(f64::from(scheduled.minute()));
        for (caption, input) in [("Hour", &hour), ("Minute", &minute)] {
            let field = column(3);
            field.pack_start(&label(caption, "muted"), false, false, 0);
            field.pack_start(input, false, false, 0);
            time.pack_start(&field, false, false, 0);
        }
        body.pack_start(&time, false, false, 0);
        let name = gtk::Entry::new();
        name.set_placeholder_text(Some("Alarm name"));
        name.set_max_length(80);
        name.set_activates_default(true);
        if let Some(a) = &saved {
            name.set_text(&a.label);
        }
        body.pack_start(&name, false, false, 0);
        body.add(&label("Repeat on", "muted"));
        let days = row(3);
        let mut weekdays = Vec::new();
        for (i, day) in ["Mo", "Tu", "We", "Th", "Fr", "Sa", "Su"]
            .iter()
            .enumerate()
        {
            let b = gtk::ToggleButton::with_label(day);
            b.set_active(
                saved
                    .as_ref()
                    .is_some_and(|a| a.daily || a.weekdays & (1 << i) != 0),
            );
            days.add(&b);
            weekdays.push(b);
        }
        body.add(&days);
        let snooze = gtk::SpinButton::with_range(1., 60., 1.);
        snooze.set_value(saved.as_ref().map_or(5., |a| f64::from(a.snooze_minutes)));
        let volume = gtk::SpinButton::with_range(0., 100., 5.);
        volume.set_value(saved.as_ref().map_or(100., |a| f64::from(a.volume)));
        let sounds = gtk::ComboBoxText::new();
        for (key, title) in [
            ("", "Dmon chime"),
            ("bell", "System bell"),
            ("silent", "Silent"),
        ] {
            sounds.append(Some(key), title);
        }
        sounds.set_active_id(Some(saved.as_ref().map_or("", |a| a.sound.as_str())));
        for (title, w) in [
            ("Snooze (minutes)", snooze.upcast_ref::<gtk::Widget>()),
            ("Volume (%)", volume.upcast_ref()),
            ("Sound", sounds.upcast_ref()),
        ] {
            let line = row(8);
            line.pack_start(&label(title, "muted"), true, true, 0);
            line.add(w);
            body.add(&line);
        }
        dialog.show_all();
        if dialog.run() == gtk::ResponseType::Accept {
            hour.update();
            minute.update();
            let time = NaiveTime::from_hms_opt(
                hour.value_as_int() as u32,
                minute.value_as_int() as u32,
                0,
            )
            .expect("bounded alarm time");
            let days = weekdays
                .iter()
                .enumerate()
                .fold(0u8, |mask, (i, b)| mask | (u8::from(b.is_active()) << i));
            let sound = sounds.active_id().unwrap_or_default().to_string();
            self.change_alarms(|alarms| {
                if let Some(alarm) = alarms.iter_mut().find(|alarm| Some(alarm.id) == id) {
                    let reschedule = alarm.time != time
                        || alarm.weekdays != days
                        || alarm.daily != (days == 127);
                    alarm.time = time;
                    alarm.label = name.text().trim().to_string();
                    alarm.daily = days == 127;
                    alarm.weekdays = days;
                    alarm.sound = sound.clone();
                    alarm.volume = volume.value_as_int() as u8;
                    alarm.snooze_minutes = snooze.value_as_int() as u8;
                    if reschedule {
                        alarm.set_enabled(alarm.enabled(), Utc::now());
                    }
                } else if id.is_none() {
                    let id = alarms.iter().map(|alarm| alarm.id).max().unwrap_or(0) + 1;
                    let mut alarm = Alarm {
                        id,
                        time,
                        label: name.text().trim().into(),
                        daily: days == 127,
                        weekdays: days,
                        sound,
                        volume: volume.value_as_int() as u8,
                        snooze_minutes: snooze.value_as_int() as u8,
                        next: None,
                        snoozed_until: None,
                    };
                    alarm.set_enabled(true, Utc::now());
                    alarms.push(alarm);
                }
            });
        }
        dialog.close();
    }

    fn add_lap(&self) {
        let mut state = self.state.borrow_mut();
        state.stopwatch.lap(Instant::now());
        let laps = &state.stopwatch.laps;
        self.laps.foreach(|w| self.laps.remove(w));
        let splits: Vec<_> = laps
            .iter()
            .enumerate()
            .map(|(i, t)| *t - if i == 0 { Duration::ZERO } else { laps[i - 1] })
            .collect();
        for (i, split) in splits.iter().enumerate().rev() {
            let line = row(10);
            margin(&line, 8);
            line.pack_start(&label(&format!("Lap {:02}", i + 1), "muted"), true, true, 0);
            if splits.len() > 1 {
                let rank = if Some(split) == splits.iter().min() {
                    "Fastest"
                } else if Some(split) == splits.iter().max() {
                    "Slowest"
                } else {
                    ""
                };
                line.add(&label(rank, "accent"));
            }
            line.add(&label(&clock::stopwatch_text(*split), "world-time"));
            line.add(&label(&clock::stopwatch_text(laps[i]), "muted"));
            self.laps.add(&line);
        }
        self.laps.show_all();
    }

    fn set_timer(&self) {
        let seconds = self.hours.value_as_int() * 3600
            + self.minutes.value_as_int() * 60
            + self.seconds.value_as_int();
        self.state.borrow_mut().timer = Timer::new(Duration::from_secs(seconds as u64));
        self.sync_waybar();
        self.refresh();
    }

    fn render_stopwatch(&self) {
        let state = self.state.borrow();
        self.stopwatch_time.set_text(&clock::stopwatch_text(
            state.stopwatch.elapsed(Instant::now()),
        ));
        let running = state.stopwatch.running();
        self.stopwatch_start.set_label(if running {
            "Pause"
        } else if state.stopwatch.elapsed(Instant::now()) > Duration::ZERO {
            "Resume"
        } else {
            "Start"
        });
        self.lap.set_sensitive(running);
    }

    fn refresh(&self) {
        let now = Utc::now();
        let local = now.with_timezone(&Local);
        self.sample.set(local);
        let p = self.prefs.borrow();
        let format = match (p.twelve, p.seconds) {
            (true, true) => "%I:%M:%S %p",
            (true, false) => "%I:%M %p",
            (false, true) => "%H:%M:%S",
            (false, false) => "%H:%M",
        };
        let digital = matches!(p.face.as_str(), "Digital" | "Flip Clock");
        self.flip.update(local, &p);
        self.local_time.set_visible(p.face != "Flip Clock");
        self.dial.set_visible(!digital);
        if let Some(local) = self.local_time.parent() {
            local.set_vexpand(digital);
        }

        let ctx = self.local_time.style_context();
        if digital {
            ctx.add_class("big-digital")
        } else {
            ctx.remove_class("big-digital")
        }
        let formatted = local.format(format).to_string();
        let style = self.local_time.style_context();
        for (name, active) in [
            ("flip", p.face == "Flip Clock"),
            ("hybrid", p.face == "Hybrid"),
            ("compact", self.window.allocated_width() < 620),
        ] {
            if active {
                style.add_class(name)
            } else {
                style.remove_class(name)
            }
        }
        if p.seconds
            && let Some((left, tail)) = formatted.rsplit_once(':')
        {
            let (sec, suffix) = tail.split_at(2);
            let c = style
                .lookup_color("dmon_accent")
                .unwrap_or_else(|| style.color(gtk::StateFlags::NORMAL));
            self.local_time.set_markup(&format!(
                "{left}:<span foreground='#{:02x}{:02x}{:02x}'>{sec}</span>{suffix}",
                (c.red() * 255.) as u8,
                (c.green() * 255.) as u8,
                (c.blue() * 255.) as u8
            ));
        } else {
            self.local_time.set_text(&formatted);
        }

        self.local_date
            .set_text(&local.format("%A, %d %B %Y").to_string());
        self.timezone
            .set_text(&format!("Local · UTC{}", local.format("%:z")));
        let key = format!(
            "{} {:?} {} {}",
            local.timestamp() / 60,
            p.cities,
            p.twelve,
            self.compare.value_as_int()
        );
        if *self.world_key.borrow() != key {
            self.world_key.replace(key);
            self.update_summary();
            for widget in self.world_detail.children() {
                self.world_detail.remove(&widget);
            }
            for widget in self.world_preview.children().into_iter().skip(1) {
                self.world_preview.remove(&widget);
            }
            for (idx, name) in p.cities.iter().enumerate() {
                let Ok(zone) = name.parse::<chrono_tz::Tz>() else {
                    continue;
                };
                let time = now.with_timezone(&zone);
                let city = name.rsplit('/').next().unwrap_or(name).replace('_', " ");
                let text = time.format(time_of_day(p.twelve)).to_string();
                if idx < 4 {
                    let line = row(8);
                    let place = column(2);
                    place.add(&label(&city, "card-title"));
                    place.add(&label(&time.format("%a, %d %b").to_string(), "muted"));
                    line.pack_start(&place, true, true, 0);
                    line.add(&label(&text, "world-time"));
                    self.world_preview.add(&line);
                }
                let compared =
                    now + chrono::TimeDelta::hours(i64::from(self.compare.value_as_int()));
                let time = compared.with_timezone(&zone);
                let local = compared.with_timezone(&Local);
                let text = time.format(time_of_day(p.twelve)).to_string();
                let line = row(8);
                line.style_context().add_class("clock-card");
                let info = column(4);
                margin(&info, 10);
                info.add(&label(&city, "card-title"));
                use chrono::Offset;
                let diff = time.offset().fix().local_minus_utc() - local.offset().local_minus_utc();
                let detail = label(
                    &format!(
                        "{} · {} · {:+.2} h",
                        name.split('/').next().unwrap_or(name),
                        time.format("%a %d %b · UTC%:z"),
                        diff as f64 / 3600.
                    ),
                    "muted",
                );
                detail.set_line_wrap(true);
                info.add(&detail);
                line.pack_start(&info, true, true, 0);
                let phase = if (6..18).contains(&time.hour()) {
                    "weather-clear-symbolic"
                } else {
                    "weather-clear-night-symbolic"
                };
                line.add(&gtk::Image::from_icon_name(
                    Some(phase),
                    gtk::IconSize::Button,
                ));
                line.add(&label(&text, "world-time"));
                for (glyph, hint, change) in [
                    ("go-up-symbolic", "Move up", -1),
                    ("go-down-symbolic", "Move down", 1),
                    ("edit-delete-symbolic", "Remove", 0),
                ] {
                    let btn = icon(glyph, hint);
                    let prefs = self.prefs.clone();
                    let zone = name.clone();
                    btn.connect_clicked(move |_| {
                        let mut p = prefs.borrow_mut();
                        if let Some(i) = p.cities.iter().position(|n| n == &zone) {
                            if change == 0 {
                                p.cities.remove(i);
                            } else {
                                let j = i.saturating_add_signed(change);
                                if j < p.cities.len() {
                                    p.cities.swap(i, j);
                                }
                            }
                            p.save();
                        }
                    });
                    line.add(&btn);
                }
                self.world_detail.add(&line);
            }
            self.world_detail.show_all();
            self.world_preview.show_all();
        }
        if self.dial.is_mapped() {
            self.dial.queue_draw();
        }
        let state = self.state.borrow();
        let countdown_now = clock::countdown_now();
        let remaining = state.timer.remaining(countdown_now);
        let seconds = remaining.as_secs() + u64::from(remaining.subsec_nanos() > 0);
        self.activity.set_visible(state.timer.running());
        self.activity
            .set_text(&format!("Timer · {}", clock::hms(seconds)));
        self.timer_time.set_text(&clock::hms(seconds));
        let running = state.timer.running();
        self.timer_start.set_label(if running {
            "Pause"
        } else if state.timer.progress(countdown_now) < 1. && seconds > 0 {
            "Resume"
        } else {
            "Start"
        });
        self.timer_start.set_sensitive(running || seconds > 0);
        self.timer_progress
            .set_fraction(state.timer.progress(countdown_now));
        self.timer_fields.set_sensitive(!running);
    }

    fn tick(self: &Rc<Self>) {
        let now = Utc::now();
        let twelve = self.prefs.borrow().twelve;
        let (alarms_changed, timer_finished, new_alert) = {
            let mut state = self.state.borrow_mut();
            let mut due = VecDeque::new();
            for alarm in &mut state.alarms {
                if alarm.take_due(now) {
                    let label = if alarm.label.is_empty() {
                        format!("Alarm · {}", alarm.time.format(time_of_day(twelve)))
                    } else {
                        alarm.label.clone()
                    };
                    due.push_back(Alert {
                        alarm: Some(alarm.id),
                        label,
                    });
                }
            }
            let alarms_changed = !due.is_empty();
            let mut timer_finished = false;
            if state.timer.take_due(clock::countdown_now()) {
                timer_finished = true;
                if let Some(application) = self.window.application() {
                    application.withdraw_notification("timer-running");
                }
                due.push_back(Alert {
                    alarm: None,
                    label: "Timer finished".into(),
                });
            }
            let new_alert = !due.is_empty() && state.alerts.is_empty();
            state.alerts.append(&mut due);
            (alarms_changed, timer_finished, new_alert)
        };
        if alarms_changed || twelve != self.alarms_twelve.get() {
            if alarms_changed
                && let Err(error) =
                    clock::save_alarms(&self.alarm_path, &self.state.borrow().alarms)
            {
                self.show_error(format!("Could not save alarms: {error}"));
            }
            self.render_alarms();
        } else if timer_finished {
            self.sync_waybar();
        }
        if new_alert {
            self.state.borrow_mut().last_ring = None;
            self.render_alert();
            self.present();
        }
        let mut state = self.state.borrow_mut();
        if !state.alerts.is_empty()
            && state
                .last_ring
                .is_none_or(|last| last.elapsed() >= Duration::from_secs(4))
        {
            state.last_ring = Some(Instant::now());
            let alarm = state
                .alerts
                .front()
                .and_then(|a| a.alarm)
                .and_then(|id| state.alarms.iter().find(|a| a.id == id));
            ring(alarm);
        }
        drop(state);
        if self.window.is_visible() {
            self.refresh();
        }
    }

    fn render_alert(&self) {
        let state = self.state.borrow();
        let notification_id = "clock-alert";
        if let Some(alert) = state.alerts.front() {
            self.alert_label.set_text(&alert.label);
            self.snooze.set_visible(alert.alarm.is_some());
            if let Some(a) = state.alarms.iter().find(|a| Some(a.id) == alert.alarm) {
                self.snooze
                    .set_label(&format!("Snooze {} min", a.snooze_minutes));
            }
            self.alert.set_reveal_child(true);
            if let Some(app) = self.window.application() {
                let notification = gio::Notification::new(&alert.label);
                notification.set_default_action("app.open");
                notification.set_body(Some(if alert.alarm.is_some() {
                    "Alarm"
                } else {
                    "Countdown timer"
                }));
                notification.set_priority(gio::NotificationPriority::Urgent);
                app.send_notification(Some(notification_id), &notification);
            }
        } else {
            self.alert.set_reveal_child(false);
            if let Some(app) = self.window.application() {
                app.withdraw_notification(notification_id);
            }
        }
    }

    fn finish_alert(self: &Rc<Self>, snooze: bool) {
        let id = self
            .state
            .borrow()
            .alerts
            .front()
            .and_then(|alert| alert.alarm);
        if snooze && let Some(id) = id {
            let saved = self.change_alarms(|alarms| {
                if let Some(alarm) = alarms.iter_mut().find(|alarm| alarm.id == id) {
                    alarm.snooze(Utc::now());
                }
            });
            if !saved {
                return;
            }
        }
        self.state.borrow_mut().alerts.pop_front();
        self.render_alert();
    }
}

fn ring(alarm: Option<&Alarm>) {
    let kind = Category::Alarms;
    let configured = alarm.map_or(100, |a| a.volume.min(100));
    let volume = (u16::from(configured) * u16::from(kind.level()) / 100) as u8;
    if volume == 0 || alarm.is_some_and(|a| a.sound == "silent") {
        return;
    }

    let mut roots: Vec<PathBuf> = std::env::var_os("DMON_DATA")
        .map(PathBuf::from)
        .into_iter()
        .collect();
    roots.push(glib::user_data_dir().join("dmon"));
    roots.push("/usr/share/dmon".into());
    let chime = roots
        .into_iter()
        .map(|root| root.join("assets/sounds/dmon-notify.wav"))
        .find(|path| path.is_file());
    let bell = PathBuf::from("/usr/share/sounds/freedesktop/stereo/bell.oga");
    let sound = if alarm.is_some_and(|a| a.sound == "bell") && bell.is_file() { Some(bell) } else { chime };
    if let Some(sound) = sound
        && let Ok(mut child) = audio_levels::play(kind, &sound, volume)
    {
        std::thread::spawn(move || {
            let _ = child.wait();
        });
    } else if volume == 100 && let Some(display) = gdk::Display::default() {
        display.beep();
    }
}

fn draw_clock(
    dial: &gtk::DrawingArea,
    cr: &gtk::cairo::Context,
    now: chrono::DateTime<Local>,
    p: &Preferences,
    mark: Option<&gtk::gdk_pixbuf::Pixbuf>,
    cache: &RefCell<Option<(String, gtk::cairo::Pattern)>>,
) {
    let (width, height) = (
        f64::from(dial.allocated_width()),
        f64::from(dial.allocated_height()),
    );
    let radius = width.min(height) * 0.43;
    let style = dial.style_context();
    let fg = style
        .lookup_color("dmon_clock_hands")
        .unwrap_or_else(|| style.color(gtk::StateFlags::NORMAL));
    let accent = style
        .lookup_color(if p.face == "Cyberpunk" {
            "dmon_secondary_accent"
        } else {
            "dmon_accent"
        })
        .unwrap_or(fg);
    let border = style.lookup_color("dmon_border").unwrap_or(fg);
    let set_color = |color: gdk::RGBA| {
        cr.set_source_rgba(color.red(), color.green(), color.blue(), color.alpha())
    };
    cr.translate(width / 2.0, height / 2.0);
    let surface = style.lookup_color("dmon_clock_face").unwrap_or(border);
    let marker = style.lookup_color("dmon_clock_markers").unwrap_or(fg);
    let minute_marker = style.lookup_color("dmon_fg3").unwrap_or(marker);
    let key = format!(
        "{width}/{height}/{}/{}/{}/{fg}/{accent}/{border}/{surface}/{marker}/{minute_marker}",
        p.face,
        p.numerals,
        dial.scale_factor()
    );
    if !cache.borrow().as_ref().is_some_and(|(k, _)| k == &key) {
        cr.push_group();
        set_color(surface);
        cr.new_path();
        cr.arc(0., 0., radius + 6., 0., TAU);
        let _ = cr.fill();
        for (r, color, width) in [(radius + 6., border, 1.5), (radius - 11., border, 0.5)] {
            set_color(color);
            cr.new_path();
            cr.arc(0., 0., r.max(1.), 0., TAU);
            cr.set_line_width(width);
            let _ = cr.stroke();
        }
        if p.face != "Minimal" {
            set_color(accent);
            cr.new_path();
            cr.arc(0., 0., radius + 6., -TAU * 0.27, -TAU * 0.23);
            cr.set_line_width(3.);
            let _ = cr.stroke();
        }
        if let Some(mark) = mark {
            let _ = cr.save();
            cr.translate(-12., -radius * 0.53);
            cr.scale(
                24. / f64::from(mark.width()),
                24. / f64::from(mark.height()),
            );
            cr.set_source_pixbuf(mark, 0., 0.);
            let _ = cr.paint();
            let _ = cr.restore();
        }
        cr.set_line_cap(gtk::cairo::LineCap::Round);
        for tick in 0..60 {
            let major = tick % 5 == 0;
            let angle = f64::from(tick) / 60.0 * TAU;
            if p.face == "Minimal" && !major {
                continue;
            }
            let cardinal = tick % 15 == 0;
            let inner = radius
                - if cardinal {
                    14.
                } else if major {
                    9.
                } else if p.face == "Precision" {
                    5.
                } else {
                    3.
                };
            if major && (p.numerals || p.face == "Classic") {
                let text = if tick == 0 {
                    "12".into()
                } else {
                    (tick / 5).to_string()
                };
                cr.set_font_size((radius * 0.09).max(9.));
                set_color(fg);
                if let Ok(e) = cr.text_extents(&text) {
                    cr.move_to(
                        angle.sin() * (radius - 26.) - e.width() / 2.,
                        -angle.cos() * (radius - 26.) + e.height() / 2.,
                    );
                    let _ = cr.show_text(&text);
                    cr.new_path();
                }
            }

            set_color(if cardinal {
                accent
            } else if major {
                marker
            } else {
                minute_marker
            });
            cr.set_line_width(if major { 2.0 } else { 1.25 });
            cr.move_to(angle.sin() * inner, -angle.cos() * inner);
            cr.line_to(angle.sin() * radius, -angle.cos() * radius);
            let _ = cr.stroke();
        }
        if let Ok(pattern) = cr.pop_group() {
            cache.replace(Some((key, pattern)));
        }
    }
    if let Some((_, pattern)) = cache.borrow().as_ref() {
        let _ = cr.set_source(pattern);
        let _ = cr.paint();
    }
    cr.set_line_cap(gtk::cairo::LineCap::Round);
    let seconds = f64::from(now.second())
        + if p.smooth {
            f64::from(now.nanosecond()) / 1e9
        } else {
            0.
        };
    let (hour, minute, second) = hand_turns(now.hour(), now.minute(), seconds);
    for (turn, length, weight, color) in [
        (hour, 0.49, 5.0, fg),
        (minute, 0.7, 3.0, fg),
        (second, 0.84, 1.5, accent),
    ] {
        if weight == 1.5 && !p.seconds {
            continue;
        }
        cr.new_path();
        let angle = turn * TAU;
        set_color(color);
        cr.set_line_width(weight);
        cr.move_to(0.0, 0.0);
        cr.line_to(
            angle.sin() * radius * length,
            -angle.cos() * radius * length,
        );
        let _ = cr.stroke();
    }
    set_color(accent);
    cr.new_path();
    cr.arc(0.0, 0.0, (radius * 0.035).clamp(4., 10.), 0.0, TAU);
    let _ = cr.fill();
    set_color(surface);
    cr.new_path();
    cr.arc(0., 0., (radius * 0.017).clamp(2., 5.), 0., TAU);
    let _ = cr.fill();
}

fn row(spacing: i32) -> gtk::Box {
    gtk::Box::new(gtk::Orientation::Horizontal, spacing)
}
fn column(spacing: i32) -> gtk::Box {
    gtk::Box::new(gtk::Orientation::Vertical, spacing)
}

fn margin(widget: &impl IsA<gtk::Widget>, pixels: i32) {
    widget.set_margin_start(pixels);
    widget.set_margin_end(pixels);
    widget.set_margin_top(pixels);
    widget.set_margin_bottom(pixels);
}

fn button(text: &str, primary: bool) -> gtk::Button {
    let button = gtk::Button::with_label(text);
    button.set_valign(gtk::Align::Center);
    if primary {
        button.style_context().add_class("primary");
    }
    button
}

fn label(text: &str, class: &str) -> gtk::Label {
    let label = gtk::Label::new(Some(text));
    label.style_context().add_class(class);
    label.set_xalign(0.0);
    label
}

fn spin(max: i32) -> gtk::SpinButton {
    let input = gtk::SpinButton::with_range(0.0, f64::from(max), 1.0);
    input.set_numeric(true);
    input.set_width_chars(2);
    input
}

fn centered_readout() -> gtk::Label {
    let readout = label("", "readout");
    readout.set_xalign(0.5);
    readout
}

fn card_with_controls(display: &gtk::Label, buttons: &[&gtk::Button]) -> gtk::Box {
    let card = column(12);
    card.style_context().add_class("clock-card");
    let controls = row(8);
    controls.set_halign(gtk::Align::Center);
    for button in buttons {
        controls.pack_start(*button, false, false, 0);
    }
    display.set_margin_top(21);
    controls.set_margin_bottom(19);
    card.pack_start(display, true, true, 0);
    card.pack_start(&controls, false, false, 0);
    card
}

fn scroll_list(list: &gtk::ListBox) -> gtk::ScrolledWindow {
    list.set_selection_mode(gtk::SelectionMode::None);
    list.style_context().add_class("clock-list");
    let scroll = gtk::ScrolledWindow::new(None::<&gtk::Adjustment>, None::<&gtk::Adjustment>);
    scroll.set_policy(gtk::PolicyType::Never, gtk::PolicyType::Automatic);
    scroll.add(list);
    scroll
}

fn dashboard_card(parent: &gtk::Box, title: &str) -> gtk::Box {
    let frame = column(0);
    frame.style_context().add_class("clock-card");
    let body = column(10);
    margin(&body, 16);
    body.pack_start(&label(title, "card-title"), false, false, 0);
    frame.add(&body);
    parent.pack_start(&frame, false, false, 0);
    body
}

fn update_weather(label: &gtk::Label, location: &str, twelve: bool) {
    let location = location.to_owned();
    let url = format!(
        "https://wttr.in/{}?format=%c+%t+%C",
        glib::uri_escape_string(&location, None::<&str>, false)
    );
    label.set_tooltip_text(Some(location.as_str()));
    let target = label.downgrade();
    glib::MainContext::default().spawn_local(async move {
        let cmd = gio::Subprocess::newv(
            &["curl", "-fsS", "--max-time", "8", &url].map(std::ffi::OsStr::new),
            gio::SubprocessFlags::STDOUT_PIPE | gio::SubprocessFlags::STDERR_SILENCE,
        );
        let mut result = None;
        if let Ok(cmd) = cmd
            && let Ok((Some(out), _)) = cmd.communicate_utf8_future(None).await
            && cmd.is_successful()
        {
            let text = out.trim();
            if text.contains('°') && text.chars().count() < 80 {
                result = Some(text.to_owned());
            }
        }
        if let Some(label) = target.upgrade()
            && label.tooltip_text().as_deref() == Some(location.as_str())
        {
            label.set_line_wrap(true);
            label.set_text(&format!(
                "{}\n{} · {}",
                location,
                result.as_deref().unwrap_or("Weather unavailable"),
                Local::now().format(time_of_day(twelve))
            ));
        }
    });
}

/// A time of day in the format chosen by the 12-hour time setting.
fn time_of_day(twelve: bool) -> &'static str {
    if twelve { "%I:%M %p" } else { "%H:%M" }
}

fn hand_turns(hour: u32, minute: u32, seconds: f64) -> (f64, f64, f64) {
    let minutes = f64::from(minute) + seconds / 60.;
    (
        (f64::from(hour % 12) + minutes / 60.) / 12.,
        minutes / 60.,
        seconds / 60.,
    )
}
#[cfg(test)]
mod dial_tests {
    use super::*;
    #[test]
    fn analog_positions_match_displayed_timestamp() {
        let (h, m, s) = hand_turns(23, 24, 36.);
        assert!((h * 360. - 342.3).abs() < 1e-9);
        assert!((m * 360. - 147.6).abs() < 1e-9);
        assert!((s * 360. - 216.).abs() < 1e-9);
        assert_eq!(hand_turns(12, 0, 0.), (0., 0., 0.));
    }
    #[test]
    fn times_follow_the_12_hour_setting() {
        let t = NaiveTime::from_hms_opt(19, 5, 0).unwrap();
        assert_eq!(t.format(time_of_day(true)).to_string(), "07:05 PM");
        assert_eq!(t.format(time_of_day(false)).to_string(), "19:05");
    }
}
