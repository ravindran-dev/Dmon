//! The same manual mute control: a bell in Notification Center, a row in Hub Settings.
use crate::{ui, util};
use gtk::gio::{self, prelude::*};
use gtk::glib;
use gtk::prelude::*;
use std::cell::{Cell, OnceCell};
use std::path::PathBuf;
use std::rc::Rc;

const MUTED: &str = "dmon-notifications-muted";
const DND: &str = "do-not-disturb";
const TIMEOUT: i32 = 2000;

fn muted_flag() -> PathBuf {
    util::env_path("XDG_STATE_HOME")
        .unwrap_or_else(|| util::home().join(".local/state"))
        .join("dmon/notifications-muted")
}

fn save_muted(muted: bool) {
    let flag = muted_flag();
    if muted {
        if let Some(dir) = flag.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        let _ = std::fs::write(flag, "");
    } else {
        let _ = std::fs::remove_file(flag);
    }
}

/// What the notification service says at the moment.
struct State {
    /// None while the service does not answer.
    muted: Option<bool>,
    do_not_disturb: bool,
    busy: bool,
    failed: bool,
}

struct Control {
    proxy: gio::DBusProxy,
    show: Rc<dyn Fn(&State)>,
    busy: Cell<bool>,
}

/// Filled as soon as the service is found.
type Link = Rc<OnceCell<Rc<Control>>>;

impl Control {
    async fn read(&self) -> Option<Vec<String>> {
        let result = self
            .proxy
            .call_future("ListModes", None, gio::DBusCallFlags::NONE, TIMEOUT)
            .await
            .ok()?;
        result.get::<(Vec<String>,)>().map(|(modes,)| modes)
    }

    fn render(&self, modes: Option<&[String]>, failed: bool) {
        let has = |name| modes.is_some_and(|modes| modes.iter().any(|mode| mode == name));
        (self.show)(&State { muted: modes.map(|_| has(MUTED)), do_not_disturb: has(DND), busy: self.busy.get(), failed });
    }

    /// One change at a time.
    fn change(self: &Rc<Self>, muted: bool) {
        if !self.busy.replace(true) {
            let control = self.clone();
            glib::spawn_future_local(async move { control.apply(muted).await });
        }
    }

    async fn apply(&self, muted: bool) {
        let Some(mut modes) = self.read().await else {
            self.busy.set(false);
            return self.render(None, true);
        };
        if muted {
            if !modes.iter().any(|mode| mode == MUTED) {
                modes.push(MUTED.into());
            }
        } else {
            modes.retain(|mode| mode != MUTED);
        }
        let result = self
            .proxy
            .call_future(
                "SetModes",
                Some(&(modes,).to_variant()),
                gio::DBusCallFlags::NONE,
                TIMEOUT,
            )
            .await;
        if result.is_ok() {
            save_muted(muted);
        }
        let modes = self.read().await;
        self.busy.set(false);
        self.render(modes.as_deref(), result.is_err());
    }
}

/// Follow the service for as long as the returned link is held.
fn link(show: Rc<dyn Fn(&State)>) -> Link {
    let link = Link::default();
    let held = Rc::downgrade(&link);
    glib::spawn_future_local(async move {
        let proxy = gio::DBusProxy::for_bus_future(
            gio::BusType::Session,
            gio::DBusProxyFlags::DO_NOT_AUTO_START
                | gio::DBusProxyFlags::GET_INVALIDATED_PROPERTIES,
            None,
            "org.freedesktop.Notifications",
            "/fr/emersion/Mako",
            "fr.emersion.Mako",
        )
        .await;
        let Some(link) = held.upgrade() else { return };
        let Ok(proxy) = proxy else {
            return show(&State { muted: None, do_not_disturb: false, busy: false, failed: false });
        };
        let control = Rc::new(Control { proxy, show, busy: Cell::default() });
        let changed = Rc::downgrade(&control);
        control
            .proxy
            .connect_local("g-properties-changed", false, move |values| {
                let view = changed.upgrade()?;
                let properties = values.get(1)?.get::<glib::Variant>().ok()?;
                if !view.busy.get()
                    && let Ok(Some(modes)) =
                        glib::VariantDict::new(Some(&properties)).lookup::<Vec<String>>("Modes")
                {
                    view.render(Some(&modes), false);
                }
                None
            });
        let _ = link.set(control.clone());
        drop(link);
        let modes = control.read().await;
        control.render(modes.as_deref(), false);
    });
    link
}

