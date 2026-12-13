//! The camera window: header, rail, viewfinder, capture dock and their state.
mod build;
mod capture;
mod inspector;
mod menus;
mod preferences;
mod state;

use crate::camera::{self, Camera, Encoding, Event};
use crate::gallery::Gallery;
use crate::imaging::{Image, Point};
use crate::settings::Settings;
use crate::view::{Aperture, Shutter, StatusDot, Viewfinder};
use crate::widgets::{self, Choice, Face, Icon, Number, Slider};
use gtk::prelude::*;
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::{Duration, Instant};

pub const PHOTO: usize = 0;
pub const VIDEO: usize = 1;
pub const PORTRAIT: usize = 2;
pub const DOCUMENT: usize = 3;
pub const BARCODE: usize = 4;
pub const MEDIA: usize = 5;
pub const SETTINGS: usize = 6;

pub struct RailItem {
    pub button: gtk::ToggleButton,
    pub face: Face,
    pub title: &'static str,
}

pub struct Tool {
    pub button: gtk::Button,
    pub face: Face,
}

pub struct Toggle {
    pub button: gtk::ToggleButton,
    pub face: Face,
}

pub struct Ui {
    pub window: gtk::Window,
    pub notice: gtk::Label,
    // header
    pub masthead: gtk::Box,
    pub mark: gtk::Image,
    pub tagline: gtk::Label,
    pub dot: StatusDot,
    pub activity: gtk::Label,
    pub studio_toggle: gtk::ToggleButton,
    pub close: gtk::Button,
    // rail
    pub rail: gtk::Box,
    pub nav: Vec<RailItem>,
    pub storage_card: gtk::Box,
    pub storage_text: gtk::Label,
    pub storage_meter: gtk::ProgressBar,
    pub rail_toggle: gtk::ToggleButton,
    // pages
    pub pages: gtk::Stack,
    pub camera_page: gtk::Box,
    // stage
    pub stage: gtk::EventBox,
    pub overlay: gtk::Overlay,
    pub view: Viewfinder,
    pub standby: gtk::Box,
    pub standby_inner: gtk::Box,
    pub aperture: Aperture,
    pub standby_title: gtk::Label,
    pub standby_detail: gtk::Label,
    pub start: gtk::Button,
    pub start_face: Face,
    pub privacy: gtk::Label,
    pub toolbar: gtk::EventBox,
    pub tools: gtk::Box,
    pub timer_tool: Tool,
    pub aspect_tool: Tool,
    pub grid_tool: Toggle,
    pub mirror_tool: Toggle,
    pub size_tool: Tool,
    pub rate_tool: Tool,
    pub power: gtk::Button,
    pub full: gtk::Button,
    pub chip: gtk::Label,
    // filmstrip and dock
    pub filmstrip: gtk::Box,
    pub open_gallery: gtk::Button,
    pub dock: gtk::Box,
    pub latest: gtk::Button,
    pub latest_picture: gtk::Image,
    pub film_toggle: gtk::ToggleButton,
    pub tally: gtk::Label,
    pub segments: Vec<(gtk::ToggleButton, Face)>,
    pub mode_note: gtk::Label,
    pub shutter: Shutter,
    pub storage: gtk::Label,
    pub pause: gtk::Button,
    pub pause_face: Face,
    pub context: gtk::Button,
    pub context_face: Face,
    pub switch_mode: gtk::Button,
    pub switch_icon: Icon,
    pub switch_camera: gtk::Button,
}

