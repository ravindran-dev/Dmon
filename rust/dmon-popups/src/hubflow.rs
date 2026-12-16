//! Native cards for browser-assisted Hub actions. The CLI owns the Google sessions.
use crate::host::{self, Handle};
use crate::hub::{column, dmon, middle, row_box, text};
use crate::{anchor, ui};
use gtk::gdk;
use gtk::gdk_pixbuf::Pixbuf;
use gtk::gio;
use gtk::glib;
use gtk::prelude::*;
use gtk_layer_shell::{Edge, KeyboardMode, Layer, LayerShell};
use serde_json::Value;
use std::cell::{Cell, RefCell};
use std::ffi::OsStr;
use std::path::PathBuf;
use std::rc::Rc;

thread_local! {
    static FLOWS: RefCell<[Option<Rc<Flow>>; 2]> = const { RefCell::new([None, None]) };
}

#[derive(Clone, Copy, Eq, PartialEq)]
pub enum Task {
    Photos,
    Connect,
}

impl Task {
    fn details(self) -> (&'static str, &'static str, &'static str, &'static str) {
        match self {
            Self::Photos => (
                "photos",
                "Google Photos wallpaper",
                "image-x-generic-symbolic",
                "dmon-photos",
            ),
            Self::Connect => (
                "connect",
                "Connect Google account",
                "web-browser-symbolic",
                "dmon-google-account",
            ),
        }
    }
}

enum Phase {
    Opening,
    Browser { url: String, opened: bool },
    Saving,
    Applying,
    Finished { first: PathBuf, applied: bool },
    Syncing,
    Connected(String),
    Setup,
    Error(String),
}

struct Flow {
    task: Task,
    window: gtk::Window,
    body: gtk::Box,
    phase: RefCell<Phase>,
    chooser: RefCell<Option<gtk::FileChooserNative>>,
    saved: Cell<u64>,
    skipped: Cell<u64>,
    last_skip: RefCell<String>,
}

fn launch(uri: &str) -> Result<(), glib::Error> {
    gio::AppInfo::launch_default_for_uri(uri, gio::AppLaunchContext::NONE)
}

impl Flow {
    fn busy(&self) -> bool {
        matches!(
            *self.phase.borrow(),
            Phase::Opening
                | Phase::Browser { .. }
                | Phase::Saving
                | Phase::Applying
                | Phase::Syncing
        )
    }

    fn close(&self) {
        if self.busy() {
            self.window.hide();
        } else {
            FLOWS.with(|flows| flows.borrow_mut()[self.task as usize].take());
            // SAFETY: this window belongs only to this card.
            unsafe { self.window.destroy() };
        }
    }

    fn button(
        label: &str,
        accent: bool,
        action: impl Fn(&Rc<Self>) + 'static,
        view: &Rc<Self>,
    ) -> gtk::Button {
        let button = gtk::Button::with_label(label);
        if accent {
            ui::set_class(&button, "hub-flow-primary", true);
        }
        let view = Rc::downgrade(view);
        button.connect_clicked(move |_| {
            if let Some(view) = view.upgrade() {
                action(&view);
            }
        });
        button
    }

