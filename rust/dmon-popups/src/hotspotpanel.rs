//! The hotspot panel: start and stop, name and password, connected devices.
use crate::host::{self, Handle, Popup};
use crate::hotspotctl::{self as ctl, Device, StartError, State};
use crate::ui::{self, boxed, inert_row, label, set_class};
use crate::{motion, util};
use gtk::gdk::keys::constants as key;
use gtk::gio::{self, prelude::*};
use gtk::glib;
use gtk::prelude::*;
use gtk_layer_shell::{KeyboardMode, LayerShell};
use std::cell::{Cell, RefCell};
use std::io::Write;
use std::process::{Command, Stdio};
use std::rc::Rc;
use std::time::Duration;

const BAR_HEIGHT: i32 = 34 + 8 + 6;
const GAP: i32 = 10;
const WIDTH: i32 = 340; // fixed: content wraps, the panel never resizes
const REFRESH_SECONDS: u32 = 3;
const WARN: &str = "\u{F0026}";
const LINK: &str = "\u{F05A9}";
const CHEVRON: &str = "›";

type Action = Rc<dyn Fn()>;

fn ago(then: i64) -> String {
    match ctl::now() - then {
        s if s < 90 => "just now".into(),
        s if s < 3600 => format!("{} min ago", s / 60),
        s if s < 86400 => format!("{} h ago", s / 3600),
        s => format!("{} d ago", s / 86400),
    }
}

fn human_bytes(bytes: i64) -> String {
    let mut n = bytes as f64;
    for unit in ["B", "KB", "MB", "GB"] {
        if n < 1024.0 {
            return if unit == "B" { format!("{n:.0} B") } else { format!("{n:.1} {unit}") };
        }
        n /= 1024.0;
    }
    format!("{n:.1} TB")
}

fn band(state: &State) -> &str {
    match state.band.as_str() {
        "bg" => "2.4 GHz",
        "a" => "5 GHz",
        "" => "auto",
        other => other,
    }
}

fn valid_ssid(text: &str) -> Option<&'static str> {
    (!(1..=32).contains(&text.len())).then_some("Name must be 1–32 bytes")
}

fn valid_password(text: &str) -> Option<&'static str> {
    (!(text.is_ascii() && (8..=63).contains(&text.len()))).then_some("Use 8–63 ASCII characters")
}

fn valid_alias(text: &str) -> Option<&'static str> {
    (!(1..=64).contains(&text.chars().count())).then_some("1–64 characters")
}

/// One quiet line on what the hotspot does to this laptop's Wi-Fi: (text, warning).
fn impact(state: &State) -> Option<(String, bool)> {
    let link = state.plan.link.as_ref();
    if state.active {
        return Some(match link.filter(|_| state.concurrent) {
            Some(link) => (format!("{LINK}  Keeps Wi-Fi: {}", link.ssid), false),
            None => (format!("{WARN}  Using the Wi-Fi card - laptop offline while sharing"), !state.concurrent),
        });
    }
    let link = link?;
    Some(match state.plan.concurrent {
        _ if state.plan.disconnects => (format!("{WARN}  Starting will disconnect {}", link.ssid), true),
        Some((channel, true)) => (format!("{LINK}  Keeps Wi-Fi: {} · Hotspot ch {channel}", link.ssid), false),
        _ => (format!("{LINK}  Stays online via {} (ch {})", link.ssid, link.channel), false),
    })
}

fn short(text: &str, classes: &[&str], width: i32) -> gtk::Label {
    let l = ui::text(text, classes, 0.0, None);
    l.set_max_width_chars(width);
    l
}

fn wrapped(text: &str, classes: &[&str]) -> gtk::Label {
    ui::text(text, classes, 0.0, Some(36))
}

fn text_button(text: &str, primary: bool, clicked: impl Fn() + 'static) -> gtk::Button {
    let button = gtk::Button::with_label(text);
    button.style_context().add_class("hs-btn");
    set_class(&button, "hs-btn-primary", primary);
    button.connect_clicked(move |_| clicked());
    button
}

fn icon_button(glyph: &str, tip: &str, clicked: impl Fn() + 'static) -> gtk::Button {
    let button = gtk::Button::with_label(glyph);
    button.set_tooltip_text(Some(tip));
    button.set_valign(gtk::Align::Center);
    button.style_context().add_class("wifi-flat");
    button.style_context().add_class("hs-icon-btn");
    button.connect_clicked(move |_| clicked());
    button
}

fn separator() -> gtk::Box {
    boxed(gtk::Orientation::Horizontal, 0, &["wifi-separator"])
}

fn section(text: &str) -> gtk::Label {
    label(&text.to_uppercase(), &["wifi-section-label"], 0.0)
}

