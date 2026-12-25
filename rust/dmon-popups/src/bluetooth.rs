//! Bluetooth devices over BlueZ's D-Bus API, updated by its signals.
use crate::host::{Handle, Popup};
use crate::motion;
use crate::ui::{self, boxed, label, message_row, row, separator};
use gtk::gdk::keys::constants as key;
use gtk::gio;
use gtk::glib::{self, ToVariant, Variant};
use gtk::prelude::*;
use gtk_layer_shell::KeyboardMode;
use std::cell::{Cell, RefCell};
use std::collections::{BTreeMap, HashMap};
use std::rc::Rc;
use std::time::Duration;

const BAR_HEIGHT: i32 = 48;
const GAP: i32 = 10;
const BLUEZ: &str = "org.bluez";
const ADAPTER: &str = "org.bluez.Adapter1";
const DEVICE: &str = "org.bluez.Device1";
const OBJECTS: &str = "org.freedesktop.DBus.ObjectManager";
const PROPERTIES: &str = "org.freedesktop.DBus.Properties";
const ICON_ON: &str = "\u{F00AF}";
const ICON_CONNECTED: &str = "\u{F00B1}";

type Props = HashMap<String, Variant>;

#[derive(Debug, PartialEq)]
struct Device {
    path: String,
    name: String,
    address: String,
    paired: bool,
    connected: bool,
}

/// Connected first, then paired, then by name.
fn sorted_devices(devices: &BTreeMap<String, Props>) -> Vec<Device> {
    let text = |p: &Props, k: &str| p.get(k).and_then(|v| v.str()).unwrap_or("").to_string();
    let flag = |p: &Props, k: &str| p.get(k).and_then(|v| v.get()).unwrap_or(false);
    let mut out: Vec<Device> = devices
        .iter()
        .map(|(path, p)| Device {
            path: path.clone(),
            name: ["Alias", "Name", "Address"]
                .iter()
                .map(|k| text(p, k))
                .find(|n| !n.is_empty())
                .unwrap_or_else(|| "Unknown device".into()),
            address: text(p, "Address"),
            paired: flag(p, "Paired"),
            connected: flag(p, "Connected"),
        })
        .collect();
    out.sort_by_key(|d| (!d.connected, !d.paired, d.name.to_lowercase()));
    out
}

#[derive(Clone)]
enum Action {
    Connect(String),
    Disconnect(String),
    Pair(String),
}

struct View {
    handle: Handle,
    bus: Option<gio::DBusConnection>,
    adapter: RefCell<Option<String>>,
    devices: RefCell<BTreeMap<String, Props>>,
    switch: gtk::Switch,
    switch_handler: RefCell<Option<glib::SignalHandlerId>>,
    list: gtk::ListBox,
    actions: RefCell<Vec<Option<Action>>>,
    scan_label: gtk::Label,
    scanning: Cell<bool>,
    error: RefCell<Option<String>>,
    refreshing: RefCell<Option<glib::SourceId>>,
}

impl View {
    // ---- BlueZ --------------------------------------------------------

    fn call(&self, path: &str, iface: &str, method: &str, args: Option<&Variant>) -> Result<Variant, glib::Error> {
        let bus = self.bus.as_ref().ok_or_else(|| glib::Error::new(gio::IOErrorEnum::NotConnected, "no system bus"))?;
        bus.call_sync(Some(BLUEZ), path, iface, method, args, None, gio::DBusCallFlags::NONE, 2_000, gio::Cancellable::NONE)
    }

    fn call_async(
        &self,
        path: &str,
        iface: &str,
        method: &str,
        args: Option<Variant>,
        done: impl FnOnce(Result<Variant, glib::Error>) + 'static,
    ) {
        if let Some(bus) = &self.bus {
            let flags = gio::DBusCallFlags::NONE;
            bus.call(Some(BLUEZ), path, iface, method, args.as_ref(), None, flags, 15_000, gio::Cancellable::NONE, done);
        }
    }

    fn load_objects(&self) {
        let Ok(reply) = self.call("/", OBJECTS, "GetManagedObjects", None) else { return };
        for object in reply.child_value(0).iter() {
            if let Some(path) = object.child_value(0).str() {
                self.add_object(path, &object.child_value(1));
            }
        }
    }