pub struct Studio {
    pub panel: gtk::Box,
    pub close: gtk::Button,
    pub connection: gtk::Label,
    pub devices: Choice,
    pub formats: Choice,
    pub rate_row: gtk::Box,
    pub rates: Choice,
    pub mode_heading: gtk::Label,
    pub filter_section: gtk::Box,
    pub filter_tiles: Vec<(gtk::ToggleButton, gtk::Image)>,
    pub adjust_section: gtk::Box,
    /// Manual focus, exposure, white balance, camera zoom.
    pub numbers: Vec<(gtk::Box, Number)>,
    /// Camera brightness, contrast and saturation.
    pub camera_sliders: Vec<(gtk::Box, Slider, u32)>,
    pub software: gtk::Box,
    pub zoom: Slider,
    pub brightness: Slider,
    pub contrast: Slider,
    pub saturation: Slider,
    pub intensity: Slider,
    pub rotation: Choice,
    pub grid: Toggle,
    pub mirror: Toggle,
    pub fill: Toggle,
    pub framing: Toggle,
    pub histogram: Toggle,
    pub photo_controls: gtk::Box,
    pub format: Choice,
    pub jpeg_quality: Number,
    pub aspect: Choice,
    pub timer: Choice,
    pub burst: Number,
    pub portrait_controls: gtk::Box,
    pub blur: Number,
    pub foreground: Number,
    pub background_choose: gtk::Button,
    pub background_clear: gtk::Button,
    pub compare: gtk::Button,
    pub video_controls: gtk::Box,
    pub mics: Choice,
    pub encoders: Choice,
    pub quality: Choice,
    pub bitrate: Number,
    pub mute: Toggle,
    pub meter: gtk::ProgressBar,
    pub document_controls: gtk::Box,
    pub page_list: gtk::ListBox,
    pub page_up: gtk::Button,
    pub page_down: gtk::Button,
    pub page_remove: gtk::Button,
    pub export_pdf: gtk::Button,
    pub export_page: gtk::Button,
    pub ocr: gtk::Button,
    pub code_controls: gtk::Box,
    pub history_list: gtk::ListBox,
    pub decoded: gtk::TextView,
    pub copy_code: gtk::Button,
    pub open_link: gtk::Button,
}

pub struct Preferences {
    pub default_mode: Choice,
    pub flags: Vec<(gtk::Switch, &'static str)>,
    pub density: Choice,
    pub theme_name: gtk::Label,
    pub folders: Vec<(gtk::Button, &'static str, &'static str)>,
    pub pattern: gtk::Entry,
    pub shortcuts: Vec<gtk::Entry>,
}

pub struct App {
    pub ui: Ui,
    pub studio: Studio,
    pub prefs_ui: Preferences,
    pub gallery: Rc<Gallery>,
    pub prefs: Rc<Settings>,
    pub camera: RefCell<Camera>,
    pub encodings: Vec<Encoding>,
    pub usable: RefCell<Vec<Encoding>>,
    pub microphones: RefCell<Vec<(String, String)>>,
    pub current: Cell<usize>,
    pub last_camera_mode: Cell<usize>,
    pub wanted: Cell<bool>,
    pub minimized: Cell<bool>,
    pub suspended: Cell<bool>,
    pub processing: Cell<bool>,
    pub closing: Cell<bool>,
    pub fullscreen: Cell<bool>,
    pub wide: Cell<bool>,
    pub studio_open: Cell<bool>,
    pub studio_chosen: Cell<bool>,
    pub studio_auto: Cell<bool>,
    pub was_live: Cell<bool>,
    pub was_recording: Cell<bool>,
    /// Set while the program itself moves toggles, so their handlers stay quiet.
    pub syncing: Cell<bool>,
    pub filter: Cell<usize>,
    pub fly: Cell<bool>,
    pub failure: RefCell<String>,
    pub burst_left: Cell<i32>,
    pub countdown: Cell<i32>,
    pub timer: RefCell<Option<glib::SourceId>>,
    pub analyzing: Cell<bool>,
    pub analysed: Cell<Instant>,
    pub revision: Cell<u32>,
    pub pages_scanned: RefCell<Vec<Image>>,
    pub codes: RefCell<Vec<String>>,
    pub background: RefCell<Option<Image>>,
    pub comparison: RefCell<Option<(Image, Image)>>,
    pub corners: Cell<Option<[Point; 4]>>,
    pub free_space: RefCell<String>,
    pub notice_revision: Cell<u32>,
    pub tray: RefCell<Option<crate::tray::Tray>>,
    pub last_wake: Cell<Instant>,
    pub faded: Cell<bool>,
    pub window_size: Cell<(i32, i32)>,
}

impl App {
    pub fn new() -> Rc<App> {
        let (sender, receiver) = glib::MainContext::channel(glib::Priority::DEFAULT);
        let prefs = Rc::new(Settings::open());
        let (ui, gallery) = build::build(&prefs);
        let studio = inspector::build(&ui, &prefs);
        let prefs_ui = preferences::build(&ui, &prefs);
        let app = Rc::new(App {
            ui,
            studio,
            prefs_ui,
            gallery,
            camera: RefCell::new(Camera::new(sender)),
            encodings: camera::encodings(),
            usable: Default::default(),
            microphones: Default::default(),
            current: Cell::new(PHOTO),
            last_camera_mode: Cell::new(PHOTO),
            wanted: Cell::new(false),
            minimized: Cell::new(false),
            suspended: Cell::new(false),
            processing: Cell::new(false),
            closing: Cell::new(false),
            fullscreen: Cell::new(false),
            wide: Cell::new(false),
            studio_open: Cell::new(false),
            studio_chosen: Cell::new(false),
            studio_auto: Cell::new(false),
            was_live: Cell::new(false),
            was_recording: Cell::new(false),
            syncing: Cell::new(false),
            filter: Cell::new(0),
            fly: Cell::new(false),
            failure: Default::default(),
            burst_left: Cell::new(0),
            countdown: Cell::new(0),
            timer: Default::default(),
            analyzing: Cell::new(false),
            analysed: Cell::new(Instant::now()),
            revision: Cell::new(0),
            pages_scanned: Default::default(),
            codes: Default::default(),
            background: Default::default(),
            comparison: Default::default(),
            corners: Cell::new(None),
            free_space: Default::default(),
            notice_revision: Cell::new(0),
            tray: Default::default(),
            last_wake: Cell::new(Instant::now()),
            faded: Cell::new(false),
            window_size: Cell::new((0, 0)),
            prefs,
        });
        let events = app.clone();
        receiver.attach(None, move |event| {
            events.event(event);
            glib::ControlFlow::Continue
        });
        app.start();
        app
    }