    fn draw(self: &Rc<Self>) {
        ui::empty(&self.body);
        let actions = row_box(8, "hub-flow-actions");
        let headline = row_box(10, "");
        if self.busy() {
            let spinner = gtk::Spinner::new();
            spinner.start();
            headline.pack_start(&spinner, false, false, 0);
        }
        let phase = self.phase.borrow();
        // The Google picker needs the entire browser window, including Done.
        self.window
            .set_layer(if matches!(*phase, Phase::Browser { opened: true, .. }) {
                Layer::Bottom
            } else {
                Layer::Overlay
            });
        let (title, detail) = match &*phase {
            Phase::Opening => match self.task {
                Task::Photos => (
                    "Opening the photo picker",
                    "Connecting to Google Photos…".into(),
                ),
                Task::Connect => (
                    "Preparing sign-in",
                    "Opening Google’s consent screen…".into(),
                ),
            },
            Phase::Browser { url, opened } => {
                let open = url.clone();
                actions.pack_start(
                    &Self::button(
                        "Open browser",
                        true,
                        move |view| {
                            let opened = launch(&open).is_ok();
                            view.phase.replace(Phase::Browser {
                                url: open.clone(),
                                opened,
                            });
                            view.draw();
                        },
                        self,
                    ),
                    false,
                    false,
                    0,
                );
                let copy = url.clone();
                actions.pack_start(
                    &Self::button(
                        "Copy link",
                        false,
                        move |_| {
                            gtk::Clipboard::get(&gdk::SELECTION_CLIPBOARD).set_text(&copy);
                        },
                        self,
                    ),
                    false,
                    false,
                    0,
                );
                let (title, detail) = match (self.task, *opened) {
                    (Task::Photos, true) => (
                        "Choose photos in your browser",
                        "Select your photos in the browser, then press Done. The first saved photo becomes your wallpaper.",
                    ),
                    (Task::Connect, true) => (
                        "Continue signing in",
                        "Choose your Google account and review the permissions in your browser.",
                    ),
                    (_, false) => (
                        "Couldn’t open the browser",
                        "Open your browser again or copy the link and paste it there.",
                    ),
                };
                (title, detail.to_owned())
            }
            Phase::Saving => (
                "Saving selected photos",
                format!("{} saved", self.saved.get()),
            ),
            Phase::Applying => (
                "Applying your wallpaper",
                format!("{} saved", self.saved.get()),
            ),
            Phase::Finished { first, applied } => {
                let title = if *applied {
                    "Wallpaper updated"
                } else {
                    "Photos saved"
                };
                let count = self.saved.get();
                let photos = if count == 1 { "photo" } else { "photos" };
                let detail = if *applied {
                    format!("{count} {photos} saved to your Google Photos wallpaper folder.")
                } else {
                    format!("{count} {photos} saved. Dmon couldn’t apply the wallpaper.")
                };
                actions.pack_start(
                    &Self::button("Choose more", false, Self::start, self),
                    false,
                    false,
                    0,
                );
                if let Some(folder) = first.parent() {
                    let uri = gio::File::for_path(folder).uri();
                    actions.pack_end(
                        &Self::button(
                            "Open folder",
                            false,
                            move |_| {
                                let _ = launch(&uri);
                            },
                            self,
                        ),
                        false,
                        false,
                        0,
                    );
                }
                (title, detail)
            }
            Phase::Syncing => (
                "Syncing your account",
                "Loading your Google account data…".into(),
            ),
            Phase::Connected(email) => ("Google account connected", email.clone()),
            Phase::Setup => {
                actions.pack_start(
                    &Self::button("Choose JSON file", true, Self::choose_client, self),
                    false,
                    false,
                    0,
                );
                actions.pack_end(
                    &Self::button(
                        "Google Cloud",
                        false,
                        |_| {
                            let _ = launch("https://console.cloud.google.com/apis/credentials");
                        },
                        self,
                    ),
                    false,
                    false,
                    0,
                );
                ("Google needs a Desktop app client", "In Google Cloud, enable the Calendar API and any add-ons you use. Create a Desktop app OAuth client, then download and choose its JSON file.".into())
            }
            Phase::Error(message) => {
                actions.pack_start(
                    &Self::button("Try again", true, Self::start, self),
                    false,
                    false,
                    0,
                );
                let title = if self.task == Task::Photos {
                    "Couldn’t import photos"
                } else {
                    "Couldn’t connect Google"
                };
                (title, message.clone())
            }
        };
        headline.pack_start(&text(title, "hub-flow-status"), true, true, 0);
        self.body.pack_start(&headline, false, false, 0);
        self.body.pack_start(
            &ui::text(&detail, &["hub-flow-detail"], 0.0, Some(42)),
            false,
            false,
            0,
        );

        if let Phase::Finished { first, .. } = &*phase
            && let Ok(preview) = Pixbuf::from_file_at_scale(first, 370, 152, true)
        {
            let preview = gtk::Image::from_pixbuf(Some(&preview));
            ui::accessible_name(&preview, "Preview of the first saved photo");
            self.body.pack_start(&preview, false, false, 0);
        }
        if self.skipped.get() > 0 {
            let skipped = text(
                &format!("Skipped {}", self.skipped.get()),
                "hub-flow-detail",
            );
            skipped.set_tooltip_text(Some(&self.last_skip.borrow()));
            self.body.pack_start(&skipped, false, false, 0);
        }
        if !actions.children().is_empty() {
            self.body.pack_start(&actions, false, false, 0);
        }
        self.body.show_all();
    }