fn editor_row(child: &impl IsA<gtk::Widget>) -> gtk::ListBoxRow {
    let row = inert_row(child);
    row.style_context().add_class("hs-editor-row");
    row
}

/// A list whose rows each run their own action.
struct Rows {
    list: gtk::ListBox,
    actions: Rc<RefCell<Vec<Option<Action>>>>,
}

impl Rows {
    fn new() -> Self {
        let list = gtk::ListBox::new();
        list.set_selection_mode(gtk::SelectionMode::None);
        let actions: Rc<RefCell<Vec<Option<Action>>>> = Rc::default();
        let on_click = actions.clone();
        list.connect_row_activated(move |_, row| {
            let action = on_click.borrow().get(row.index() as usize).cloned().flatten();
            if let Some(action) = action {
                action();
            }
        });
        Self { list, actions }
    }

    fn add(&self, row: &gtk::ListBoxRow, action: Option<Action>) {
        self.list.add(row);
        self.actions.borrow_mut().push(action);
    }

    /// key ............ value [buttons] ›
    fn add_value(&self, key: &str, value: &gtk::Label, action: Option<Action>, extra: &[&gtk::Button]) {
        let row = gtk::ListBoxRow::new();
        row.style_context().add_class("wifi-row");
        row.set_activatable(action.is_some());
        let line = boxed(gtk::Orientation::Horizontal, 6, &[]);
        line.set_margin_top(4);
        line.set_margin_bottom(4);
        line.pack_start(&label(key, &["hs-key"], 0.0), false, false, 0);
        line.pack_start(&boxed(gtk::Orientation::Horizontal, 0, &[]), true, true, 0);
        line.pack_start(value, false, false, 0);
        for button in extra {
            line.pack_start(*button, false, false, 0);
        }
        if action.is_some() {
            line.pack_start(&label(CHEVRON, &["hs-chevron"], 0.0), false, false, 2);
        }
        row.add(&line);
        self.add(&row, action);
    }
}

struct View {
    handle: Handle,
    window: gtk::Window,
    body: gtk::Box,
    status: gtk::Label,
    error: gtk::Label,
    switch: gtk::Switch,
    switch_handler: RefCell<Option<glib::SignalHandlerId>>,
    spinner: gtk::Spinner,
    impact: RefCell<Option<gtk::Label>>,
    state: RefCell<Option<State>>,
    password: RefCell<Option<String>>,
    password_visible: Cell<bool>,
    expanded: RefCell<String>,
    editors: RefCell<Vec<gtk::Revealer>>,
    busy: Cell<bool>,
    reading: Cell<bool>,
    read_again: Cell<bool>,
    confirming: Cell<bool>,
    body_stale: Cell<bool>,
}