    fn start(self: &Rc<Self>) {
        inspector::connect(self);
        preferences::connect(self);
        build::connect(self);
        menus::connect(self);
        self.refresh_devices();
        self.refresh_microphones();
        self.set_mode(self.prefs.int("defaultMode", 0).clamp(0, 4) as usize);
        self.update_storage();
        let app = self.clone();
        glib::timeout_add_local(Duration::from_millis(3500), move || {
            app.update_storage();
            glib::ControlFlow::Continue
        });
        let app = self.clone();
        glib::timeout_add_local(Duration::from_millis(250), move || {
            app.tick();
            glib::ControlFlow::Continue
        });
        if self.prefs.flag("startup", false) {
            self.wanted.set(true);
            let app = self.clone();
            glib::idle_add_local_once(move || {
                app.enable_camera(true);
                app.update_state();
            });
        }
        self.gallery.refresh();
        self.refresh_filters();
        self.update_state();
    }

    pub fn enable_camera(&self, on: bool) {
        let result = self.camera.borrow_mut().enable(on);
        if let Err(error) = result {
            self.wanted.set(false);
            *self.failure.borrow_mut() = error;
        }
    }

    fn event(self: &Rc<Self>, event: Event) {
        match event {
            Event::Frame(generation) => {
                let first = self.camera.borrow_mut().receive(generation);
                let Some(first) = first else { return };
                let frame = self.camera.borrow().frame.clone();
                if let Some(frame) = frame {
                    self.ui.view.show(&frame);
                    self.analyse(frame);
                }
                if first {
                    self.update_hardware();
                    self.update_state();
                }
            }
            Event::Ended(generation, message) => {
                let reason = self.camera.borrow_mut().ended(generation, &message);
                if let Some(reason) = reason {
                    self.camera_failed(reason);
                }
            }
            Event::Level(level) => self.studio.meter.set_fraction(level as f64 / 100.0),
            Event::VideoDone(result) => {
                self.camera.borrow_mut().video_done();
                match result {
                    Ok(path) => self.added(&path),
                    Err(error) => self.status(&error, true),
                }
                self.update_state();
            }
        }
    }

