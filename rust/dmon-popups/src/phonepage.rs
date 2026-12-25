//! Phone in Dmon Tools: pair, send files and the clipboard, ring, battery.
use crate::host::Handle;
use crate::pagekit::{self, Page, button, card, work};
use crate::phone::{self, Pair, Phone};
use crate::ui;
use gtk::gio;
use gtk::glib;
use gtk::prelude::*;
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::Duration;

struct View {
    handle: Handle,
    page: Page,
    /// The phones in the list, and whether the firewall card stands above them.
    shown: RefCell<Option<(Vec<Phone>, bool)>>,
    /// A message of ours stays for a few rounds.
    said: Cell<u32>,
}

enum State {
    Missing,
    Failed(String),
    Phones(Vec<Phone>, bool),
}

fn look() -> State {
    if !phone::installed() {
        return State::Missing;
    }
    match phone::phones() {
        Ok(all) => State::Phones(all, phone::shut_out()),
        // its service was just started by this very question
        Err(why) if why.contains("No such object") => State::Phones(Vec::new(), phone::shut_out()),
        Err(why) => State::Failed(why),
    }
}

impl View {
    fn say(&self, words: &str) {
        self.page.note.set_text(words);
        self.said.set(3);
    }

    fn refresh(self: &Rc<Self>) {
        let view = self.clone();
        work(self.handle, look, move |state| view.fill(state));
    }

    /// Do something slow and say how it went.
    fn act(self: &Rc<Self>, good: &'static str, job: impl FnOnce() -> Result<(), String> + Send + 'static) {
        let view = self.clone();
        work(self.handle, job, move |done| {
            view.say(done.as_ref().map_or_else(String::as_str, |()| good));
            view.refresh();
        });
    }

    fn fill(self: &Rc<Self>, state: State) {
        let quiet = self.said.get() == 0;
        self.said.set(self.said.get().saturating_sub(1));
        let (all, shut) = match state {
            State::Phones(all, shut) => (all, shut),
            State::Missing | State::Failed(_) => {
                ui::empty(&self.page.list);
                self.shown.take();
                self.page.note.set_text(&match state {
                    State::Failed(why) => format!("{} does not answer: {why}", phone::app().0),
                    _ => "Needs Dmon Plus on this computer and on the phone. Neither it nor KDE Connect is installed here.".into(),
                });
                return;
            }
        };
        if quiet {
            self.page.note.set_text(if shut {
                "The firewall keeps phones out."
            } else if all.is_empty() {
                "Looking… Open the app on the phone, on the same Wi-Fi."
            } else {
                "The phone's notifications and copied text arrive by themselves once it is paired."
            });
        }
        // rebuilding under the pointer would lose a click
        let now = (all, shut);
        if self.shown.borrow().as_ref() == Some(&now) {
            return;
        }
        ui::empty(&self.page.list);
        if shut {
            let open = button("Let phones in", "Open the firewall for phones", true);
            let handle = self.handle;
            open.connect_clicked(move |_| {
                pagekit::ask_and_tell(handle, "Phone", "Phones on your network can reach this computer now.", phone::let_in);
            });
            self.page.list.pack_start(&card("\u{F0498}", "Dmon Shield is on", "Opens ports 1714 to 1764", &[open.upcast_ref()]), false, false, 0);
        }
        for phone in &now.0 {
            self.add(phone);
        }
        self.page.list.show_all();
        self.shown.replace(Some(now));
    }

