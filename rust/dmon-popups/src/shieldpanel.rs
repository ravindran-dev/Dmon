//! Dmon Shield: firewall switch, pending updates and open ports in one panel.
use crate::host::{Handle, Popup};
use crate::shield::{self, Firewall, Ports, Updates};
use crate::ui::{self, boxed, set_class, text};
use crate::motion;
use gtk::gdk::keys::constants as key;
use gtk::gio;
use gtk::glib;
use gtk::prelude::*;
use gtk_layer_shell::KeyboardMode;
use std::cell::RefCell;
use std::rc::Rc;
use std::time::Duration;

const BAR_HEIGHT: i32 = 34 + 8 + 6;
const GAP: i32 = 10;
const WRAP: i32 = 42;
const SHOWN_PORTS: usize = 6;

struct View {
    handle: Handle,
    firewall: RefCell<Firewall>,
    ports: RefCell<Option<Ports>>,
    subtitle: gtk::Label,
    toggle: gtk::Switch,
    firewall_note: gtk::Label,
    update_title: gtk::Label,
    update_note: gtk::Label,
    update: gtk::Button,
    again: gtk::Button,
    port_list: gtk::Box,
}

fn say(title: &str, detail: &str) {
    ui::spawn(&["notify-send", "-a", "Dmon Shield", "-i", "security-high-symbolic", title, detail]);
}

/// "firefox, linux, curl and 3 more"
fn names(all: &[String], most: usize) -> String {
    let shown = all.iter().take(most).cloned().collect::<Vec<_>>().join(", ");
    if all.len() > most { format!("{shown} and {} more", all.len() - most) } else { shown }
}

fn describe(updates: &Updates) -> (String, String) {
    if updates.total == 0 {
        return ("Everything is up to date".into(), String::new());
    }
    let plural = |n: usize, one: &str| if n == 1 { format!("1 {one}") } else { format!("{n} {one}s") };
    let mut lines = Vec::new();
    if !updates.fixes.is_empty() {
        let fixes: Vec<String> = updates.fixes.iter().map(|(p, s)| format!("{p} ({})", s.to_lowercase())).collect();
        lines.push(format!("Fixes known security problems: {}", names(&fixes, 4)));
    }
    if !updates.exposed.is_empty() {
        let lead = if updates.fixes.is_empty() { "Update these soon" } else { "Also important" };
        lines.push(format!("{lead}: {}", names(&updates.exposed, 5)));
    }
    if updates.tracker_missing {
        lines.push("Arch's security list could not be loaded.".into());
    }
    let title = match updates.fixes.len() {
        0 => format!("{} waiting", plural(updates.total, "update")),
        n => format!("{} waiting, {}", plural(updates.total, "update"), plural(n, "security fix").replace("fixs", "fixes")),
    };
    (title, lines.join("\n"))
}

impl View {
    fn render_firewall(&self) {
        let firewall = self.firewall.borrow();
        let on = firewall.on || firewall.other.is_some();
        self.toggle.set_active(on);
        self.toggle.set_state(on);
        self.toggle.set_sensitive(firewall.installed && firewall.other.is_none());
        self.firewall_note.set_text(&match (firewall.other, firewall.installed, firewall.on) {
            (Some(other), ..) => format!("Managed by {other}."),
            (_, false, _) => "Install it once with: sudo ~/dmon/shield/install.sh".into(),
            (_, _, true) => "Other devices can't connect to this computer. The hotspot keeps working.".into(),
            _ => "Any device on your network can reach the open ports below.".into(),
        });
        self.subtitle.set_text(if on { "Protected" } else { "Firewall off" });
        set_class(&self.subtitle, "shield-good", on);
    }

