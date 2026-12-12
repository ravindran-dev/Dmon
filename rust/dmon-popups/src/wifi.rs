//! Wi-Fi networks, connecting, and the hotspot switch.
use crate::host::{Handle, Popup};
use crate::hotspotctl::{self as hotspot, StartError};
use crate::nm::{Network, Nm, Snapshot};
use crate::ui::{self, boxed, inert_row, label, message_row, row, separator};
use crate::{motion, util};
use gtk::gdk::keys::constants as key;
use gtk::gio;
use gtk::glib;
use gtk::prelude::*;
use gtk_layer_shell::KeyboardMode;
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::Duration;

const BAR_HEIGHT: i32 = 48;
const GAP: i32 = 10;
const MIN_WIDTH: i32 = 320;
const MAX_HEIGHT: i32 = 560;
const SHORT_PASSWORD: &str = "Password must be at least 8 characters";

#[derive(Clone)]
enum Action {
    Connect(Network),
    Disconnect,
}

fn signal_icon(strength: u8) -> &'static str {
    match strength {
        80.. => "\u{F0928}",
        60.. => "\u{F0925}",
        40.. => "\u{F0922}",
        _ => "\u{F091F}",
    }
}

struct View {
    handle: Handle,
    nm: RefCell<Option<Nm>>,
    state: RefCell<Snapshot>,
    reading: Cell<bool>,
    stale: Cell<bool>,
    switch: gtk::Switch,
    switch_handler: RefCell<Option<glib::SignalHandlerId>>,
    list: gtk::ListBox,
    actions: RefCell<Vec<Option<Action>>>,
    asking: RefCell<Option<String>>, // the network whose password is being typed
    password_error: RefCell<Option<gtk::Label>>,
    error: RefCell<String>,
    hotspot_switch: gtk::Switch,
    hotspot_handler: RefCell<Option<glib::SignalHandlerId>>,
    hotspot_name: gtk::Label,
    hotspot_password_row: gtk::Box,
    hotspot_change: gtk::Button,
    hotspot_form: gtk::Box,
    hotspot_password: RefCell<Option<String>>,
    fetching_password: Cell<bool>,
}

fn form() -> gtk::Box {
    let form = boxed(gtk::Orientation::Vertical, 8, &[]);
    form.set_margin_start(16);
    form.set_margin_end(16);
    form
}

fn flat_button(text: &str, clicked: impl Fn() + 'static) -> gtk::Button {
    let button = gtk::Button::with_label(text);
    button.style_context().add_class("wifi-flat");
    button.connect_clicked(move |_| clicked());
    button
}

fn buttons(cancel: gtk::Button, submit: gtk::Button) -> gtk::Box {
    let line = boxed(gtk::Orientation::Horizontal, 8, &[]);
    line.pack_end(&submit, false, false, 0);
    line.pack_end(&cancel, false, false, 0);
    line
}

fn focus_later(entry: &gtk::Entry) {
    let entry = entry.clone();
    glib::idle_add_local_once(move || entry.grab_focus());
}

impl View {
    // ---- state ---------------------------------------------------------

    /// Read NetworkManager again. Bursts of changes end in one more read.
    async fn read(self: &Rc<Self>) {
        self.stale.set(true);
        if self.reading.replace(true) {
            return;
        }
        while self.stale.replace(false) {
            let Some(nm) = self.nm.borrow().clone() else { break };
            match nm.snapshot().await {
                Ok(state) => {
                    self.state.replace(state);
                }
                Err(message) => eprintln!("wifi: {message}"),
            }
        }
        self.reading.set(false);
    }

    fn reload(self: &Rc<Self>) {
        let view = self.clone();
        glib::spawn_future_local(async move {
            view.read().await;
            if view.handle.is_open() {
                view.refresh();
            }
        });
    }

