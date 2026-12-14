use gtk::prelude::*;
use serde::{Deserialize, Serialize};
use std::{cell::RefCell, path::PathBuf, rc::Rc};

#[derive(Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct Preferences {
    pub face: String,
    pub seconds: bool,
    pub smooth: bool,
    pub numerals: bool,
    pub twelve: bool,
    pub expanded: bool,
    pub location: String,
    pub cities: Vec<String>,
}
impl Default for Preferences {
    fn default() -> Self {
        Self {
            face: "Dmon Signature".into(),
            seconds: true,
            smooth: false,
            numerals: false,
            twelve: false,
            expanded: false,
            location: String::new(),
            cities: ["America/New_York", "Europe/London", "Asia/Tokyo"]
                .map(String::from)
                .to_vec(),
        }
    }
}
impl Preferences {
    fn path() -> PathBuf {
        crate::clock::config_home().join("dmon-clock/preferences.json")
    }
    pub fn load() -> Rc<RefCell<Self>> {
        Rc::new(RefCell::new(
            std::fs::read(Self::path())
                .ok()
                .and_then(|b| serde_json::from_slice(&b).ok())
                .unwrap_or_default(),
        ))
    }
    pub fn save(&self) {
        let path = Self::path();
        let result = (|| -> std::io::Result<()> {
            let parent = path.parent().unwrap();
            std::fs::create_dir_all(parent)?;
            let file = tempfile::NamedTempFile::new_in(parent)?;
            serde_json::to_writer(&file, self)?;
            file.persist(path)?;
            Ok(())
        })();
        if let Err(e) = result {
            eprintln!("Clock preferences: {e}");
        }
    }
}
pub type Settings = Rc<RefCell<Preferences>>;
pub fn icon(name: &str, tip: &str) -> gtk::Button {
    let b = gtk::Button::new();
    let i = gtk::Image::from_icon_name(Some(name), gtk::IconSize::Button);
    i.set_pixel_size(22);
    if matches!(
        name,
        "globe-symbolic" | "appointment-soon-symbolic" | "media-playback-start-symbolic"
    ) {
        let glyph = name.to_owned();
        let area = gtk::DrawingArea::new();
        area.set_size_request(24, 24);
        area.connect_draw(move |w, c| {
            use std::f64::consts::TAU;
            let fg = w.style_context().color(w.state_flags());
            c.set_source_rgba(fg.red(), fg.green(), fg.blue(), fg.alpha());
            c.set_line_width(1.6);
            c.set_line_cap(gtk::cairo::LineCap::Round);
            c.translate(
                f64::from(w.allocated_width()) / 2.,
                f64::from(w.allocated_height()) / 2.,
            );
            match glyph.as_str() {
                "globe-symbolic" => {
                    c.arc(0., 0., 8.8, 0., TAU);
                    let _ = c.stroke();
                    let _ = c.save();
                    c.scale(0.48, 1.);
                    c.arc(0., 0., 8.8, 0., TAU);
                    let _ = c.restore();
                    let _ = c.stroke();
                    for y in [-3., 3.] {
                        c.move_to(-8., y);
                        c.line_to(8., y);
                        let _ = c.stroke();
                    }
                }
                "appointment-soon-symbolic" => {
                    for y in [-8., 8.] {
                        c.move_to(-6., y);
                        c.line_to(6., y);
                        let _ = c.stroke();
                    }
                    c.move_to(-5., -7.);
                    c.curve_to(-5., -2., -1., -1., 0., 0.);
                    c.curve_to(1., 1., 5., 2., 5., 7.);
                    c.move_to(5., -7.);
                    c.curve_to(5., -2., 1., -1., 0., 0.);
                    c.curve_to(-1., 1., -5., 2., -5., 7.);
                    let _ = c.stroke();
                }
                _ => {
                    c.arc(0., 1.5, 7.6, 0., TAU);
                    let _ = c.stroke();
                    c.move_to(-2., -9.);
                    c.line_to(2., -9.);
                    c.move_to(0., -9.);
                    c.line_to(0., -6.5);
                    c.move_to(0., 2.);
                    c.line_to(3., -1.);
                    let _ = c.stroke();
                }
            }
            gtk::glib::Propagation::Proceed
        });
        b.set_image(Some(&area));
    } else {
        b.set_image(Some(&i));
    }
    b.set_tooltip_text(Some(tip));
    if let Some(a) = b.accessible() {
        a.set_name(tip);
    }
    b.style_context().add_class("icon-control");
    b
}
pub fn options(page: &gtk::Box, p: &Settings) {
    for (text, get) in [
        (
            "Show seconds",
            (|p: &mut Preferences| &mut p.seconds) as fn(&mut Preferences) -> &mut bool,
        ),
        ("Smooth second hand", |p| &mut p.smooth),
        ("Hour numerals", |p| &mut p.numerals),
        ("12-hour time", |p| &mut p.twelve),
        ("Expand navigation", |p| &mut p.expanded),
    ] {
        let b = gtk::CheckButton::with_label(text);
        b.set_active(*get(&mut p.borrow_mut()));
        let p = p.clone();
        b.connect_toggled(move |b| {
            let mut p = p.borrow_mut();
            *get(&mut p) = b.is_active();
            p.save();
        });
        page.pack_start(&b, false, false, 0);
    }
}

/// Two reusable labels per tile let GTK animate a changed digit pair once.
pub struct FlipTime {
    pub widget: gtk::Box,
    tiles: Vec<gtk::Stack>,
    period: gtk::Label,
}
impl FlipTime {
    pub fn new() -> Self {
        let widget = gtk::Box::new(gtk::Orientation::Horizontal, 6);
        widget.set_halign(gtk::Align::Center);
        widget.set_no_show_all(true);
        let mut tiles = Vec::new();
        for _ in 0..3 {
            let tile = gtk::Stack::new();
            tile.set_transition_type(gtk::StackTransitionType::SlideDown);
            tile.set_transition_duration(130);
            for name in ["front", "back"] {
                let digit = gtk::Label::new(Some("00"));
                digit.style_context().add_class("flip-tile");
                tile.add_named(&digit, name);
            }
            widget.add(&tile);
            tile.show_all();
            tiles.push(tile);
        }
        let period = gtk::Label::new(None);
        widget.add(&period);
        Self {
            widget,
            tiles,
            period,
        }
    }
    pub fn update(&self, time: chrono::DateTime<chrono::Local>, prefs: &Preferences) {
        let visible = prefs.face == "Flip Clock";
        self.widget.set_visible(visible);
        if !visible {
            return;
        }
        for (i, (tile, format)) in self
            .tiles
            .iter()
            .zip([if prefs.twelve { "%I" } else { "%H" }, "%M", "%S"])
            .enumerate()
        {
            tile.set_visible(i < 2 || prefs.seconds);
            let value = time.format(format).to_string();
            if tile
                .visible_child()
                .and_then(|w| w.downcast::<gtk::Label>().ok())
                .is_some_and(|l| l.text() == value)
            {
                continue;
            }
            let next = if tile.visible_child_name().as_deref() == Some("front") {
                "back"
            } else {
                "front"
            };
            if let Some(label) = tile
                .child_by_name(next)
                .and_then(|w| w.downcast::<gtk::Label>().ok())
            {
                label.set_text(&value);
                tile.set_visible_child_name(next);
            }
        }
        self.period.set_visible(prefs.twelve);
        self.period.set_text(&time.format("%p").to_string());
    }
}
