//! Small pieces shared by the camera's screens: labels, icon buttons, number and
//! choice fields, menus and the framed Dmon dialog.
use crate::{icons, theme};
use gtk::cairo::Context;
use gtk::prelude::*;
use std::cell::{Cell, RefCell};
use std::rc::Rc;

pub fn rounded(cr: &Context, x: f64, y: f64, w: f64, h: f64, r: f64) {
    use std::f64::consts::PI;
    let r = r.min(w / 2.0).min(h / 2.0).max(0.0);
    cr.new_sub_path();
    cr.arc(x + w - r, y + r, r, -PI / 2.0, 0.0);
    cr.arc(x + w - r, y + h - r, r, 0.0, PI / 2.0);
    cr.arc(x + r, y + h - r, r, PI / 2.0, PI);
    cr.arc(x + r, y + r, r, PI, 3.0 * PI / 2.0);
    cr.close_path();
}

pub fn class(widget: &impl IsA<gtk::Widget>, names: &str) {
    for name in names.split_whitespace() {
        widget.style_context().add_class(name);
    }
}

pub fn set_class(widget: &impl IsA<gtk::Widget>, name: &str, on: bool) {
    if on {
        widget.style_context().add_class(name);
    } else {
        widget.style_context().remove_class(name);
    }
}

pub fn named(widget: &impl IsA<gtk::Widget>, name: &str) {
    if let Some(accessible) = widget.accessible() {
        accessible.set_name(name);
    }
}

pub fn row(spacing: i32) -> gtk::Box {
    gtk::Box::new(gtk::Orientation::Horizontal, spacing)
}

pub fn column(spacing: i32) -> gtk::Box {
    gtk::Box::new(gtk::Orientation::Vertical, spacing)
}

pub fn label(text: &str, style: &str) -> gtk::Label {
    let label = gtk::Label::new(Some(text));
    label.set_xalign(0.0);
    class(&label, style);
    label
}

pub fn wrapped(text: &str, style: &str) -> gtk::Label {
    let label = label(text, style);
    label.set_line_wrap(true);
    label.set_justify(gtk::Justification::Center);
    label.set_xalign(0.5);
    label.set_max_width_chars(60);
    label
}

pub fn caption(text: &str) -> gtk::Label {
    label(&text.to_uppercase(), "caption")
}

/// A line icon that follows the text colour of the widget it sits in.
#[derive(Clone)]
pub struct Icon {
    pub area: gtk::DrawingArea,
    name: Rc<Cell<&'static str>>,
}

impl Icon {
    pub fn new(name: &'static str, size: i32) -> Icon {
        let area = gtk::DrawingArea::new();
        area.set_size_request(size, size);
        area.set_halign(gtk::Align::Center);
        area.set_valign(gtk::Align::Center);
        let name = Rc::new(Cell::new(name));
        let shown = name.clone();
        area.connect_draw(move |area, cr| {
            let context = area.style_context();
            let colour = context.color(context.state());
            cr.set_source_rgba(colour.red(), colour.green(), colour.blue(), colour.alpha());
            let scale = area.allocated_width().min(area.allocated_height()) as f64 / 24.0;
            cr.scale(scale, scale);
            icons::draw(cr, shown.get());
            glib::Propagation::Stop
        });
        Icon { area, name }
    }

    pub fn set(&self, name: &'static str) {
        if self.name.replace(name) != name {
            self.area.queue_draw();
        }
    }
}

/// A button's contents: an optional icon beside an optional label.
#[derive(Clone)]
pub struct Face {
    pub icon: Option<Icon>,
    pub label: gtk::Label,
}

impl Face {
    pub fn set_text(&self, text: &str) {
        self.label.set_text(text);
        self.label.set_visible(!text.is_empty());
    }
}