    /// Run an action on NetworkManager without blocking the panel.
    fn request<F>(self: &Rc<Self>, action: impl FnOnce(Nm) -> F + 'static)
    where
        F: Future<Output = Result<(), String>> + 'static,
    {
        let (view, nm) = (self.clone(), self.nm.borrow().clone());
        glib::spawn_future_local(async move {
            let result = match nm {
                Some(nm) => action(nm).await,
                None => Err("NetworkManager is not running".into()),
            };
            if let Err(message) = result {
                view.error.replace(message);
            }
            view.reload();
        });
    }

    fn scan(&self) {
        if let (Some(nm), Some(device)) = (self.nm.borrow().clone(), self.state.borrow().device.clone()) {
            glib::spawn_future_local(async move { nm.scan(&device).await });
        }
    }

    // ---- the list --------------------------------------------------------

    fn set_quiet(switch: &gtk::Switch, handler: &RefCell<Option<glib::SignalHandlerId>>, on: bool) {
        if let Some(id) = handler.borrow().as_ref() {
            switch.block_signal(id);
            switch.set_active(on);
            switch.unblock_signal(id);
        }
    }

    fn add(&self, row: gtk::ListBoxRow, action: Option<Action>) {
        self.list.add(&row);
        self.actions.borrow_mut().push(action);
    }

    fn refresh(self: &Rc<Self>) {
        let state = self.state.borrow();
        Self::set_quiet(&self.switch, &self.switch_handler, state.enabled);
        if state.device.is_some() {
            self.refresh_hotspot(&state);
        }
        if self.asking.borrow().is_some() {
            return; // do not disturb a password being typed
        }
        ui::empty(&self.list);
        self.actions.borrow_mut().clear();
        self.fill(&state);
        self.list.show_all();
    }

    fn fill(self: &Rc<Self>, state: &Snapshot) {
        if state.device.is_none() {
            return self.add(message_row("No Wi-Fi device found"), None);
        }
        let error = self.error.borrow();
        if !error.is_empty() {
            self.add(message_row(&error), None);
        }
        if self.hotspot_on(state) {
            self.add(ui::section("Hotspot Active"), None);
            return self.add(message_row("Wi-Fi scanning is paused while the hotspot is on"), None);
        }
        if !state.enabled {
            return self.add(message_row("Turn Wi-Fi on to see networks"), None);
        }
        let (known, other): (Vec<&Network>, Vec<&Network>) = state.networks.iter().partition(|n| n.in_use || n.saved);
        if !known.is_empty() {
            let saved = known.iter().filter(|n| !n.in_use).count();
            self.add(ui::section(if saved > 1 { "Known Networks" } else { "Known Network" }), None);
            for network in known {
                self.add_network(network);
            }
            self.add(separator(), None);
        }
        self.add(ui::section("Other Networks"), None);
        if other.is_empty() {
            self.add(message_row("No other networks in range"), None);
        }
        for network in other {
            self.add_network(network);
        }
    }

    fn add_network(&self, n: &Network) {
        let name = label(&n.ssid, if n.in_use { &["ssid", "connected"] } else { &["ssid"] }, 0.0);
        name.set_hexpand(true);
        let mut parts = Vec::new();
        if n.in_use {
            parts.push(label("✓", &["check"], 0.0));
        }
        parts.push(name);
        if !n.security.is_empty() {
            parts.push(label("\u{F023}", &["secondary"], 0.0));
        }
        parts.push(label(signal_icon(n.strength), &["secondary"], 0.0));
        let row = row(&parts.iter().collect::<Vec<_>>(), "wifi-row");
        let security = if n.security.is_empty() { "Open" } else { n.security };
        row.set_tooltip_text(Some(&format!("{}% · {security}", n.strength)));
        self.add(row, Some(if n.in_use { Action::Disconnect } else { Action::Connect(n.clone()) }));
    }

    fn activate(self: &Rc<Self>, index: i32) {
        let action = self.actions.borrow().get(index as usize).cloned().flatten();
        self.error.take();
        match action {
            Some(Action::Connect(network)) if network.saved || network.security.is_empty() => {
                self.join(network.ssid, String::new())
            }
            Some(Action::Connect(network)) => self.ask_password(network.ssid),
            Some(Action::Disconnect) => {
                if let Some(device) = self.state.borrow().device.clone() {
                    self.request(move |nm| async move { nm.disconnect(&device).await });
                }
            }
            None => {}
        }
    }

    fn join(self: &Rc<Self>, ssid: String, password: String) {
        let (view, nm, state) = (self.clone(), self.nm.borrow().clone(), self.state.borrow().clone());
        glib::spawn_future_local(async move {
            let Some(nm) = nm else { return };
            let result = nm.join(&state, &ssid, &password).await;
            if !view.handle.is_open() {
                return;
            }
            match (result, view.password_error.borrow().as_ref()) {
                (Ok(()), _) => ui::close_later(view.handle),
                (Err(message), Some(shown)) => shown.set_text(&message),
                (Err(message), None) => {
                    view.error.replace(message);
                    view.reload();
                }
            }
        });
    }

    /// The row that was clicked is still handling the event: replace it later.
    fn ask_password(self: &Rc<Self>, ssid: String) {
        let view = self.clone();
        glib::idle_add_local_once(move || {
            if view.handle.is_open() {
                view.show_password_form(ssid);
            }
        });
    }

    fn show_password_form(self: &Rc<Self>, ssid: String) {
        ui::empty(&self.list);
        self.actions.borrow_mut().clear();
        let form = form();
        form.set_margin_top(8);
        form.set_margin_bottom(8);
        form.pack_start(&label(&format!("Enter password for “{ssid}”"), &[], 0.0), false, false, 0);
        let entry = gtk::Entry::new();
        entry.set_visibility(false);
        entry.style_context().add_class("wifi-password");
        form.pack_start(&entry, false, false, 0);
        let error = label("", &["secondary"], 0.0);
        form.pack_start(&error, false, false, 0);
        let (view, typed, name) = (self.clone(), entry.clone(), ssid.clone());
        let submit = Rc::new(move || view.join(name.clone(), typed.text().to_string()));
        let on_enter = submit.clone();
        entry.connect_activate(move |_| on_enter());
        let view = self.clone();
        let cancel = flat_button("Cancel", move || {
            let view = view.clone();
            glib::idle_add_local_once(move || {
                view.asking.take();
                view.password_error.take();
                if view.handle.is_open() {
                    view.refresh();
                }
            });
        });
        form.pack_start(&buttons(cancel, flat_button("Connect", move || submit())), false, false, 0);
        self.asking.replace(Some(ssid));
        self.password_error.replace(Some(error));
        self.add(inert_row(&form), None);
        self.list.show_all();
        focus_later(&entry);
    }

    // ---- hotspot -----------------------------------------------------------

    /// By profile, not by interface: next to Wi-Fi it runs on its own one.
    fn hotspot_on(&self, state: &Snapshot) -> bool {
        hotspot::concurrent_active() || state.active.iter().any(|id| id == hotspot::PROFILE)
    }

    fn refresh_hotspot(self: &Rc<Self>, state: &Snapshot) {
        let on = self.hotspot_on(state);
        Self::set_quiet(&self.hotspot_switch, &self.hotspot_handler, on);
        let name = state.profiles.iter().find(|p| p.id == hotspot::PROFILE).map(|p| p.ssid.clone());
        self.hotspot_name.set_text(&match &name {
            Some(name) if on => format!("Sharing internet as “{name}”"),
            Some(name) => name.clone(),
            None => "Not configured".into(),
        });
        self.hotspot_password_row.set_visible(name.is_some());
        if name.is_none() {
            return;
        }
        // the edit form starts from the current password: no button until it is known
        self.hotspot_change.set_visible(self.hotspot_password.borrow().is_some());
        if self.hotspot_password.borrow().is_none() {
            self.fetch_password();
        }
    }

    fn fetch_password(self: &Rc<Self>) {
        if self.fetching_password.replace(true) {
            return;
        }
        let view = self.clone();
        glib::spawn_future_local(async move {
            let found = gio::spawn_blocking(hotspot::password).await;
            view.fetching_password.set(false);
            if let Ok(Ok(password)) = found {
                if !password.is_empty() && view.handle.is_open() {
                    view.hotspot_password.replace(Some(password));
                    view.refresh();
                }
            }
        });
    }

    /// Run a hotspot change in the background, then show where it got to.
    fn hotspot_work(
        self: &Rc<Self>,
        work: impl FnOnce() -> Result<(), StartError> + Send + 'static,
        done: impl FnOnce(&Rc<Self>, Option<String>) + 'static,
    ) {
        let view = self.clone();
        glib::spawn_future_local(async move {
            let result = gio::spawn_blocking(work).await.unwrap_or_else(|_| Err("Hotspot action failed".to_string().into()));
            if !view.handle.is_open() {
                return;
            }
            match result {
                // the hotspot panel explains what starting would cut, and asks
                Err(StartError::WouldDisconnect(_)) => return view.open_popup(&["hotspot", "--fixed", "--confirm-start"]),
                Err(StartError::Failed(message)) => done(&view, Some(message)),
                Ok(()) => done(&view, None),
            }
            view.reload();
        });
    }

    fn switch_hotspot(self: &Rc<Self>, on: bool) -> glib::Propagation {
        let saved = self.state.borrow().profiles.iter().any(|p| p.id == hotspot::PROFILE);
        if on && !saved {
            // the first start needs a name and password: flip only once it runs
            let view = self.clone();
            glib::idle_add_local_once(move || view.show_hotspot_form(false));
            return glib::Propagation::Stop;
        }
        let work = move || {
            if on { hotspot::start(false, false).map(drop) } else { hotspot::stop().map(drop).map_err(StartError::from) }
        };
        self.hotspot_work(work, |view, error| {
            view.error.replace(error.unwrap_or_default());
        });
        glib::Propagation::Proceed
    }

    fn close_hotspot_form(self: &Rc<Self>) {
        let view = self.clone();
        glib::idle_add_local_once(move || {
            if view.handle.is_open() {
                ui::empty(&view.hotspot_form);
                view.refresh();
            }
        });
    }

    fn show_hotspot_form(self: &Rc<Self>, editing: bool) {
        if !self.handle.is_open() || !self.hotspot_form.children().is_empty() {
            return;
        }
        let form = form();
        form.set_margin_top(4);
        form.set_margin_bottom(10);
        let add = |w: &gtk::Widget| form.pack_start(w, false, false, 0);
        add(label("Hotspot name", &[], 0.0).upcast_ref());
        let saved = self.state.borrow().profiles.iter().find(|p| p.id == hotspot::PROFILE).map(|p| p.ssid.clone());
        let name = gtk::Entry::new();
        name.set_text(&saved.unwrap_or_else(hotspot::default_ssid));
        name.style_context().add_class("wifi-password");
        add(name.upcast_ref());
        add(label("Password (min 8 characters)", &[], 0.0).upcast_ref());
        let password = gtk::Entry::new();
        password.set_visibility(false);
        let current = self.hotspot_password.borrow().clone().filter(|_| editing);
        password.set_text(&current.unwrap_or_else(hotspot::new_password));
        password.style_context().add_class("wifi-password");
        password.set_hexpand(true);
        let line = boxed(gtk::Orientation::Horizontal, 4, &[]);
        line.pack_start(&password, true, true, 0);
        let reveal = gtk::ToggleButton::with_label("Show");
        reveal.style_context().add_class("wifi-flat");
        let shown = password.clone();
        reveal.connect_toggled(move |b| {
            shown.set_visibility(b.is_active());
            b.set_label(if b.is_active() { "Hide" } else { "Show" });
        });
        line.pack_start(&reveal, false, false, 0);
        add(line.upcast_ref());
        let error = label("", &["secondary"], 0.0);
        error.set_line_wrap(true);
        error.set_max_width_chars(40);
        add(error.upcast_ref());

        let (view, ssid, psk) = (self.clone(), name.clone(), password.clone());
        let submit = Rc::new(move || {
            let (ssid, psk) = (ssid.text().to_string(), psk.text().to_string());
            if psk.chars().count() < 8 {
                return error.set_text(SHORT_PASSWORD);
            }
            let (shown, saved) = (error.clone(), psk.clone());
            let running = view.hotspot_on(&view.state.borrow());
            view.hotspot_work(move || save_hotspot(editing, running, &ssid, &psk), move |view, failed| match failed {
                Some(message) => shown.set_text(&message),
                None => {
                    view.hotspot_password.replace(Some(saved));
                    view.close_hotspot_form();
                }
            });
        });
        let on_enter = submit.clone();
        password.connect_activate(move |_| on_enter());
        let view = self.clone();
        let cancel = flat_button("Cancel", move || view.close_hotspot_form());
        let title = if editing { "Save" } else { "Start" };
        form.pack_start(&buttons(cancel, flat_button(title, move || submit())), false, false, 0);
        self.hotspot_form.pack_start(&form, false, false, 0);
        self.hotspot_form.show_all();
        focus_later(&name);
    }

    /// Close first: the other popup must not find this one still open.
    fn open_popup(&self, args: &'static [&'static str]) {
        let handle = self.handle;
        glib::idle_add_local_once(move || {
            handle.close();
            let script = util::config_home().join("sway/waybar/scripts/popup.sh").to_string_lossy().into_owned();
            let mut command = vec![script.as_str()];
            command.extend(args);
            ui::spawn(&command);
        });
    }
}