    /// The result line comes after the existing wallpaper command has finished.
    fn event(self: &Rc<Self>, line: &str) -> bool {
        let Ok(value) = serde_json::from_str::<Value>(line) else {
            return false;
        };
        match value["stage"].as_str() {
            Some("browser") => {
                let Some(url) = value["url"]
                    .as_str()
                    .filter(|url| url.starts_with("https://"))
                else {
                    return false;
                };
                self.phase.replace(Phase::Browser {
                    url: url.to_owned(),
                    opened: launch(url).is_ok(),
                });
            }
            Some("downloading") => {
                self.phase.replace(Phase::Saving);
            }
            Some("applying") => {
                self.phase.replace(Phase::Applying);
            }
            Some("syncing") => {
                self.phase.replace(Phase::Syncing);
            }
            Some("connected") => {
                self.phase.replace(Phase::Connected(
                    value["email"].as_str().unwrap_or_default().to_owned(),
                ));
            }
            Some("setup") => {
                self.phase.replace(Phase::Setup);
            }
            Some("saved") => self.saved.set(self.saved.get() + 1),
            Some("skipped") => {
                self.skipped.set(self.skipped.get() + 1);
                let name = value["name"].as_str().unwrap_or("Photo");
                let message = value["message"].as_str().unwrap_or("Could not download");
                self.last_skip
                    .replace(format!("{name} · {message}").chars().take(300).collect());
            }
            Some("finished") => {
                self.saved
                    .set(value["count"].as_u64().unwrap_or(self.saved.get()));
                let first = PathBuf::from(value["path"].as_str().unwrap_or_default());
                self.phase.replace(Phase::Finished {
                    first,
                    applied: value["applied"] == true,
                });
            }
            Some("error") => {
                let message = value["message"]
                    .as_str()
                    .unwrap_or("Check your Google connection and try again.");
                self.phase
                    .replace(Phase::Error(message.chars().take(350).collect()));
            }
            _ => return false,
        }
        self.draw();
        !self.busy()
    }

    fn choose_client(self: &Rc<Self>) {
        if self.chooser.borrow().is_some() {
            return;
        }
        let chooser = gtk::FileChooserNative::new(
            Some("Choose your Google OAuth client file"),
            Some(&self.window),
            gtk::FileChooserAction::Open,
            Some("Connect"),
            Some("Cancel"),
        );
        let filter = gtk::FileFilter::new();
        filter.set_name(Some("Google client JSON"));
        filter.add_pattern("*.json");
        chooser.add_filter(filter);
        let view = Rc::downgrade(self);
        chooser.connect_response(move |chooser, response| {
            if let Some(view) = view.upgrade() {
                view.chooser.take();
                if response == gtk::ResponseType::Accept
                    && let Some(file) = chooser.filename()
                {
                    view.run(Some(file));
                } else {
                    view.draw();
                }
            }
            chooser.destroy();
        });
        self.chooser.replace(Some(chooser.clone()));
        self.window.set_layer(Layer::Bottom);
        chooser.show();
    }

    fn start(self: &Rc<Self>) {
        self.run(None);
    }

    fn run(self: &Rc<Self>, client: Option<PathBuf>) {
        self.phase.replace(Phase::Opening);
        self.saved.set(0);
        self.skipped.set(0);
        self.last_skip.borrow_mut().clear();
        self.draw();
        let command = dmon();
        let mut argv = [command.as_str(), "account", self.task.details().0, "--json"]
            .map(OsStr::new)
            .to_vec();
        argv.extend(client.as_deref().map(|path| path.as_os_str()));
        let process = gio::Subprocess::newv(
            &argv,
            gio::SubprocessFlags::STDOUT_PIPE | gio::SubprocessFlags::STDERR_SILENCE,
        );
        let Ok(process) = process else {
            self.phase.replace(Phase::Error(
                "Couldn’t start the Dmon account command.".into(),
            ));
            return self.draw();
        };
        let stream = gio::DataInputStream::new(&process.stdout_pipe().expect("piped stdout"));
        let view = self.clone();
        glib::spawn_future_local(async move {
            let mut finished = false;
            while let Ok(Some(line)) = stream.read_line_utf8_future(glib::Priority::DEFAULT).await {
                if view.event(&line) {
                    finished = true;
                    break;
                }
            }
            if !finished {
                view.phase.replace(Phase::Error(
                    "The account command closed before it finished.".into(),
                ));
                view.draw();
            }
            let _ = process.wait_future().await;
        });
    }
}

