//! Right-click menus and keyboard shortcuts.
use super::*;
use crate::widgets::{Choice, Menu};
use gtk::gdk::ModifierType;
use preferences::DEFAULT_KEYS;

/// "ctrl+," and friends in one spelling, so stored and typed keys compare equal.
pub fn normalize(text: &str) -> String {
    let text = text.trim();
    let (body, plus) = match text.strip_suffix('+') {
        Some(body) if body.is_empty() || body.ends_with('+') => (body, true),
        _ => (text, false),
    };
    let mut modifiers = [false; 4];
    let mut key = if plus { "+".to_string() } else { String::new() };
    for part in body.split('+').map(str::trim).filter(|p| !p.is_empty()) {
        match part.to_lowercase().as_str() {
            "ctrl" | "control" => modifiers[0] = true,
            "shift" => modifiers[1] = true,
            "alt" => modifiers[2] = true,
            "meta" | "super" => modifiers[3] = true,
            lower => {
                key = match lower {
                    "esc" => "Esc".into(),
                    "enter" => "Return".into(),
                    "delete" => "Del".into(),
                    _ => {
                        let mut chars = lower.chars();
                        chars.next().map(|c| c.to_uppercase().collect::<String>() + chars.as_str()).unwrap_or_default()
                    }
                }
            }
        }
    }
    if key.is_empty() {
        return String::new();
    }
    let mut out = String::new();
    for (on, name) in modifiers.into_iter().zip(["Ctrl", "Shift", "Alt", "Meta"]) {
        if on {
            out += name;
            out.push('+');
        }
    }
    out + &key
}

/// The same spelling for a key the user pressed.
fn pressed(event: &gtk::gdk::EventKey) -> String {
    use gtk::gdk::keys::constants as key;
    let value = event.keyval();
    let name = match value {
        key::space => "Space".to_string(),
        key::Escape => "Esc".to_string(),
        key::Return | key::KP_Enter => "Return".to_string(),
        key::Delete => "Del".to_string(),
        _ => match value.to_unicode().filter(|c| !c.is_control()) {
            Some(c) => c.to_uppercase().collect(),
            None => value.name().map(|n| n.to_string()).unwrap_or_default(),
        },
    };
    let state = event.state();
    let mut text = String::new();
    for (mask, modifier) in [
        (ModifierType::CONTROL_MASK, "Ctrl+"),
        (ModifierType::SHIFT_MASK, "Shift+"),
        (ModifierType::MOD1_MASK, "Alt+"),
        (ModifierType::SUPER_MASK, "Meta+"),
    ] {
        if state.contains(mask) {
            text += modifier;
        }
    }
    normalize(&(text + &name))
}

/// A combo box offered as a submenu, so menus and the inspector share one state.
fn choices(menu: &Menu, title: &str, icon: &'static str, source: &Choice) {
    let items = source.items();
    if items.is_empty() {
        return;
    }
    let sub = menu.submenu(Some(icon), title);
    for (i, item) in items.into_iter().enumerate() {
        let target = source.clone();
        let chosen = i == source.index();
        sub.item(chosen.then_some("check"), &item, "", source.widget.is_sensitive(), move || target.set_index(i));
    }
}

fn right_click(widget: &impl IsA<gtk::Widget>, show: impl Fn() + 'static) {
    widget.add_events(gtk::gdk::EventMask::BUTTON_PRESS_MASK);
    widget.connect_button_press_event(move |_, event| {
        if event.button() != 3 {
            return glib::Propagation::Proceed;
        }
        show();
        glib::Propagation::Stop
    });
}

impl App {
    fn toggle_entry(&self, menu: &Menu, title: &str, model: &gtk::ToggleButton) {
        let target = model.clone();
        menu.check(title, model.is_active(), true, move |on| target.set_active(on));
    }

