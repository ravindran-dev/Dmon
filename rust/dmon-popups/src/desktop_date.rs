//! The desktop date card and the agenda line shared by calendar shapes.
use crate::account::{self, format};
use crate::ui::{boxed, label, set_class};
use gtk::Orientation::{Horizontal, Vertical};
use gtk::glib::DateTime;
use gtk::prelude::*;

pub struct DateCard {
    pub root: gtk::Box,
    month: gtk::Label,
    day: gtk::Label,
    weekday: gtk::Label,
    summary: gtk::Label,
}

impl DateCard {
    pub fn new() -> Self {
        let root = boxed(Vertical, 0, &["desktop-date"]);
        root.set_size_request(154, 154);
        root.set_halign(gtk::Align::Center);
        root.set_valign(gtk::Align::Center);

        let header = boxed(Horizontal, 7, &["desktop-date-header"]);
        let icon = gtk::Image::from_icon_name(Some("x-office-calendar-symbolic"), gtk::IconSize::Menu);
        icon.set_pixel_size(14);
        header.pack_start(&icon, false, false, 0);
        let month = label("", &["desktop-date-month"], 0.0);
        month.set_ellipsize(gtk::pango::EllipsizeMode::End);
        header.pack_start(&month, true, true, 0);
        root.pack_start(&header, false, false, 0);

        let date = boxed(Vertical, 0, &["desktop-date-main"]);
        date.set_valign(gtk::Align::Center);
        let day = label("", &["desktop-date-day"], 0.0);
        let weekday = label("", &["desktop-date-weekday"], 0.0);
        weekday.set_ellipsize(gtk::pango::EllipsizeMode::End);
        date.pack_start(&day, false, false, 0);
        date.pack_start(&weekday, false, false, 0);
        root.pack_start(&date, true, true, 0);

        let summary = label("", &["desktop-date-agenda"], 0.0);
        summary.set_ellipsize(gtk::pango::EllipsizeMode::End);
        root.pack_start(&summary, false, false, 0);
        Self { root, month, day, weekday, summary }
    }

    pub fn update(&self, now: &DateTime) {
        let title = format(now, "%B %Y");
        if self.month.text() != title {
            self.month.set_text(&title);
        }
        let day = now.day_of_month().to_string();
        if self.day.text() != day {
            self.day.set_text(&day);
        }
        let weekday = format(now, "%A");
        if self.weekday.text() != weekday {
            self.weekday.set_text(&weekday);
        }
        let (summary, has_events) = event_summary(now);
        if self.summary.text() != summary {
            self.summary.set_text(&summary);
            self.summary.set_tooltip_text(has_events.then_some(&summary));
        }
        set_class(&self.summary, "has-events", has_events);
    }
}

pub fn event_summary(now: &DateTime) -> (String, bool) {
    let Some(account) = account::cached() else { return ("No events".into(), false) };
    let events = account::events(&account);
    let today = account::day_number(now);
    let mut todays_events = events.iter()
        .filter(|event| account::day_number(&event.start) <= today && today <= account::day_number(&event.end));
    match todays_events.next() {
        None => ("No events".into(), false),
        Some(first) => match todays_events.count() {
            0 => (first.title.clone(), true),
            n => (format!("{} events", n + 1), true),
        },
    }
}