pub fn face(button: &impl IsA<gtk::Button>, text: &str, icon: Option<(&'static str, i32)>, vertical: bool) -> Face {
    let content = if vertical { column(4) } else { row(7) };
    content.set_halign(gtk::Align::Center);
    content.set_valign(gtk::Align::Center);
    let icon = icon.map(|(name, size)| {
        let icon = Icon::new(name, size);
        content.pack_start(&icon.area, false, false, 0);
        icon
    });
    let label = gtk::Label::new(Some(text));
    label.set_no_show_all(true);
    label.set_visible(!text.is_empty());
    content.pack_start(&label, false, false, 0);
    button.upcast_ref::<gtk::Button>().add(&content);
    Face { icon, label }
}

pub fn button(text: &str, icon: Option<&'static str>, style: &str) -> (gtk::Button, Face) {
    let button = gtk::Button::new();
    let face = face(&button, text, icon.map(|i| (i, 18)), false);
    class(&button, style);
    named(&button, text);
    (button, face)
}

pub fn icon_button(name: &str, icon: &'static str, style: &str) -> (gtk::Button, Face) {
    let (button, face) = button("", Some(icon), style);
    button.set_tooltip_text(Some(name));
    named(&button, name);
    button.set_focus_on_click(false);
    (button, face)
}

pub fn toggle(text: &str, icon: Option<(&'static str, i32)>, style: &str, vertical: bool) -> (gtk::ToggleButton, Face) {
    let button = gtk::ToggleButton::new();
    let face = face(&button, text, icon, vertical);
    class(&button, style);
    named(&button, text);
    (button, face)
}

/// A whole-number field without arrows; wheel and arrow keys step it.
#[derive(Clone)]
pub struct Number(Rc<NumberState>);

type Handlers = RefCell<Vec<Rc<dyn Fn(i32)>>>;

struct NumberState {
    entry: gtk::Entry,
    value: Cell<i32>,
    range: Cell<(i32, i32)>,
    step: Cell<i32>,
    special: Option<&'static str>,
    handlers: Handlers,
}

impl Number {
    pub fn new(name: &str, minimum: i32, maximum: i32, value: i32, step: i32, special: Option<&'static str>) -> Number {
        let entry = gtk::Entry::new();
        entry.set_width_chars(4);
        entry.set_max_width_chars(8);
        named(&entry, name);
        let number = Number(Rc::new(NumberState {
            entry,
            value: Cell::new(value.clamp(minimum, maximum)),
            range: Cell::new((minimum, maximum)),
            step: Cell::new(step.max(1)),
            special,
            handlers: Default::default(),
        }));
        number.write();
        let n = number.clone();
        number.0.entry.connect_activate(move |_| n.read());
        let n = number.clone();
        number.0.entry.connect_focus_out_event(move |_, _| {
            n.read();
            glib::Propagation::Proceed
        });
        number.0.entry.add_events(gtk::gdk::EventMask::SCROLL_MASK);
        let n = number.clone();
        number.0.entry.connect_scroll_event(move |entry, event| {
            if !entry.has_focus() {
                return glib::Propagation::Proceed;
            }
            let up = event.direction() == gtk::gdk::ScrollDirection::Up || event.delta().1 < 0.0;
            n.set(n.value() + if up { n.0.step.get() } else { -n.0.step.get() });
            glib::Propagation::Stop
        });
        let n = number.clone();
        number.0.entry.connect_key_press_event(move |_, event| {
            use gtk::gdk::keys::constants as key;
            let by = match event.keyval() {
                key::Up => n.0.step.get(),
                key::Down => -n.0.step.get(),
                _ => return glib::Propagation::Proceed,
            };
            n.set(n.value() + by);
            glib::Propagation::Stop
        });
        number
    }

    pub fn widget(&self) -> &gtk::Entry {
        &self.0.entry
    }

    pub fn value(&self) -> i32 {
        self.0.value.get()
    }

    fn write(&self) {
        let value = self.value();
        let text = match self.0.special {
            Some(special) if value == self.0.range.get().0 => special.to_string(),
            _ => value.to_string(),
        };
        self.0.entry.set_text(&text);
    }

    fn read(&self) {
        match self.0.entry.text().trim().parse::<i32>() {
            Ok(value) => self.set(value),
            Err(_) => self.write(),
        }
    }

    pub fn set_silent(&self, value: i32) {
        let (low, high) = self.0.range.get();
        self.0.value.set(value.clamp(low, high));
        self.write();
    }

    pub fn set(&self, value: i32) {
        let before = self.value();
        self.set_silent(value);
        if self.value() != before {
            let handlers = self.0.handlers.borrow().clone();
            for handler in handlers {
                handler(self.value());
            }
        }
    }

    pub fn set_range(&self, minimum: i32, maximum: i32, step: i32) {
        self.0.range.set((minimum, maximum));
        self.0.step.set(step.max(1));
        self.set_silent(self.value());
    }

    pub fn connect(&self, handler: impl Fn(i32) + 'static) {
        self.0.handlers.borrow_mut().push(Rc::new(handler));
    }
}

/// Slider, value and "restore default", as in the Qt inspector.
#[derive(Clone)]
pub struct Slider {
    pub root: gtk::Box,
    scale: gtk::Scale,
    number: Number,
    reset: gtk::Button,
    default: Rc<Cell<i32>>,
}

impl Slider {
    pub fn new(name: &str, minimum: i32, maximum: i32, value: i32) -> Slider {
        let root = row(6);
        let scale = gtk::Scale::new(gtk::Orientation::Horizontal, None::<&gtk::Adjustment>);
        scale.set_draw_value(false);
        scale.set_range(minimum as f64, maximum as f64);
        scale.set_value(value as f64);
        named(&scale, name);
        let number = Number::new(name, minimum, maximum, value, 1, None);
        number.widget().set_alignment(0.5);
        number.widget().set_width_chars(3);
        number.widget().set_max_width_chars(3);
        let (reset, _) = icon_button(&format!("Reset {name}"), "reset", "quiet");
        root.pack_start(&scale, true, true, 0);
        root.pack_start(number.widget(), false, false, 0);
        root.pack_start(&reset, false, false, 0);
        let slider = Slider { root, scale, number, reset, default: Rc::new(Cell::new(value)) };
        let s = slider.clone();
        slider.scale.connect_value_changed(move |scale| s.number.set(scale.value().round() as i32));
        let s = slider.clone();
        slider.number.connect(move |value| {
            s.scale.set_value(value as f64);
            s.reset.set_sensitive(value != s.default.get());
        });
        let s = slider.clone();
        slider.reset.connect_clicked(move |_| s.reset());
        slider.reset.set_sensitive(false);
        // right-click anywhere on the row restores the default
        let s = slider.clone();
        let label = format!("Reset {name}");
        let menu = move |_: &gtk::Scale, event: &gtk::gdk::EventButton| {
            if event.button() != 3 {
                return glib::Propagation::Proceed;
            }
            let menu = Menu::new();
            let s = s.clone();
            menu.item(Some("reset"), &label, "", true, move || s.reset());
            menu.popup();
            glib::Propagation::Stop
        };
        slider.scale.connect_button_press_event(menu);
        slider
    }

    pub fn value(&self) -> i32 {
        self.number.value()
    }

    pub fn reset(&self) {
        self.number.set(self.default.get());
    }

    pub fn configure(&self, minimum: i32, maximum: i32, step: i32, value: i32, default: i32) {
        self.default.set(default);
        self.number.set_range(minimum, maximum, step);
        self.number.set_silent(value);
        self.scale.set_range(minimum as f64, maximum as f64);
        self.scale.set_increments(step as f64, step as f64 * 5.0);
        self.scale.set_value(value as f64);
        self.reset.set_sensitive(value != default);
        self.reset.set_tooltip_text(Some(&format!("Restore default ({default})")));
    }

    pub fn connect(&self, handler: impl Fn(i32) + 'static) {
        self.number.connect(handler);
    }
}

/// A drop-down that reports changes the way the Qt combo boxes did.
#[derive(Clone)]
pub struct Choice {
    pub widget: gtk::ComboBoxText,
    items: Rc<RefCell<Vec<String>>>,
    silent: Rc<Cell<bool>>,
}

impl Choice {
    pub fn new(name: &str, items: &[&str]) -> Choice {
        let widget = gtk::ComboBoxText::new();
        named(&widget, name);
        for cell in widget.cells() {
            if let Ok(text) = cell.downcast::<gtk::CellRendererText>() {
                text.set_ellipsize(gtk::pango::EllipsizeMode::End);
                text.set_width_chars(6);
            }
        }
        let choice = Choice { widget, items: Default::default(), silent: Default::default() };
        choice.set_items(items.iter().map(|s| s.to_string()).collect(), 0);
        choice
    }

    pub fn set_items(&self, items: Vec<String>, selected: usize) {
        self.silent.set(true);
        self.widget.remove_all();
        for item in &items {
            self.widget.append_text(item);
        }
        let selected = selected.min(items.len().saturating_sub(1));
        let empty = items.is_empty();
        *self.items.borrow_mut() = items;
        self.widget.set_active((!empty).then_some(selected as u32));
        self.silent.set(false);
    }

    pub fn items(&self) -> Vec<String> {
        self.items.borrow().clone()
    }

    pub fn index(&self) -> usize {
        self.widget.active().map_or(0, |i| i as usize)
    }

    pub fn text(&self) -> String {
        self.items.borrow().get(self.index()).cloned().unwrap_or_default()
    }

    pub fn set_index(&self, index: usize) {
        self.widget.set_active(Some(index as u32));
    }

    pub fn connect(&self, handler: impl Fn(usize) + 'static) {
        let silent = self.silent.clone();
        self.widget.connect_changed(move |combo| {
            if !silent.get()
                && let Some(index) = combo.active()
            {
                handler(index as usize);
            }
        });
    }
}

/// Right-click menus with Dmon icons, shortcuts and checks.
pub struct Menu(pub gtk::Menu);

fn see_through(menu: &gtk::Menu) {
    if let Some(top) = menu.toplevel()
        && let Some(screen) = gtk::gdk::Screen::default()
        && let Some(visual) = screen.rgba_visual()
    {
        top.set_visual(Some(&visual));
    }
}

impl Menu {
    pub fn new() -> Menu {
        let menu = gtk::Menu::new();
        see_through(&menu);
        Menu(menu)
    }

    fn content(icon: Option<&'static str>, text: &str, shortcut: &str) -> gtk::Box {
        let content = row(10);
        let slot = column(0);
        slot.set_size_request(16, 16);
        if let Some(icon) = icon {
            slot.pack_start(&Icon::new(icon, 16).area, false, false, 0);
        }
        content.pack_start(&slot, false, false, 0);
        content.pack_start(&label(text, ""), true, true, 0);
        if !shortcut.is_empty() {
            let accel = label(shortcut, "accel");
            accel.set_margin_start(24);
            content.pack_end(&accel, false, false, 0);
        }
        content
    }

    pub fn item(&self, icon: Option<&'static str>, text: &str, shortcut: &str, enabled: bool, run: impl Fn() + 'static) {
        let item = gtk::MenuItem::new();
        item.add(&Self::content(icon, text, shortcut));
        item.set_sensitive(enabled);
        named(&item, text);
        item.connect_activate(move |_| run());
        self.0.append(&item);
    }

    pub fn check(&self, text: &str, active: bool, enabled: bool, run: impl Fn(bool) + 'static) {
        let item = gtk::CheckMenuItem::with_label(text);
        item.set_active(active);
        item.set_sensitive(enabled);
        item.connect_toggled(move |i| run(i.is_active()));
        self.0.append(&item);
    }

    pub fn submenu(&self, icon: Option<&'static str>, text: &str) -> Menu {
        let item = gtk::MenuItem::new();
        item.add(&Self::content(icon, text, ""));
        named(&item, text);
        let menu = Menu::new();
        item.set_submenu(Some(&menu.0));
        self.0.append(&item);
        menu
    }

    pub fn separator(&self) {
        self.0.append(&gtk::SeparatorMenuItem::new());
    }

    pub fn popup(&self) {
        if self.0.children().is_empty() {
            return;
        }
        self.0.show_all();
        self.0.popup_at_pointer(None);
        // keep the menu alive until it closes
        let menu = RefCell::new(Some(self.0.clone()));
        self.0.connect_selection_done(move |_| {
            if let Some(menu) = menu.borrow_mut().take() {
                glib::idle_add_local_once(move || {
                    // SAFETY: the menu is closed and nothing else refers to it.
                    unsafe { menu.destroy() };
                });
            }
        });
    }
}

pub fn brand_mark(size: i32) -> gtk::Image {
    let image = gtk::Image::new();
    paint_mark(&image, size);
    image
}

pub fn paint_mark(image: &gtk::Image, size: i32) {
    const DARK: &[u8] = include_bytes!("../../../assets/brand/svg/dmon-mark-small.svg");
    const LIGHT: &[u8] = include_bytes!("../../../assets/brand/svg/dmon-mark-small-light.svg");
    let data = if theme::current(|t| t.light) { LIGHT } else { DARK };
    image.set_from_pixbuf(picture(data, size).as_ref());
}

pub fn picture(data: &[u8], size: i32) -> Option<gtk::gdk_pixbuf::Pixbuf> {
    use gtk::gdk_pixbuf::prelude::*;
    let loader = gtk::gdk_pixbuf::PixbufLoader::new();
    loader.connect_size_prepared(move |l, _, _| l.set_size(size, size));
    loader.write(data).ok()?;
    loader.close().ok()?;
    loader.pixbuf()
}

/// The framed window every Dmon dialog shares.
pub struct Dialog {
    pub window: gtk::Dialog,
    pub body: gtk::Box,
    pub lead: gtk::Box,
    pub actions: gtk::Box,
    pub title: gtk::Label,
    pub subtitle: gtk::Label,
}

impl Dialog {
    pub fn new(parent: &impl IsA<gtk::Window>, title: &str, detail: &str) -> Dialog {
        let window = gtk::Dialog::new();
        window.set_title(title);
        window.set_transient_for(Some(parent));
        window.set_modal(true);
        window.set_destroy_with_parent(true);
        let content = column(14);
        content.set_margin_start(18);
        content.set_margin_end(18);
        content.set_margin_top(16);
        content.set_margin_bottom(16);
        let head = row(12);
        head.pack_start(&brand_mark(28), false, false, 0);
        let words = column(1);
        words.set_valign(gtk::Align::Center);
        let heading = label(title, "title");
        heading.set_ellipsize(gtk::pango::EllipsizeMode::Middle);
        let subtitle = label(detail, "muted");
        subtitle.set_line_wrap(true);
        subtitle.set_max_width_chars(70);
        subtitle.set_no_show_all(true);
        subtitle.set_visible(!detail.is_empty());
        words.pack_start(&heading, false, false, 0);
        words.pack_start(&subtitle, false, false, 0);
        head.pack_start(&words, true, true, 0);
        content.pack_start(&head, false, false, 0);
        let body = column(10);
        content.pack_start(&body, true, true, 0);
        let footer = row(8);
        let lead = row(6);
        let actions = row(8);
        footer.pack_start(&lead, false, false, 0);
        footer.pack_end(&actions, false, false, 0);
        content.pack_start(&footer, false, false, 0);
        window.content_area().pack_start(&content, true, true, 0);
        Dialog { window, body, lead, actions, title: heading, subtitle }
    }

    /// `style` is "primary", "danger" or "quiet".
    pub fn action(&self, text: &str, icon: Option<&'static str>, style: &str) -> gtk::Button {
        let (button, _) = button(text, icon, style);
        self.actions.pack_start(&button, false, false, 0);
        button
    }

    /// Show until answered; true when accepted.
    pub fn run(&self) -> bool {
        self.window.show_all();
        let accepted = self.window.run() == gtk::ResponseType::Accept;
        self.window.hide();
        accepted
    }

    pub fn accepts(&self, button: &gtk::Button) {
        let window = self.window.clone();
        button.connect_clicked(move |_| window.response(gtk::ResponseType::Accept));
    }

    pub fn rejects(&self, button: &gtk::Button) {
        let window = self.window.clone();
        button.connect_clicked(move |_| window.response(gtk::ResponseType::Cancel));
    }
}

impl Drop for Dialog {
    fn drop(&mut self) {
        // SAFETY: the dialog owns its window, and nothing uses it afterwards.
        unsafe { self.window.destroy() };
    }
}

pub fn ask_text(parent: &impl IsA<gtk::Window>, title: &str, prompt: &str, value: &str, accept: &str) -> Option<String> {
    let dialog = Dialog::new(parent, title, prompt);
    let entry = gtk::Entry::new();
    entry.set_text(value);
    entry.set_width_chars(34);
    named(&entry, prompt);
    dialog.body.pack_start(&entry, false, false, 0);
    let cancel = dialog.action("Cancel", None, "quiet");
    let ok = dialog.action(accept, Some("check"), "primary");
    dialog.rejects(&cancel);
    dialog.accepts(&ok);
    let window = dialog.window.clone();
    entry.connect_activate(move |_| window.response(gtk::ResponseType::Accept));
    entry.grab_focus();
    dialog.run().then(|| entry.text().trim().to_string())
}

pub fn ask_confirm(parent: &impl IsA<gtk::Window>, title: &str, text: &str, accept: &str, danger: bool) -> bool {
    let dialog = Dialog::new(parent, title, "");
    let message = label(text, "");
    message.set_line_wrap(true);
    message.set_max_width_chars(56);
    dialog.body.pack_start(&message, false, false, 0);
    let cancel = dialog.action("Cancel", None, "quiet");
    let ok = dialog.action(accept, None, if danger { "danger" } else { "primary" });
    dialog.rejects(&cancel);
    dialog.accepts(&ok);
    cancel.grab_focus();
    dialog.run()
}

/// The desktop's file chooser.
pub fn choose(
    parent: &impl IsA<gtk::Window>,
    title: &str,
    action: gtk::FileChooserAction,
    start: &std::path::Path,
    filter: Option<(&str, &[&str])>,
) -> Option<std::path::PathBuf> {
    let chooser = gtk::FileChooserNative::new(Some(title), Some(parent), action, None, None);
    if action == gtk::FileChooserAction::Save {
        if let Some(folder) = start.parent() {
            chooser.set_current_folder(folder);
        }
        if let Some(name) = start.file_name() {
            chooser.set_current_name(&name.to_string_lossy());
        }
    } else if start.is_dir() {
        chooser.set_current_folder(start);
    }
    if let Some((name, patterns)) = filter {
        let files = gtk::FileFilter::new();
        files.set_name(Some(name));
        for pattern in patterns {
            files.add_pattern(pattern);
        }
        chooser.add_filter(files);
    }
    (chooser.run() == gtk::ResponseType::Accept).then(|| chooser.filename()).flatten()
}

/// Run `work` off the interface thread, then hand its result back to it.
pub fn background<T: Send + 'static>(work: impl FnOnce() -> T + Send + 'static, then: impl FnOnce(T) + 'static) {
    let (tx, rx) = glib::MainContext::channel(glib::Priority::DEFAULT);
    std::thread::spawn(move || {
        let _ = tx.send(work());
    });
    let mut then = Some(then);
    rx.attach(None, move |result| {
        if let Some(then) = then.take() {
            then(result);
        }
        glib::ControlFlow::Break
    });
}