pub fn open(hub: Handle, task: Task) {
    ui::close_later(hub);
    FLOWS.with(|flows| {
        for other in flows
            .borrow()
            .iter()
            .flatten()
            .filter(|flow| flow.task != task)
        {
            other.window.hide();
        }
    });
    if let Some(previous) = FLOWS.with(|flows| flows.borrow()[task as usize].clone()) {
        previous.window.show();
        return;
    }

    let (_, title, symbol, namespace) = task.details();
    let window = gtk::Window::new(gtk::WindowType::Toplevel);
    window.set_title(title);
    window.set_decorated(false);
    window.set_resizable(false);
    window.set_app_paintable(true);
    let screen = WidgetExt::screen(&window);
    window.set_visual(
        screen
            .as_ref()
            .and_then(|screen| screen.rgba_visual())
            .as_ref(),
    );
    ui::set_class(&window, "dmon-hub-flow", true);
    window.init_layer_shell();
    window.set_namespace(namespace);
    window.set_layer(Layer::Overlay);
    window.set_keyboard_mode(KeyboardMode::OnDemand);
    window.set_anchor(Edge::Top, true);
    window.set_anchor(Edge::Right, true);
    window.set_layer_shell_margin(Edge::Top, 12);
    window.set_layer_shell_margin(Edge::Right, 12);
    if let Some(monitor) = anchor::active_monitor(&window) {
        window.set_monitor(&monitor);
    }
    if let Some(screen) = screen {
        let css = gtk::CssProvider::new();
        let path = host::popup_dir("hub").join("styles.css");
        if css.load_from_path(&path.to_string_lossy()).is_ok() {
            gtk::StyleContext::add_provider_for_screen(
                &screen,
                &css,
                gtk::STYLE_PROVIDER_PRIORITY_APPLICATION,
            );
            window.connect_destroy(move |_| {
                gtk::StyleContext::remove_provider_for_screen(&screen, &css)
            });
        }
    }

    let panel = column(15, "hub-flow-panel");
    let header = row_box(10, "hub-flow-header");
    let icon = gtk::Image::from_icon_name(Some(symbol), gtk::IconSize::LargeToolbar);
    header.pack_start(&middle(icon), false, false, 0);
    header.pack_start(&text(title, "hub-flow-title"), true, true, 0);
    let close = gtk::Button::from_icon_name(Some("window-close-symbolic"), gtk::IconSize::Button);
    ui::accessible_name(&close, "Close");
    header.pack_end(&close, false, false, 0);
    panel.pack_start(&header, false, false, 0);
    let body = column(10, "");
    panel.pack_start(&body, false, false, 0);
    window.add(&panel);

    let view = Rc::new(Flow {
        task,
        window,
        body,
        phase: RefCell::new(Phase::Opening),
        chooser: RefCell::default(),
        saved: Cell::new(0),
        skipped: Cell::new(0),
        last_skip: RefCell::default(),
    });
    let weak = Rc::downgrade(&view);
    close.connect_clicked(move |_| {
        if let Some(view) = weak.upgrade() {
            view.close();
        }
    });
    let weak = Rc::downgrade(&view);
    view.window.connect_delete_event(move |_, _| {
        if let Some(view) = weak.upgrade() {
            view.close();
        }
        glib::Propagation::Stop
    });
    let weak = Rc::downgrade(&view);
    view.window.connect_key_press_event(move |_, event| {
        if event.keyval() == gdk::keys::constants::Escape
            && let Some(view) = weak.upgrade()
        {
            view.close();
            return glib::Propagation::Stop;
        }
        glib::Propagation::Proceed
    });
    FLOWS.with(|flows| flows.borrow_mut()[task as usize] = Some(view.clone()));
    view.start();
    view.window.show_all();
}