    fn add_object(&self, path: &str, interfaces: &Variant) {
        for entry in interfaces.iter() {
            match entry.child_value(0).str() {
                Some(ADAPTER) => {
                    self.adapter.replace(Some(path.to_string()));
                }
                Some(DEVICE) => {
                    let props = entry.child_value(1).get::<Props>().unwrap_or_default();
                    self.devices.borrow_mut().insert(path.to_string(), props);
                }
                _ => {}
            }
        }
    }

    fn on_signal(self: &Rc<Self>, path: &str, signal: &str, params: &Variant) {
        match signal {
            "InterfacesAdded" => {
                if let Some(object) = params.child_value(0).str() {
                    self.add_object(object, &params.child_value(1));
                }
            }
            "InterfacesRemoved" => {
                let gone: Vec<String> = params.child_value(1).get().unwrap_or_default();
                let object = params.child_value(0).str().unwrap_or("").to_string();
                if gone.iter().any(|i| i == DEVICE) {
                    self.devices.borrow_mut().remove(&object);
                }
                if gone.iter().any(|i| i == ADAPTER) && self.adapter.borrow().as_deref() == Some(&object) {
                    self.adapter.replace(None);
                }
            }
            _ => match params.child_value(0).str() {
                Some(DEVICE) => {
                    let mut devices = self.devices.borrow_mut();
                    let Some(props) = devices.get_mut(path) else { return };
                    props.extend(params.child_value(1).get::<Props>().unwrap_or_default());
                }
                Some(ADAPTER) if self.adapter.borrow().as_deref() == Some(path) => {}
                _ => return,
            },
        }
        self.queue_refresh();
    }

    fn enabled(&self) -> bool {
        let Some(adapter) = self.adapter.borrow().clone() else { return false };
        self.call(&adapter, PROPERTIES, "Get", Some(&(ADAPTER, "Powered").to_variant()))
            .ok()
            .and_then(|r| r.child_value(0).as_variant()?.get())
            .unwrap_or(false)
    }

    fn set_enabled(self: &Rc<Self>, on: bool) {
        let Some(adapter) = self.adapter.borrow().clone() else { return };
        let args = (ADAPTER, "Powered", on.to_variant()).to_variant();
        // not waited for: powering up can take seconds and this process serves every popup
        let view = self.clone();
        self.call_async(&adapter, PROPERTIES, "Set", Some(args), move |r| {
            if let Err(e) = r {
                view.fail(&e, "Couldn't change Bluetooth power: "); // e.g. blocked by rfkill
            }
        });
    }

    fn adapter_call(&self, method: &str) {
        if let Some(adapter) = self.adapter.borrow().clone() {
            self.call_async(&adapter, ADAPTER, method, None, |_| {});
        }
    }

    fn device_call(self: &Rc<Self>, path: &str, method: &str) {
        let view = self.clone();
        self.call_async(path, DEVICE, method, None, move |r| view.done(r));
    }

    fn done(self: &Rc<Self>, result: Result<Variant, glib::Error>) {
        if let Err(e) = result {
            self.fail(&e, "");
        }
    }

    fn fail(self: &Rc<Self>, error: &glib::Error, prefix: &str) {
        if self.handle.is_open() {
            self.error.replace(Some(format!("{prefix}{}", error.message())));
            self.refresh();
        }
    }

    fn activate(self: &Rc<Self>, index: i32) {
        let action = usize::try_from(index).ok().and_then(|i| self.actions.borrow().get(i).cloned().flatten());
        match action {
            Some(Action::Connect(path)) => self.device_call(&path, "Connect"),
            Some(Action::Disconnect(path)) => self.device_call(&path, "Disconnect"),
            Some(Action::Pair(path)) => {
                // no agent: fine for "just works" devices, a clean error for PIN ones
                let view = self.clone();
                let device = path.clone();
                self.call_async(&path, DEVICE, "Pair", None, move |r| match r {
                    Ok(_) => view.device_call(&device, "Connect"),
                    Err(_) => view.done(r),
                });
            }
            None => {}
        }
    }

    fn toggle_scan(self: &Rc<Self>) {
        let on = !self.scanning.get();
        self.adapter_call(if on { "StartDiscovery" } else { "StopDiscovery" });
        self.scanning.set(on);
        self.refresh();
    }