impl View {
    /// Run blocking work in the background, then `done` with its result here.
    fn work<T: Send + 'static>(
        self: &Rc<Self>,
        work: impl FnOnce() -> Result<T, String> + Send + 'static,
        done: impl FnOnce(&Rc<Self>, Result<T, String>) + 'static,
    ) {
        let view = self.clone();
        glib::spawn_future_local(async move {
            let result = gio::spawn_blocking(work).await.unwrap_or_else(|_| Err("Hotspot action failed".into()));
            if view.handle.is_open() {
                done(&view, result);
            }
        });
    }

    // ---- state -----------------------------------------------------------

    fn reload(self: &Rc<Self>) {
        if self.busy.get() || self.reading.replace(true) {
            self.read_again.set(true);
            return;
        }
        self.read_again.set(false);
        self.work(ctl::read_state, |view, result| {
            view.reading.set(false);
            if view.busy.get() {
                return;
            }
            if view.read_again.get() {
                return view.reload();
            }
            match result {
                Ok(state) => {
                    if state.active {
                        view.confirming.set(false);
                    }
                    view.state.replace(Some(state));
                }
                Err(message) => {
                    view.show_error(&message);
                    view.state.borrow_mut().get_or_insert_default();
                }
            }
            if view.confirming.get() || view.editing() {
                view.body_stale.set(true);
                view.show_status();
            } else {
                view.render();
            }
        });
    }

    fn editing(&self) -> bool {
        self.editors.borrow().iter().any(|e| e.reveals_child())
    }

    fn show_error(self: &Rc<Self>, message: &str) {
        self.error.set_text(&message.trim().chars().take(220).collect::<String>());
        self.error.show();
        let view = Rc::downgrade(self);
        glib::timeout_add_seconds_local_once(6, move || {
            if let Some(view) = view.upgrade().filter(|v| v.handle.is_open()) {
                view.error.hide();
            }
        });
    }

    fn spin(&self, on: bool) {
        self.spinner.set_visible(on);
        if on { self.spinner.start() } else { self.spinner.stop() }
    }

    fn set_switch(&self, on: bool) {
        if let Some(id) = self.switch_handler.borrow().as_ref() {
            self.switch.block_signal(id);
            self.switch.set_active(on);
            self.switch.set_state(on);
            self.switch.unblock_signal(id);
        }
    }

    fn show_status(&self) {
        let state = self.state.borrow();
        let Some(state) = state.as_ref().filter(|_| !self.busy.get()) else { return };
        self.set_switch(state.active);
        self.switch.set_sensitive(true);
        self.spin(false);
        self.status.set_text(&if !state.exists {
            "Not set up yet".into()
        } else if state.active {
            let count = state.clients.len();
            format!("Sharing · {count} device{} · {}", if count == 1 { "" } else { "s" }, band(state))
        } else {
            "Off".into()
        });
    }

    // ---- the body ----------------------------------------------------------

    fn add(&self, widget: &impl IsA<gtk::Widget>) {
        self.body.pack_start(widget, false, false, 0);
    }

    /// Rebuild after the click that asked for it is over.
    fn render_later(self: &Rc<Self>) {
        let view = self.clone();
        glib::idle_add_local_once(move || {
            if view.handle.is_open() && view.state.borrow().is_some() {
                view.render();
            }
        });
    }

    fn render(self: &Rc<Self>) {
        self.body_stale.set(false);
        self.editors.borrow_mut().clear();
        self.impact.take();
        ui::empty(&self.body);
        self.show_status();
        let state = self.state.borrow();
        let Some(state) = state.as_ref() else { return };
        if state.exists { self.render_hotspot(state) } else { self.render_setup() }
        self.body.show_all();
    }

    fn render_setup(self: &Rc<Self>) {
        self.add(&separator());
        let text = "Share this laptop's connection over Wi-Fi.\nA WPA2 network is created with a random password.";
        let message = label(text, &["secondary", "hs-empty"], 0.0);
        message.set_line_wrap(true);
        self.add(&message);
        let view = self.clone();
        let button = text_button("Set up hotspot", true, move || {
            view.loading();
            view.work(ctl::ensure, |view, result| {
                if let Err(message) = result {
                    view.show_error(&message);
                }
                view.reload();
            });
        });
        button.set_margin_start(16);
        button.set_margin_end(16);
        button.set_margin_bottom(10);
        self.add(&button);
    }

    fn render_hotspot(self: &Rc<Self>, state: &State) {
        if let Some((text, warn)) = impact(state) {
            let line = short(&text, &["hs-impact"], 40);
            set_class(&line, "hs-impact-warn", warn);
            line.set_tooltip_text(Some(state.plan.reason.as_str()).filter(|r| !r.is_empty()));
            self.add(&line);
            self.impact.replace(Some(line));
        }

        // ---- network
        self.add(&separator());
        self.add(&section("Network"));
        let net = Rows::new();
        let view = self.clone();
        let (editor, open) = self.editor("Network name", &state.ssid, valid_ssid, false, move |name| {
            view.modify("Name saved", None, move || {
                ctl::nmcli(&["connection", "modify", ctl::PROFILE, "802-11-wireless.ssid", &name]).map(drop)
            })
        });
        net.add_value("Name", &short(&state.ssid, &["hs-value"], 16), Some(open), &[]);
        net.add(&editor_row(&editor), None);

        let visible = self.password_visible.get();
        let password = self.password.borrow().clone().filter(|_| visible);
        let value = label(password.as_deref().unwrap_or("••••••••••"), &["hs-value", "hs-mono"], 0.0);
        value.set_selectable(visible);
        let view = self.clone();
        let (glyph, tip) = if visible { ("\u{F0209}", "Hide password") } else { ("\u{F0208}", "Show password") };
        let eye = icon_button(glyph, tip, move || {
            view.with_password(|view, _| {
                view.password_visible.set(!view.password_visible.get());
                view.render_later();
            })
        });
        let view = self.clone();
        let copy = icon_button("\u{F018F}", "Copy password", move || view.with_password(|view, p| view.copy(p)));
        let view = self.clone();
        let (editor, open) = self.editor("New password", "", valid_password, true, move |psk| {
            let saved = psk.clone();
            view.modify("Password saved", Some(saved), move || ctl::set_psk(&psk))
        });
        net.add_value("Password", &value, Some(open), &[&eye, &copy]);
        net.add(&editor_row(&editor), None);
        let mut security = format!("WPA2 · {}", band(state));
        if !["", "0"].contains(&state.channel.as_str()) {
            security.push_str(&format!(" · ch {}", state.channel));
        }
        net.add_value("Security", &label(&security, &["hs-value", "secondary"], 0.0), None, &[]);
        self.add(&net.list);

        // ---- devices
        self.add(&separator());
        let count = state.clients.len();
        self.add(&section(&if state.active { format!("Devices · {count}") } else { "Devices".into() }));
        if !state.active {
            self.add(&wrapped("Turn on the hotspot to share this connection.", &["secondary", "hs-empty"]));
        } else if count == 0 {
            self.add(&wrapped("No devices connected yet.", &["secondary", "hs-empty"]));
        } else {
            self.add_devices(&state.clients, state);
        }
        if !state.recent.is_empty() {
            self.add(&section("Recent"));
            self.add_devices(&state.recent[..state.recent.len().min(5)], state);
        }
    }

    fn add_devices(self: &Rc<Self>, devices: &[Device], state: &State) {
        let rows = Rows::new();
        for device in devices {
            self.add_device(&rows, device, state.paused.contains(&device.mac));
        }
        self.add(&rows.list);
    }

    fn add_device(self: &Rc<Self>, rows: &Rows, device: &Device, paused: bool) {
        use gtk::Orientation::{Horizontal, Vertical};
        let expanded = *self.expanded.borrow() == device.mac;
        let recent = device.last_seen.is_some();
        let row = gtk::ListBoxRow::new();
        row.style_context().add_class("wifi-row");
        set_class(&row, "hs-recent", recent);
        let line = boxed(Horizontal, 8, &[]);
        line.set_margin_top(4);
        line.set_margin_bottom(4);
        line.pack_start(&label("\u{F011C}", &["hs-device-icon"], 0.0), false, false, 0);
        let names = boxed(Vertical, 0, &[]);
        names.pack_start(&short(&device.name, &["ssid"], 18), false, false, 0);
        let detail = match device.last_seen {
            Some(then) => format!("Left {}", ago(then)),
            None if device.ip.is_empty() => device.mac.clone(),
            None => device.ip.clone(),
        };
        let detail = if paused { format!("Paused · {detail}") } else { detail };
        names.pack_start(&label(&detail, &["secondary", "hs-small"], 0.0), false, false, 0);
        line.pack_start(&names, true, true, 0);
        if !device.signal.is_empty() {
            let signal = format!("{} dBm", device.signal);
            line.pack_start(&label(&signal, &["secondary", "hs-small"], 0.0), false, false, 0);
        }
        line.pack_start(&label(if expanded { "⌄" } else { CHEVRON }, &["hs-chevron"], 0.0), false, false, 2);
        row.add(&line);
        let (view, mac) = (self.clone(), device.mac.clone());
        rows.add(&row, Some(Rc::new(move || {
            view.expanded.replace(if expanded { String::new() } else { mac.clone() });
            view.render_later();
        })));
        if expanded {
            rows.add(&editor_row(&self.device_details(device, paused)), None);
        }
    }

    fn device_details(self: &Rc<Self>, device: &Device, paused: bool) -> gtk::Box {
        use gtk::Orientation::{Horizontal, Vertical};
        let or_dash = |s: &str| if s.is_empty() { "—".to_string() } else { s.to_string() };
        let details = boxed(Vertical, 3, &["hs-details"]);
        let facts = match device.last_seen {
            Some(then) => vec![("Status", "Not connected".to_string()), ("Last seen", ago(then))],
            None => vec![
                ("IP", or_dash(&device.ip)),
                ("Connected", or_dash(&device.duration)),
                ("Traffic", format!("↓ {}  ↑ {}", human_bytes(device.tx), human_bytes(device.rx))),
            ],
        };
        for (key, value) in [("MAC", device.mac.clone())].into_iter().chain(facts) {
            let line = boxed(Horizontal, 8, &[]);
            line.pack_start(&label(key, &["hs-key", "hs-small"], 0.0), false, false, 0);
            line.pack_end(&label(&value, &["hs-value", "hs-mono", "hs-small"], 0.0), false, false, 0);
            details.pack_start(&line, false, false, 0);
        }
        let actions = boxed(Horizontal, 6, &[]);
        actions.set_halign(gtk::Align::End);
        actions.set_margin_top(6);
        let (view, mac) = (self.clone(), device.mac.clone());
        let (editor, open) = self.editor("Device name", &device.name, valid_alias, false, move |alias| {
            let mac = mac.clone();
            view.then_reload(move || ctl::rename(&mac, &alias), None);
        });
        actions.pack_start(&text_button("Rename", false, move || open()), false, false, 0);
        let recent = device.last_seen.is_some();
        if paused || !recent {
            let (view, device) = (self.clone(), device.clone());
            let title = if paused { "Resume internet" } else { "Pause" };
            let button = text_button(title, paused, move || {
                let mac = device.mac.clone();
                let done = format!("{}: internet {}", device.name, if paused { "resumed" } else { "paused" });
                view.then_reload(move || ctl::pause(&mac, !paused), Some(done));
            });
            actions.pack_start(&button, false, false, 0);
        }
        if !recent {
            // the device usually rejoins by itself; Pause is what cuts its internet
            let (view, mac) = (self.clone(), device.mac.clone());
            let button = text_button("Disconnect", false, move || {
                let mac = mac.clone();
                view.then_reload(move || ctl::kick(&mac).map_err(|_| "Disconnect cancelled or failed".into()), None);
            });
            actions.pack_start(&button, false, false, 0);
        }
        details.pack_start(&actions, false, false, 0);
        if recent {
            let note = "A hotspot can't pull a device back - rejoin from the device's Wi-Fi list. \
                        It reconnects automatically if it remembers this network.";
            details.pack_start(&wrapped(note, &["secondary", "hs-small"]), false, false, 4);
        }
        details.pack_start(&editor, false, false, 0);
        details
    }

    /// An entry with Cancel and Save that slides open in place.
    fn editor(
        self: &Rc<Self>,
        placeholder: &str,
        initial: &str,
        invalid: fn(&str) -> Option<&'static str>,
        secret: bool,
        save: impl Fn(String) + 'static,
    ) -> (gtk::Revealer, Action) {
        let reveal = gtk::Revealer::new();
        reveal.set_transition_type(gtk::RevealerTransitionType::SlideDown);
        reveal.set_transition_duration(160);
        let view = Rc::downgrade(self);
        reveal.connect_reveal_child_notify(move |_| {
            if let Some(view) = view.upgrade().filter(|v| v.body_stale.get() && !v.editing()) {
                view.reload(); // the panel was not rebuilt while the editor was open
            }
        });
        let form = boxed(gtk::Orientation::Vertical, 6, &["hs-editor"]);
        let entry = gtk::Entry::new();
        entry.style_context().add_class("wifi-password");
        entry.set_placeholder_text(Some(placeholder));
        if secret {
            entry.set_visibility(false);
            entry.set_icon_from_icon_name(gtk::EntryIconPosition::Secondary, Some("view-reveal-symbolic"));
            entry.connect_icon_press(|e, _, _| e.set_visibility(!gtk::prelude::EntryExt::is_visible(e)));
        }
        let advice = if secret {
            "8–63 characters · Enter to save · Esc to cancel"
        } else {
            "1–32 bytes · Enter to save · Esc to cancel"
        };
        let hint = label("", &["secondary", "hs-hint"], 0.0);
        let line = boxed(gtk::Orientation::Horizontal, 6, &[]);
        line.set_halign(gtk::Align::End);

        let (window, editor) = (self.window.clone(), reveal.clone());
        let close = Rc::new(move || {
            editor.set_reveal_child(false);
            window.set_keyboard_mode(KeyboardMode::OnDemand);
        });
        let (typed, shown, done) = (entry.clone(), hint.clone(), close.clone());
        let submit = Rc::new(move || {
            let value = typed.text().to_string();
            if let Some(message) = invalid(&value) {
                shown.set_text(message);
                set_class(&shown, "hs-invalid", true);
                return;
            }
            done();
            save(value);
        });
        let on_enter = submit.clone();
        entry.connect_activate(move |_| on_enter());
        line.pack_start(&text_button("Cancel", false, move || close()), false, false, 0);
        line.pack_start(&text_button("Save", true, move || submit()), false, false, 0);
        form.pack_start(&entry, false, false, 0);
        form.pack_start(&hint, false, false, 0);
        form.pack_start(&line, false, false, 0);
        reveal.add(&form);
        self.editors.borrow_mut().push(reveal.clone());

        let (view, editor, initial) = (self.clone(), reveal.clone(), initial.to_string());
        let open = move || {
            let others = view.editors.borrow().clone();
            others.iter().filter(|o| **o != editor).for_each(|o| o.set_reveal_child(false));
            entry.set_text(&initial);
            hint.set_text(advice);
            set_class(&hint, "hs-invalid", false);
            editor.set_reveal_child(!editor.reveals_child());
            if editor.reveals_child() {
                view.window.set_keyboard_mode(KeyboardMode::Exclusive);
                entry.grab_focus();
            }
        };
        (reveal, Rc::new(open))
    }

    /// Ask before the hotspot cuts this laptop's internet.
    fn confirm(self: &Rc<Self>) {
        let plan = self.state.borrow().as_ref().map(|s| s.plan.clone()).unwrap_or_default();
        self.confirming.set(true);
        let form = boxed(gtk::Orientation::Vertical, 6, &["hs-editor", "hs-confirm"]);
        let add = |w: &gtk::Widget| form.pack_start(w, false, false, 0);
        add(label(&format!("{WARN}  Your Wi-Fi will disconnect"), &["hs-key"], 0.0).upcast_ref());
        let mut reason = plan.reason.clone();
        if let Some(other) = &plan.alternative {
            reason.push_str(&format!(
                " Share from {} instead to stay online - you're switched back when the hotspot stops.",
                other.ssid
            ));
        } else if reason.contains("channel") {
            reason.push_str(" Tip: connect once to your router's 2.4 GHz network to get a stay-online option here.");
        }
        add(wrapped(&reason, &["secondary", "hs-small"]).upcast_ref());
        let choice = |title: &str, primary: bool, then: fn(&Rc<Self>)| {
            let view = self.clone();
            text_button(title, primary, move || {
                view.confirming.set(false);
                let view = view.clone();
                glib::idle_add_local_once(move || {
                    if view.handle.is_open() {
                        view.render();
                        then(&view);
                    }
                });
            })
        };
        if let Some(other) = &plan.alternative {
            // the choice that stays online comes first
            let title = format!("Use {} & share", other.ssid);
            add(choice(&title, true, |view| view.start(false, true)).upcast_ref());
        }
        let line = boxed(gtk::Orientation::Horizontal, 6, &[]);
        line.set_halign(gtk::Align::End);
        line.pack_start(&choice("Cancel", false, |_| {}), false, false, 0);
        let anyway = choice("Start anyway", plan.alternative.is_none(), |view| view.start(true, false));
        line.pack_start(&anyway, false, false, 0);
        form.pack_start(&line, false, false, 0);
        self.add(&form);
        self.body.reorder_child(&form, 0);
        form.show_all();
        if let Some(line) = self.impact.borrow().as_ref() {
            line.hide(); // the box says it all
        }
    }

    // ---- actions ---------------------------------------------------------------

    fn loading(&self) {
        self.status.set_text("Reading NetworkManager…");
        self.spin(true);
        self.switch.set_sensitive(false);
    }

    fn begin(&self, status: &str) {
        self.busy.set(true);
        self.spin(true);
        self.switch.set_sensitive(false);
        self.status.set_text(status);
    }

    /// The switch moves only once NetworkManager has answered.
    fn toggle(self: &Rc<Self>, on: bool) {
        if self.busy.get() {
            return;
        }
        if !on {
            self.begin("Stopping…");
            return self.work(ctl::stop, |view, result| {
                view.busy.set(false);
                let resumed = result.unwrap_or_else(|message| {
                    view.show_error(&message);
                    String::new()
                });
                view.status.set_text(&if resumed.is_empty() {
                    "Stopped".into()
                } else {
                    format!("Stopped · reconnecting to {resumed}…")
                });
                view.reload();
            });
        }
        if self.state.borrow().as_ref().is_some_and(|s| s.plan.disconnects) {
            self.set_switch(false); // GTK moved the knob already
            if !self.confirming.get() {
                self.confirm();
            }
            return;
        }
        self.start(false, false);
    }

    fn start(self: &Rc<Self>, allow_disconnect: bool, via_alternative: bool) {
        self.begin(if via_alternative { "Switching network…" } else { "Starting…" });
        let work = move || {
            ctl::start(allow_disconnect, via_alternative).map_err(|e| match e {
                StartError::WouldDisconnect(message) | StartError::Failed(message) => message,
            })
        };
        self.work(work, |view, result| {
            view.busy.set(false);
            match result {
                Ok(true) => view.status.set_text("Sharing · Wi-Fi stays connected"),
                Ok(false) => {}
                Err(message) => view.show_error(&message),
            }
            view.reload();
        });
    }

    fn then_reload(self: &Rc<Self>, work: impl FnOnce() -> Result<(), String> + Send + 'static, done: Option<String>) {
        self.work(work, |view, result| {
            match (result, done) {
                (Err(message), _) => view.show_error(&message),
                (Ok(()), Some(text)) => view.status.set_text(&text),
                _ => {}
            }
            view.reload();
        });
    }

    fn modify(
        self: &Rc<Self>,
        message: &'static str,
        password: Option<String>,
        work: impl FnOnce() -> Result<(), String> + Send + 'static,
    ) {
        self.work(work, move |view, result| {
            if let Err(message) = result {
                return view.show_error(&message);
            }
            if password.is_some() {
                view.password.replace(password);
            }
            let active = view.state.borrow().as_ref().is_some_and(|s| s.active);
            view.status.set_text(&format!("{message}{}", if active { " · restart hotspot to apply" } else { "" }));
            view.reload();
        });
    }

    fn with_password(self: &Rc<Self>, then: impl FnOnce(&Rc<Self>, &str) + 'static) {
        let known = self.password.borrow().clone();
        if let Some(password) = known {
            return then(self, &password);
        }
        self.work(ctl::password, |view, result| match result {
            Ok(password) => {
                view.password.replace(Some(password.clone()));
                then(view, &password);
            }
            Err(message) => view.show_error(&message),
        });
    }

    /// Marked sensitive, which keeps it out of the clipboard history.
    fn copy(&self, password: &str) {
        let child = Command::new("wl-copy").arg("--sensitive").stdin(Stdio::piped()).stdout(Stdio::null()).stderr(Stdio::null()).spawn();
        let Ok(mut child) = child else { return self.status.set_text("wl-copy is not installed") };
        if let Some(mut pipe) = child.stdin.take() {
            let _ = pipe.write_all(password.as_bytes());
        }
        std::thread::spawn(move || child.wait());
        self.status.set_text("Password copied to clipboard");
    }
}