    fn render_ports(self: &Rc<Self>) {
        ui::empty(&self.port_list);
        let ports = self.ports.borrow();
        let Some(ports) = ports.as_ref() else { return };
        let on = self.firewall.borrow().on;
        for port in ports.open.iter().take(SHOWN_PORTS) {
            let row = boxed(gtk::Orientation::Horizontal, 8, &["shield-port"]);
            let number = format!("{} {}", port.port, port.protocol.to_uppercase());
            let words = boxed(gtk::Orientation::Vertical, 1, &[]);
            words.pack_start(&text(&port.program, &["shield-title"], 0.0, None), false, false, 0);
            let state = match (on, port.allowed) {
                (true, true) => " · let in",
                (true, false) => " · blocked",
                _ => " · open",
            };
            words.pack_start(&text(&format!("{number}{state}"), &["shield-note"], 0.0, None), false, false, 0);
            row.pack_start(&words, true, true, 0);
            // the hotspot's own ports have no button: without them it breaks
            let fixed = port.allowed && matches!(port.port, 53 | 67 | 68 | 546 | 5353);
            if on && !fixed {
                let (action, caption) = if port.allowed { ("deny", "Block") } else { ("allow", "Allow") };
                let button = gtk::Button::with_label(caption);
                button.style_context().add_class("shield-button");
                button.set_valign(gtk::Align::Center);
                ui::accessible_name(&button, &format!("{caption} {} on port {number}", port.program));
                let (view, protocol, number) = (self.clone(), port.protocol, port.port.to_string());
                let done = format!("{} {} port {number}", port.program, if port.allowed { "is blocked on" } else { "may use" });
                button.connect_clicked(move |_| {
                    view.change(vec![action.into(), protocol.into(), number.clone()], done.clone());
                });
                row.pack_end(&button, false, false, 0);
            }
            self.port_list.pack_start(&row, false, false, 0);
        }
        let hidden = ports.open.len().saturating_sub(SHOWN_PORTS);
        let mut note = match (ports.open.is_empty(), hidden) {
            (true, _) => "Nothing on this computer listens to the network.".to_string(),
            (_, 0) => String::new(),
            (_, n) => format!("{n} more open. "),
        };
        if ports.private > 0 {
            note += &format!(" {} more only for this computer.", ports.private);
        }
        self.port_list.pack_start(&text(note.trim(), &["shield-note"], 0.0, Some(WRAP)), false, false, 0);
        self.port_list.show_all();
    }

    /// The password window would open behind this full-screen layer: step aside.
    fn change(&self, args: Vec<String>, done: String) {
        self.handle.close();
        glib::spawn_future_local(async move {
            let result = gio::spawn_blocking(move || {
                shield::change(&args.iter().map(String::as_str).collect::<Vec<_>>())
            })
            .await;
            match result.unwrap_or_else(|_| Err("The firewall could not be changed.".into())) {
                Ok(()) => say("Dmon Shield", &done),
                Err(why) => say("Firewall unchanged", &why),
            }
        });
    }

    fn load(self: &Rc<Self>) {
        let view = self.clone();
        glib::spawn_future_local(async move {
            let Ok((firewall, ports)) = gio::spawn_blocking(|| (shield::firewall(), shield::ports())).await else { return };
            if !view.handle.is_open() {
                return;
            }
            let ports = ports.ok();
            let same = *view.firewall.borrow() == firewall && *view.ports.borrow() == ports && ports.is_some();
            if !same {
                view.firewall.replace(firewall);
                view.ports.replace(ports);
                view.render_firewall();
                view.render_ports();
            }
        });
    }

    fn check_updates(self: &Rc<Self>, again: bool) {
        self.again.set_sensitive(false);
        self.update_title.set_text("Checking for updates…");
        let view = self.clone();
        glib::spawn_future_local(async move {
            let result = gio::spawn_blocking(move || shield::updates(again)).await;
            if !view.handle.is_open() {
                return;
            }
            view.again.set_sensitive(true);
            let (title, note, urgent, any) = match result.unwrap_or_else(|_| Err("Couldn't check for updates.".into())) {
                Ok(updates) => {
                    let (title, note) = describe(&updates);
                    (title, note, !updates.fixes.is_empty(), updates.total > 0)
                }
                Err(why) => (why, String::new(), false, false),
            };
            view.update_title.set_text(&title);
            set_class(&view.update_title, "shield-urgent", urgent);
            view.update_note.set_text(&note);
            view.update_note.set_visible(!note.is_empty());
            view.update.set_visible(any);
        });
    }

    fn run_update(&self) {
        let Some(terminal) = ["kitty", "foot"].into_iter().find(|t| glib::find_program_in_path(t).is_some()) else {
            return say("Updates need a terminal", "Run: dmon update --run");
        };
        self.handle.close();
        let script = "PATH=\"$HOME/.local/bin:$PATH\"; dmon update --run; printf '\\nPress Enter to close '; read -r _";
        ui::spawn(&[terminal, "--title", "Dmon update", "sh", "-c", script]);
    }
}

fn section(title: &str) -> gtk::Label {
    text(title, &["shield-section"], 0.0, None)
}