    pub fn camera_failed(self: &Rc<Self>, message: String) {
        self.burst_left.set(0);
        self.wanted.set(false);
        // with no picture, the standby screen already explains the failure
        *self.failure.borrow_mut() = message;
        self.update_state();
    }

    fn tick(self: &Rc<Self>) {
        let failure = self.camera.borrow_mut().tick();
        if let Some(message) = failure {
            self.camera_failed(message);
        }
        if self.camera.borrow().recording() {
            self.update_state();
        }
        // floating controls step aside from a live picture left alone
        if self.was_live.get() && !self.faded.get() && self.last_wake.get().elapsed() > Duration::from_millis(2800) {
            let focused = self.ui.window.focused_widget().is_some_and(|w| w.is_ancestor(&self.ui.toolbar));
            if !focused {
                self.fade(false);
            }
        }
    }

    pub fn fade(self: &Rc<Self>, shown: bool) {
        if self.faded.get() != shown {
            return;
        }
        self.faded.set(!shown);
        let duration = crate::theme::animation(if shown { 120 } else { 420 }).max(1) as f64;
        let start = Instant::now();
        let from = self.ui.toolbar.opacity();
        let to = if shown { 1.0 } else { 0.0 };
        let app = self.clone();
        glib::timeout_add_local(Duration::from_millis(16), move || {
            if app.faded.get() == shown {
                return glib::ControlFlow::Break;
            }
            let t = (start.elapsed().as_millis() as f64 / duration).min(1.0);
            app.ui.toolbar.set_opacity(from + (to - from) * t);
            app.ui.chip.set_opacity(from + (to - from) * t);
            if t < 1.0 { glib::ControlFlow::Continue } else { glib::ControlFlow::Break }
        });
    }

    pub fn wake(self: &Rc<Self>) {
        self.last_wake.set(Instant::now());
        self.fade(true);
    }

    pub fn status(self: &Rc<Self>, message: &str, error: bool) {
        let revision = self.notice_revision.get().wrapping_add(1);
        self.notice_revision.set(revision);
        self.ui.notice.set_text(message);
        widgets::set_class(&self.ui.notice, "error", error);
        self.ui.notice.set_visible(!message.is_empty());
        self.place_notice();
    }

    pub fn place_notice(&self) {
        let dock = self.current.get() <= BARCODE && self.ui.dock.is_visible();
        self.ui.notice.set_margin_bottom(if dock { 132 + 26 } else { 18 });
    }

    /// The path a new capture of this kind should be written to.
    pub fn new_path(&self, mode: usize, extension: &str) -> Option<std::path::PathBuf> {
        let directory = self.directory(mode);
        crate::imaging::storage_path(&directory, &self.prefs.text("datePattern", "yyyyMMdd-HHmmss"), extension)
    }

    pub fn directory(&self, mode: usize) -> std::path::PathBuf {
        let key = match mode {
            VIDEO => "videoDir",
            DOCUMENT => "documentDir",
            _ => "photoDir",
        };
        crate::gallery::folder(&self.prefs, key)
    }

    pub fn update_storage(&self) {
        let directory = self.directory(match self.current.get() {
            VIDEO => VIDEO,
            DOCUMENT => DOCUMENT,
            _ => PHOTO,
        });
        let disk = crate::system::disk(&directory).or_else(|| crate::system::disk(&crate::settings::home()));
        let text = disk.map_or("Storage unavailable".to_string(), |d| format!("{} free", crate::system::size_text(d.0)));
        self.ui.storage.set_text(&text);
        self.ui.storage_text.set_text(&text);
        self.ui.storage_meter.set_fraction(match disk {
            Some((free, total)) if total > 0 => 1.0 - free as f64 / total as f64,
            _ => 0.0,
        });
        *self.free_space.borrow_mut() = text;
        self.update_context();
    }
}