/// Watch the helper's files: they change when the hotspot or its devices do.
fn watch_files(view: &Rc<View>) -> Option<gio::FileMonitor> {
    let dir = gio::File::for_path(ctl::RUN_DIR);
    let monitor = dir.monitor_directory(gio::FileMonitorFlags::WATCH_MOVES, gio::Cancellable::NONE).ok()?;
    let view = Rc::downgrade(view);
    monitor.connect_changed(move |_, file, other, _| {
        let ours = |f: &gio::File| f.basename().is_some_and(|n| n.as_os_str() == "active" || n.as_os_str() == "leases");
        if let (true, Some(view)) = (ours(file) || other.is_some_and(ours), view.upgrade()) {
            view.reload();
        }
    });
    Some(monitor)
}

pub fn build(handle: Handle) -> Popup {
    use gtk::Orientation::{Horizontal, Vertical};
    ui::spawn(&["pkill", "-x", "rofi"]);
    let window = ui::overlay("wifi-popup", "hotspot", KeyboardMode::OnDemand);
    window.style_context().add_class("wifi-popup");
    let root = boxed(Vertical, 0, &["wifi-popup-panel"]);
    root.set_halign(gtk::Align::End);
    root.set_valign(gtk::Align::Start);
    root.set_size_request(WIDTH, -1);
    window.add(&root);

    let head = boxed(Horizontal, 0, &["wifi-header"]);
    let titles = boxed(Vertical, 2, &[]);
    titles.pack_start(&label("Hotspot", &["title"], 0.0), false, false, 0);
    let status = short("", &["secondary"], 30);
    titles.pack_start(&status, false, false, 0);
    head.pack_start(&titles, true, true, 0);
    let switch = gtk::Switch::new();
    switch.set_valign(gtk::Align::Center);
    head.pack_end(&switch, false, false, 0);
    let spinner = gtk::Spinner::new();
    spinner.set_no_show_all(true);
    head.pack_end(&spinner, false, false, 8);
    root.pack_start(&head, false, false, 0);
    let error = wrapped("", &["hs-error"]);
    error.set_no_show_all(true);
    root.pack_start(&error, false, false, 0);
    let body = boxed(Vertical, 0, &[]);
    root.pack_start(&body, false, false, 0);

    let footer = boxed(Vertical, 0, &[]);
    footer.pack_start(&separator(), false, false, 0);
    let settings = Rows::new();
    let row = gtk::ListBoxRow::new();
    row.style_context().add_class("wifi-row");
    row.style_context().add_class("hs-footer-row");
    let line = boxed(Horizontal, 8, &[]);
    let link = label("Hotspot Settings…", &["hs-link"], 0.0);
    link.set_hexpand(true);
    line.pack_start(&link, true, true, 0);
    row.add(&line);
    footer.pack_start(&settings.list, false, false, 0);
    root.pack_end(&footer, false, false, 0);

    let view = Rc::new(View {
        handle,
        window: window.clone(),
        body,
        status,
        error,
        switch: switch.clone(),
        switch_handler: RefCell::default(),
        spinner,
        impact: RefCell::default(),
        state: RefCell::default(),
        password: RefCell::default(),
        password_visible: Cell::new(false),
        expanded: RefCell::default(),
        editors: RefCell::default(),
        busy: Cell::new(false),
        reading: Cell::new(false),
        read_again: Cell::new(false),
        confirming: Cell::new(false),
        body_stale: Cell::new(false),
    });
    let v = view.clone();
    settings.add(&row, Some(Rc::new(move || {
        let uuid = v.state.borrow().as_ref().map(|s| s.uuid.clone()).unwrap_or_default();
        let edit = format!("--edit={uuid}");
        let command = ["nm-connection-editor", edit.as_str()];
        ui::spawn(if uuid.is_empty() { &command[..1] } else { &command });
        ui::close_later(handle);
    })));
    let v = view.clone();
    let id = switch.connect_state_set(move |_, on| {
        let view = v.clone();
        glib::idle_add_local_once(move || view.toggle(on));
        glib::Propagation::Stop
    });
    view.switch_handler.replace(Some(id));
    ui::close_on_outside_click(&window, &root, handle);
    let v = view.clone();
    window.connect_key_press_event(move |window, event| {
        if event.keyval() != key::Escape {
            return glib::Propagation::Proceed;
        }
        if v.editing() {
            let editors = v.editors.borrow().clone();
            editors.iter().for_each(|e| e.set_reveal_child(false));
            window.set_keyboard_mode(KeyboardMode::OnDemand);
        } else {
            ui::close_later(handle);
        }
        glib::Propagation::Stop
    });

    view.loading();
    view.reload();
    if host::has_arg("--confirm-start") {
        // handed over by the Wi-Fi popup: starting would disconnect Wi-Fi
        let v = view.clone();
        glib::spawn_future_local(async move {
            while v.handle.is_open() && v.state.borrow().is_none() {
                glib::timeout_future(Duration::from_millis(30)).await;
            }
            if v.handle.is_open() {
                v.toggle(true);
            }
        });
    }

    let monitor = Rc::new(RefCell::new(watch_files(&view)));
    let parent = std::path::Path::new(ctl::RUN_DIR).parent().and_then(|p| {
        // the helper creates its directory on the first start after boot
        gio::File::for_path(p).monitor_directory(gio::FileMonitorFlags::WATCH_MOVES, gio::Cancellable::NONE).ok()
    });
    if let Some(parent) = &parent {
        let (v, monitor) = (view.clone(), monitor.clone());
        parent.connect_changed(move |_, file, _, _| {
            if file.path().is_some_and(|p| p.as_os_str() == ctl::RUN_DIR) {
                monitor.replace(watch_files(&v));
                v.reload();
            }
        });
    }
    let subscription = Rc::new(RefCell::new(None));
    let (v, watching) = (view.clone(), subscription.clone());
    glib::spawn_future_local(async move {
        if let Some(nm) = crate::nm::Nm::connect().await {
            if v.handle.is_open() {
                let view = v.clone();
                watching.replace(Some(nm.watch(move || view.reload())));
            }
        }
    });
    let v = view.clone();
    let poll = glib::timeout_add_seconds_local(REFRESH_SECONDS, move || {
        let active = v.state.borrow().as_ref().is_some_and(|s| s.active);
        if active && !v.busy.get() && !v.reading.get() {
            v.reload();
        }
        glib::ControlFlow::Continue
    });

    let (shown, panel) = (window.clone(), root.clone());
    Popup {
        window,
        show: Box::new(move || motion::show_at_button(&shown, &panel, "hotspot", BAR_HEIGHT, GAP)),
        cleanup: Box::new(move || {
            poll.remove();
            subscription.take();
            for monitor in monitor.take().into_iter().chain(parent) {
                monitor.cancel();
            }
        }),
    }
}

