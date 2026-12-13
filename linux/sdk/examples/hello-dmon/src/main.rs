//! Hello Dmon - a GTK app that follows the active Dmon theme.

use dmon_sdk::theme;
use gtk::prelude::*;

fn main() -> Result<(), gtk::glib::BoolError> {
    gtk::init()?;
    let css = format!(
        "window {{ background: {}; color: {}; }}
         label.title {{ font-size: 22px; font-weight: 700; color: {}; }}",
        theme::hex("bg0"),
        theme::hex("fg"),
        theme::hex("accent"),
    );
    let provider = gtk::CssProvider::new();
    provider.load_from_data(css.as_bytes()).expect("valid CSS");
    let window = gtk::Window::new(gtk::WindowType::Toplevel);
    window.set_title("Hello Dmon");
    if let Some(screen) = gtk::prelude::WidgetExt::screen(&window) {
        gtk::StyleContext::add_provider_for_screen(&screen, &provider, gtk::STYLE_PROVIDER_PRIORITY_USER);
    }
    let column = gtk::Box::new(gtk::Orientation::Vertical, 8);
    column.set_margin(24);
    let title = gtk::Label::new(Some("Hello Dmon"));
    title.style_context().add_class("title");
    column.add(&title);
    column.add(&gtk::Label::new(Some("Built with the Dmon SDK.")));
    window.add(&column);
    window.connect_destroy(|_| gtk::main_quit());
    window.show_all();
    gtk::main();
    Ok(())
}