    // ---- content ------------------------------------------------------

    /// Scanning signals every RSSI change: rebuild at most twice a second, or
    /// rows would be replaced while being clicked.
    fn queue_refresh(self: &Rc<Self>) {
        if self.refreshing.borrow().is_some() {
            return;
        }
        let view = self.clone();
        let id = glib::timeout_add_local_once(Duration::from_millis(500), move || {
            view.refreshing.take();
            view.refresh();
        });
        self.refreshing.replace(Some(id));
    }

    fn add(&self, row: gtk::ListBoxRow, action: Option<Action>) {
        self.list.add(&row);
        self.actions.borrow_mut().push(action);
    }

    fn device_row(&self, d: &Device) -> gtk::ListBoxRow {
        let name = label(&d.name, if d.connected { &["ssid", "connected"] } else { &["ssid"] }, 0.0);
        name.set_hexpand(true);
        let icon = label(if d.connected { ICON_CONNECTED } else { ICON_ON }, &["secondary"], 0.0);
        let check = label("✓", &["check"], 0.0);
        let parts: &[&gtk::Label] = if d.connected { &[&check, &name, &icon] } else { &[&name, &icon] };
        let row = row(parts, "wifi-row");
        row.set_tooltip_text(Some(&d.address));
        row
    }

    fn refresh(self: &Rc<Self>) {
        for child in self.list.children() {
            self.list.remove(&child);
        }
        self.actions.borrow_mut().clear();
        let enabled = self.enabled();
        if let Some(handler) = self.switch_handler.borrow().as_ref() {
            self.switch.block_signal(handler);
            self.switch.set_active(enabled);
            self.switch.unblock_signal(handler);
        }
        if !enabled {
            self.scanning.set(false); // switching off ends the search
        }
        let scanning = self.scanning.get();
        self.scan_label.set_text(if scanning { "Scanning…" } else { "Scan for Devices" });

        if self.adapter.borrow().is_none() || !enabled {
            let missing = self.adapter.borrow().is_none();
            self.add(message_row(if missing { "No Bluetooth adapter found" } else { "Turn Bluetooth on to see devices" }), None);
            self.list.show_all();
            return;
        }
        if let Some(text) = self.error.take() {
            self.add(message_row(&text), None);
        }
        let (paired, other): (Vec<Device>, Vec<Device>) =
            sorted_devices(&self.devices.borrow()).into_iter().partition(|d| d.paired);
        if !paired.is_empty() {
            self.add(ui::section(if paired.len() > 1 { "Paired Devices" } else { "Paired Device" }), None);
            for d in &paired {
                let path = d.path.clone();
                let action = if d.connected { Action::Disconnect(path) } else { Action::Connect(path) };
                self.add(self.device_row(d), Some(action));
            }
            self.add(separator(), None);
        }
        self.add(ui::section("Other Devices"), None);
        for d in &other {
            let path = d.path.clone();
            let action = if d.connected { Action::Disconnect(path) } else { Action::Pair(path) };
            self.add(self.device_row(d), Some(action));
        }
        if other.is_empty() {
            self.add(message_row(if scanning { "Scanning for devices…" } else { "No other devices found" }), None);
        }
        self.list.show_all();
    }
}