/// The bar's right click: toggle without the panel, unless starting would cut
/// this laptop's Wi-Fi. Then the panel opens and asks.
pub fn toggle_from_bar() -> i32 {
    let notify = |text: &str| ui::spawn_and_wait(&["notify-send", "Hotspot", text]);
    let result = if ctl::active() {
        ctl::stop().map(|_| "Hotspot stopped.".to_string())
    } else {
        match ctl::start(false, false) {
            Ok(true) => Ok("Hotspot started - Wi-Fi stays connected.".into()),
            Ok(false) => Ok("Hotspot started.".into()),
            Err(StartError::WouldDisconnect(_)) => {
                let script = util::config_home().join("sway/waybar/scripts/popup.sh");
                ui::spawn_and_wait(&[&script.to_string_lossy(), "hotspot", "--confirm-start"]);
                return 0;
            }
            Err(StartError::Failed(message)) => Err(message),
        }
    };
    let failed = result.is_err();
    notify(&result.unwrap_or_else(|e| e));
    failed as i32
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn entries_are_checked_before_saving() {
        assert!(valid_ssid("café").is_none() && valid_ssid("").is_some() && valid_ssid(&"é".repeat(17)).is_some());
        assert!(valid_password("12345678").is_none() && valid_password("1234567").is_some());
        assert!(valid_password("pässword1").is_some() && valid_password(&"x".repeat(64)).is_some());
        assert!(valid_alias("Phone").is_none() && valid_alias("").is_some());
    }

    #[test]
    fn wording() {
        assert_eq!([human_bytes(12), human_bytes(2048), human_bytes(5 << 40)], ["12 B", "2.0 KB", "5.0 TB"]);
        assert_eq!(ago(ctl::now() - 7300), "2 h ago");
        assert_eq!(impact(&State::default()), None);
        let sharing = State { active: true, ..State::default() };
        assert!(impact(&sharing).unwrap().1);
    }
}
