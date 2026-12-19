//! Month view, live clock and the connected Google agenda.
use crate::account::{self, Date, Event, STALE_AFTER, date_of, day_number, describe, events, format, now, status};
use crate::host::{Handle, Popup};
use crate::ui::{self, boxed, label};
use crate::{motion, util};
use gtk::gdk::{self, keys::constants as key};
use gtk::gio;
use gtk::glib::{self, DateTime};
use gtk::pango;
use gtk::prelude::*;
use gtk_layer_shell::KeyboardMode;
use serde_json::Value;
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;
use std::time::Duration;

fn noon(year: i32, month: i32, day: i32) -> DateTime {
    DateTime::from_local(year, month, day, 12, 0, 0.0).expect("valid calendar date")
}

/// Six Monday-first weeks, so the height never changes while paging.
pub(crate) fn weeks(year: i32, month: i32) -> Vec<Vec<DateTime>> {
    let first = noon(year, month, 1);
    let start = first.add_days(1 - first.day_of_week()).expect("in range");
    (0..6).map(|w| (0..7).map(|d| start.add_days(w * 7 + d).expect("in range")).collect()).collect()
}

fn shifted(year: i32, month: i32, by: i32) -> (i32, i32) {
    let total = year * 12 + month - 1 + by;
    (total.div_euclid(12), total.rem_euclid(12) + 1)
}

/// Titles per day, including every day of multi-day events.
fn busy_days(events: &[Event]) -> HashMap<Date, Vec<String>> {
    let mut days: HashMap<Date, Vec<String>> = HashMap::new();
    for event in events {
        let mut last = event.end.clone();
        if last.to_unix() > event.start.to_unix() {
            last = last.add_seconds(-1.0).unwrap_or(last); // Google's end is exclusive
        }
        let first = day_number(&event.start);
        let (mut day, last) = (first, day_number(&last));
        while day <= last && day - first < 62 {
            if let Ok(t) = DateTime::from_unix_utc(day * 86400 + 43200) {
                days.entry(date_of(&t)).or_default().push(event.title.clone());
            }
            day += 1;
        }
    }
    days
}

struct View {
    handle: Handle,
    month: Cell<(i32, i32)>,
    title: gtk::Label,
    grid: gtk::Grid,
    agenda: gtk::Box,
    footer: gtk::Label,
    account: RefCell<Option<Value>>,
}

impl View {
    fn load_account(self: &Rc<Self>) {
        let account = account::cached();
        for child in self.agenda.children() {
            // SAFETY: rows are owned by the agenda box only.
            unsafe { child.destroy() };
        }
        self.agenda.set_visible(account.is_some());
        self.agenda.set_no_show_all(account.is_none());
        if let Some(account) = &account {
            self.fill_agenda(account);
        }
        self.account.replace(account);
    }

    fn fill_agenda(self: &Rc<Self>, account: &Value) {
        let now = now();
        let all = events(account);
        let line = |text: &str, class: &str| {
            let l = label(text, &[class], 0.0);
            l.set_ellipsize(pango::EllipsizeMode::End);
            l.set_max_width_chars(1);
            l.set_hexpand(true);
            l
        };
        self.agenda.pack_start(&line(&status(&all, &now), "secondary"), false, false, 0);
        let upcoming: Vec<&Event> = all.iter().filter(|e| e.end.to_unix() > now.to_unix()).take(4).collect();
        if upcoming.is_empty() {
            self.agenda.pack_start(&label("No upcoming events", &["secondary"], 0.0), false, false, 0);
        }
        for event in upcoming {
            let row = boxed(gtk::Orientation::Vertical, 0, &[]);
            let join = if event.meet.is_empty() { "" } else { "  ·  Join video call" };
            let title = line(&event.title, "cal-event-title");
            let hex = event.color.strip_prefix('#').unwrap_or("");
            if event.color.starts_with('#') && hex.len() == 6 && hex.bytes().all(|b| b.is_ascii_hexdigit()) {
                title.set_markup(&format!(
                    "<span foreground=\"{}\">●</span>  {}",
                    event.color,
                    glib::markup_escape_text(&event.title)
                ));
            }
            row.pack_start(&title, false, false, 0);
            row.pack_start(&line(&format!("{}{join}", describe(event, &now)), "cal-event-time"), false, false, 0);
            let button = gtk::Button::new();
            button.add(&row);
            button.style_context().add_class("wifi-flat");
            let link = if event.meet.is_empty() { event.link.clone() } else { event.meet.clone() };
            let handle = self.handle;
            button.connect_clicked(move |_| {
                if link.starts_with("https://")
                    && gio::AppInfo::launch_default_for_uri(&link, None::<&gio::AppLaunchContext>).is_ok()
                {
                    ui::close_later(handle);
                }
            });
            self.agenda.pack_start(&button, false, false, 0);
        }
        self.agenda.show_all();
    }