    fn add(self: &Rc<Self>, phone: &Phone) {
        let glyph = match phone.kind.as_str() {
            "tablet" => "\u{F04F7}",
            "desktop" | "laptop" => "\u{F0322}",
            _ => "\u{F011C}",
        };
        let simple = |caption: &str, name: &str, primary: bool, method: &'static str, good: &'static str| {
            let button = button(caption, &format!("{name}: {}", phone.name), primary);
            let (view, id) = (self.clone(), phone.id.clone());
            button.connect_clicked(move |_| {
                let id = id.clone();
                view.act(good, move || phone::tell(&id, "", method, None).map(drop));
            });
            button
        };
        let (detail, controls): (String, Vec<gtk::Button>) = match phone.pair {
            Pair::No => ("Not paired".into(), vec![simple("Pair", "Pair", true, "requestPairing", "Accept it on the phone when the numbers match.")]),
            Pair::Asked => (format!("Check the number on the phone: {}", phone.code), vec![simple("Cancel", "Cancel pairing", false, "cancelPairing", "Cancelled.")]),
            Pair::Asks => (
                format!("Wants to pair. Its number must be {}", phone.code),
                vec![simple("Refuse", "Refuse", false, "cancelPairing", "Refused."), simple("Accept", "Accept", true, "acceptPairing", "Paired.")],
            ),
            Pair::Yes => {
                let unpair = button("Unpair", &format!("Unpair {}", phone.name), false);
                let (view, id) = (self.clone(), phone.id.clone());
                pagekit::sure(&unpair, "Sure?", move || {
                    let id = id.clone();
                    view.act("Unpaired.", move || phone::tell(&id, "", "unpair", None).map(drop));
                });
                let detail = match (phone.near, phone.battery) {
                    (false, _) => "Not on this network".into(),
                    (_, Some((charge, true))) => format!("Connected · {charge}%, charging"),
                    (_, Some((charge, false))) => format!("Connected · {charge}%"),
                    _ => "Connected".into(),
                };
                (detail, vec![unpair])
            }
        };
        let refs: Vec<&gtk::Widget> = controls.iter().map(|b| b.upcast_ref()).collect();
        self.page.list.pack_start(&card(glyph, &phone.name, &detail, &refs), false, false, 0);
        if phone.pair != Pair::Yes || !phone.near {
            return;
        }
        let row = ui::boxed(gtk::Orientation::Horizontal, 8, &["phone-actions"]);
        row.set_homogeneous(true);
        let can = |plugin: &str| phone.can.iter().any(|p| p == plugin);
        if can("kdeconnect_share") {
            let send = button("Send files", &format!("Send files to {}", phone.name), true);
            let (handle, id) = (self.handle, phone.id.clone());
            send.connect_clicked(move |_| choose(handle, id.clone()));
            row.pack_start(&send, true, true, 0);
        }
        for (plugin, part, caption, method, good) in [
            ("kdeconnect_clipboard", "clipboard", "Send clipboard", "sendClipboard", "The copied text is on the phone."),
            ("kdeconnect_findmyphone", "findmyphone", "Ring", "ring", "It rings now."),
            ("kdeconnect_sftp", "sftp", "Browse", "startBrowsing", "Opening the phone's files…"),
        ] {
            if !can(plugin) {
                continue;
            }
            let button = button(caption, &format!("{caption}: {}", phone.name), false);
            let (view, id) = (self.clone(), phone.id.clone());
            button.connect_clicked(move |_| {
                let id = id.clone();
                view.act(good, move || phone::tell(&id, part, method, None).map(drop));
            });
            row.pack_start(&button, true, true, 0);
        }
        self.page.list.pack_start(&row, false, false, 0);
    }
}

/// The panel closes for the file dialog, which would otherwise open below it.
fn choose(handle: Handle, id: String) {
    glib::idle_add_local_once(move || {
        handle.close_now();
        let dialog = gtk::FileChooserNative::new(Some("Send to the phone"), None::<&gtk::Window>, gtk::FileChooserAction::Open, Some("Send"), None);
        dialog.set_select_multiple(true);
        let keep = RefCell::new(Some(dialog.clone()));
        dialog.connect_response(move |dialog, answer| {
            let uris: Vec<String> = dialog.uris().iter().map(ToString::to_string).collect();
            // it lives until it is answered
            keep.take();
            if answer != gtk::ResponseType::Accept || uris.is_empty() {
                return;
            }
            let id = id.clone();
            glib::spawn_future_local(async move {
                let count = uris.len();
                let done = gio::spawn_blocking(move || phone::send(&id, &uris)).await;
                let (title, detail) = match done {
                    Ok(Ok(())) => ("Sending to the phone", if count == 1 { "1 file".to_string() } else { format!("{count} files") }),
                    Ok(Err(why)) => ("Nothing was sent", why),
                    Err(_) => ("Nothing was sent", String::new()),
                };
                ui::spawn(&["notify-send", "-a", "Dmon", "-i", "phone-symbolic", title, &detail]);
            });
        });
        dialog.show();
    });
}

pub fn page(handle: Handle, back: Rc<dyn Fn()>) -> (gtk::Box, Rc<dyn Fn()>) {
    let page = pagekit::page("Phone", back);
    // two lines from the start: a new message must not move the buttons
    page.note.set_size_request(-1, 32);
    page.note.set_yalign(0.0);
    let more = button(phone::app().0, "Open the phone app for everything else", false);
    let search = button("Search", "Search for phones again", false);
    if phone::installed() {
        page.head.pack_end(&search, false, false, 0);
        page.head.pack_end(&more, false, false, 0);
        page.head.show_all();
    }
    more.connect_clicked(move |_| {
        phone::open_app();
        ui::close_later(handle);
    });
    let root = page.root.clone();
    let view = Rc::new(View { handle, page, shown: RefCell::default(), said: Cell::default() });
    let v = view.clone();
    search.connect_clicked(move |_| v.act("Searching…", phone::search));
    let running = Cell::new(false);
    let start = move || {
        view.refresh();
        if running.replace(true) {
            return;
        }
        let weak = Rc::downgrade(&view);
        glib::timeout_add_local(Duration::from_secs(2), move || {
            let Some(view) = weak.upgrade().filter(|v| v.handle.is_open()) else { return glib::ControlFlow::Break };
            if view.page.root.is_mapped() {
                view.refresh();
            }
            glib::ControlFlow::Continue
        });
    };
    (root, Rc::new(start))
}
