use super::*;
use crate::launch;
use glib::translate::{FromGlibPtrFull, ToGlibPtr};
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::os::unix::fs::OpenOptionsExt;
use std::process::{Command, Stdio};

pub(super) fn expand_home(value: &str) -> PathBuf {
    if let Some(tail) = value.strip_prefix("~/") {
        platform::home().join(tail)
    } else if value == "~" {
        platform::home()
    } else {
        PathBuf::from(value)
    }
}

pub(super) struct Tray {
    item: glib::Object,
    _menu: gtk::Menu,
    set_status: unsafe extern "C" fn(*mut glib::gobject_ffi::GObject, i32),
    _lib: libloading::Library,
}
impl Tray {
    fn new(hub: &Rc<Hub>) -> Option<Self> {
        use std::ffi::c_char;
        let lib = unsafe {
            libloading::Library::new("libayatana-appindicator3.so.1")
                .or_else(|_| libloading::Library::new("libappindicator3.so.1"))
        }
        .ok()?;
        type Object = glib::gobject_ffi::GObject;
        let create = unsafe {
            lib.get::<unsafe extern "C" fn(*const c_char, *const c_char, i32) -> *mut Object>(
                b"app_indicator_new\0",
            )
        }
        .ok()?;
        let set_menu = unsafe {
            lib.get::<unsafe extern "C" fn(*mut Object, *mut gtk::ffi::GtkMenu)>(
                b"app_indicator_set_menu\0",
            )
        }
        .ok()?;
        let title = unsafe {
            lib.get::<unsafe extern "C" fn(*mut Object, *const c_char)>(
                b"app_indicator_set_title\0",
            )
        }
        .ok()?;
        let secondary = unsafe {
            lib.get::<unsafe extern "C" fn(*mut Object, *mut gtk::ffi::GtkWidget)>(
                b"app_indicator_set_secondary_activate_target\0",
            )
        }
        .ok()?;
        let set_status = *unsafe {
            lib.get::<unsafe extern "C" fn(*mut Object, i32)>(b"app_indicator_set_status\0")
        }
        .ok()?;
        let window = Rc::downgrade(hub);
        let menu = gtk::Menu::new();
        let open = gtk::MenuItem::with_label("Open Dmon Gaming Hub");
        open.connect_activate(move |_| {
            if let Some(hub) = window.upgrade() {
                hub.restore();
            }
        });
        menu.append(&open);
        let window = Rc::downgrade(hub);
        let quit = gtk::MenuItem::with_label("Quit Gaming Hub");
        quit.connect_activate(move |_| {
            if let Some(hub) = window.upgrade() {
                hub.win.close()
            }
        });
        menu.append(&quit);
        menu.show_all();
        let item = unsafe {
            let ptr = create(c"org.dmon.Gaming".as_ptr(), c"dmon-gaming".as_ptr(), 0);
            if ptr.is_null() {
                return None;
            }
            title(ptr, c"Dmon Gaming Hub".as_ptr());
            set_menu(ptr, menu.to_glib_none().0);
            secondary(ptr, open.upcast_ref::<gtk::Widget>().to_glib_none().0);
            glib::Object::from_glib_full(ptr)
        };
        Some(Self {
            item,
            _menu: menu,
            set_status,
            _lib: lib,
        })
    }
    fn background(&self, on: bool) {
        unsafe {
            (self.set_status)(self.item.to_glib_none().0, i32::from(on));
        }
    }
}

pub(super) fn window_button(
    action: &str,
    title: &str,
    callback: impl Fn() + 'static,
) -> gtk::Button {
    let control = style(
        gtk::Button::new(),
        &format!("window-control window-{action}"),
    );
    control.set_tooltip_text(Some(title));
    if let Some(a) = control.accessible() {
        a.set_name(title)
    }
    let area = gtk::DrawingArea::new();
    area.set_size_request(14, 14);
    area.set_valign(gtk::Align::Center);
    area.set_halign(gtk::Align::Center);
    let action = action.to_owned();
    let style = control.style_context();
    area.connect_draw(move |area, cr| {
        let color = style.color(area.state_flags());
        cr.set_source_rgba(color.red(), color.green(), color.blue(), color.alpha());
        cr.set_line_width(1.25);
        cr.set_line_cap(gtk::cairo::LineCap::Round);
        cr.set_line_join(gtk::cairo::LineJoin::Round);
        match action.as_str() {
            "minimize" => {
                cr.move_to(3., 9.3);
                cr.line_to(11., 9.3);
            }
            "maximize" => cr.rectangle(3.5, 3.5, 7., 7.),
            _ => {
                cr.move_to(3.7, 3.7);
                cr.line_to(10.3, 10.3);
                cr.move_to(3.7, 10.3);
                cr.line_to(10.3, 3.7);
            }
        }
        let _ = cr.stroke();
        glib::Propagation::Proceed
    });
    control.add(&area);
    control.connect_clicked(move |_| callback());
    control
}
pub(super) fn has_steam() -> bool {
    gio::AppInfo::default_for_uri_scheme("steam").is_some() || platform::which("steam").is_some()
}
fn details(game: &Game) -> Option<&str> {
    if game.kind == "Epic Games" && game.id == "Fortnite" {
        Some(platform::FORTNITE_CLOUD)
    } else {
        None
    }
}