    fn sync_account(self: &Rc<Self>) {
        let synced = self.account.borrow().as_ref().map(|a| a["synced"].as_f64().unwrap_or(0.0));
        let Some(synced) = synced else { return };
        if now().to_unix() - synced as i64 <= STALE_AFTER {
            return;
        }
        let dmon = util::home().join(".local/bin/dmon");
        let command = if dmon.is_file() { dmon.into_os_string() } else { "dmon".into() };
        let args = [command.as_os_str(), "account".as_ref(), "sync".as_ref(), "--quiet".as_ref()];
        let Ok(process) = gio::Subprocess::newv(&args, gio::SubprocessFlags::STDERR_SILENCE) else { return };
        let view = self.clone();
        process.wait_async(None::<&gio::Cancellable>, move |result| {
            if result.is_ok() && view.handle.is_open() {
                view.load_account();
                view.render();
            }
        });
    }

    fn render(&self) {
        for child in self.grid.children() {
            self.grid.remove(&child);
        }
        let (year, month) = self.month.get();
        let today = date_of(&now());
        self.title.set_text(&format(&noon(year, month, 1), "%B %Y"));
        self.grid.attach(&label("wk", &["cal-week", "cal-head"], 0.5), 0, 0, 1, 1);
        let weeks = weeks(year, month);
        for (i, day) in weeks[0].iter().enumerate() {
            let classes: &[&str] = if i >= 5 { &["cal-head", "cal-weekend"] } else { &["cal-head"] };
            let name: String = format(day, "%a").chars().take(2).collect();
            self.grid.attach(&label(&name, classes, 0.5), i as i32 + 1, 0, 1, 1);
        }
        let busy = self.account.borrow().as_ref().map(|a| busy_days(&events(a))).unwrap_or_default();
        for (r, week) in weeks.iter().enumerate() {
            let number = format!("{:02}", week[0].week_of_year());
            self.grid.attach(&label(&number, &["cal-week"], 0.5), 0, r as i32 + 1, 1, 1);
            for (c, day) in week.iter().enumerate() {
                let mut classes = vec!["cal-day"];
                if day.month() != month {
                    classes.push("cal-other");
                } else if day.day_of_week() >= 6 {
                    classes.push("cal-weekend");
                }
                if date_of(day) == today {
                    classes.push("cal-today");
                }
                let cell = label(&day.day_of_month().to_string(), &classes, 0.5);
                if let Some(titles) = busy.get(&date_of(day)) {
                    cell.style_context().add_class("cal-busy");
                    cell.set_tooltip_text(Some(&titles[..titles.len().min(6)].join("\n")));
                }
                self.grid.attach(&cell, c as i32 + 1, r as i32 + 1, 1, 1);
            }
        }
        self.grid.show_all();
    }

    fn tick(&self) {
        let t = now();
        let utc = DateTime::now_utc().expect("utc time");
        self.footer.set_text(&format!(
            "{}  ·  {}\nUTC {}  ·  week {:02}  ·  day {:03}  ·  epoch {}",
            format(&t, "%a %d %b  %H:%M:%S"),
            t.timezone_abbreviation(),
            format(&utc, "%H:%M"),
            t.week_of_year(),
            t.day_of_year(),
            t.to_unix(),
        ));
    }

    fn shift(&self, by: i32) {
        let (year, month) = self.month.get();
        self.month.set(shifted(year, month, by));
        self.render();
    }
}

