//! The desktop date card and the agenda line shared by calendar shapes.
use crate::account::{self, format};
use crate::ui::{self, boxed, label, set_class};
use gtk::Orientation::{Horizontal, Vertical};
use gtk::cairo::{Context, LinearGradient};
use gtk::gdk::RGBA;
use gtk::glib::{self, DateTime};
use gtk::prelude::*;
use std::cell::{Cell, RefCell};
use std::f64::consts::{FRAC_PI_2, PI};
use std::time::SystemTime;

pub struct DateCard {
    pub root: gtk::Box,
    month: gtk::Label,
    year: gtk::Label,
    day: gtk::Label,
    weekday: gtk::Label,
    week: [gtk::Label; 7],
    date: Cell<Option<(i32, i32, i32)>>,
    summary: gtk::Label,
}

impl DateCard {
    pub fn new() -> Self {
        let root = boxed(Vertical, 0, &["desktop-date"]);
        root.set_size_request(154, 154);
        root.set_halign(gtk::Align::Center);
        root.set_valign(gtk::Align::Center);

        let header = boxed(Horizontal, 6, &["desktop-date-header"]);
        let icon = gtk::Image::from_icon_name(Some("x-office-calendar-symbolic"), gtk::IconSize::Menu);
        icon.set_pixel_size(12);
        icon.style_context().add_class("desktop-date-icon");
        header.pack_start(&icon, false, false, 0);
        let month = label("", &["desktop-date-month"], 0.0);
        month.set_ellipsize(gtk::pango::EllipsizeMode::End);
        header.pack_start(&month, true, true, 0);
        let year = label("", &["desktop-date-year"], 1.0);
        header.pack_end(&year, false, false, 0);
        root.pack_start(&header, false, false, 0);

        let main = boxed(Horizontal, 5, &["desktop-date-main"]);
        main.set_baseline_position(gtk::BaselinePosition::Center);
        let day = label("", &["desktop-date-day"], 0.0);
        main.pack_start(&day, false, false, 0);
        let weekday = label("", &["desktop-date-weekday"], 1.0);
        weekday.set_valign(gtk::Align::Center);
        weekday.set_ellipsize(gtk::pango::EllipsizeMode::End);
        main.pack_end(&weekday, true, true, 0);
        root.pack_start(&main, true, true, 0);

        let week_row = boxed(Horizontal, 2, &["desktop-date-week"]);
        week_row.set_homogeneous(true);
        let week = std::array::from_fn(|_| {
            let cell = label("", &["desktop-date-week-day"], 0.5);
            week_row.pack_start(&cell, true, true, 0);
            cell
        });
        root.pack_start(&week_row, false, false, 0);

        let summary = label("", &["desktop-date-agenda"], 0.0);
        summary.set_ellipsize(gtk::pango::EllipsizeMode::End);
        let footer = boxed(Vertical, 0, &["desktop-date-footer"]);
        footer.pack_start(&summary, false, false, 0);
        root.pack_start(&footer, false, false, 0);
        let footer_ref = footer.downgrade();
        root.connect_draw(move |card, cr| {
            if let Some(footer) = footer_ref.upgrade() {
                draw_sheet(card, &footer, cr);
            }
            glib::Propagation::Proceed
        });
        Self { root, month, year, day, weekday, week, date: Cell::new(None), summary }
    }

    pub fn update(&self, now: &DateTime) {
        let date = (now.year(), now.month(), now.day_of_month());
        if self.date.replace(Some(date)) != Some(date) {
            self.month.set_text(&format(now, "%B"));
            self.year.set_text(&now.year().to_string());
            self.day.set_text(&now.day_of_month().to_string());
            self.weekday.set_text(&format(now, "%A"));
            let weekday = now.day_of_week() - 1;
            for (index, cell) in self.week.iter().enumerate() {
                if let Ok(day) = now.add_days(index as i32 - weekday) {
                    cell.set_text(&day.day_of_month().to_string());
                    ui::accessible_name(cell, &format(&day, "%A %-d %B"));
                    set_class(cell, "today", index as i32 == weekday);
                }
            }
        }
        let (summary, has_events) = event_summary(now);
        if self.summary.text() != summary {
            self.summary.set_text(&summary);
            self.summary.set_tooltip_text(has_events.then_some(&summary));
        }
        set_class(&self.summary, "has-events", has_events);
    }
}