pub fn build(handle: Handle) -> Popup {
    use gtk::Orientation::{Horizontal, Vertical};
    ui::close_wofi_prompt();
    let window = ui::overlay("wifi-popup", "bluetooth", KeyboardMode::OnDemand);
    window.style_context().add_class("wifi-popup");
    window.set_resizable(false);

    let root = boxed(Vertical, 0, &["wifi-popup-panel"]);
    root.set_halign(gtk::Align::End);
    root.set_valign(gtk::Align::Start);
    root.set_margin_end(GAP);
    root.set_size_request(320, -1);
    window.add(&root);

    let header = boxed(Horizontal, 0, &["wifi-header"]);
    let title = label("Bluetooth", &["title"], 0.0);
    title.set_hexpand(true);
    let switch = gtk::Switch::new();
    switch.set_valign(gtk::Align::Center);
    header.pack_start(&title, true, true, 0);
    header.pack_end(&switch, false, false, 0);
    root.pack_start(&header, false, false, 0);

    let scroller = gtk::ScrolledWindow::new(None::<&gtk::Adjustment>, None::<&gtk::Adjustment>);
    scroller.set_policy(gtk::PolicyType::Never, gtk::PolicyType::Automatic);
    scroller.set_max_content_height(560);
    scroller.set_propagate_natural_height(true);
    root.pack_start(&scroller, true, true, 0);
    let list = gtk::ListBox::new();
    list.set_selection_mode(gtk::SelectionMode::None);
    scroller.add(&list);

    // pinned below the scroller: reachable however long the list gets
    let footer = gtk::ListBox::new();
    footer.set_selection_mode(gtk::SelectionMode::None);
    footer.add(&separator());
    let scan_label = label("Scan for Devices", &[], 0.0);
    footer.add(&row(&[&scan_label], "wifi-settings-row"));
    root.pack_end(&footer, false, false, 0);

    let bus = gio::bus_get_sync(gio::BusType::System, gio::Cancellable::NONE).ok();
    if let Some(bus) = &bus {
        bus.set_exit_on_close(false); // this process outlives a bus restart
    }
    let view = Rc::new(View {
        handle,
        bus: bus.clone(),
        adapter: RefCell::default(),
        devices: RefCell::default(),
        switch: switch.clone(),
        switch_handler: RefCell::default(),
        list: list.clone(),
        actions: RefCell::default(),
        scan_label,
        scanning: Cell::new(false),
        error: RefCell::default(),
        refreshing: RefCell::default(),
    });
    let mut subscriptions = Vec::new();
    if let Some(bus) = &bus {
        for (iface, signal) in
            [(OBJECTS, "InterfacesAdded"), (OBJECTS, "InterfacesRemoved"), (PROPERTIES, "PropertiesChanged")]
        {
            let view = view.clone();
            subscriptions.push(bus.signal_subscribe(
                Some(BLUEZ), Some(iface), Some(signal), None, None, gio::DBusSignalFlags::NONE,
                move |_, _, path, _, signal, params| view.on_signal(path, signal, params),
            ));
        }
    }
    view.load_objects();

    let v = view.clone();
    let id = switch.connect_state_set(move |_, on| {
        v.set_enabled(on);
        glib::Propagation::Proceed
    });
    view.switch_handler.replace(Some(id));
    let v = view.clone();
    list.connect_row_activated(move |_, row| v.activate(row.index()));
    let v = view.clone();
    footer.connect_row_activated(move |_, _| v.toggle_scan());
    view.refresh();

    ui::close_on_outside_click(&window, &root, handle);
    window.connect_key_press_event(move |_, event| {
        if event.keyval() == key::Escape {
            ui::close_later(handle);
        }
        glib::Propagation::Proceed
    });

    let (shown, panel) = (window.clone(), root.clone());
    Popup {
        window,
        show: Box::new(move || motion::show_at_button(&shown, &panel, "bluetooth", BAR_HEIGHT, GAP)),
        cleanup: Box::new(move || {
            if let Some(id) = view.refreshing.take() {
                id.remove();
            }
            if view.scanning.get() {
                view.adapter_call("StopDiscovery");
            }
            if let Some(bus) = bus {
                subscriptions.into_iter().for_each(|id| bus.signal_unsubscribe(id));
            }
        }),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn devices_sort_connected_then_paired_then_by_name() {
        let device = |name: &str, paired: bool, connected: bool| -> Props {
            [("Alias", name.to_variant()), ("Paired", paired.to_variant()), ("Connected", connected.to_variant())]
                .map(|(k, v)| (k.to_string(), v))
                .into()
        };
        let devices = [
            ("/1", device("zed", false, false)), ("/2", device("Amp", false, false)),
            ("/3", device("Mouse", true, false)), ("/4", device("Phones", true, true)), ("/5", Props::new()),
        ]
        .map(|(k, v)| (k.to_string(), v))
        .into();
        let names: Vec<String> = sorted_devices(&devices).into_iter().map(|d| d.name).collect();
        assert_eq!(names, ["Phones", "Mouse", "Amp", "Unknown device", "zed"]);
    }
}