impl Hub {
    pub(super) fn minimize(self: &Rc<Self>) {
        if !platform::sway_command(std::process::id(), "move scratchpad") {
            self.win.iconify();
        }
        if self.tray.borrow().is_none() {
            *self.tray.borrow_mut() = Tray::new(self);
        }
        if let Some(tray) = self.tray.borrow().as_ref() {
            tray.background(true);
        }
    }
    pub(super) fn restore(&self) {
        if let Some(tray) = self.tray.borrow().as_ref() {
            tray.background(false);
        }
        let restore = platform::restore_sway(std::process::id());
        let _ = restore;
        if let Some(app) = self.win.application()
            && let Some(dialog) = app
                .windows()
                .into_iter()
                .find(|win| win.is_modal() && win.is_visible())
            {
                dialog.present();
                return;
            }
        self.win.deiconify();
        self.win.present();
    }
    pub(super) fn toggle_maximize(&self) {
        let mut restore = self.sway_restore.borrow_mut();
        if let Some(command) = restore.as_ref()
            && platform::sway_command(std::process::id(), command) {
                *restore = None;
                return;
            }
        if let Some(command) = platform::maximize_sway(std::process::id()) {
            *restore = Some(command);
            return;
        }
        if self.win.is_maximized() {
            self.win.unmaximize()
        } else {
            self.win.maximize()
        }
    }
    pub(super) fn open(&self, url: &str) -> bool {
        let result = gio::AppInfo::launch_default_for_uri(url, gio::AppLaunchContext::NONE);
        if let Err(e) = result {
            self.notice(&e.to_string(), true);
            return false;
        }
        true
    }
    pub(super) fn steam(&self, uri: &str) -> bool {
        if gio::AppInfo::default_for_uri_scheme("steam").is_some() {
            return self.open(uri);
        }
        if let Some(steam) = platform::which("steam") {
            return self.run_detached(Command::new(steam).arg(uri));
        }
        self.notice("Install Steam to open this in the client.", true);
        false
    }
    pub(super) fn run_detached(&self, command: &mut Command) -> bool {
        match command.spawn() {
            Ok(mut child) => {
                std::thread::spawn(move || {
                    let _ = child.wait();
                });
                true
            }
            Err(error) => {
                self.notice(&error.to_string(), true);
                false
            }
        }
    }
    pub(super) fn download(&self, game: &Game) -> Option<(String, Option<f64>)> {
        let data = self.data.borrow();
        if game.kind == "Epic Games"
            && let Some(item) = data.transfers.get(&game.id)
        {
            let fraction = downloads::download_status(&stores::download_log(&game.id))
                .progress
                .map(|v| v / 100.);
            let name = match (item.pid, item.intent.as_str(), fraction) {
                (None, _, _) => "Paused",
                (Some(_), "pause", _) => "Pausing…",
                (Some(_), "cancel", _) => "Cancelling…",
                (_, _, Some(_)) => "Downloading",
                _ => "Preparing install",
            };
            return Some((name.into(), fraction));
        }
        if game.kind == "Steam"
            && let Some(item) = data
                .steam
                .iter()
                .find(|item| item.appid == game.id && item.downloading())
        {
            let (done, total) = if item.downloaded < item.to_download {
                (item.downloaded, item.to_download)
            } else {
                (item.staged, item.to_stage)
            };
            return Some((
                if item.downloaded < item.to_download {
                    "Downloading"
                } else {
                    "Installing"
                }
                .into(),
                (total > 0).then(|| done as f64 / total as f64),
            ));
        }
        None
    }
    pub(super) fn game_action(&self, game: &Game) -> (&'static str, &'static str) {
        if self.download(game).is_some() {
            ("View download", "folder-download-symbolic")
        } else if game.installed && details(game).is_some() {
            ("Play in browser", "web-browser-symbolic")
        } else if game.installed || game.kind == "Launcher" {
            ("Play", "media-playback-start-symbolic")
        } else {
            ("Install", "folder-download-symbolic")
        }
    }
    pub(super) fn launch_game(self: &Rc<Self>, game: Game) {
        if self.data.borrow().pending.contains(&game.key) {
            self.notice(&format!("{} is already being managed.", game.name), false);
            return;
        }
        if self.download(&game).is_some() {
            self.navigate("Downloads");
            return;
        }
        if game.installed
            && let Some(url) = details(&game)
        {
            if self.open(url) {
                self.notice("Opened Fortnite on Xbox Cloud Gaming.", false)
            }
            return;
        }
        if let Some(executable) = &game.executable {
            self.run_typed(
                &shlex::try_quote(&executable.to_string_lossy()).unwrap_or_default(),
                Some(game.clone()),
            );
            return;
        }
        if !game.command.is_empty() {
            self.run_typed(&game.command, Some(game.clone()));
            return;
        }
        if !game.uri.is_empty() {
            if self.open(&game.uri) {
                self.record_launch(&game)
            }
            return;
        }
        if game.kind == "Steam" && stores::STEAM_ID.is_match(&game.id) {
            if game.installed {
                if self.steam(&format!("steam://rungameid/{}", game.id)) {
                    self.record_launch(&game)
                }
            } else if self.steam(&format!("steam://install/{}", game.id)) {
                self.notice(
                    &format!("Continue the installation of {} in Steam.", game.name),
                    false,
                )
            }
            return;
        }
        if game.kind == "Epic Games" && stores::EPIC_ID.is_match(&game.id) {
            if game.installed {
                self.launch_epic(game)
            } else {
                self.start_download(&game.id, &game.name)
            }
            return;
        }
        if let Some(ref app) = game.app {
            match app.launch(&[], gio::AppLaunchContext::NONE) {
                Ok(()) => {
                    if game.kind != "Launcher" {
                        self.record_launch(&game)
                    }
                }
                Err(error) => self.notice(&error.to_string(), true),
            }
        }
    }
    fn launch_epic(self: &Rc<Self>, game: Game) {
        let Some(exe) = stores::legendary() else {
            self.notice("Install Legendary to launch this Epic game.", true);
            return;
        };
        let folder = platform::state().join("gaming-launches");
        let log = folder.join(format!("{}.log", game.id));
        let result = (|| {
            fs::create_dir_all(&folder)?;
            let file = OpenOptions::new()
                .create(true)
                .write(true)
                .truncate(true)
                .mode(0o600)
                .open(&log)?;
            Command::new(exe)
                .args(["launch", &game.id])
                .stdin(Stdio::null())
                .stdout(file.try_clone()?)
                .stderr(file)
                .spawn()
        })();
        let mut child = match result {
            Ok(child) => child,
            Err(error) => {
                self.notice(&error.to_string(), true);
                return;
            }
        };
        self.data.borrow_mut().pending.insert(game.key.clone());
        self.notice(&format!("Starting {} through Legendary…", game.name), false);
        let weak = Rc::downgrade(self);
        async_task(
            move || child.wait().is_ok_and(|exit| exit.success()),
            move |success| {
                let Some(hub) = weak.upgrade() else { return };
                hub.data.borrow_mut().pending.remove(&game.key);
                if success {
                    hub.record_launch(&game);
                    hub.notice(
                        &format!("Launch sent to Legendary for {}.", game.name),
                        false,
                    )
                } else {
                    let problem = platform::read(&log);
                    if problem.contains("No such file or directory: 'wine'") {
                        hub.notice(
                            &format!(
                                "{} needs Wine or a compatible runner configured in Legendary.",
                                game.name
                            ),
                            true,
                        );
                    } else {
                        hub.notice(
                            &format!(
                                "Legendary could not launch {}. See {} for details.",
                                game.name,
                                log.display()
                            ),
                            true,
                        );
                    }
                }
            },
        );
    }
    pub(super) fn start_download(self: &Rc<Self>, id: &str, name: &str) {
        self.refresh_transfers();
        if self
            .data
            .borrow()
            .transfers
            .values()
            .any(|v| v.pid.is_some())
        {
            self.notice(
                "Pause or finish the current Epic download before starting another.",
                false,
            );
            return;
        }
        match stores::begin_download(id, name) {
            Ok(transfer) => {
                self.data
                    .borrow_mut()
                    .transfers
                    .insert(id.to_owned(), transfer);
                self.refresh_library();
                self.draw();
            }
            Err(error) => self.notice(&format!("Could not start the Epic install. {error}"), true),
        }
    }
    pub(super) fn stop_download(self: &Rc<Self>, id: &str, action: &str) {
        let Some(item) = self.data.borrow().transfers.get(id).cloned() else {
            return;
        };
        if item.pid.is_some() && !item.intent.is_empty() {
            return;
        }
        if action == "cancel"
            && !self.confirm(
                &format!("Cancel the download for {}?", item.name),
                "Downloaded files stay available if you install the game again.",
                "Cancel download",
            )
        {
            return;
        }
        match stores::stop_download(&item, action) {
            Ok(()) => {
                let mut data = self.data.borrow_mut();
                if item.pid.is_none() {
                    data.transfers.remove(id);
                } else if let Some(transfer) = data.transfers.get_mut(id) {
                    transfer.intent = action.into();
                }
                drop(data);
                self.draw();
            }
            Err(error) => self.notice(
                &format!("Could not {action} the Epic download. {error}"),
                true,
            ),
        }
    }
    pub(super) fn refresh_transfers(self: &Rc<Self>) {
        let Some(exe) = stores::legendary() else {
            return;
        };
        let active = downloads::epic_processes(&exe, &platform::epic_logs(), Path::new("/proc"));
        let mut data = self.data.borrow_mut();
        let done: Vec<_> = data
            .transfers
            .iter()
            .filter(|(id, transfer)| {
                transfer.pid.is_some() && !active.iter().any(|(_, key, _)| key == *id)
            })
            .map(|(id, transfer)| (id.clone(), transfer.clone()))
            .collect();
        for (id, transfer) in &done {
            let completed = downloads::download_status(&stores::download_log(id)).completed;
            if transfer.intent == "pause" && !completed {
                if let Some(item) = data.transfers.get_mut(id) {
                    item.pid = None;
                }
            } else {
                data.transfers.remove(id);
                stores::clear_intent(id);
                if completed {
                    self.notice(&format!("Installed {}.", transfer.name), false);
                } else if transfer.intent == "cancel" {
                    self.notice(
                        &format!("Cancelled the download for {}.", transfer.name),
                        false,
                    );
                } else {
                    self.notice(
                        &format!(
                            "The Epic install stopped. Check the download log at {}.",
                            stores::download_log(id).display()
                        ),
                        true,
                    );
                }
            }
        }
        let detail_redraw = data.page == "Game"
            && data
                .transfers
                .keys()
                .any(|id| data.selection == format!("epic:{id}"));
        let download_page = data.page == "Downloads";
        drop(data);
        self.draw_download_widgets();
        if !done.is_empty() {
            self.refresh_hardware();
            self.refresh_library();
            self.draw();
        } else if detail_redraw || download_page {
            self.draw();
        }
    }
    pub(super) fn confirm(&self, title: &str, description: &str, positive: &str) -> bool {
        let d = gtk::MessageDialog::new(
            Some(&self.win),
            gtk::DialogFlags::MODAL,
            gtk::MessageType::Question,
            gtk::ButtonsType::None,
            title,
        );
        style(d.clone(), "gaming-window");
        d.set_secondary_text(Some(description));
        d.add_button("Cancel", gtk::ResponseType::Cancel);
        style(
            d.add_button(positive, gtk::ResponseType::Accept),
            "cancel-download",
        );
        d.set_default_response(gtk::ResponseType::Cancel);
        let response = d.run();
        unsafe { d.destroy() };
        response == gtk::ResponseType::Accept
    }
    pub(super) fn remove_label(&self, game: &Game) -> Option<&'static str> {
        if !game.installed || self.download(game).is_some() {
            return None;
        }
        if self.data.borrow().pending.contains(&game.key) {
            return Some("Uninstalling…");
        }
        if game.runner == "Heroic" {
            Some("Manage in Heroic")
        } else {
            match game.kind.as_str() {
                "Steam" => Some("Uninstall in Steam"),
                "Lutris" => Some("Manage in Lutris"),
                "Portable" => Some("Move to Trash"),
                "Epic Games" if game.runner == "Legendary" => Some("Uninstall"),
                "Flatpak" if stores::FLATPAK_ID.is_match(&game.id) => Some("Uninstall"),
                _ => None,
            }
        }
    }
    pub(super) fn uninstall(self: &Rc<Self>, game: Game) {
        if self.data.borrow().pending.contains(&game.key) {
            return;
        }
        let Some(label) = self.remove_label(&game) else {
            return;
        };
        for (kind, ids, exe) in [
            (
                "Heroic",
                &["com.heroicgameslauncher.hgl.desktop", "heroic.desktop"][..],
                "heroic",
            ),
            (
                "Lutris",
                &["net.lutris.Lutris.desktop", "lutris.desktop"][..],
                "lutris",
            ),
        ] {
            if (game.kind == kind || game.runner == kind)
                || (kind == "Heroic" && label == "Manage in Heroic")
            {
                for id in ids {
                    if let Some(app) = gio::DesktopAppInfo::new(id) {
                        match app.launch(&[], gio::AppLaunchContext::NONE) {
                            Ok(()) => self.notice(
                                &format!("Use the game’s uninstall action in {kind}."),
                                false,
                            ),
                            Err(e) => self.notice(&e.to_string(), true),
                        }
                        return;
                    }
                }
                if let Some(path) = platform::which(exe) {
                    self.run_detached(&mut Command::new(path));
                } else {
                    self.notice(&format!("Open {kind} to uninstall this game."), true);
                }
                return;
            }
        }
        let (summary, question, confirm) = match game.kind.as_str() {
            "Portable" => (
                "Only the AppImage will move to the Trash.",
                "Move to Trash",
                "Move to Trash",
            ),
            "Steam" => (
                "Steam will open its uninstall dialog for this game.",
                "Uninstall",
                "Open Steam",
            ),
            "Flatpak" => (
                "This removes the Flatpak app and keeps its app data.",
                "Uninstall",
                "Uninstall",
            ),
            _ => (
                "This removes the installed files and cached installation data. You can reinstall from your Epic library.",
                "Uninstall",
                "Uninstall",
            ),
        };
        if !self.confirm(&format!("{question} {}?", game.name), summary, confirm) {
            return;
        }
        if game.kind == "Portable" {
            if let Some(path) = &game.executable
                && path.is_file()
            {
                match gio::File::for_path(path).trash(gio::Cancellable::NONE) {
                    Ok(()) => {
                        self.notice(&format!("Moved {} to the Trash.", game.name), false);
                        self.refresh_hardware();
                    }
                    Err(e) => self.notice(&e.to_string(), true),
                }
            }
            return;
        }
        if game.kind == "Steam" && stores::STEAM_ID.is_match(&game.id) {
            self.steam(&format!("steam://uninstall/{}", game.id));
            return;
        }
        let mut command;
        if game.kind == "Epic Games" && stores::EPIC_ID.is_match(&game.id) {
            let Some(exe) = stores::legendary() else {
                self.notice("Install Legendary to uninstall this game.", true);
                return;
            };
            let info = platform::read_json(platform::legendary_path().join("installed.json"));
            if info[&game.id]["install_path"].as_str().map(Path::new) != game.location.as_deref() {
                self.notice("The Epic installation moved or was already removed.", true);
                return;
            }
            command = Command::new(exe);
            command.args(["--yes", "uninstall", &game.id]);
        } else if game.kind == "Flatpak" && stores::FLATPAK_ID.is_match(&game.id) {
            command = Command::new("flatpak");
            command.args([
                "uninstall",
                "--app",
                "--no-related",
                "--noninteractive",
                "--assumeyes",
                &game.id,
            ]);
        } else {
            return;
        }
        self.data.borrow_mut().pending.insert(game.key.clone());
        self.draw();
        self.notice(&format!("Uninstalling {}…", game.name), false);
        let weak = Rc::downgrade(self);
        async_task(
            move || command.output(),
            move |result| {
                let Some(hub) = weak.upgrade() else { return };
                hub.data.borrow_mut().pending.remove(&game.key);
                let verified = game.kind != "Epic Games"
                    || platform::read_json(platform::legendary_path().join("installed.json"))
                        .as_object()
                        .is_some_and(|map| !map.contains_key(&game.id));
                match result {
                    Ok(out)
                        if out.status.success()
                            && verified
                            && !String::from_utf8_lossy(&out.stderr).contains("ERROR:") =>
                    {
                        if game.kind == "Epic Games" {
                            let _ = stores::clean_leftovers(&game.id);
                        }
                        hub.notice(&format!("Uninstalled {}.", game.name), false);
                    }
                    Ok(out) => hub.notice(
                        &format!(
                            "Could not finish uninstalling {}. {}",
                            game.name,
                            String::from_utf8_lossy(&out.stderr)
                                .lines()
                                .last()
                                .unwrap_or_default()
                        ),
                        true,
                    ),
                    Err(error) => hub.notice(&error.to_string(), true),
                }
                hub.refresh_hardware();
                hub.draw();
            },
        );
    }
    pub(super) fn cleanup(self: &Rc<Self>, game: Game) {
        if !self.confirm(&format!("Remove leftover installation files for {}?",game.name),
            "This clears cached manifests, resume data and logs. Saved games and library artwork are kept.","Clean leftovers"){return}
        if self.data.borrow().transfers.contains_key(&game.id) {
            self.notice(
                "Finish or cancel the download before clearing leftover files.",
                true,
            );
            return;
        }
        match stores::clean_leftovers(&game.id) {
            Ok(()) => {
                self.draw();
                self.notice(
                    &format!("Cleared leftover installation files for {}.", game.name),
                    false,
                );
            }
            Err(error) => self.notice(&error, true),
        }
    }
    pub(super) fn prefix(&self) -> Result<Vec<String>, String> {
        let data = self.data.borrow();
        let launch = &data.saved["options"];
        let options = json!({"performance":launch["performance"]==true&&data.profiles.iter().any(|id|id=="performance"),
            "discrete":launch["discrete"]==true,"boost":launch["boost"]==true&&platform::which("gamemoderun").is_some(),
            "hud":launch["hud"]==true&&platform::which("mangohud").is_some(),
            "fps":launch["fps"].as_i64().filter(|v|platform::FPS.contains(v)&&platform::which("mangohud").is_some()),
            "devices":data.devices,"profiles":data.profiles,"gamemode_available":platform::which("gamemoderun").is_some(),
            "mangohud_available":platform::which("mangohud").is_some()});
        let parsed: launch::Options = serde_json::from_value(options).map_err(|e| e.to_string())?;
        let result = launch::launch_prefix(parsed);
        if let Some(error) = result["error"].as_str() {
            return Err(error.into());
        }
        serde_json::from_value(result["argv"].clone()).map_err(|e| e.to_string())
    }
    fn checked_command(command: &str) -> Result<Vec<String>, String> {
        let mut argv = shlex::split(command)
            .filter(|a| !a.is_empty())
            .ok_or("Enter a game executable or command.")?;
        argv[0] = expand_home(&argv[0]).to_string_lossy().into_owned();
        if platform::which(&argv[0]).is_none() {
            return Err(format!("Executable unavailable: {}", argv[0]));
        }
        Ok(argv)
    }
    pub(super) fn run_typed(self: &Rc<Self>, command: &str, game: Option<Game>) {
        let argv = Self::checked_command(command).and_then(|command| {
            self.prefix().map(|mut prefix| {
                prefix.extend(command);
                prefix
            })
        });
        let (args, mut child) = match argv.and_then(|args| {
            let child = Command::new(&args[0])
                .args(&args[1..])
                .spawn()
                .map_err(|error| error.to_string())?;
            Ok((args, child))
        }) {
            Ok(started) => started,
            Err(error) => {
                self.notice(&error, true);
                return;
            }
        };
        let title = match &game {
            Some(game) => {
                self.record_launch(game);
                game.name.clone()
            }
            None => {
                let program = Self::checked_command(command)
                    .ok()
                    .and_then(|argv| argv.into_iter().next())
                    .unwrap_or_else(|| args[0].clone());
                let title = Path::new(&program)
                    .file_name()
                    .map_or_else(|| program.clone(), |name| name.to_string_lossy().into_owned());
                self.record_named(&format!("command:{program}"), &title);
                title
            }
        };
        let weak = Rc::downgrade(self);
        async_task(
            move || child.wait().is_ok_and(|status| status.success()),
            move |ok| {
                if !ok && let Some(hub) = weak.upgrade() {
                    hub.notice(&format!("{title} closed with an error."), true);
                }
            },
        );
    }
    pub(super) fn copy_steam(&self) {
        match self.prefix() {
            Ok(mut args) if !args.is_empty() => {
                args.push("%command%".into());
                let text = launch::shell_join(args.iter().map(String::as_str));
                gtk::Clipboard::get(&gdk::SELECTION_CLIPBOARD).set_text(&text);
                self.notice("Copied Steam launch options.", false);
            }
            Ok(_) => self.notice("Select at least one launch option first.", true),
            Err(error) => self.notice(&error, true),
        }
    }
    pub(super) fn edit_game(self: &Rc<Self>, game: Option<Game>) {
        let entry = game
            .as_ref()
            .map(|g| self.data.borrow().saved["custom"][&g.key].clone())
            .unwrap_or(Value::Null);
        let dialog = gtk::Dialog::with_buttons(
            Some(if game.is_some() {
                "Edit Game"
            } else {
                "Add Game"
            }),
            Some(&self.win),
            gtk::DialogFlags::MODAL,
            &[
                ("Cancel", gtk::ResponseType::Cancel),
                ("Save", gtk::ResponseType::Ok),
            ],
        );
        if game.is_some() {
            dialog.add_button("Remove Shortcut", gtk::ResponseType::Reject);
        }
        dialog.set_default_response(gtk::ResponseType::Ok);
        dialog.set_default_size(460, -1);
        style(dialog.clone(), "gaming-window");
        let area = dialog.content_area();
        area.set_border_width(14);
        area.set_spacing(8);
        let name = gtk::Entry::new();
        name.set_text(entry["name"].as_str().unwrap_or_default());
        name.set_placeholder_text(Some("Game name"));
        let command = gtk::Entry::new();
        command.set_text(entry["command"].as_str().unwrap_or_default());
        command.set_placeholder_text(Some("Executable and optional arguments"));
        let cover = gtk::Entry::new();
        cover.set_text(entry["cover"].as_str().unwrap_or_default());
        cover.set_placeholder_text(Some("Optional image file"));
        let genre = gtk::ComboBoxText::new();
        genre.append(Some(""), "Uncategorized");
        for kind in GENRES
            .iter()
            .map(|(_, label)| *label)
            .collect::<BTreeSet<_>>()
        {
            genre.append(Some(kind), kind);
        }
        genre.set_active_id(Some(entry["genre"].as_str().unwrap_or_default()));
        add(&area, &label("Name", "strong"));
        add(&area, &name);
        add(&area, &label("Command", "strong"));
        add(&area, &self.browse_line(&dialog, &command, true));
        add(&area, &label("Genre", "strong"));
        add(&area, &genre);
        add(&area, &label("Cover art", "strong"));
        add(&area, &self.browse_line(&dialog, &cover, false));
        let problem = wrapped("", "muted");
        add(&area, &problem);
        area.show_all();
        loop {
            match dialog.run() {
                gtk::ResponseType::Reject => {
                    if let Some(game) = &game {
                        if let Some(custom) = self.data.borrow_mut().saved["custom"].as_object_mut()
                        {
                            custom.remove(&game.key);
                        }
                        if let Some(favorites) =
                            self.data.borrow_mut().saved["favorites"].as_array_mut()
                        {
                            favorites.retain(|value| value != &game.key);
                        }
                        self.save();
                        self.refresh_library();
                        self.draw();
                    }
                    break;
                }
                gtk::ResponseType::Ok => {
                    let value = name.text();
                    let program = command.text();
                    let image = cover.text();
                    if let Err(error) = Self::checked_command(&program) {
                        problem.set_text(&error);
                        continue;
                    }
                    if value.trim().is_empty() {
                        problem.set_text("Enter a game name.");
                        continue;
                    }
                    if !image.trim().is_empty()
                        && read_art(&expand_home(image.trim()), false).is_none()
                    {
                        problem.set_text("Choose a readable image for the cover art.");
                        continue;
                    }
                    let key = game
                        .as_ref()
                        .map(|g| g.key.clone())
                        .unwrap_or_else(|| format!("custom:{}", glib::uuid_string_random()));
                    let mut data = self.data.borrow_mut();
                    data.saved["custom"][&key] = json!({"name":value.trim(),"command":program.trim(),"genre":genre.active_id().map(|g|g.to_string()).unwrap_or_default(),"cover":image.trim()});
                    data.selection = key;
                    drop(data);
                    self.save();
                    self.refresh_library();
                    self.draw();
                    break;
                }
                _ => break,
            }
        }
        unsafe { dialog.destroy() }
    }
    fn browse_line(&self, dialog: &gtk::Dialog, entry: &gtk::Entry, command: bool) -> Row {
        let row = row(6);
        fill(&row, entry);
        let dialog = dialog.clone();
        let entry = entry.clone();
        add(
            &row,
            &button("Browse", "", "", move || {
                let picker = gtk::FileChooserNative::new(
                    Some(if command {
                        "Choose an executable"
                    } else {
                        "Choose cover art"
                    }),
                    Some(&dialog),
                    gtk::FileChooserAction::Open,
                    Some("Select"),
                    Some("Cancel"),
                );
                if !command {
                    let filter = gtk::FileFilter::new();
                    filter.set_name(Some("Images"));
                    filter.add_pixbuf_formats();
                    picker.add_filter(filter);
                }
                if picker.run() == gtk::ResponseType::Accept
                    && let Some(path) = picker.filename()
                {
                    let text = path.to_string_lossy();
                    if command {
                        if let Ok(quoted) = shlex::try_quote(&text) {
                            entry.set_text(&quoted);
                        }
                    } else {
                        entry.set_text(&text)
                    }
                }
            }),
        );
        row
    }
    pub(super) fn sign_in(&self) {
        let Some(exe) = stores::legendary() else {
            self.notice("Install Legendary to sign in to Epic Games.", true);
            return;
        };
        let Some(terminal) = platform::which("kitty").or_else(|| platform::which("foot")) else {
            self.notice(
                "Run legendary auth in your terminal, then return here to sync.",
                true,
            );
            return;
        };
        if self.run_detached(Command::new(terminal).arg("--hold").arg(exe).arg("auth")) {
            self.notice(
                "Finish Epic sign-in in the terminal, then choose Sync Library.",
                false,
            );
        }
    }
    pub(super) fn sync_store(
        self: &Rc<Self>,
        kind: &str,
        task: impl FnOnce() -> Result<stores::Titles, String> + Send + 'static,
        details: Value,
    ) {
        let key = format!("sync:{kind}");
        if !self.data.borrow_mut().pending.insert(key.clone()) {
            self.notice("Library sync is already running.", false);
            return;
        }
        self.notice("Syncing your owned games…", false);
        let provider = kind.to_owned();
        let weak = Rc::downgrade(self);
        async_task(task, move |result| {
            let Some(hub) = weak.upgrade() else { return };
            hub.data.borrow_mut().pending.remove(&key);
            match result {
                Ok(mut titles) => {
                    // A file import only has IDs; keep the names already looked up.
                    let known = super::titles(&hub.data.borrow().saved, &provider);
                    for (id, name) in &mut titles {
                        if *name == format!("Steam app {id}")
                            && let Some(old) = known.get(id)
                        {
                            old.clone_into(name);
                        }
                    }
                    let count = titles.len();
                    let mut row = details;
                    row["games"] = json!(titles);
                    let mut data = hub.data.borrow_mut();
                    data.saved["stores"][&provider] = row;
                    data.query.clear();
                    data.filter = if provider == "epic" {
                        "Epic Games"
                    } else {
                        "Steam"
                    }
                    .into();
                    data.library_limit = 30;
                    drop(data);
                    hub.save();
                    hub.refresh_library();
                    hub.search.set_text("");
                    hub.navigate("Library");
                    hub.notice(
                        &format!(
                            "Synced {count} {} titles.",
                            if provider == "epic" {
                                "Epic Games"
                            } else {
                                "Steam"
                            }
                        ),
                        false,
                    );
                }
                Err(error) => hub.notice(&error, true),
            }
        });
    }
    pub(super) fn forget(self: &Rc<Self>, kind: &str) {
        if self.data.borrow().pending.contains(&format!("sync:{kind}")) {
            self.notice("Wait for the library sync to finish.", false);
            return;
        }
        if let Some(stores) = self.data.borrow_mut().saved["stores"].as_object_mut() {
            stores.remove(kind);
        }
        self.data.borrow_mut().filter = "All Games".into();
        self.save();
        self.refresh_library();
        self.draw();
    }
    fn open_steam_data(self: &Rc<Self>) {
        let url = "https://store.steampowered.com/dynamicstore/userdata/";
        if let Some(firefox) = platform::which("firefox")
            && self.run_detached(Command::new(firefox).args(["--new-tab", url]))
        {
            return;
        }
        self.open(url);
    }
    pub(super) fn steam_import(self: &Rc<Self>) {
        if self.data.borrow().pending.contains("sync:steam") {
            self.notice("Steam library sync is already running.", false);
            return;
        }
        let dialog = gtk::Dialog::with_buttons(
            Some("Import Steam Library"),
            Some(&self.win),
            gtk::DialogFlags::MODAL,
            &[
                ("Cancel", gtk::ResponseType::Cancel),
                ("Choose JSON File", gtk::ResponseType::Ok),
            ],
        );
        style(dialog.clone(), "gaming-window");
        dialog.set_default_size(485, -1);
        let area = dialog.content_area();
        area.set_border_width(16);
        area.set_spacing(12);
        add(&area, &label("Save your Steam library from Firefox", "section"));
        add(
            &area,
            &wrapped(
                "Open the Steam page below while signed in. Use Firefox’s Save button or Ctrl+S to save the JSON, then choose that file here.",
                "muted",
            ),
        );
        add(
            &area,
            &button("Open Library Data in Firefox", "primary", "web-browser-symbolic", {
                let hub = self.clone();
                move || hub.open_steam_data()
            }),
        );
        add(
            &area,
            &wrapped(
                "Dmon imports owned game IDs and looks up their names with Steam.",
                "muted",
            ),
        );
        area.show_all();
        let response = dialog.run();
        unsafe {
            dialog.destroy();
        }
        if response != gtk::ResponseType::Ok {
            return;
        }
        let picker = gtk::FileChooserNative::new(
            Some("Choose Steam Library JSON"),
            Some(&self.win),
            gtk::FileChooserAction::Open,
            Some("Import"),
            Some("Cancel"),
        );
        if let Some(downloads) = glib::user_special_dir(glib::UserDirectory::Downloads) {
            picker.set_current_folder(downloads);
        }
        if picker.run() == gtk::ResponseType::Accept
            && let Some(file) = picker.filename()
        {
            self.data.borrow_mut().steam_misses.clear();
            self.sync_store(
                "steam",
                move || stores::steam_file(&file),
                json!({"source":"firefox"}),
            )
        }
    }
    pub(super) fn steam_connect(self: &Rc<Self>) {
        if self.data.borrow().pending.contains("sync:steam") {
            self.notice("Steam library sync is already running.", false);
            return;
        }
        let dialog = gtk::Dialog::with_buttons(
            Some("Connect Steam"),
            Some(&self.win),
            gtk::DialogFlags::MODAL,
            &[
                ("Cancel", gtk::ResponseType::Cancel),
                ("Sync Library", gtk::ResponseType::Ok),
            ],
        );
        dialog.set_default_size(460, -1);
        style(dialog.clone(), "gaming-window");
        let area = dialog.content_area();
        area.set_border_width(14);
        area.set_spacing(8);
        let id = gtk::Entry::new();
        id.set_input_purpose(gtk::InputPurpose::Digits);
        let steamid = self.data.borrow().saved["stores"]["steam"]["steamid"]
            .as_str()
            .unwrap_or_default()
            .to_owned();
        id.set_text(&steamid);
        let key = gtk::Entry::new();
        key.set_visibility(false);
        key.set_input_purpose(gtk::InputPurpose::Password);
        key.set_activates_default(true);
        dialog.set_default_response(gtk::ResponseType::Ok);
        for (name, entry) in [("SteamID64", &id), ("Steam Web API key", &key)] {
            add(&area, &label(name, "strong"));
            add(&area, entry);
        }
        add(
            &area,
            &wrapped(
                "Your key is sent to Steam for this sync and is never saved by Dmon.",
                "muted",
            ),
        );
        let links = row(8);
        for (text, url) in [
            (
                "Steam account details",
                "https://store.steampowered.com/account/",
            ),
            (
                "Open Steam API key page",
                "https://steamcommunity.com/dev/apikey",
            ),
        ] {
            let hub = self.clone();
            add(
                &links,
                &button(text, "", "", move || {
                    hub.open(url);
                }),
            );
        }
        add(&area, &links);
        area.show_all();
        let answer = dialog.run();
        let secret = key.text().trim().to_owned();
        key.set_text("");
        let id = id.text().trim().to_owned();
        unsafe {
            dialog.destroy();
        }
        if answer == gtk::ResponseType::Ok {
            let details = json!({"steamid":id});
            self.sync_store("steam", move || stores::steam_owned(&id, &secret), details);
        }
    }
    pub(super) fn resolve_steam(self: &Rc<Self>) {
        let mut data = self.data.borrow_mut();
        if data.pending.contains("steam-metadata") {
            return;
        }
        let ids: Vec<_> = data
            .games
            .iter()
            .filter(|game| {
                game.name == format!("Steam app {}", game.id)
                    && !data.steam_misses.contains(&game.id)
            })
            .take(18)
            .map(|game| game.id.clone())
            .collect();
        if ids.is_empty() {
            return;
        }
        data.pending.insert("steam-metadata".into());
        data.steam_misses.extend(ids.iter().cloned());
        drop(data);
        let weak = Rc::downgrade(self);
        async_task(
            move || stores::steam_titles(ids),
            move |titles| {
                let Some(hub) = weak.upgrade() else { return };
                let mut data = hub.data.borrow_mut();
                data.pending.remove("steam-metadata");
                if !titles.is_empty()
                    && let Some(games) = data.saved["stores"]["steam"]["games"].as_object_mut()
                {
                    for (id, name) in titles {
                        games.insert(id, json!(name));
                    }
                    drop(data);
                    hub.save();
                    hub.refresh_library();
                    hub.draw();
                }
            },
        );
    }
    pub(super) fn search_epic(self: &Rc<Self>, term: &str) {
        let term = term.trim();
        if term.is_empty() {
            return;
        }
        let mut data = self.data.borrow_mut();
        data.searched = term.to_owned();
        data.offers.clear();
        data.error.clear();
        data.query_seq += 1;
        data.search_pending = true;
        let seq = data.query_seq;
        drop(data);
        self.navigate("Epic Search");
        let weak = Rc::downgrade(self);
        let term = term.to_owned();
        async_task(
            move || stores::epic_search(&term),
            move |result| {
                let Some(hub) = weak.upgrade() else { return };
                let mut data = hub.data.borrow_mut();
                if data.query_seq != seq {
                    return;
                }
                data.search_pending = false;
                match result {
                    Ok(offers) => data.offers = offers,
                    Err(error) => data.error = error,
                }
                let redraw = data.page == "Epic Search";
                drop(data);
                if redraw {
                    hub.draw();
                }
            },
        );
    }
    pub(super) fn change_profile(self: &Rc<Self>, profile: String) {
        if self.widgets_loading.get() || profile.is_empty() || self.data.borrow().profile == profile
        {
            return;
        }
        self.profile.set_sensitive(false);
        let weak = Rc::downgrade(self);
        async_task(
            move || {
                Command::new("powerprofilesctl")
                    .args(["set", &profile])
                    .output()
            },
            move |out| {
                if let Some(hub) = weak.upgrade() {
                    if !out.as_ref().is_ok_and(|result| result.status.success()) {
                        hub.notice("Could not change the power profile.", true);
                    }
                    hub.profile.set_sensitive(true);
                    hub.refresh_profile();
                }
            },
        );
    }
    pub(super) fn change_fans(self: &Rc<Self>, mode: &str) {
        if self.widgets_loading.get() {
            return;
        }
        let value = match mode {
            "auto" => "2",
            "max" => "0",
            _ => return,
        };
        let Some(path) = platform::fan_control() else {
            return;
        };
        let weak = Rc::downgrade(self);
        self.fan.set_sensitive(false);
        async_task(
            move || {
                if platform::fan_control().as_ref() != Some(&path) {
                    return false;
                }
                let Ok(mut child) = Command::new("pkexec")
                    .arg("/usr/bin/tee")
                    .arg(&path)
                    .stdin(Stdio::piped())
                    .stdout(Stdio::null())
                    .spawn()
                else {
                    return false;
                };
                if let Some(mut stdin) = child.stdin.take() {
                    let _ = writeln!(stdin, "{value}");
                }
                child.wait().is_ok_and(|out| out.success())
            },
            move |ok| {
                if let Some(hub) = weak.upgrade() {
                    if !ok {
                        hub.notice("Could not change the fan mode.", true);
                    }
                    hub.fan.set_sensitive(true);
                    hub.refresh_hardware();
                }
            },
        );
    }
}