pub fn build(handle: Handle) -> Popup {
    use gtk::Orientation::{Horizontal, Vertical};
    let window = ui::overlay("wifi-popup", "shield", KeyboardMode::OnDemand);
    window.style_context().add_class("wifi-popup");
    let root = boxed(Vertical, 0, &["wifi-popup-panel", "shield-panel", motion::SLIDE_IN_RIGHT]);
    root.set_halign(gtk::Align::End);
    root.set_valign(gtk::Align::Start);
    root.set_margin_end(GAP);
    window.add(&root);

    let head = boxed(Horizontal, 8, &["shield-header"]);
    head.pack_start(&text("Dmon Shield", &["title"], 0.0, None), false, false, 0);
    let subtitle = text("", &["subtitle"], 1.0, None);
    head.pack_end(&subtitle, true, true, 0);
    root.pack_start(&head, false, false, 0);

    let card = |inside: &gtk::Box| {
        inside.style_context().add_class("shield-card");
        root.pack_start(inside, false, false, 0);
    };
    let firewall = boxed(Horizontal, 12, &[]);
    let words = boxed(Vertical, 2, &[]);
    words.pack_start(&text("Firewall", &["shield-title"], 0.0, None), false, false, 0);
    let firewall_note = text("Loading…", &["shield-note"], 0.0, Some(WRAP - 8));
    words.pack_start(&firewall_note, false, false, 0);
    firewall.pack_start(&words, true, true, 0);
    let toggle = gtk::Switch::new();
    toggle.set_valign(gtk::Align::Center);
    toggle.set_sensitive(false);
    ui::accessible_name(&toggle, "Firewall");
    firewall.pack_end(&toggle, false, false, 0);
    card(&firewall);

    let updates = boxed(Vertical, 6, &[]);
    let update_title = text("", &["shield-title"], 0.0, Some(WRAP));
    updates.pack_start(&update_title, false, false, 0);
    let update_note = text("", &["shield-note"], 0.0, Some(WRAP));
    update_note.set_no_show_all(true);
    updates.pack_start(&update_note, false, false, 0);
    let actions = boxed(Horizontal, 8, &[]);
    let update = gtk::Button::with_label("Update now");
    update.style_context().add_class("shield-button");
    update.style_context().add_class("shield-primary");
    update.set_no_show_all(true);
    let again = gtk::Button::with_label("Check again");
    again.style_context().add_class("shield-button");
    actions.pack_start(&update, false, false, 0);
    actions.pack_start(&again, false, false, 0);
    updates.pack_start(&actions, false, false, 0);
    card(&updates);

    root.pack_start(&section("Open to the network"), false, false, 0);
    let port_list = boxed(Vertical, 6, &[]);
    port_list.pack_start(&text("Loading…", &["shield-note"], 0.0, None), false, false, 0);
    card(&port_list);

    let view = Rc::new(View {
        handle, firewall: RefCell::default(), ports: RefCell::default(), subtitle, toggle: toggle.clone(), firewall_note,
        update_title, update_note, update: update.clone(), again: again.clone(), port_list,
    });
    let v = view.clone();
    // only a click or key asks for a change; render sets the state before this can differ
    toggle.connect_state_set(move |_, on| {
        if on != v.firewall.borrow().on && v.firewall.borrow().other.is_none() {
            let (action, done) = if on { ("on", "Firewall is on, also after a restart.") } else { ("off", "Firewall is off.") };
            v.change(vec![action.into()], done.into());
        }
        glib::Propagation::Stop
    });
    let v = view.clone();
    update.connect_clicked(move |_| v.run_update());
    let v = view.clone();
    again.connect_clicked(move |_| v.check_updates(true));
    ui::close_on_outside_click(&window, &root, handle);
    window.connect_key_press_event(move |_, event| {
        if event.keyval() == key::Escape {
            ui::close_later(handle);
            return glib::Propagation::Stop;
        }
        glib::Propagation::Proceed
    });
    let v = view.clone();
    let poll = glib::timeout_add_local(Duration::from_secs(4), move || {
        v.load();
        glib::ControlFlow::Continue
    });

    let (shown, panel) = (window.clone(), root.clone());
    Popup {
        window,
        show: Box::new(move || {
            motion::show_at_button(&shown, &panel, "shield", BAR_HEIGHT, GAP);
            view.load();
            view.check_updates(false);
        }),
        cleanup: Box::new(move || poll.remove()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn describes_updates_in_words() {
        let mut updates = Updates { total: 1, ..Updates::default() };
        assert_eq!(describe(&Updates::default()).0, "Everything is up to date");
        assert_eq!(describe(&updates), ("1 update waiting".into(), String::new()));
        updates.total = 320;
        updates.fixes = vec![("vim".into(), "High".into()), ("curl".into(), "Low".into())];
        updates.exposed = ["linux", "firefox", "a", "b", "c", "d"].map(String::from).into();
        let (title, note) = describe(&updates);
        assert_eq!(title, "320 updates waiting, 2 security fixes");
        assert!(note.contains("vim (high), curl (low)") && note.ends_with("linux, firefox, a, b, c and 1 more"));
        updates.fixes.pop();
        assert!(describe(&updates).0.ends_with("1 security fix"));
    }
}
