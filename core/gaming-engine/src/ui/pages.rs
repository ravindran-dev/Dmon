use super::*;
use chrono::{DateTime, Local, Utc};

fn put_button<W>(container: &Row, hub: &Rc<Hub>, title: &str, classes: &str, glyph: &str, action: W)
where
    W: Fn(&Rc<Hub>) + 'static,
{
    let hub = Rc::downgrade(hub);
    add(
        container,
        &button(title, classes, glyph, move || {
            if let Some(hub) = hub.upgrade() {
                action(&hub)
            }
        }),
    );
}
fn action<W>(hub: &Rc<Hub>, title: &str, classes: &str, glyph: &str, callback: W) -> gtk::Button
where
    W: Fn(&Rc<Hub>) + 'static,
{
    let hub = Rc::downgrade(hub);
    button(title, classes, glyph, move || {
        if let Some(hub) = hub.upgrade() {
            callback(&hub)
        }
    })
}
fn browser(hub: &Rc<Hub>, title: &str, url: &str, classes: &str) -> gtk::Button {
    let url = url.to_owned();
    action(hub, title, classes, "web-browser-symbolic", move |hub| {
        hub.open(&url);
    })
}
fn stamp(value: u64, format: &str) -> String {
    i64::try_from(value)
        .ok()
        .filter(|v| *v > 0 && *v < 4102444800)
        .and_then(|v| DateTime::<Utc>::from_timestamp(v, 0))
        .map(|date| date.with_timezone(&Local).format(format).to_string())
        .unwrap_or_default()
}
fn gib(bytes: u64) -> String {
    format!("{:.1} GiB", bytes as f64 / 1_073_741_824.)
}

