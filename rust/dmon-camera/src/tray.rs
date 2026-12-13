//! The "recording" status icon in the desktop's tray (StatusNotifierItem).
use gtk::gio;
use gtk::prelude::*;

const INTERFACE: &str = r#"<node><interface name="org.kde.StatusNotifierItem">
<property name="Category" type="s" access="read"/><property name="Id" type="s" access="read"/>
<property name="Title" type="s" access="read"/><property name="Status" type="s" access="read"/>
<property name="IconName" type="s" access="read"/><property name="ItemIsMenu" type="b" access="read"/>
<property name="ToolTip" type="(sa(iiay)ss)" access="read"/>
<method name="Activate"><arg name="x" type="i" direction="in"/><arg name="y" type="i" direction="in"/></method>
</interface></node>"#;

const PATH: &str = "/StatusNotifierItem";

/// The icon stays while this value lives.
pub struct Tray {
    bus: gio::DBusConnection,
    registration: Option<gio::RegistrationId>,
    name: Option<gio::OwnerId>,
}

impl Tray {
    pub fn show(window: &gtk::Window, tooltip: &str) -> Option<Tray> {
        let bus = gio::bus_get_sync(gio::BusType::Session, gio::Cancellable::NONE).ok()?;
        let interface = gio::DBusNodeInfo::for_xml(INTERFACE).ok()?.lookup_interface("org.kde.StatusNotifierItem")?;
        let window = window.clone();
        // the callbacks run on this thread, which owns the window
        let (clicked, clicks) = glib::MainContext::channel::<()>(glib::Priority::DEFAULT);
        clicks.attach(None, move |()| {
            window.deiconify();
            window.present();
            glib::ControlFlow::Continue
        });
        let clicked = std::sync::Mutex::new(clicked);
        let tip = tooltip.to_string();
        let registration = bus
            .register_object(
                PATH,
                &interface,
                move |_, _, _, _, method, _, invocation| {
                    if method == "Activate"
                        && let Ok(clicked) = clicked.lock()
                    {
                        let _ = clicked.send(());
                    }
                    invocation.return_value(None);
                },
                move |_, _, _, _, property| match property {
                    "Category" => "ApplicationStatus".to_variant(),
                    "Id" => "org.dmon.Camera".to_variant(),
                    "Title" => "Dmon Camera".to_variant(),
                    "Status" => "Active".to_variant(),
                    "IconName" => "media-record".to_variant(),
                    "ToolTip" => ("", Vec::<(i32, i32, Vec<u8>)>::new(), tip.as_str(), "").to_variant(),
                    _ => false.to_variant(),
                },
                |_, _, _, _, _, _| false,
            )
            .ok()?;
        let own = format!("org.kde.StatusNotifierItem-{}-1", std::process::id());
        let service = own.clone();
        let name = gio::bus_own_name_on_connection(
            &bus,
            &own,
            gio::BusNameOwnerFlags::NONE,
            move |bus, _| {
                bus.call(
                    Some("org.kde.StatusNotifierWatcher"),
                    "/StatusNotifierWatcher",
                    "org.kde.StatusNotifierWatcher",
                    "RegisterStatusNotifierItem",
                    Some(&(service.as_str(),).to_variant()),
                    None,
                    gio::DBusCallFlags::NONE,
                    2000,
                    gio::Cancellable::NONE,
                    |_| {},
                );
            },
            |_, _| {},
        );
        Some(Tray { bus, registration: Some(registration), name: Some(name) })
    }
}

impl Drop for Tray {
    fn drop(&mut self) {
        if let Some(name) = self.name.take() {
            gio::bus_unown_name(name);
        }
        if let Some(registration) = self.registration.take() {
            let _ = self.bus.unregister_object(registration);
        }
    }
}