    pub fn stage_menu(self: &Rc<Self>) {
        let menu = Menu::new();
        let current = self.current.get();
        let s = &self.studio;
        if current != BARCODE && self.ui.shutter.button.is_sensitive() {
            let title = self.ui.shutter.button.tooltip_text().unwrap_or_default();
            let a = self.clone();
            menu.item(Some(if current == VIDEO { "camera-video" } else { "camera-photo" }), &title, "", true, move || a.capture());
        }
        let a = self.clone();
        if self.wanted.get() || self.camera.borrow().active() {
            menu.item(Some("stop"), "Stop camera", "", !self.camera.borrow().video_busy(), move || a.toggle_camera());
        } else {
            menu.item(Some("camera-photo"), "Enable Camera", "", self.ui.start.is_sensitive(), move || a.toggle_camera());
        }
        menu.separator();
        if current == PHOTO || current == PORTRAIT {
            choices(&menu, "Timer", "timer", &s.timer);
            choices(&menu, "Aspect ratio", "aspect", &s.aspect);
        }
        choices(&menu, "Resolution", "resolution", &s.formats);
        if current == VIDEO {
            choices(&menu, "Frame rate", "camera-video", &s.rates);
        }
        choices(&menu, "Rotate preview", "rotate", &s.rotation);
        menu.separator();
        self.toggle_entry(&menu, "Composition grid", &s.grid.button);
        self.toggle_entry(&menu, "Mirror preview", &s.mirror.button);
        self.toggle_entry(&menu, "Fill the frame", &s.fill.button);
        self.toggle_entry(&menu, "Framing guides", &s.framing.button);
        self.toggle_entry(&menu, "Luminance histogram", &s.histogram.button);
        menu.separator();
        if current == PHOTO || current == PORTRAIT {
            let a = self.clone();
            menu.item(Some("reset"), "Reset adjustments", "", true, move || a.reset_adjustments());
        }
        let (a, open) = (self.clone(), self.studio_open.get());
        menu.item(Some("settings"), if open { "Hide studio" } else { "Show studio" }, "", true, move || a.choose_studio(!open));
        let a = self.clone();
        let title = if self.fullscreen.get() { "Leave fullscreen" } else { "Fullscreen" };
        menu.item(Some("fullscreen"), title, "F11", true, move || a.toggle_fullscreen());
        menu.popup();
    }

    fn shutter_menu(self: &Rc<Self>) {
        if !matches!(self.current.get(), PHOTO | PORTRAIT) {
            return;
        }
        let menu = Menu::new();
        choices(&menu, "Timer", "timer", &self.studio.timer);
        let bursts = menu.submenu(Some("camera-photo"), "Burst");
        for count in [1, 3, 5, 10] {
            let burst = self.studio.burst.clone();
            let title = if count == 1 { "Single shot".to_string() } else { format!("{count} photos") };
            bursts.item((burst.value() == count).then_some("check"), &title, "", true, move || burst.set(count));
        }
        menu.popup();
    }

    fn pages_menu(self: &Rc<Self>) {
        let menu = Menu::new();
        let row = self.page_row();
        let count = self.pages_scanned.borrow().len();
        let a = self.clone();
        menu.item(Some("up"), "Move up", "", row.is_some_and(|r| r > 0), move || a.move_page(-1));
        let a = self.clone();
        menu.item(Some("down"), "Move down", "", row.is_some_and(|r| r + 1 < count), move || a.move_page(1));
        menu.separator();
        let a = self.clone();
        menu.item(Some("open"), "Export page…", "", row.is_some(), move || a.export_pages(false));
        let a = self.clone();
        menu.item(Some("scanner"), "Export all as PDF…", "", count > 0, move || a.export_pages(true));
        if crate::system::which("tesseract").is_some() {
            let a = self.clone();
            menu.item(Some("barcode"), "Recognize text", "", row.is_some(), move || a.recognize_page());
        }
        menu.separator();
        let a = self.clone();
        menu.item(Some("trash"), "Remove page", "Del", row.is_some(), move || a.remove_page());
        menu.popup();
    }

    fn history_menu(self: &Rc<Self>) {
        let menu = Menu::new();
        let selected = self.selected_code().map(|c| c.0);
        let a = self.clone();
        menu.item(Some("copy"), "Copy result", "Ctrl+C", selected.is_some(), move || a.copy_result());
        let a = self.clone();
        menu.item(Some("open"), "Open link…", "", self.selected_link().is_some(), move || a.open_link());
        menu.separator();
        let a = self.clone();
        menu.item(Some("close"), "Remove from history", "", selected.is_some(), move || {
            if let Some(row) = selected {
                a.codes.borrow_mut().remove(row);
                a.fill_history(None);
            }
        });
        let a = self.clone();
        menu.item(Some("trash"), "Clear history", "", !self.codes.borrow().is_empty(), move || {
            a.codes.borrow_mut().clear();
            a.fill_history(None);
        });
        menu.popup();
    }

    pub fn assign_shortcut(self: &Rc<Self>, index: usize) {
        let entry = &self.prefs_ui.shortcuts[index];
        let key = format!("key/{index}");
        let sequence = normalize(&entry.text());
        let taken = !sequence.is_empty()
            && self.prefs_ui.shortcuts.iter().enumerate().any(|(i, e)| i != index && normalize(&e.text()) == sequence);
        if taken {
            self.status("That shortcut is already assigned.", true);
            entry.set_text(&self.prefs.text(&key, DEFAULT_KEYS[index]));
            return;
        }
        if entry.text() != sequence {
            entry.set_text(&sequence);
        }
        self.prefs.set(&key, &sequence);
        self.shortcut_hints();
    }