/// A bell for a header; `note` says in words when nothing pops up.
pub fn bell(note: &gtk::Label) -> gtk::Button {
    let button = gtk::Button::with_label("\u{F009A}");
    button.style_context().add_class("notif-icon-btn");
    button.set_sensitive(false);
    let muted = Rc::new(Cell::new(false));
    let (shown, text, state) = (button.downgrade(), note.downgrade(), muted.clone());
    let link = link(Rc::new(move |now: &State| {
        let (Some(button), Some(text)) = (shown.upgrade(), text.upgrade()) else { return };
        let on = now.muted == Some(true);
        state.set(on);
        button.set_sensitive(now.muted.is_some() && !now.busy);
        button.set_label(if on { "\u{F009B}" } else { "\u{F009A}" });
        ui::set_class(&button, "muted", on);
        let tip = match now.muted {
            _ if now.failed => "Couldn’t change notification mute",
            None => "Notification service unavailable",
            Some(true) => "Show banners and play sounds again",
            Some(false) => "Mute: no banners, no sounds",
        };
        button.set_tooltip_text(Some(tip));
        ui::accessible_name(&button, if on { "Unmute notifications" } else { "Mute notifications" });
        let words = if on { "Muted" } else if now.do_not_disturb { "Do Not Disturb" } else { "" };
        text.set_text(words);
        text.set_visible(!words.is_empty());
    }));
    button.connect_clicked(move |button| {
        if let Some(control) = link.get() {
            button.set_sensitive(false);
            control.change(!muted.get());
        }
    });
    button
}

pub fn row() -> gtk::Box {
    let row = ui::boxed(gtk::Orientation::Horizontal, 12, &["notification-mute"]);
    let texts = ui::boxed(gtk::Orientation::Vertical, 2, &[]);
    let title = ui::text(
        "Mute notifications",
        &["notification-mute-title"],
        0.0,
        None,
    );
    let detail = ui::text(
        "Loading notification settings…",
        &["notification-mute-detail", "secondary"],
        0.0,
        None,
    );
    texts.pack_start(&title, false, false, 0);
    texts.pack_start(&detail, false, false, 0);
    row.pack_start(&texts, true, true, 0);

    let toggle = gtk::Switch::new();
    toggle.set_valign(gtk::Align::Center);
    toggle.set_sensitive(false);
    ui::accessible_name(&toggle, "Mute notifications");
    row.pack_end(&toggle, false, false, 0);

    let syncing = Rc::new(Cell::new(false));
    let (shown, words, quiet) = (toggle.downgrade(), detail.downgrade(), syncing.clone());
    let link = link(Rc::new(move |now: &State| {
        let (Some(toggle), Some(detail)) = (shown.upgrade(), words.upgrade()) else { return };
        let muted = now.muted == Some(true);
        quiet.set(true);
        toggle.set_active(muted);
        toggle.set_state(muted);
        quiet.set(false);
        toggle.set_sensitive(now.muted.is_some() && !now.busy);
        detail.set_text(if now.failed {
            "Couldn’t change notification mute"
        } else if now.muted.is_none() {
            "Notification service unavailable"
        } else if !muted && now.do_not_disturb {
            "Do Not Disturb is active"
        } else {
            "Hide notification banners and mute their sounds"
        });
    }));
    toggle.connect_state_set(move |toggle, muted| {
        if syncing.get() {
            return glib::Propagation::Proceed;
        }
        if let Some(control) = link.get() {
            toggle.set_sensitive(false);
            control.change(muted);
        }
        glib::Propagation::Stop
    });
    row
}