pub fn build(handle: Handle) -> Popup {
    use gtk::Orientation::{Horizontal, Vertical};
    let window = ui::overlay("wifi-popup", "calendar", KeyboardMode::OnDemand);
    window.style_context().add_class("wifi-popup");

    let root = boxed(Vertical, 0, &["wifi-popup-panel", "cal-panel"]);
    root.set_halign(gtk::Align::Center);
    root.set_valign(gtk::Align::Start);
    root.set_margin_end(0);
    window.add(&root);

    let head = boxed(Horizontal, 0, &["wifi-header"]);
    let nav = |glyph: &str| {
        let b = gtk::Button::with_label(glyph);
        b.style_context().add_class("wifi-flat");
        b.style_context().add_class("cal-nav");
        b
    };
    let (previous, next) = (nav("\u{F0141}"), nav("\u{F0142}"));
    let title = label("", &["title", "cal-title"], 0.5);
    title.set_hexpand(true);
    head.pack_start(&previous, false, false, 0);
    head.pack_start(&title, true, true, 0);
    head.pack_end(&next, false, false, 0);
    root.pack_start(&head, false, false, 0);

    let grid = gtk::Grid::new();
    grid.set_column_homogeneous(true);
    grid.set_row_spacing(2);
    grid.set_column_spacing(2);
    grid.style_context().add_class("cal-grid");
    root.pack_start(&grid, false, false, 0);
    let agenda = boxed(Vertical, 2, &["cal-agenda"]);
    root.pack_start(&agenda, false, false, 0);
    root.pack_start(&boxed(Horizontal, 0, &["wifi-separator"]), false, false, 0);
    let footer = label("", &["secondary", "cal-footer"], 0.0);
    root.pack_start(&footer, false, false, 0);

    let today = now();
    let view = Rc::new(View {
        handle,
        month: Cell::new((today.year(), today.month())),
        title,
        grid,
        agenda,
        footer,
        account: RefCell::default(),
    });
    view.load_account();
    view.render();
    view.tick();

    for (button, by) in [(previous, -1), (next, 1)] {
        let view = view.clone();
        button.connect_clicked(move |_| view.shift(by));
    }
    ui::close_on_outside_click(&window, &root, handle);
    window.add_events(gdk::EventMask::SCROLL_MASK);
    let scrolled = view.clone();
    window.connect_scroll_event(move |_, event| {
        let down = match event.direction() {
            gdk::ScrollDirection::Smooth => event.delta().1 > 0.0,
            direction => direction == gdk::ScrollDirection::Down,
        };
        scrolled.shift(if down { 1 } else { -1 });
        glib::Propagation::Stop
    });
    let keyed = view.clone();
    window.connect_key_press_event(move |_, event| {
        match event.keyval() {
            key::Escape => ui::close_later(handle),
            key::Left | key::h => keyed.shift(-1),
            key::Right | key::l => keyed.shift(1),
            key::Up | key::k => keyed.shift(-12),
            key::Down | key::j => keyed.shift(12),
            key::t | key::Home => {
                let today = now();
                keyed.month.set((today.year(), today.month()));
                keyed.render();
            }
            _ => {}
        }
        glib::Propagation::Proceed
    });

    let ticking = view.clone();
    let timer = glib::timeout_add_local(Duration::from_secs(1), move || {
        ticking.tick();
        glib::ControlFlow::Continue
    });

    let (shown, panel) = (window.clone(), root.clone());
    Popup {
        window,
        show: Box::new(move || {
            motion::show_below_bar(&shown, &panel);
            view.sync_account();
        }),
        cleanup: Box::new(move || timer.remove()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::account::when;

    #[test]
    fn month_grid_is_six_monday_first_weeks() {
        let w = weeks(2026, 12);
        assert_eq!(w.len(), 6);
        assert_eq!(date_of(&w[0][0]), (2026, 11, 30));
        assert_eq!(date_of(&w[5][6]), (2027, 1, 10));
        assert_eq!(shifted(2026, 12, 1), (2027, 1));
        assert_eq!(shifted(2026, 1, -1), (2025, 12));
        assert_eq!(shifted(2026, 3, -12), (2025, 3));
    }

    #[test]
    fn agenda_wording_matches_the_python_account_library() {
        let account = serde_json::json!({"email": "a@b", "events": [
            {"title": "Standup", "start": "2026-12-12T10:00:00", "end": "2026-12-12T10:30:00", "allDay": false},
            {"title": "Review", "start": "2026-12-12T10:30:00", "end": "2026-12-12T11:00:00", "allDay": false},
            {"title": "Trip", "start": "2026-12-14", "end": "2026-12-16", "allDay": true}]});
        let all = events(&account);
        let now = when("2026-12-12T10:10:00").unwrap();
        assert_eq!(status(&all, &now), "In Standup until 11:00");
        assert_eq!(describe(&all[0], &now), "Now · until 10:30");
        assert_eq!(describe(&all[2], &now), "Mon 14 Dec · all day");
        assert_eq!(status(&all, &when("2026-12-12T09:00:00").unwrap()), "Free until 10:00 · Standup");
        let busy = busy_days(&all);
        assert!(busy.contains_key(&(2026, 12, 15)) && !busy.contains_key(&(2026, 12, 16)));
    }
}
