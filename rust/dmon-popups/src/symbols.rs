//! Dmon's outline symbols, rendered in the theme's colours.
use gtk::cairo::Surface;
use gtk::gdk::{self, prelude::*};
use gtk::gdk_pixbuf::{PixbufLoader, prelude::PixbufLoaderExt};
use std::cell::RefCell;
use std::collections::{BTreeMap, HashMap};

type Key = (String, i32, String, i32);

thread_local!(static CACHE: RefCell<HashMap<Key, Surface>> = RefCell::default());

pub fn exists(name: &str) -> bool {
    volume_svg(name, "#000").is_some() || SYMBOLS.iter().any(|s| s.0 == name)
}

pub(crate) fn volume_svg(name: &str, color: &str) -> Option<String> {
    let speaker = "M2 6.15c-.41 0-.75.34-.75.75v2.2c0 .41.34.75.75.75h1.85l2.75 2.4c.44.38 1.05.07 1.05-.5V4.25c0-.57-.61-.88-1.05-.5L3.85 6.15z";
    let body = match name {
        "audio-volume-high-symbolic" => format!(
            "<path fill=\"{color}\" d=\"{speaker}\"/>\
             <g fill=\"none\" stroke=\"{color}\" stroke-width=\"1.45\" stroke-linecap=\"round\">\
             <path d=\"M9.75 5.6a3.35 3.35 0 0 1 0 4.8\"/>\
             <path d=\"M12.1 3.75a6.05 6.05 0 0 1 0 8.5\"/></g>"
        ),
        "audio-volume-medium-symbolic" => format!(
            "<path fill=\"{color}\" d=\"{speaker}\"/>\
             <g fill=\"none\" stroke=\"{color}\" stroke-width=\"1.45\" stroke-linecap=\"round\">\
             <path d=\"M9.75 5.6a3.35 3.35 0 0 1 0 4.8\"/>\
             <path d=\"M12.1 3.75a6.05 6.05 0 0 1 0 8.5\" opacity=\"0.26\"/></g>"
        ),
        "audio-volume-low-symbolic" => format!(
            "<path fill=\"{color}\" d=\"{speaker}\"/>\
             <g fill=\"none\" stroke=\"{color}\" stroke-width=\"1.45\" stroke-linecap=\"round\">\
             <path d=\"M9.75 5.6a3.35 3.35 0 0 1 0 4.8\" opacity=\"0.26\"/>\
             <path d=\"M12.1 3.75a6.05 6.05 0 0 1 0 8.5\" opacity=\"0.26\"/></g>"
        ),
        "audio-volume-muted-symbolic" => format!(
            "<path fill=\"{color}\" opacity=\"0.46\" d=\"{speaker}\"/>\
             <path fill=\"none\" stroke=\"{color}\" stroke-width=\"1.5\" stroke-linecap=\"round\" \
             d=\"M10.4 6.1l3.8 3.8m0-3.8-3.8 3.8\"/>"
        ),
        _ => return None,
    };
    Some(format!("<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"16\" height=\"16\" viewBox=\"0 0 16 16\">{body}</svg>"))
}

fn render(name: &str, size: i32, color: &str, scale: i32) -> Option<Surface> {
    if let Some(svg) = volume_svg(name, color) {
        return svg_surface(&svg, size, scale);
    }
    let path = SYMBOLS.iter().find(|s| s.0 == name)?.1;
    let fill = if name == "starred-symbolic" { color } else { "none" };
    let svg = format!(
        "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"24\" height=\"24\" viewBox=\"0 0 24 24\">\
         <path d=\"{path}\" fill=\"{fill}\" stroke=\"{color}\" stroke-width=\"1.75\" \
         stroke-linecap=\"round\" stroke-linejoin=\"round\"/></svg>"
    );
    svg_surface(&svg, size, scale)
}

pub fn svg_surface(svg: &str, size: i32, scale: i32) -> Option<Surface> {
    let loader = PixbufLoader::with_type("svg").ok()?;
    loader.set_size(size * scale, size * scale);
    let written = loader.write(svg.as_bytes());
    loader.close().ok()?;
    written.ok()?;
    loader.pixbuf()?.create_surface(scale, None::<&gdk::Window>)
}