    fn shortcut_hints(&self) {
        for (item, title, index) in [(PHOTO, "Photo", 2), (VIDEO, "Video", 3), (DOCUMENT, "Documents", 4), (MEDIA, "Gallery", 5), (SETTINGS, "Settings", 8)] {
            let key = self.prefs_ui.shortcuts[index].text();
            let tip = if key.is_empty() { title.to_string() } else { format!("{title}  ({key})") };
            self.ui.nav[item].button.set_tooltip_text(Some(&tip));
        }
    }

    fn key(self: &Rc<Self>, event: &gtk::gdk::EventKey) -> glib::Propagation {
        let sequence = pressed(event);
        if sequence == "Esc" {
            let current = self.current.get();
            if current >= MEDIA {
                self.set_mode(self.last_camera_mode.get());
            } else if self.fullscreen.get() {
                self.toggle_fullscreen();
            } else if self.timer.borrow().is_some() {
                self.capture();
            } else if self.studio_open.get() {
                self.choose_studio(false);
            } else {
                return glib::Propagation::Proceed;
            }
            return glib::Propagation::Stop;
        }
        let found = self.prefs_ui.shortcuts.iter().position(|e| {
            let key = normalize(&e.text());
            !key.is_empty() && key == sequence
        });
        let Some(index) = found else { return glib::Propagation::Proceed };
        // plain keys belong to whatever is being typed into
        let typing = self.ui.window.focused_widget().is_some_and(|w| w.is::<gtk::Entry>());
        if typing && !sequence.contains('+') {
            return glib::Propagation::Proceed;
        }
        let current = self.current.get();
        match index {
            0 if current != VIDEO && current <= DOCUMENT => self.capture(),
            1 if current == VIDEO => self.capture(),
            2 => self.set_mode(PHOTO),
            3 => self.set_mode(VIDEO),
            4 => self.set_mode(DOCUMENT),
            5 => self.set_mode(MEDIA),
            6 if current == VIDEO => self.studio.mute.button.set_active(!self.studio.mute.button.is_active()),
            7 => self.toggle_fullscreen(),
            8 => self.set_mode(SETTINGS),
            _ => {}
        }
        glib::Propagation::Stop
    }
}

pub fn connect(app: &Rc<App>) {
    let a = app.clone();
    app.ui.window.connect_key_press_event(move |_, event| a.key(event));
    let a = app.clone();
    right_click(&app.ui.stage, move || a.stage_menu());
    let a = app.clone();
    right_click(&app.ui.latest, move || {
        if let Some(path) = a.gallery.latest() {
            let menu = Menu::new();
            a.gallery.menu(&menu, &[path]);
            menu.popup();
        }
    });
    let a = app.clone();
    right_click(&app.ui.shutter.button, move || a.shutter_menu());
    let a = app.clone();
    right_click(&app.studio.page_list, move || a.pages_menu());
    let a = app.clone();
    right_click(&app.studio.history_list, move || a.history_menu());
    let a = app.clone();
    let rail = app.ui.rail.parent().expect("rail holder");
    right_click(&rail, move || {
        let menu = Menu::new();
        let toggle = a.ui.rail_toggle.clone();
        menu.check("Show labels", a.prefs.flag("railExpanded", true), true, move |show| toggle.set_active(show));
        menu.popup();
    });
    let a = app.clone();
    app.studio.page_list.connect_key_press_event(move |_, event| {
        if pressed(event) == "Del" {
            a.remove_page();
            return glib::Propagation::Stop;
        }
        glib::Propagation::Proceed
    });
    let a = app.clone();
    app.studio.history_list.connect_key_press_event(move |_, event| {
        if pressed(event) == "Ctrl+C" {
            a.copy_result();
            return glib::Propagation::Stop;
        }
        glib::Propagation::Proceed
    });
    app.shortcut_hints();
}

#[cfg(test)]
mod tests {
    #[test]
    fn shortcuts_have_one_spelling() {
        use super::normalize;
        assert_eq!(normalize("ctrl+,"), "Ctrl+,");
        assert_eq!(normalize(" space "), "Space");
        assert_eq!(normalize("shift+ctrl+a"), "Ctrl+Shift+A");
        assert_eq!(normalize("Ctrl++"), "Ctrl++");
        assert_eq!(normalize("f11"), "F11");
        assert_eq!(normalize("Ctrl+"), "");
    }
}