impl Hub {
    pub(super) fn header(self: &Rc<Self>) -> gtk::HeaderBar {
        let header = style(gtk::HeaderBar::new(), "gaming-header");
        header.set_title(Some("Dmon Gaming Hub"));
        let brand = row(10);
        add(&brand, &self.logo);
        add(&brand, &label("dmon", "brand"));
        add(&brand, &gtk::Separator::new(gtk::Orientation::Vertical));
        add(&brand, &label("Gaming Hub", "app-title"));
        header.pack_start(&brand);
        let search = style(row(6), "header-search");
        fill(&search, &self.search);
        let shortcut = label("Ctrl K", "muted keycap");
        shortcut.set_valign(gtk::Align::Center);
        add(&search, &shortcut);
        header.set_custom_title(Some(&search));
        let actions = row(8);
        actions.set_valign(gtk::Align::Center);
        let group = style(row(0), "header-actions");
        let profile = style(row(7), "header-profile");
        let gauge = style(row(0), "profile-emblem");
        gauge.set_valign(gtk::Align::Center);
        fill(&gauge, &glyph("power-gauge", 15));
        add(&profile, &gauge);
        add(&profile, &self.profile_status);
        add(&group, &profile);
        add(
            &group,
            &style(
                gtk::Separator::new(gtk::Orientation::Vertical),
                "profile-divider",
            ),
        );
        self.header_settings.set_tooltip_text(Some("Settings"));
        if let Some(a) = self.header_settings.accessible() {
            a.set_name("Settings")
        }
        self.header_settings
            .add(&glyph("emblem-system-symbolic", 16));
        let weak = Rc::downgrade(self);
        self.header_settings.connect_clicked(move |_| {
            if let Some(hub) = weak.upgrade() {
                hub.navigate("Settings")
            }
        });
        add(&group, &self.header_settings);
        add(&actions, &group);
        let controls = style(row(2), "window-controls");
        controls.set_homogeneous(true);
        for (kind, title) in [
            ("minimize", "Minimize"),
            ("maximize", "Maximize"),
            ("close", "Close"),
        ] {
            let weak = Rc::downgrade(self);
            let button = actions::window_button(kind, title, move || {
                if let Some(hub) = weak.upgrade() {
                    match kind {
                        "minimize" => hub.minimize(),
                        "maximize" => hub.toggle_maximize(),
                        _ => hub.win.close(),
                    }
                }
            });
            fill(&controls, &button);
        }
        add(&actions, &controls);
        header.pack_end(&actions);
        header
    }
    pub(super) fn rail(self: &Rc<Self>) -> Row {
        let rail = style(col(4), "rail");
        rail.set_size_request(160, -1);
        let footer = style(col(6), "rail-footer");
        for (index, (name, glyph)) in PAGES.iter().enumerate() {
            if index == 4 {
                add(
                    &rail,
                    &style(
                        gtk::Separator::new(gtk::Orientation::Horizontal),
                        "rail-divider",
                    ),
                );
            }
            let button = action(self, name, "nav-link", glyph, move |hub| hub.navigate(name));
            if let Some(child) = button
                .child()
                .and_then(|w| w.downcast::<gtk::Box>().ok())
                .and_then(|row| row.children().first().cloned())
            {
                child.style_context().add_class("nav-icon");
            }
            add(if *name == "Settings" { &footer } else { &rail }, &button);
            self.nav.borrow_mut().insert(name.to_string(), button);
        }
        let host = platform::read("/sys/class/dmi/id/product_name");
        if !host.is_empty() {
            add(
                &footer,
                &style(
                    gtk::Separator::new(gtk::Orientation::Horizontal),
                    "rail-divider",
                ),
            );
            let machine = style(row(7), "rail-system");
            add(&machine, &glyph("launch-gpu", 15));
            let text = wrapped(&host, "muted");
            text.set_max_width_chars(15);
            fill(&machine, &text);
            add(&footer, &machine);
        }
        rail.pack_end(&footer, false, false, 0);
        rail
    }
    fn section<W: IsA<gtk::Widget>>(
        self: &Rc<Self>,
        name: &str,
        glyph: &str,
        body: &W,
        destination: Option<&str>,
        side: bool,
    ) -> Row {
        let more = destination.map(|where_| {
            let page = where_.to_owned();
            action(
                self,
                &format!("Open {where_}"),
                "tool-icon",
                "go-next-symbolic",
                move |hub| hub.navigate(&page),
            )
        });
        panel(name, glyph, body, side, more.as_ref())
    }
    pub(super) fn make_sidebar(self: &Rc<Self>) {
        let performance = col(8);
        let metrics = row(5);
        metrics.set_homogeneous(true);
        for tile in [&self.cpu, &self.gpu, &self.ram] {
            fill(&metrics, &tile.row);
        }
        add(&performance, &metrics);
        let controls = style(col(0), "performance-controls");
        let fps = gtk::ComboBoxText::new();
        fps.append(Some("0"), "Uncapped");
        for value in platform::FPS {
            fps.append(Some(&value.to_string()), &format!("{value} FPS"));
        }
        let configured = self.data.borrow().saved["options"]["fps"]
            .as_i64()
            .unwrap_or_default();
        let hud = platform::which("mangohud").is_some();
        fps.set_active_id(Some(&if hud { configured } else { 0 }.to_string()));
        fps.set_sensitive(hud);
        fps.set_tooltip_text(Some(if hud {
            "Applied on launch through MangoHud"
        } else {
            "Requires MangoHud"
        }));
        let weak = Rc::downgrade(self);
        fps.connect_changed(move |value| {
            if let Some(hub) = weak.upgrade() {
                hub.set_option(
                    "fps",
                    json!(
                        value
                            .active_id()
                            .and_then(|v| v.parse::<i64>().ok())
                            .unwrap_or_default()
                    ),
                );
            }
        });
        let boost = gtk::Switch::new();
        let available = platform::which("gamemoderun").is_some();
        boost.set_sensitive(available);
        boost.set_active(available && self.option("boost"));
        boost.set_tooltip_text(Some(if available {
            "Request GameMode on launch"
        } else {
            "Requires Feral GameMode"
        }));
        let weak = Rc::downgrade(self);
        boost.connect_active_notify(move |widget| {
            if let Some(hub) = weak.upgrade() {
                hub.set_option("boost", json!(widget.is_active()));
            }
        });
        let choose = gtk::SizeGroup::new(gtk::SizeGroupMode::Horizontal);
        for field in [&fps, &self.profile, &self.fan] {
            field.set_width_request(121);
            choose.add_widget(field);
        }
        for (name, id) in [
            ("Auto", "auto"),
            ("Max", "max"),
            ("Firmware managed", "unknown"),
        ] {
            self.fan.append(Some(id), name);
        }
        self.fan.set_active_id(Some("unknown"));
        let weak = Rc::downgrade(self);
        self.profile.connect_changed(move |widget| {
            if let Some(hub) = weak.upgrade()
                && let Some(id) = widget.active_id()
            {
                hub.change_profile(id.to_string())
            }
        });
        let weak = Rc::downgrade(self);
        self.fan.connect_changed(move |widget| {
            if let Some(hub) = weak.upgrade()
                && let Some(id) = widget.active_id()
            {
                hub.change_fans(&id)
            }
        });
        for (title, symbol, widget) in [
            ("FPS limit", "launch-overlay", fps.upcast::<gtk::Widget>()),
            ("GameMode", "input-gaming-symbolic", boost.upcast()),
            (
                "Power profile",
                "power-gauge",
                self.profile.clone().upcast(),
            ),
            ("Fans", "system-run-symbolic", self.fan.clone().upcast()),
        ] {
            let line = style(row(6), "control-row");
            add(&line, &style(glyph(symbol, 15), "section-icon"));
            fill(&line, &label(title, ""));
            if let Some(a) = widget.accessible() {
                a.set_name(title)
            }
            widget.set_valign(gtk::Align::Center);
            add(&line, &widget);
            add(&controls, &line);
        }
        add(&performance, &controls);
        let fans = style(row(6), "fan-readings");
        add(
            &fans,
            &style(glyph("system-run-symbolic", 12), "card-meta-icon"),
        );
        fill(&fans, &self.fan_status);
        add(&performance, &fans);
        let panel = self.section(
            "Performance",
            "launch-overlay",
            &performance,
            Some("Settings"),
            true,
        );
        self.size.add_widget(&panel);
        add(&self.sidebar, &panel);
        add(
            &self.sidebar,
            &self.section(
                "Downloads",
                "folder-download-symbolic",
                &self.downloads,
                Some("Downloads"),
                true,
            ),
        );
        add(
            &self.sidebar,
            &self.section(
                "Controller",
                "input-gaming-symbolic",
                &self.controller,
                None,
                true,
            ),
        );
        add(
            &self.sidebar,
            &self.section(
                "Friends & Party",
                "system-users-symbolic",
                &status("Steam chat and invites"),
                Some("Friends & Party"),
                true,
            ),
        );
        self.draw_controllers();
        self.draw_download_widgets();
    }
    pub(super) fn draw_controllers(&self) {
        clear(&self.controller);
        let data = self.data.borrow();
        if data.controllers.is_empty() {
            add(&self.controller, &status("No controller connected"));
        }
        for name in &data.controllers {
            let controller = row(8);
            add(
                &controller,
                &style(glyph("input-gaming-symbolic", 25), "section-icon"),
            );
            let detail = col(3);
            add(&detail, &clipped(name, "strong", 23));
            add(&detail, &label("Connected", "good"));
            fill(&controller, &detail);
            add(&self.controller, &controller);
        }
        self.controller.show_all();
    }
    pub(super) fn draw_download_widgets(self: &Rc<Self>) {
        self.draw_downloads(&self.downloads, true);
    }
    fn draw_downloads(self: &Rc<Self>, box_: &Row, compact: bool) {
        clear(box_);
        let data = self.data.borrow();
        let mut transfers = data.transfers.values().cloned().collect::<Vec<_>>();
        transfers.sort_by_key(|item| item.pid.is_none());
        let steam = data
            .steam
            .iter()
            .filter(|title| title.downloading())
            .cloned()
            .collect::<Vec<_>>();
        drop(data);
        let epic_row = |item: &stores::Transfer| {
            let transfer = style(col(5), "download-item");
            let head = row(5);
            fill(&head, &clipped(&item.name, "strong", 30));
            if item.pid.is_none() || item.intent.is_empty() {
                let classes = if compact {
                    "download-control tool-icon"
                } else {
                    "download-control"
                };
                if item.pid.is_none() {
                    let id = item.id.clone();
                    let title = item.name.clone();
                    put_button(
                        &head,
                        self,
                        "Resume",
                        classes,
                        "media-playback-start-symbolic",
                        move |hub| hub.start_download(&id, &title),
                    );
                } else {
                    let id = item.id.clone();
                    put_button(
                        &head,
                        self,
                        "Pause",
                        classes,
                        "media-playback-pause-symbolic",
                        move |hub| hub.stop_download(&id, "pause"),
                    );
                }
                let id = item.id.clone();
                put_button(
                    &head,
                    self,
                    "Cancel",
                    &format!("{classes} cancel-download"),
                    "window-close-symbolic",
                    move |hub| hub.stop_download(&id, "cancel"),
                );
            }
            add(&transfer, &head);
            let game = Game {
                id: item.id.clone(),
                kind: "Epic Games".into(),
                ..Game::default()
            };
            if let Some((name, progress)) = self.download(&game) {
                add(
                    &transfer,
                    &self.download_meter(&name, progress, "Epic Games", false),
                );
            }
            add(box_, &transfer);
        };
        let steam_row = |title: &discovery::SteamTitle| {
            let transfer = style(col(5), "download-item");
            add(&transfer, &clipped(&title.name, "strong", 30));
            let game = Game {
                id: title.appid.clone(),
                kind: "Steam".into(),
                ..Game::default()
            };
            if let Some((name, progress)) = self.download(&game) {
                let (done, total) = if title.downloaded < title.to_download {
                    (title.downloaded, title.to_download)
                } else {
                    (title.staged, title.to_stage)
                };
                let mut detail = if total > 0 {
                    format!("{} / {}", gib(done), gib(total))
                } else {
                    "Steam".into()
                };
                if title.downloaded < title.to_download
                    && let Some(rate) = self.data.borrow().rates.get(&title.appid)
                {
                    detail.push_str(&format!("  ·  {:.1} MiB/s", rate / 1_048_576.));
                }
                add(
                    &transfer,
                    &self.download_meter(&name, progress, &detail, false),
                );
            }
            add(box_, &transfer);
        };
        // Running Epic transfers first, then Steam, then anything paused.
        let running = transfers.iter().filter(|item| item.pid.is_some()).count();
        let mut left = if compact { 2 } else { usize::MAX };
        for item in transfers.iter().take(running.min(left)) {
            epic_row(item);
        }
        left -= running.min(left);
        for title in steam.iter().take(left) {
            steam_row(title);
        }
        left -= steam.len().min(left);
        for item in transfers.iter().skip(running).take(left) {
            epic_row(item);
        }
        let total = transfers.len() + steam.len();
        if total == 0 {
            let msg = if actions::has_steam() || stores::legendary().is_some() {
                "No active game downloads"
            } else {
                "Connect Steam or Epic to manage downloads"
            };
            if compact {
                add(box_, &status(msg));
            } else {
                add(box_, &wrapped(&format!("{msg}."), "muted"));
            }
        }
        if compact && total > 2 {
            add(
                box_,
                &label(&format!("{} more in Downloads", total - 2), "muted"),
            );
        }
        if !compact && actions::has_steam() {
            put_button(
                box_,
                self,
                "Manage in Steam",
                "",
                "folder-download-symbolic",
                |hub| {
                    hub.steam("steam://nav/downloads");
                },
            );
        }
        box_.show_all();
    }
    fn download_meter(
        &self,
        name: &str,
        fraction: Option<f64>,
        source: &str,
        compact: bool,
    ) -> Row {
        let body = col(4);
        let mut description = match fraction {
            Some(v) if compact => format!("{:.0}% · {name}", v * 100.),
            Some(v) => format!("{name}  ·  {:.0}%", v * 100.),
            None => name.to_owned(),
        };
        if !source.is_empty() {
            description.push_str("  ·  ");
            description.push_str(source);
        }
        if compact {
            add(&body, &clipped(&description, "muted", 18));
        } else {
            add(&body, &wrapped(&description, "muted"));
        }
        if let Some(fraction) = fraction {
            add(&body, &meter(fraction).0);
        }
        body
    }
    pub(super) fn draw(self: &Rc<Self>) {
        if self.closed.get() {
            return;
        }
        let page = self.data.borrow().page.clone();
        let selected = match page.as_str() {
            "Game" => self.data.borrow().detail_back.0.clone(),
            "Epic Search" => "Store".into(),
            _ => page.clone(),
        };
        let settings = self.header_settings.style_context();
        if selected == "Settings" {
            settings.add_class("current");
        } else {
            settings.remove_class("current");
        }
        for (name, button) in self.nav.borrow().iter() {
            if name == &selected {
                button.style_context().add_class("current");
            } else {
                button.style_context().remove_class("current");
            }
        }
        if let Some(old) = self.hero.borrow_mut().take() {
            self.size.remove_widget(&old)
        }
        clear(&self.page);
        match page.as_str() {
            "Library" => add(&self.page, &self.library(false)),
            "Game" => self.game_page(),
            "Store" => self.store_page(),
            "Epic Search" => self.epic_results(),
            "Game Pass" => {
                let hero=self.empty_hero("Xbox Game Pass","Play supported cloud titles in your browser. Sign in to Xbox to see what’s available.",
                    action(self, "Open Xbox Cloud Gaming", "primary", "applications-games-symbolic", |hub| {
                        hub.open(platform::CLOUD);
                    }),None);
                add(&self.page, &hero);
            }
            "Achievements" => self.achievements_page(),
            "Friends & Party" => {
                let content = col(8);
                add(
                    &content,
                    &wrapped(
                        "Use your signed-in Steam session to chat, see who’s playing, and manage invites.",
                        "muted",
                    ),
                );
                if actions::has_steam() {
                    put_button(
                        &content,
                        self,
                        "Open Steam Friends",
                        "primary",
                        "system-users-symbolic",
                        |hub| {
                            hub.steam("steam://open/friends");
                        },
                    );
                }
                add(
                    &content,
                    &browser(
                        self,
                        "Open Steam Web Chat",
                        "https://steamcommunity.com/chat/",
                        "",
                    ),
                );
                add(
                    &self.page,
                    &self.section(
                        "Friends & Party",
                        "system-users-symbolic",
                        &content,
                        None,
                        false,
                    ),
                );
            }
            "Downloads" => {
                let content = col(10);
                self.draw_downloads(&content, false);
                add(
                    &self.page,
                    &self.section(
                        "Game Downloads",
                        "folder-download-symbolic",
                        &content,
                        None,
                        false,
                    ),
                );
            }
            "Settings" => self.settings_page(),
            _ => self.home(),
        }
        self.page.show_all();
    }
    fn emblem(&self, game: &Game, size: i32) -> Option<gdk_pixbuf::Pixbuf> {
        let theme = gtk::IconTheme::default()?;
        if let Some(icon) = game.app.as_ref().and_then(|app| app.icon())
            && let Some(info) = theme.lookup_by_gicon(&icon, size, gtk::IconLookupFlags::FORCE_SIZE)
                && let Ok(pix) = info.load_icon() {
                    return Some(pix);
                }
        let (r, g, b) = palette("accent");
        theme
            .lookup_icon("input-gaming-symbolic", size, gtk::IconLookupFlags::FORCE_SIZE)?
            .load_symbolic(&gdk::RGBA::new(r, g, b, 1.), None, None, None)
            .ok()
            .map(|(image, _)| image)
    }
    fn game_art(self: &Rc<Self>, game: Option<&Game>, role: &str, height: i32) -> gtk::DrawingArea {
        let hero = role == "banner";
        let local = game.and_then(|game| {
            if hero {
                game.banner.clone().or_else(|| game.cover.clone())
            } else {
                game.cover.clone()
            }
        });
        let provider = game.and_then(|game| match game.kind.as_str() {
            "Steam" => Some("steam"),
            "Epic Games" => Some("epic"),
            _ => None,
        });
        let key = game
            .zip(provider)
            .filter(|(game, _)| !game.id.is_empty())
            .map(|(game, provider)| (provider.to_owned(), game.id.clone(), role.to_owned()));
        let cache = key
            .as_ref()
            .map(|(provider, id, role)| {
                platform::cache()
                    .join("gaming-art")
                    .join(format!("{provider}-{id}-{role}"))
            })
            .filter(|path| path.is_file());
        let fallback = game
            .is_none()
            .then(|| platform::assets().join("expedition.jpg"));
        let path = local.as_ref().or(cache.as_ref()).or(fallback.as_ref());
        let (art, pix) = artwork(
            height,
            hero,
            path.map(PathBuf::as_path),
            game.and_then(|game| self.emblem(game, if hero { 84 } else { 38 })),
        );
        if path.is_none()
            && let Some(key) = key
        {
            let mut state = self.data.borrow_mut();
            if !state.artwork_tried.contains(&key) && !state.artwork_inflight.contains(&key) {
                state.artwork_inflight.insert(key.clone());
                drop(state);
                let task = key.clone();
                let weak = Rc::downgrade(self);
                let weak_art = art.downgrade();
                async_task(
                    move || stores::artwork(&task.0, &task.1, &task.2),
                    move |path| {
                        let Some(hub) = weak.upgrade() else { return };
                        let mut state = hub.data.borrow_mut();
                        state.artwork_inflight.remove(&key);
                        state.artwork_tried.insert(key);
                        drop(state);
                        if let Some(path) = path {
                            if let Some(art) = weak_art.upgrade() {
                                *pix.borrow_mut() = read_art(&path, hero);
                                art.queue_draw();
                            } else {
                                hub.draw();
                            }
                        }
                    },
                );
            }
        }
        art
    }
    fn hero_base(
        self: &Rc<Self>,
        game: Option<&Game>,
        heading: &str,
        caption: &str,
        detail: bool,
        primary: &gtk::Button,
        secondary: Option<&gtk::Button>,
    ) -> gtk::Overlay {
        let hero = style(
            gtk::Overlay::new(),
            if detail { "hero detail-hero" } else { "hero" },
        );
        hero.add(&self.game_art(game, "banner", if detail { 200 } else { 223 }));
        let body = style(col(7), "hero-copy");
        body.set_halign(gtk::Align::Start);
        body.set_valign(gtk::Align::Center);
        if let Some(game) = game {
            let badge = style(label(&game.kind.to_uppercase(), "eyebrow"), "badge");
            badge.set_halign(gtk::Align::Start);
            add(&body, &badge);
        }
        let title = wrapped(heading, "hero-title");
        title.set_max_width_chars(24);
        title.set_lines(2);
        title.set_ellipsize(gtk::pango::EllipsizeMode::End);
        add(&body, &title);
        if !caption.is_empty() {
            let copy = wrapped(caption, "muted hero-description");
            copy.set_size_request(242, -1);
            copy.set_max_width_chars(36);
            add(&body, &copy);
        }
        if let Some(game) = game
            && let Some((name, progress)) = self.download(game)
        {
            add(&body, &self.download_meter(&name, progress, "", true));
        }
        let buttons = style(row(8), "hero-buttons");
        add(&buttons, primary);
        if let Some(secondary) = secondary {
            add(&buttons, secondary);
        }
        add(&body, &buttons);
        hero.add_overlay(&body);
        if game.is_some()
            && !detail
            && self
                .data
                .borrow()
                .games
                .iter()
                .filter(|game| game.installed)
                .count()
                > 1
        {
            let controls = style(row(4), "hero-control");
            controls.set_halign(gtk::Align::End);
            controls.set_valign(gtk::Align::End);
            put_button(
                &controls,
                self,
                "Previous game",
                "tool-icon",
                "go-previous-symbolic",
                |hub| hub.cycle(-1),
            );
            put_button(
                &controls,
                self,
                "Next game",
                "tool-icon",
                "go-next-symbolic",
                |hub| hub.cycle(1),
            );
            hero.add_overlay(&controls);
        }
        hero
    }
    fn empty_hero(
        self: &Rc<Self>,
        heading: &str,
        caption: &str,
        first: gtk::Button,
        second: Option<gtk::Button>,
    ) -> gtk::Overlay {
        self.hero_base(None, heading, caption, false, &first, second.as_ref())
    }
    fn game_hero(self: &Rc<Self>, game: &Game, detail: bool) -> gtk::Overlay {
        let (title, icon) = self.game_action(game);
        let launch = game.clone();
        let first = action(self, title, "primary", icon, move |hub| {
            hub.launch_game(launch.clone())
        });
        let selected = game.clone();
        let second = if detail && game.kind == "Custom" {
            action(
                self,
                "Edit game",
                "",
                "document-edit-symbolic",
                move |hub| hub.edit_game(Some(selected.clone())),
            )
        } else if detail {
            let favorite = self.favorites().contains(&game.key);
            action(
                self,
                if favorite {
                    "Remove Favorite"
                } else {
                    "Favorite"
                },
                "",
                if favorite {
                    "starred-symbolic"
                } else {
                    "non-starred-symbolic"
                },
                move |hub| hub.favorite(&selected),
            )
        } else {
            action(self, "Game details", "", "view-list-symbolic", move |hub| {
                hub.select(&selected)
            })
        };
        let caption = [
            if self.download(game).is_some() {
                ""
            } else {
                &game.status
            },
            &game.genre,
        ]
        .into_iter()
        .filter(|word| !word.is_empty())
        .collect::<Vec<_>>()
        .join("  ·  ");
        self.hero_base(
            Some(game),
            &game.name,
            &caption,
            detail,
            &first,
            Some(&second),
        )
    }
    fn cycle(self: &Rc<Self>, step: isize) {
        let mut data = self.data.borrow_mut();
        let titles = data
            .games
            .iter()
            .filter(|game| game.installed)
            .map(|game| game.key.clone())
            .collect::<Vec<_>>();
        if titles.is_empty() {
            return;
        }
        let current = titles
            .iter()
            .position(|id| id == &data.selection)
            .unwrap_or_default();
        data.selection =
            titles[(current as isize + step).rem_euclid(titles.len() as isize) as usize].clone();
        drop(data);
        self.draw();
    }
    fn home(self: &Rc<Self>) {
        let hero = if let Some(game) = self.selection() {
            self.game_hero(&game, false)
        } else {
            self.empty_hero(
                "Ready to play",
                "Add a game to your library or find something new to play.",
                action(self, "Add Game", "primary", "list-add-symbolic", |hub| {
                    hub.edit_game(None)
                }),
                Some(action(
                    self,
                    "Connect Stores",
                    "",
                    "system-software-install-symbolic",
                    |hub| hub.navigate("Store"),
                )),
            )
        };
        add(&self.page, &hero);
        self.size.add_widget(&hero);
        *self.hero.borrow_mut() = Some(hero);
        add(&self.page, &self.library(true));
        let lower = row(14);
        lower.set_homogeneous(true);
        fill(
            &lower,
            &self.section(
                "Recent Activity",
                "document-open-recent-symbolic",
                &self.activity(),
                None,
                false,
            ),
        );
        fill(
            &lower,
            &self.section(
                "Achievements",
                "emblem-favorite-symbolic",
                &self.milestones(true),
                Some("Achievements"),
                false,
            ),
        );
        add(&self.page, &lower);
    }
    fn set_filter(self: &Rc<Self>, filter: &str) {
        let mut data = self.data.borrow_mut();
        data.filter = filter.to_owned();
        data.library_limit = 30;
        drop(data);
        self.draw();
        self.resolve_steam();
    }
    fn library(self: &Rc<Self>, compact: bool) -> Row {
        let data = self.data.borrow();
        let (all, filter, query, limit) = (
            data.games.clone(),
            data.filter.clone(),
            data.query.clone(),
            data.library_limit,
        );
        drop(data);
        let section = style(col(8), "panel library-panel");
        let title = style(row(8), "panel-head");
        add(
            &title,
            &style(glyph("view-grid-symbolic", 16), "section-icon"),
        );
        fill(&title, &label("Game Library", "section"));
        for (label, options) in [
            (
                "Source",
                all.iter()
                    .filter(|game| game.kind != "Launcher")
                    .map(|game| game.kind.as_str())
                    .collect::<BTreeSet<_>>(),
            ),
            (
                "Genre",
                all.iter()
                    .map(|game| game.genre.as_str())
                    .filter(|genre| !genre.is_empty())
                    .collect::<BTreeSet<_>>(),
            ),
        ] {
            if options.is_empty() {
                continue;
            }
            let selector = gtk::ComboBoxText::new();
            selector.append(Some(""), label);
            for option in &options {
                selector.append(Some(option), option);
            }
            selector.set_active_id(Some(if options.contains(filter.as_str()) {
                &filter
            } else {
                ""
            }));
            let weak = Rc::downgrade(self);
            selector.connect_changed(move |selector| {
                if let Some(hub) = weak.upgrade() {
                    let option = selector.active_id().unwrap_or_default();
                    hub.set_filter(if option.is_empty() {
                        "All Games"
                    } else {
                        &option
                    });
                }
            });
            add(&title, &selector);
        }
        if glib::find_program_in_path("archon-store").is_some() {
            put_button(&title, self, "Get Games", "", "folder-download-symbolic", |hub| {
                hub.run_detached(std::process::Command::new("archon-store").args(["page", "play"]));
            });
        }
        if !compact || !all.is_empty() {
            put_button(&title, self, "Add Game", "", "list-add-symbolic", |hub| {
                hub.edit_game(None)
            });
        }
        add(&section, &title);
        let filters = row(5);
        for name in ["All Games", "Installed", "Recent", "Favorites"] {
            put_button(
                &filters,
                self,
                name,
                if filter == name {
                    "chip primary"
                } else {
                    "chip"
                },
                "",
                move |hub| hub.set_filter(name),
            );
        }
        add(&section, &filters);
        if !query.is_empty() {
            let query = query.clone();
            let button = action(
                self,
                "Search Epic Store",
                "",
                "system-search-symbolic",
                move |hub| hub.search_epic(&query),
            );
            button.set_halign(gtk::Align::Start);
            add(&section, &button);
        }
        let favorites = self.favorites();
        let matches: Vec<_> = all
            .iter()
            .filter(|game| {
                let filter = match filter.as_str() {
                    "All Games" => true,
                    "Installed" => game.installed,
                    "Recent" => game.last_played > 0,
                    "Favorites" => favorites.contains(&game.key),
                    other => game.kind == other || game.genre == other,
                };
                let haystack = format!("{} {} {}", game.name, game.kind, game.genre).to_lowercase();
                filter
                    && query
                        .to_lowercase()
                        .split_whitespace()
                        .all(|term| haystack.contains(term))
            })
            .collect();
        if matches.is_empty() {
            add(
                &section,
                &empty(
                    "view-grid-symbolic",
                    if all.is_empty() {
                        "Your library is empty"
                    } else {
                        "No matching games"
                    },
                    if all.is_empty() {
                        "Add a local game or install one through Steam."
                    } else {
                        "Try another search or filter."
                    },
                ),
            );
            return section;
        }
        let grid = gtk::FlowBox::new();
        grid.set_selection_mode(gtk::SelectionMode::None);
        grid.set_homogeneous(true);
        grid.set_row_spacing(8);
        grid.set_column_spacing(8);
        grid.set_min_children_per_line(1);
        grid.set_max_children_per_line(6);
        grid.set_activate_on_single_click(false);
        let shown = if compact { 6 } else { limit };
        for game in matches.iter().take(shown) {
            grid.add(&self.card(game));
        }
        add(&section, &grid);
        if matches.len() > shown {
            if compact {
                put_button(
                    &section,
                    self,
                    &format!("View all {} games", matches.len()),
                    "",
                    "",
                    |hub| hub.navigate("Library"),
                );
            } else {
                put_button(
                    &section,
                    self,
                    &format!("Show more games · {shown} of {}", matches.len()),
                    "",
                    "",
                    |hub| {
                        let position = hub.page_scroll.vadjustment().value();
                        hub.data.borrow_mut().library_limit += 30;
                        hub.draw();
                        hub.page_scroll.vadjustment().set_value(position);
                        hub.resolve_steam();
                    },
                );
            }
        }
        section
    }
    fn card(self: &Rc<Self>, game: &Game) -> gtk::Overlay {
        let selected = self.data.borrow().selection == game.key;
        let wrapper = style(
            gtk::Overlay::new(),
            if selected {
                "cover-frame featured"
            } else {
                "cover-frame"
            },
        );
        let tile = style(gtk::Button::new(), "card-play");
        tile.set_tooltip_text(Some(&format!("Open {}", game.name)));
        if let Some(a) = tile.accessible() {
            a.set_name(&format!("Open {}", game.name));
        }
        let content = col(2);
        add(&content, &self.game_art(Some(game), "cover", 86));
        let copy = style(col(3), "cover-label");
        add(&copy, &clipped(&game.name, "strong", 15));
        if let Some((name, progress)) = self.download(game) {
            add(&copy, &self.download_meter(&name, progress, "", true));
        } else {
            let meta = row(5);
            let icon = if game.installed {
                "emblem-ok-symbolic"
            } else if !game.id.is_empty() {
                "folder-download-symbolic"
            } else {
                "go-next-symbolic"
            };
            let dot = style(
                glyph(icon, 12),
                if game.installed {
                    "section-icon"
                } else {
                    "card-meta-icon"
                },
            );
            dot.set_tooltip_text(Some(&game.status));
            add(&meta, &dot);
            let source = clipped(&game.kind, "muted card-source", 14);
            source.set_tooltip_text(Some(&game.status));
            fill(&meta, &source);
            add(&copy, &meta);
        }
        add(&content, &copy);
        tile.add(&content);
        wrapper.add(&tile);
        let weak = Rc::downgrade(self);
        let picked = game.clone();
        tile.connect_clicked(move |_| {
            if let Some(hub) = weak.upgrade() {
                hub.select(&picked)
            }
        });
        let favorite = self.favorites().contains(&game.key);
        let selected = game.clone();
        let star = action(
            self,
            if favorite {
                "Remove favorite"
            } else {
                "Add favorite"
            },
            if favorite {
                "favorite marked"
            } else {
                "favorite"
            },
            if favorite {
                "starred-symbolic"
            } else {
                "non-starred-symbolic"
            },
            move |hub| hub.favorite(&selected),
        );
        star.set_halign(gtk::Align::End);
        star.set_valign(gtk::Align::Start);
        wrapper.add_overlay(&star);
        if !game.id.is_empty() && !game.installed && self.download(game).is_none() {
            let selected = game.clone();
            let install = action(
                self,
                &format!("Install {}", game.name),
                "tool-icon card-install",
                "folder-download-symbolic",
                move |hub| hub.launch_game(selected.clone()),
            );
            install.set_halign(gtk::Align::Start);
            install.set_valign(gtk::Align::Start);
            wrapper.add_overlay(&install);
        }
        wrapper
    }
    pub(super) fn leave_game(self: &Rc<Self>) {
        let (page, offset) = self.data.borrow().detail_back.clone();
        self.navigate(&page);
        let scroll = self.page_scroll.clone();
        glib::idle_add_local_once(move || scroll.vadjustment().set_value(offset));
    }
    fn game_page(self: &Rc<Self>) {
        let Some(game) = self.selection() else {
            add(&self.page, &self.library(false));
            return;
        };
        let caption = format!("Back to {}", self.data.borrow().detail_back.0);
        let back = action(self, &caption, "", "go-previous-symbolic", |hub| {
            hub.leave_game()
        });
        back.set_halign(gtk::Align::Start);
        add(&self.page, &back);
        add(&self.page, &self.game_hero(&game, true));
        if game.kind == "Epic Games" && game.id == "Fortnite" {
            let bar = style(row(10), "panel");
            add(&bar, &plate("applications-games-symbolic", 19));
            let description = col(3);
            add(&description, &label("Play Fortnite on Linux", "strong"));
            add(
                &description,
                &wrapped(
                    "Play in your browser with Xbox Cloud Gaming. Local play uses Epic’s Linux beta setup.",
                    "muted",
                ),
            );
            fill(&bar, &description);
            if !game.installed || self.download(&game).is_some() {
                add(
                    &bar,
                    &browser(self, "Play in browser", platform::FORTNITE_CLOUD, ""),
                );
            }
            add(
                &bar,
                &browser(self, "Linux setup", platform::FORTNITE_LINUX, ""),
            );
            add(&self.page, &bar);
        }
        let info = row(12);
        let cover = self.game_art(Some(&game), "cover", 106);
        cover.set_size_request(80, 106);
        cover.set_valign(gtk::Align::Start);
        add(&info, &cover);
        let content = col(5);
        let metadata = if game.kind == "Epic Games" {
            stores::metadata(&game.id)
        } else {
            Value::Null
        };
        for (title, value) in [
            ("Source", game.kind.clone()),
            ("Genre", game.genre.clone()),
            (
                "Developer",
                metadata["developer"].as_str().unwrap_or_default().into(),
            ),
            ("Launcher", game.runner.clone()),
            ("Version", game.version.clone()),
            (
                "Size",
                if game.size > 0 {
                    gib(game.size)
                } else {
                    String::new()
                },
            ),
            (
                "Location",
                game.location
                    .as_ref()
                    .map(|v| v.to_string_lossy().into_owned())
                    .unwrap_or_default(),
            ),
            (
                "App ID",
                if game.kind == "Flatpak" {
                    game.id.clone()
                } else {
                    String::new()
                },
            ),
            ("Last played", stamp(game.last_played, "%b %d, %Y")),
        ] {
            if value.trim().is_empty() {
                continue;
            }
            let line = style(row(8), "detail-row");
            let caption = label(title, "muted");
            caption.set_size_request(76, -1);
            add(&line, &caption);
            let detail = clipped(&value, "strong", 32);
            detail.set_tooltip_text(Some(&value));
            if title == "Location" {
                detail.set_ellipsize(gtk::pango::EllipsizeMode::Middle);
                detail.set_selectable(true);
            }
            fill(&line, &detail);
            add(&content, &line);
        }
        let description = metadata["description"]
            .as_str()
            .filter(|v| !v.is_empty())
            .unwrap_or(&game.description)
            .trim();
        if !description.is_empty() && !description.eq_ignore_ascii_case(&game.name) {
            add(
                &content,
                &wrapped(&description.chars().take(1600).collect::<String>(), "muted"),
            );
        }
        fill(&info, &content);
        let remove = self
            .remove_label(&game)
            .map(|text| {
                let game = game.clone();
                let button = action(
                    self,
                    text,
                    "cancel-download",
                    "user-trash-symbolic",
                    move |hub| hub.uninstall(game.clone()),
                );
                button.set_sensitive(text != "Uninstalling…");
                button
            })
            .or_else(|| {
                if game.kind == "Epic Games"
                    && !game.installed
                    && self.download(&game).is_none()
                    && !stores::leftovers(&game.id).is_empty()
                {
                    let game = game.clone();
                    Some(action(
                        self,
                        "Clean leftovers",
                        "cancel-download",
                        "user-trash-symbolic",
                        move |hub| hub.cleanup(game.clone()),
                    ))
                } else {
                    None
                }
            });
        add(
            &self.page,
            &panel(
                "About this game",
                "view-list-symbolic",
                &info,
                false,
                remove.as_ref(),
            ),
        );
    }
    fn activity(&self) -> Row {
        let body = col(7);
        let data = self.data.borrow();
        for entry in data.saved["recent"]
            .as_array()
            .into_iter()
            .flatten()
            .take(3)
        {
            let Some(name) = entry["name"].as_str() else {
                continue;
            };
            let line = row(6);
            add(
                &line,
                &style(glyph("media-playback-start-symbolic", 16), "section-icon"),
            );
            let detail = col(2);
            add(&detail, &clipped(&format!("Launched {name}"), "strong", 21));
            let date = stamp(entry["time"].as_u64().unwrap_or_default(), "%b %d · %H:%M");
            if !date.is_empty() {
                add(&detail, &label(&date, "muted"));
            }
            fill(&line, &detail);
            add(&body, &line);
        }
        if body.children().is_empty() {
            add(
                &body,
                &empty(
                    "document-open-recent-symbolic",
                    "No recent launches",
                    "Games you launch from Dmon appear here.",
                ),
            );
        }
        body
    }
    fn milestones(&self, compact: bool) -> Row {
        let body = col(8);
        let data = self.data.borrow();
        let milestones = data.saved["milestones"]
            .as_array()
            .cloned()
            .unwrap_or_default();
        let count = ACHIEVEMENTS
            .iter()
            .filter(|(name, _, _)| milestones.iter().any(|v| v == *name))
            .count();
        let progress = col(6);
        if compact {
            add(
                &progress,
                &label(&format!("{count} of 4 unlocked"), "muted"),
            );
        } else {
            let line = row(8);
            fill(&line, &label("Dmon milestones", "section"));
            add(
                &line,
                &label(&format!("{count} / 4 unlocked"), "good achievement-count"),
            );
            add(&progress, &line);
        }
        add(&progress, &meter(count as f64 / 4.).0);
        if compact {
            add(&body, &progress)
        } else {
            let summary = style(row(13), "achievement-summary");
            add(
                &summary,
                &style(plate("emblem-favorite-symbolic", 26), "summary-emblem"),
            );
            progress.set_valign(gtk::Align::Center);
            fill(&summary, &progress);
            add(&body, &summary);
        }
        let grid = gtk::Grid::new();
        grid.set_column_spacing(8);
        grid.set_row_spacing(8);
        grid.set_column_homogeneous(true);
        grid.set_row_homogeneous(true);
        for (index, (name, description, symbol)) in ACHIEVEMENTS.iter().enumerate() {
            let unlocked = milestones.iter().any(|v| v == *name);
            let tile = style(
                row(9),
                if compact {
                    "milestone"
                } else {
                    "achievement-tile"
                },
            );
            if unlocked {
                tile.style_context().add_class("earned");
            }
            if compact {
                tile.set_tooltip_text(Some(description));
                add(
                    &tile,
                    &style(
                        glyph(symbol, 15),
                        if unlocked {
                            "achievement-unlocked"
                        } else {
                            "card-meta-icon"
                        },
                    ),
                );
                fill(
                    &tile,
                    &clipped(name, if unlocked { "good" } else { "muted" }, 16),
                );
            } else {
                add(&tile, &plate(symbol, 19));
                let detail = col(3);
                detail.set_valign(gtk::Align::Center);
                add(&detail, &wrapped(name, "strong"));
                add(&detail, &wrapped(description, "muted small-copy"));
                add(
                    &detail,
                    &label(
                        if unlocked { "Unlocked" } else { "Locked" },
                        if unlocked {
                            "good achievement-state"
                        } else {
                            "muted achievement-state"
                        },
                    ),
                );
                fill(&tile, &detail);
            }
            grid.attach(&tile, (index % 2) as i32, (index / 2) as i32, 1, 1);
        }
        add(&body, &grid);
        body
    }
    fn achievements_page(self: &Rc<Self>) {
        add(&self.page, &label("Achievements", "page-heading"));
        add(&self.page, &self.milestones(false));
        let steam = style(row(11), "panel steam-achievements");
        add(&steam, &plate("applications-games-symbolic", 19));
        let detail = col(3);
        add(&detail, &label("Steam achievements", "section"));
        add(
            &detail,
            &wrapped(
                "View game activity on your Steam profile.",
                "muted small-copy",
            ),
        );
        fill(&steam, &detail);
        let open = browser(
            self,
            "Open Steam profile",
            "https://steamcommunity.com/my/games/",
            "",
        );
        open.set_valign(gtk::Align::Center);
        add(&steam, &open);
        add(&self.page, &steam);
    }
    fn accounts(self: &Rc<Self>) -> Row {
        let content = col(12);
        for (id, provider, symbol) in [
            ("steam", "Steam", "steam"),
            ("epic", "Epic Games", "applications-games-symbolic"),
        ] {
            let card = style(col(10), "store-account");
            let head = row(10);
            let symbol = if gtk::IconTheme::default().is_some_and(|theme| theme.has_icon(symbol)) {
                symbol
            } else {
                "applications-games-symbolic"
            };
            add(&head, &style(glyph(symbol, 24), "provider-icon"));
            let identity = col(3);
            add(&identity, &label(provider, "section"));
            let synced = self.data.borrow().saved["stores"][id].get("games").is_some();
            let detail = if synced {
                let count = titles(&self.data.borrow().saved, id).len();
                let plural = if count == 1 { "" } else { "s" };
                format!("{count} game{plural} in your Dmon library")
            } else if id == "steam" {
                "Bring your owned games over from your signed-in Firefox session.".into()
            } else {
                "Sign in through Epic to download and manage your games.".into()
            };
            add(&identity, &wrapped(&detail, "muted"));
            fill(&head, &identity);
            let client = if id == "steam" {
                actions::has_steam()
            } else {
                stores::legendary().is_some()
            };
            let badge = style(
                label(
                    if client { "Client ready" } else { "Client needed" },
                    "muted",
                ),
                "provider-badge",
            );
            badge.set_valign(gtk::Align::Center);
            add(&head, &badge);
            add(&card, &head);
            let controls = row(6);
            if id == "steam" {
                put_button(&controls, self, "Import from Firefox", "primary", "", Hub::steam_import);
                put_button(&controls, self, "Use API Key", "", "", Hub::steam_connect);
                if !client {
                    add(
                        &controls,
                        &browser(
                            self,
                            "Get Steam",
                            if platform::which("flatpak").is_some() {
                                "https://flathub.org/apps/com.valvesoftware.Steam"
                            } else {
                                "https://store.steampowered.com/about/"
                            },
                            "",
                        ),
                    );
                }
            } else if client {
                put_button(&controls, self, "Sign In", "primary", "", |hub| hub.sign_in());
                put_button(&controls, self, "Sync Library", "", "", |hub| {
                    hub.sync_store("epic", stores::epic_owned, json!({}))
                });
            } else {
                add(
                    &controls,
                    &browser(
                        self,
                        "Set Up Legendary",
                        "https://github.com/legendary-gl/legendary#installation",
                        "primary",
                    ),
                );
                put_button(&controls, self, "Detect", "", "", |hub| {
                    if stores::legendary().is_some() {
                        hub.draw();
                        hub.notice("Legendary is ready. Sign in to Epic Games.", false);
                        hub.refresh_library();
                    } else {
                        hub.notice("Legendary is still unavailable in your executable path.", true);
                    }
                });
            }
            if synced {
                put_button(
                    &controls,
                    self,
                    &format!("Forget {provider} library"),
                    "tool-icon",
                    "edit-clear-symbolic",
                    move |hub| hub.forget(id),
                );
            }
            add(&card, &controls);
            add(&content, &card);
        }
        content
    }
    fn store_page(self: &Rc<Self>) {
        let intro = style(col(4), "store-intro");
        add(&intro, &label("Game Stores", "store-title"));
        add(
            &intro,
            &wrapped(
                "Connect your libraries to see the games you own in Dmon.",
                "muted",
            ),
        );
        add(&self.page, &intro);
        add(
            &self.page,
            &self.section(
                "Epic Games Store",
                "system-search-symbolic",
                &self.epic_field(),
                None,
                false,
            ),
        );
        add(&self.page, &self.accounts());
        let content = col(8);
        let line = row(8);
        let search = gtk::SearchEntry::new();
        search.set_placeholder_text(Some("Search the Steam Store"));
        let weak = Rc::downgrade(self);
        let hit = search.clone();
        let find = move || {
            if let Some(hub) = weak.upgrade() {
                let value = hit.text();
                let term = value.trim();
                if term.is_empty() {
                    hit.grab_focus();
                    return;
                }
                let encoded = url::form_urlencoded::Serializer::new(String::new())
                    .append_pair("term", term)
                    .finish();
                hub.open(&format!("{}search/?{encoded}", platform::STORE));
            }
        };
        let enter = find.clone();
        search.connect_activate(move |_| enter());
        fill(&line, &search);
        add(&line, &button("Search Steam", "", "", find));
        add(&content, &line);
        let links = row(6);
        links.set_homogeneous(true);
        for (name, url) in [
            ("Steam", platform::STORE),
            ("Epic", "https://store.epicgames.com/"),
            ("GOG", "https://www.gog.com/"),
            ("itch.io", "https://itch.io/games"),
        ] {
            let url = url.to_owned();
            fill(
                &links,
                &action(self, name, "", "", move |hub| {
                    hub.open(&url);
                }),
            );
        }
        add(&content, &links);
        add(
            &self.page,
            &self.section(
                "Browse Stores",
                "system-software-install-symbolic",
                &content,
                None,
                false,
            ),
        );
    }
    fn epic_field(self: &Rc<Self>) -> Row {
        let line = row(8);
        let entry = gtk::SearchEntry::new();
        entry.set_placeholder_text(Some("Search Epic Games"));
        entry.set_max_length(120);
        entry.set_text(&self.data.borrow().searched);
        let weak = Rc::downgrade(self);
        entry.connect_activate(move |entry| {
            if let Some(hub) = weak.upgrade() {
                hub.search_epic(&entry.text())
            }
        });
        let query = entry.clone();
        fill(&line, &entry);
        put_button(&line, self, "Search Epic", "primary", "", move |hub| {
            hub.search_epic(&query.text())
        });
        line
    }
    fn epic_results(self: &Rc<Self>) {
        let back = action(self, "Back to Store", "", "go-previous-symbolic", |hub| {
            hub.navigate("Store")
        });
        back.set_halign(gtk::Align::Start);
        add(&self.page, &back);
        add(
            &self.page,
            &self.section(
                "Epic Games Store",
                "system-search-symbolic",
                &self.epic_field(),
                None,
                false,
            ),
        );
        let body = col(7);
        let data = self.data.borrow();
        let (games, offers, query, pending, error) = (
            data.games.clone(),
            data.offers.clone(),
            data.searched.to_lowercase(),
            data.search_pending,
            data.error.clone(),
        );
        drop(data);
        let mut shown = BTreeSet::new();
        for game in games.iter().filter(|game| {
            game.kind == "Epic Games"
                && query
                    .split_whitespace()
                    .all(|term| game.name.to_lowercase().contains(term))
        }) {
            shown.insert(game.key.clone());
            self.epic_result(&body, Some(game), &game.name, "");
        }
        let mut links = BTreeSet::new();
        for offer in offers {
            let game = games.iter().find(|game| {
                game.kind == "Epic Games" && offer.matches(&game.name, &stores::metadata(&game.id))
            });
            if shown.iter().any(|id| {
                games
                    .iter()
                    .any(|g| &g.key == id && g.name.eq_ignore_ascii_case(&offer.name))
            }) {
                continue;
            }
            if let Some(game) = game {
                if !shown.insert(game.key.clone()) {
                    continue;
                }
            } else if !links.insert(offer.url.clone()) {
                continue;
            }
            self.epic_result(&body, game, &offer.name, &offer.url);
        }
        if pending {
            add(&body, &label("Searching Epic Games…", "muted"));
        } else if !error.is_empty() {
            add(&body, &wrapped(&error, "muted"));
            let encoded = url::form_urlencoded::Serializer::new(String::new())
                .append_pair("q", &query)
                .finish();
            add(
                &body,
                &browser(
                    self,
                    "Search on Epic",
                    &format!("https://store.epicgames.com/en-US/browse?{encoded}"),
                    "",
                ),
            );
        } else if body.children().is_empty() {
            add(&body, &label("No matching Epic games.", "muted"));
        }
        add(
            &self.page,
            &self.section("Search results", "view-list-symbolic", &body, None, false),
        );
    }
    fn epic_result(self: &Rc<Self>, body: &Row, game: Option<&Game>, title: &str, url: &str) {
        let line = style(row(8), "empty-state");
        let info = col(4);
        if let Some(game) = game {
            let selected = game.clone();
            let title = action(self, title, "", "go-next-symbolic", move |hub| {
                hub.select(&selected)
            });
            title.set_halign(gtk::Align::Start);
            add(&info, &title);
            if let Some((name, fraction)) = self.download(game) {
                add(&info, &self.download_meter(&name, fraction, "Epic Games", false));
            } else {
                add(
                    &info,
                    &label(
                        if game.installed {
                            &game.status
                        } else {
                            "In your Epic library"
                        },
                        "muted",
                    ),
                );
            }
            fill(&line, &info);
            let (name, glyph) = self.game_action(game);
            let picked = game.clone();
            let launch = action(self, name, "primary", glyph, move |hub| {
                hub.launch_game(picked.clone())
            });
            launch.set_valign(gtk::Align::Center);
            if name == "Install" && stores::legendary().is_none() {
                launch.set_sensitive(false);
                launch.set_tooltip_text(Some(
                    "Install Legendary and connect your Epic account in Store.",
                ));
            }
            add(&line, &launch);
        } else {
            add(&info, &wrapped(title, "strong"));
            add(&info, &label("Epic Games Store", "muted"));
            fill(&line, &info);
            let action = browser(self, "View on Epic", url, "");
            action.set_valign(gtk::Align::Center);
            add(&line, &action);
        }
        add(body, &line);
    }
    fn settings_page(self: &Rc<Self>) {
        add(&self.page, &label("Settings", "page-heading"));
        let preferences = col(5);
        add(
            &preferences,
            &wrapped(
                "Applies to commands run here and copied Steam launch options.",
                "muted small-copy",
            ),
        );
        let launch = col(0);
        let data = self.data.borrow();
        let performance = data.profiles.iter().any(|profile| profile == "performance");
        let discrete = data.devices.len() >= 2;
        drop(data);
        let hud = platform::which("mangohud").is_some();
        for (key, title, description, icon, available) in [
            (
                "performance",
                "Performance mode",
                "Hold the Performance power profile while the game runs.",
                "launch-power",
                performance,
            ),
            (
                "discrete",
                "Discrete GPU",
                "Prefer the dedicated GPU when launching a game.",
                "launch-gpu",
                discrete,
            ),
            (
                "hud",
                "MangoHud overlay",
                if hud {
                    "Show FPS and hardware stats."
                } else {
                    "Requires MangoHud."
                },
                "launch-overlay",
                hud,
            ),
        ] {
            let row = style(row(11), "preference");
            add(&row, &plate(icon, 19));
            let detail = col(3);
            detail.set_valign(gtk::Align::Center);
            add(&detail, &label(title, "strong"));
            add(&detail, &wrapped(description, "muted small-copy"));
            fill(&row, &detail);
            let toggle = gtk::Switch::new();
            toggle.set_sensitive(available);
            toggle.set_active(available && self.option(key));
            toggle.set_valign(gtk::Align::Center);
            if let Some(a) = toggle.accessible() {
                a.set_name(title);
            }
            let weak = Rc::downgrade(self);
            toggle.connect_active_notify(move |widget| {
                if let Some(hub) = weak.upgrade() {
                    hub.set_option(key, json!(widget.is_active()));
                }
            });
            add(&row, &toggle);
            add(&launch, &row);
        }
        add(&preferences, &launch);
        add(
            &self.page,
            &self.section(
                "Launch preferences",
                "applications-games-symbolic",
                &preferences,
                None,
                false,
            ),
        );
        let tools = gtk::FlowBox::new();
        tools.set_selection_mode(gtk::SelectionMode::None);
        tools.set_homogeneous(true);
        tools.set_column_spacing(9);
        tools.set_row_spacing(9);
        tools.set_min_children_per_line(1);
        tools.set_max_children_per_line(2);
        tools.set_activate_on_single_click(false);
        let command = gtk::Entry::new();
        command.set_placeholder_text(Some("Game executable and arguments"));
        command.set_width_chars(12);
        let weak = Rc::downgrade(self);
        command.connect_activate(move |entry| {
            if let Some(hub) = weak.upgrade() {
                hub.run_typed(&entry.text(), None)
            }
        });
        let line = row(6);
        fill(&line, &command);
        put_button(&line, self, "Run", "primary", "", move |hub| {
            hub.run_typed(&command.text(), None)
        });
        tools.add(&self.section("Run a command", "launch-terminal", &line, None, false));
        let steam = col(6);
        add(
            &steam,
            &wrapped(
                "Paste into Properties → Launch Options in native Steam.",
                "muted small-copy",
            ),
        );
        let copy = action(
            self,
            "Copy launch options",
            "",
            "edit-copy-symbolic",
            |hub| hub.copy_steam(),
        );
        copy.set_halign(gtk::Align::Start);
        add(&steam, &copy);
        tools.add(&self.section(
            "Steam launch options",
            "edit-copy-symbolic",
            &steam,
            None,
            false,
        ));
        add(&self.page, &tools);
        let system = col(0);
        let data = self.data.borrow();
        for device in &data.devices {
            let item = style(row(10), "preference driver-row");
            add(&item, &plate("launch-gpu", 17));
            fill(&item, &wrapped(&device.name, "strong"));
            let driver = label(
                if device.driver.is_empty() {
                    "No kernel driver"
                } else {
                    &device.driver
                },
                "driver-chip",
            );
            driver.set_valign(gtk::Align::Center);
            add(&item, &driver);
            add(&system, &item);
        }
        if data.devices.is_empty() {
            add(&system, &label("No graphics devices detected.", "muted"));
        }
        drop(data);
        let rescan = action(self, "Rescan", "", "view-refresh-symbolic", |hub| {
            hub.data.borrow_mut().artwork_tried.clear();
            hub.refresh_hardware();
            hub.refresh_transfers();
            hub.refresh_library();
            hub.draw();
            hub.notice("Refreshing game and hardware data.", false)
        });
        rescan.set_tooltip_text(Some("Rescan library and hardware"));
        add(
            &self.page,
            &panel(
                "Graphics & drivers",
                "launch-gpu",
                &system,
                false,
                Some(&rescan),
            ),
        );
    }
}