pub fn surface(name: &str, size: i32, colors: &BTreeMap<String, String>, tone: &str, scale: i32) -> Option<Surface> {
    let token = match tone {
        "lime" => "accent",
        "amber" => "warning",
        "blue" => "info",
        "violet" => "magenta",
        "mint" => "success",
        "danger" => "error",
        "on_accent" => tone,
        "fg" => "icon_main",
        _ => "icon_quiet",
    };
    let color = crate::theme::color(colors, token).map_or("#A4ADB8", String::as_str);
    let key = (name.to_string(), size, color.to_string(), scale);
    if let Some(found) = CACHE.with(|c| c.borrow().get(&key).cloned()) {
        return Some(found);
    }
    let made = render(name, size, color, scale)?;
    CACHE.with(|c| {
        let mut c = c.borrow_mut();
        if c.len() > 192 {
            c.clear(); // a theme change leaves the old colours behind
        }
        c.insert(key, made.clone());
    });
    Some(made)
}

pub fn image(name: &str, size: i32, colors: &BTreeMap<String, String>, tone: &str, scale: i32) -> gtk::Image {
    gtk::Image::from_surface(surface(name, size, colors, tone, scale).as_ref())
}

#[rustfmt::skip]
const SYMBOLS: &[(&str, &str)] = &[
    ("utilities-terminal-symbolic", "M5 3h14a2 2 0 0 1 2 2v14a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2V5a2 2 0 0 1 2-2Z M7 8l4 4-4 4 M13 16h4"),
    ("folder-symbolic", "M3 6a2 2 0 0 1 2-2h4l2 3h8a2 2 0 0 1 2 2v9a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2Z M3 10h18"),
    ("web-browser-symbolic", "M12 22a10 10 0 1 0 0-20 10 10 0 0 0 0 20Z M2 12h20 M12 2c6 6 6 14 0 20-6-6-6-14 0-20Z"),
    ("preferences-system-symbolic", "M12.22 2h-.44a2 2 0 0 0-2 2v.18a2 2 0 0 1-1 1.73l-.43.25a2 2 0 0 1-2 0l-.15-.08a2 2 0 0 0-2.73.73l-.22.38a2 2 0 0 0 .73 2.73l.15.1a2 2 0 0 1 1 1.72v.51a2 2 0 0 1-1 1.74l-.15.09a2 2 0 0 0-.73 2.73l.22.38a2 2 0 0 0 2.73.73l.15-.08a2 2 0 0 1 2 0l.43.25a2 2 0 0 1 1 1.73V20a2 2 0 0 0 2 2h.44a2 2 0 0 0 2-2v-.18a2 2 0 0 1 1-1.73l.43-.25a2 2 0 0 1 2 0l.15.08a2 2 0 0 0 2.73-.73l.22-.39a2 2 0 0 0-.73-2.73l-.15-.08a2 2 0 0 1-1-1.74v-.5a2 2 0 0 1 1-1.74l.15-.09a2 2 0 0 0 .73-2.73l-.22-.38a2 2 0 0 0-2.73-.73l-.15.08a2 2 0 0 1-2 0l-.43-.25a2 2 0 0 1-1-1.73V4a2 2 0 0 0-2-2Z M12 15a3 3 0 1 0 0-6 3 3 0 0 0 0 6Z"),
    ("applications-graphics-symbolic", "M12 3a9 9 0 1 0 0 18h1a1.8 1.8 0 0 0 1.3-3.1 2.1 2.1 0 0 1 1.5-3.6H18a3 3 0 0 0 3-3c0-4.5-4-8.3-9-8.3Z M7.5 10h.01 M10 6.9h.01 M14.2 6.6h.01 M17.5 9.2h.01"),
    ("utilities-system-monitor-symbolic", "M5 3h14a2 2 0 0 1 2 2v14a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2V5a2 2 0 0 1 2-2Z M5 13h3l3-5 3 8 2-3h3"),
    ("accessories-calculator-symbolic", "M7 2h10a2 2 0 0 1 2 2v16a2 2 0 0 1-2 2H7a2 2 0 0 1-2-2V4a2 2 0 0 1 2-2Z M8 6h8v3H8Z M8 13h1m6 0h1m-8 4h1m6 0h1"),
    ("preferences-desktop-symbolic", "M4 6h16 M4 12h16 M4 18h16 M8 4v4 M15 10v4 M10 16v4"),
    ("camera-photo-symbolic", "M5.5 7.5 C7.2 7.5 7.7 7.1 8.3 5.9 C8.8 4.9 9.4 4.5 10.6 4.5 H13.4 C14.6 4.5 15.2 4.9 15.7 5.9 C16.3 7.1 16.8 7.5 18.5 7.5 C20.3 7.5 21.5 8.7 21.5 10.5 V16.5 C21.5 18.6 20.1 20 18 20 H6 C3.9 20 2.5 18.6 2.5 16.5 V10.5 C2.5 8.7 3.7 7.5 5.5 7.5 Z M5 5.4c.6-.3 1.3-.3 1.9 0 M12 17.75a4 4 0 1 0 0-8 4 4 0 0 0 0 8Z M12 15.1a1.35 1.35 0 1 0 0-2.7 1.35 1.35 0 0 0 0 2.7Z M18 10.6h.01"),
    ("image-x-generic-symbolic", "M5 3h14a2 2 0 0 1 2 2v14a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2V5a2 2 0 0 1 2-2Z M4 16l5-5 4 4 3-3 4 4 M15.5 8h.01"),
    ("input-keyboard-symbolic", "M4 6h16a2 2 0 0 1 2 2v8a2 2 0 0 1-2 2H4a2 2 0 0 1-2-2V8a2 2 0 0 1 2-2Z M6 10h.01 M10 10h.01 M14 10h.01 M18 10h.01 M7 14h10"),
    ("dialog-information-symbolic", "M12 22a10 10 0 1 0 0-20 10 10 0 0 0 0 20Z M12 10.5v6 M12 7.5h.01"),
    ("display-brightness-symbolic", "M17 12a5 5 0 1 1-10 0 5 5 0 0 1 10 0Z M12 2v2m0 16v2M2 12h2m16 0h2M5 5l1.5 1.5m11 11L19 19m0-14-1.5 1.5m-11 11L5 19"),
    ("dialog-warning-symbolic", "M10.3 4.6a2 2 0 0 1 3.4 0l8 13.4a2 2 0 0 1-1.7 3H4a2 2 0 0 1-1.7-3Z M12 9v4.5 M12 17h.01"),
    ("computer-symbolic", "M9 3v2 M15 3v2 M9 19v2 M15 19v2 M3 9h2 M3 15h2 M19 9h2 M19 15h2 M7 5h10a2 2 0 0 1 2 2v10a2 2 0 0 1-2 2H7a2 2 0 0 1-2-2V7a2 2 0 0 1 2-2Z M9 9h6v6H9Z"),
    ("system-lock-screen-symbolic", "M7 11V8a5 5 0 0 1 10 0v3 M6 11h12a2 2 0 0 1 2 2v6a2 2 0 0 1-2 2H6a2 2 0 0 1-2-2v-6a2 2 0 0 1 2-2Z M12 15v2"),
    ("weather-clear-night-symbolic", "M21 13.2A9 9 0 1 1 10.8 3a8 8 0 0 0 10.2 10.2Z"),
    ("system-log-out-symbolic", "M14 4H6a2 2 0 0 0-2 2v12a2 2 0 0 0 2 2h8 M10 12h11 M17 8l4 4-4 4"),
    ("system-reboot-symbolic", "M20 6v5h-5 M20 11a8 8 0 1 0-1.8 6.6"),
    ("system-shutdown-symbolic", "M12 2v10 M17.7 5.8a8 8 0 1 1-11.4 0"),
    ("view-grid-symbolic", "M4 4h6v6H4Z M14 4h6v6h-6Z M4 14h6v6H4Z M14 14h6v6h-6Z"),
    ("window-close-symbolic", "M6 6l12 12 M18 6 6 18"),
    ("go-next-symbolic", "M9 5l7 7-7 7"),
    ("go-previous-symbolic", "M15 5l-7 7 7 7"),
    ("go-up-symbolic", "M5 15l7-7 7 7"),
    ("go-down-symbolic", "M5 9l7 7 7-7"),
    ("list-remove-symbolic", "M5 12h14"),
    ("object-select-symbolic", "M4 12l5 5L20 6"),
    ("non-starred-symbolic", "M12 3l2.7 5.8 6.3.8-4.6 4.5 1.1 6.2-5.5-3-5.5 3 1.1-6.2L3 9.6l6.3-.8Z"),
    ("dmon-super", "M15 6v12a3 3 0 1 0 3-3H6a3 3 0 1 0 3 3V6a3 3 0 1 0-3 3h12a3 3 0 1 0-3-3Z"),
    ("dmon-pin", "M9 4h6l-1 6 3 3v2H7v-2l3-3Z M12 15v6"),
    ("dmon-clock", "M12 21a9 9 0 1 0 0-18 9 9 0 0 0 0 18Z M12 7v5l3 2"),
    ("dmon-layers", "M12 3l9 5-9 5-9-5Z M3 13l9 5 9-5"),
    ("dmon-screen", "M4 4h16a1 1 0 0 1 1 1v11a1 1 0 0 1-1 1H4a1 1 0 0 1-1-1V5a1 1 0 0 1 1-1Z M8 21h8 M12 17v4"),
    ("dmon-edit", "M4 20l1-4L16 5l3 3L8 19Z M14 7l3 3"),
    ("dmon-plus", "M12 5v14 M5 12h14"),
    ("dmon-ram", "M3 7h18v9H3Z M7 10v3 M12 10v3 M17 10v3 M6 16v3 M18 16v3"),
    ("dmon-disk", "M5 4h14l2 9v6a1 1 0 0 1-1 1H4a1 1 0 0 1-1-1v-6Z M3 13h18 M7 17h.01"),
    ("dmon-video", "M3 7h12v10H3Z M15 10l6-3v10l-6-3"),
    ("dmon-circle", "M12 21a9 9 0 1 0 0-18 9 9 0 0 0 0 18Z"),
    ("dmon-check", "M12 21a9 9 0 1 0 0-18 9 9 0 0 0 0 18Z M8 12l3 3 5-6"),
    ("dmon-mail", "M3 6h18v12H3Z M3 7l9 6 9-6"),
    ("dmon-play", "M4 6a2 2 0 0 1 2-2h12a2 2 0 0 1 2 2v12a2 2 0 0 1-2 2H6a2 2 0 0 1-2-2Z M10 9l5 3-5 3Z"),
    ("dmon-drive", "M8 3h8l6 11-4 7H6l-4-7Z M8 3l6 11H2 M16 3l-6 11 M22 14H10"),
    ("dmon-person", "M12 12a4 4 0 1 0 0-8 4 4 0 0 0 0 8Z M4 21a8 8 0 0 1 16 0"),
    ("dmon-bell", "M6 16V11a6 6 0 0 1 12 0v5l2 2H4Z M10 21h4"),
    ("dmon-moon", "M21 13.2A9 9 0 1 1 10.8 3a7 7 0 0 0 10.2 10.2Z"),
    ("dmon-file", "M6 3h8l4 4v14H6Z M14 3v5h4 M9 12h6 M9 16h6"),
    ("starred-symbolic", "M12 3l2.7 5.8 6.3.8-4.6 4.5 1.1 6.2-5.5-3-5.5 3 1.1-6.2L3 9.6l6.3-.8Z"),
    ("dmon-prompt", "M5 6l6 6-6 6 M13 18h6"),
    ("dmon-clipboard", "M9 4H7a2 2 0 0 0-2 2v13a2 2 0 0 0 2 2h10a2 2 0 0 0 2-2V6a2 2 0 0 0-2-2h-2 M9 3h6v3H9Z M9 11h6 M9 15h6"),
    ("dmon-camera", "M5.5 7.5 C7.2 7.5 7.7 7.1 8.3 5.9 C8.8 4.9 9.4 4.5 10.6 4.5 H13.4 C14.6 4.5 15.2 4.9 15.7 5.9 C16.3 7.1 16.8 7.5 18.5 7.5 C20.3 7.5 21.5 8.7 21.5 10.5 V16.5 C21.5 18.6 20.1 20 18 20 H6 C3.9 20 2.5 18.6 2.5 16.5 V10.5 C2.5 8.7 3.7 7.5 5.5 7.5 Z M5 5.4c.6-.3 1.3-.3 1.9 0 M12 17.75a4 4 0 1 0 0-8 4 4 0 0 0 0 8Z M12 15.1a1.35 1.35 0 1 0 0-2.7 1.35 1.35 0 0 0 0 2.7Z M18 10.6h.01"),
    ("dmon-search", "M11 18a7 7 0 1 0 0-14 7 7 0 0 0 0 14Z M20 20l-4-4"),
];