fn draw_sheet(card: &gtk::Box, footer: &gtk::Box, cr: &Context) {
    let Some((_, seam)) = footer.translate_coordinates(card, 0, 0) else { return };
    let style = card.style_context();
    let (Some(paper), Some(surface), Some(agenda), Some(outline), Some(rule)) = (
        style.lookup_color("date_paper"),
        style.lookup_color("date_surface"),
        style.lookup_color("date_footer"),
        style.lookup_color("date_outline"),
        style.lookup_color("date_rule"),
    ) else { return };
    let w = f64::from(card.allocated_width());
    let h = f64::from(card.allocated_height());
    let (left, top, right, bottom) = (2.5, 2.5, w - 2.5, h - 2.5);
    let seam = f64::from(seam) + 0.5;
    let (shoulder_left, shoulder_right, base, notch) = (29.0, 21.0, 15.0, 5.5);

    cr.new_path();
    cr.arc(left + shoulder_left, top + shoulder_left, shoulder_left, PI, 1.5 * PI);
    cr.arc(right - shoulder_right, top + shoulder_right, shoulder_right, 1.5 * PI, 2.0 * PI);
    cr.arc_negative(right, seam, notch, -FRAC_PI_2, -1.5 * PI);
    cr.arc(right - base, bottom - base, base, 0.0, FRAC_PI_2);
    cr.arc(left + base, bottom - base, base, FRAC_PI_2, PI);
    cr.arc_negative(left, seam, notch, FRAC_PI_2, -FRAC_PI_2);
    cr.close_path();

    let Ok(edge) = cr.copy_path() else { return };
    let _ = cr.save();
    cr.clip();
    let gradient = LinearGradient::new(left, top, right, seam);
    gradient.add_color_stop_rgb(0.0, paper.red(), paper.green(), paper.blue());
    gradient.add_color_stop_rgb(1.0, surface.red(), surface.green(), surface.blue());
    let _ = cr.set_source(&gradient);
    let _ = cr.paint();
    source_color(cr, agenda);
    cr.rectangle(left, seam, right - left, bottom - seam);
    let _ = cr.fill();
    let _ = cr.restore();

    let _ = cr.save();
    cr.append_path(&edge);
    source_color(cr, outline);
    cr.set_line_width(1.0);
    let _ = cr.stroke();
    source_color(cr, rule);
    cr.set_dash(&[2.0, 3.0], 0.0);
    cr.move_to(left + notch + 3.0, seam);
    cr.line_to(right - notch - 3.0, seam);
    let _ = cr.stroke();
    let _ = cr.restore();
}

fn source_color(cr: &Context, color: RGBA) {
    cr.set_source_rgba(color.red(), color.green(), color.blue(), color.alpha());
}

struct Agenda {
    day: i64,
    modified: Option<SystemTime>,
    summary: (String, bool),
}

thread_local! {
    static AGENDA: RefCell<Option<Agenda>> = const { RefCell::new(None) };
}

pub fn event_summary(now: &DateTime) -> (String, bool) {
    let day = account::day_number(now);
    let modified = std::fs::metadata(account::cache_dir().join("account.json"))
        .and_then(|metadata| metadata.modified()).ok();
    AGENDA.with_borrow_mut(|memo| {
        if let Some(agenda) = memo.as_ref().filter(|agenda| agenda.day == day && agenda.modified == modified) {
            return agenda.summary.clone();
        }
        let summary = read_agenda(day);
        *memo = Some(Agenda { day, modified, summary: summary.clone() });
        summary
    })
}

fn read_agenda(today: i64) -> (String, bool) {
    let Some(account) = account::cached() else { return ("No events".into(), false) };
    let events = account::events(&account);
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
