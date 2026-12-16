//! The same manual mute control in Notification Center and Hub Settings.
use crate::ui;
use gtk::gio::{self, prelude::*};
use gtk::glib;
use gtk::prelude::*;
use std::cell::Cell;
use std::rc::Rc;

const MUTED: &str = "dmon-notifications-muted";
const DND: &str = "do-not-disturb";
const TIMEOUT: i32 = 2000;

struct Control {
    proxy: gio::DBusProxy,
    toggle: glib::WeakRef<gtk::Switch>,
    detail: glib::WeakRef<gtk::Label>,
    syncing: Cell<bool>,
    busy: Cell<bool>,
}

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
        let (Some(toggle), Some(detail)) = (self.toggle.upgrade(), self.detail.upgrade()) else {
            return;
        };
        let has = |name| modes.is_some_and(|modes| modes.iter().any(|mode| mode == name));
        let muted = has(MUTED);
        self.syncing.set(true);
        toggle.set_active(muted);
        toggle.set_state(muted);
        self.syncing.set(false);
        toggle.set_sensitive(modes.is_some() && !self.busy.get());
        let message = if failed {
            "Couldn’t change notification mute"
        } else if modes.is_none() {
            "Notification service unavailable"
        } else if !muted && has(DND) {
            "Do Not Disturb is active"
        } else {
            "Hide notification banners and mute their sounds"
        };
        detail.set_text(message);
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
        let modes = self.read().await;
        self.busy.set(false);
        self.render(modes.as_deref(), result.is_err());
    }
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

    let (toggle, detail) = (toggle.downgrade(), detail.downgrade());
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
        let Ok(proxy) = proxy else {
            if let Some(detail) = detail.upgrade() {
                detail.set_text("Notification service unavailable");
            }
            return;
        };
        let Some(widget) = toggle.upgrade() else {
            return;
        };
        let control = Rc::new(Control {
            proxy,
            toggle,
            detail,
            syncing: Cell::default(),
            busy: Cell::default(),
        });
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
        let clicked = control.clone();
        widget.connect_state_set(move |toggle, muted| {
            if clicked.syncing.get() {
                return glib::Propagation::Proceed;
            }
            if !clicked.busy.replace(true) {
                toggle.set_sensitive(false);
                let view = clicked.clone();
                glib::spawn_future_local(async move { view.apply(muted).await });
            }
            glib::Propagation::Stop
        });
        let modes = control.read().await;
        control.render(modes.as_deref(), false);
    });
    row
}