/// Save name and password, and (re)start the hotspot so devices see them.
fn save_hotspot(editing: bool, running: bool, ssid: &str, password: &str) -> Result<(), StartError> {
    if !editing {
        hotspot::ensure()?;
    }
    hotspot::nmcli(&["connection", "modify", hotspot::PROFILE, "802-11-wireless.ssid", ssid])?;
    hotspot::set_psk(password)?;
    match (editing, running) {
        (false, _) => hotspot::start(false, false).map(drop),
        (true, false) => Ok(()),
        // `connection up` would take the Wi-Fi interface and drop the connection
        (true, true) if hotspot::concurrent_active() => {
            hotspot::stop()?;
            hotspot::start(false, false).map(drop)
        }
        (true, true) => hotspot::nmcli(&["connection", "up", hotspot::PROFILE]).map(drop).map_err(StartError::from),
    }
}

pub fn build(handle: Handle) -> Popup {
    use gtk::Orientation::{Horizontal, Vertical};
    ui::close_wofi_prompt();
    let window = ui::overlay("wifi-popup", "wifi", KeyboardMode::OnDemand);
    window.set_resizable(false);
    window.style_context().add_class("wifi-popup");
    let root = boxed(Vertical, 0, &["wifi-popup-panel"]);
    root.set_halign(gtk::Align::End);
    root.set_valign(gtk::Align::Start);
    root.set_margin_end(GAP);
    root.set_size_request(MIN_WIDTH, -1);
    window.add(&root);

    let header = boxed(Horizontal, 0, &["wifi-header"]);
    let title = label("Wi-Fi", &["title"], 0.0);
    title.set_hexpand(true);
    let switch = gtk::Switch::new();
    switch.set_valign(gtk::Align::Center);
    header.pack_start(&title, true, true, 0);
    header.pack_end(&switch, false, false, 0);
    root.pack_start(&header, false, false, 0);

    let scroller = gtk::ScrolledWindow::new(None::<&gtk::Adjustment>, None::<&gtk::Adjustment>);
    scroller.set_policy(gtk::PolicyType::Never, gtk::PolicyType::Automatic);
    scroller.set_max_content_height(MAX_HEIGHT);
    scroller.set_propagate_natural_height(true);
    root.pack_start(&scroller, true, true, 0);
    let list = gtk::ListBox::new();
    list.set_selection_mode(gtk::SelectionMode::None);
    scroller.add(&list);

    // ---- pinned below the list: hotspot, speed test, settings
    let section = boxed(Vertical, 0, &[]);
    section.pack_start(&boxed(Horizontal, 0, &["wifi-separator"]), false, false, 0);
    let line = boxed(Horizontal, 0, &["wifi-header"]);
    let titles = boxed(Vertical, 2, &[]);
    titles.pack_start(&label("Hotspot", &["title"], 0.0), false, false, 0);
    let hotspot_name = label("", &["secondary"], 0.0);
    titles.pack_start(&hotspot_name, false, false, 0);
    let password_row = boxed(Horizontal, 6, &[]);
    let change = gtk::Button::with_label("Change");
    change.style_context().add_class("wifi-flat");
    change.style_context().add_class("wifi-hotspot-change");
    password_row.pack_start(&change, false, false, 0);
    change.set_no_show_all(true);
    password_row.set_no_show_all(true);
    titles.pack_start(&password_row, false, false, 0);
    titles.set_hexpand(true);
    let hotspot_switch = gtk::Switch::new();
    hotspot_switch.set_valign(gtk::Align::Center);
    line.pack_start(&titles, true, true, 0);
    line.pack_end(&hotspot_switch, false, false, 0);
    section.pack_start(&line, false, false, 0);
    let form = boxed(Vertical, 0, &[]);
    section.pack_start(&form, false, false, 0);

    let view = Rc::new(View {
        handle,
        nm: RefCell::default(),
        state: RefCell::default(),
        reading: Cell::new(false),
        stale: Cell::new(false),
        switch: switch.clone(),
        switch_handler: RefCell::default(),
        list: list.clone(),
        actions: RefCell::default(),
        asking: RefCell::default(),
        password_error: RefCell::default(),
        error: RefCell::default(),
        hotspot_switch: hotspot_switch.clone(),
        hotspot_handler: RefCell::default(),
        hotspot_name,
        hotspot_password_row: password_row,
        hotspot_change: change.clone(),
        hotspot_form: form,
        hotspot_password: RefCell::default(),
        fetching_password: Cell::new(false),
    });

    let v = view.clone();
    let more = flat_button("Devices & settings  ›", move || v.open_popup(&["hotspot", "--fixed"]));
    more.style_context().add_class("wifi-hotspot-more");
    more.set_halign(gtk::Align::Start);
    section.pack_start(&more, false, false, 0);

    let footer = gtk::ListBox::new();
    footer.set_selection_mode(gtk::SelectionMode::None);
    let speed = label("Network Speed Test…", &[], 0.0);
    speed.set_hexpand(true);
    footer.add(&row(&[&speed, &label("›", &["secondary"], 0.0)], "wifi-settings-row"));
    footer.add(&row(&[&label("Wi-Fi Settings…", &[], 0.0)], "wifi-settings-row"));
    root.pack_end(&section, false, false, 0);
    root.pack_end(&footer, false, false, 0);

    let v = view.clone();
    footer.connect_row_activated(move |_, row| {
        if row.index() == 0 {
            v.open_popup(&["netspeed", "--test"]);
        } else {
            ui::spawn(&["nm-connection-editor"]);
            ui::close_later(handle);
        }
    });
    let v = view.clone();
    list.connect_row_activated(move |_, row| v.activate(row.index()));
    let v = view.clone();
    let id = switch.connect_state_set(move |_, on| {
        v.error.take();
        v.request(move |nm| async move { nm.set_enabled(on).await });
        glib::Propagation::Proceed
    });
    view.switch_handler.replace(Some(id));
    let v = view.clone();
    let id = hotspot_switch.connect_state_set(move |_, on| v.switch_hotspot(on));
    view.hotspot_handler.replace(Some(id));
    let v = view.clone();
    change.connect_clicked(move |_| v.show_hotspot_form(true));
    ui::close_on_outside_click(&window, &root, handle);
    window.connect_key_press_event(move |_, event| {
        if event.keyval() == key::Escape {
            ui::close_later(handle);
        }
        glib::Propagation::Proceed
    });

    let subscription = Rc::new(RefCell::new(None));
    let v = view.clone();
    let scanning = glib::timeout_add_seconds_local(10, move || {
        v.scan();
        glib::ControlFlow::Continue
    });
    let (shown, panel, watching) = (window.clone(), root.clone(), subscription.clone());
    Popup {
        window,
        show: Box::new(move || {
            glib::spawn_future_local(async move {
                // open with the list already in place, unless NetworkManager is slow
                let load = async {
                    view.nm.replace(Nm::connect().await);
                    view.read().await;
                };
                let _ = glib::future_with_timeout(Duration::from_millis(600), load).await;
                if !handle.is_open() {
                    return;
                }
                view.reading.set(false);
                if let Some(nm) = view.nm.borrow().as_ref() {
                    let v = view.clone();
                    watching.replace(Some(nm.watch(move || v.reload())));
                }
                if view.state.borrow().device.is_none() {
                    view.reload();
                }
                view.refresh();
                view.scan();
                motion::show_at_button(&shown, &panel, "wifi", BAR_HEIGHT, GAP);
            });
        }),
        cleanup: Box::new(move || {
            scanning.remove();
            subscription.take();
        }),
    }
}
