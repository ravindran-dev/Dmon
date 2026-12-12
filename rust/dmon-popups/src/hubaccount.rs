//! The hub's Google account pages. They show what `dmon account sync` cached;
//! every change goes through the `dmon account` command.
use crate::account::{self, Event};
use crate::hub::{Hub, centered, column, dmon, flexible, middle, row_box, text};
use crate::search::Item;
use crate::ui::{self, empty, set_class};
use cairo::{Format, ImageSurface};
use gtk::gdk::{self, prelude::*};
use gtk::gdk_pixbuf::Pixbuf;
use gtk::gio;
use gtk::glib::{self, DateTime};
use gtk::pango;
use gtk::prelude::*;
use serde_json::{Value, json};
use std::cell::Cell;
use std::f64::consts::PI;
use std::path::{Path, PathBuf};
use std::rc::Rc;

/// key, title, the add-on it needs
const TABS: [(&str, &str, &str); 5] = [
    ("overview", "Overview", ""), ("youtube", "YouTube", "youtube"), ("mail", "Mail", "gmail"),
    ("drive", "Drive", "drive"), ("settings", "Settings", ""),
];
const DRIVE_GROUPS: [&str; 8] = ["All", "Docs", "Sheets", "Slides", "PDFs", "Images", "Videos", "Folders"];
const CONNECT: &str = r#""$0" account connect; printf "\nPress Enter to close. "; read _"#;
const PHOTOS: &str = r#""$0" account photos; printf "\nPress Enter to close. "; read _"#;

fn s<'a>(value: &'a Value, name: &str) -> &'a str {
    value[name].as_str().unwrap_or("")
}

fn list<'a>(value: &'a Value, name: &str) -> &'a [Value] {
    value[name].as_array().map_or(&[], Vec::as_slice)
}

fn in_group(group: &str, mime: &str) -> bool {
    match group {
        "Docs" => mime.ends_with("document") || mime.ends_with("text/plain") || mime.contains("word"),
        "Sheets" => mime.contains("sheet"),
        "Slides" => mime.contains("presentation"),
        "PDFs" => mime == "application/pdf",
        "Images" => mime.starts_with("image/"),
        "Videos" => mime.starts_with("video/"),
        "Folders" => mime.ends_with("folder"),
        _ => true,
    }
}

fn compact(number: i64) -> String {
    if number < 1000 {
        return number.to_string();
    }
    format!("{:.1}k", number as f64 / 1000.0).replace(".0k", "k")
}

fn thousands(number: i64) -> String {
    let digits = number.to_string();
    let mut out = String::new();
    for (i, c) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i) % 3 == 0 {
            out.push(',');
        }
        out.push(c);
    }
    out
}

fn ago(when: Option<DateTime>) -> String {
    let Some(when) = when else { return String::new() };
    let seconds = account::now().to_unix() - when.to_unix();
    match seconds {
        ..60 => "now".into(),
        60..3600 => format!("{}m ago", seconds / 60),
        3600..86400 => format!("{}h ago", seconds / 3600),
        86400..604_800 => format!("{}d ago", seconds / 86400),
        _ => account::format(&when, "%d %b"),
    }
}

fn due_text(due: &str) -> String {
    let Some(day) = due.get(..10).and_then(account::when) else { return String::new() };
    match account::day_number(&day) - account::day_number(&account::now()) {
        ..0 => "Overdue".into(),
        0 => "Today".into(),
        1 => "Tomorrow".into(),
        _ => account::format(&day, "%a %d %b"),
    }
}

/// `value` as it may appear in a URL query.
fn quoted(value: &str) -> String {
    let safe = |b: u8| b.is_ascii_alphanumeric() || b"-._~".contains(&b);
    value.bytes().map(|b| if safe(b) { (b as char).to_string() } else { format!("%{b:02X}") }).collect()
}

/// Round profile picture.
fn photo(path: &Path, size: i32, scale: i32) -> Option<gtk::Image> {
    let pixels = size * scale;
    let picture = Pixbuf::from_file_at_scale(path, pixels, pixels, false).ok()?;
    let surface = ImageSurface::create(Format::ARgb32, pixels, pixels).ok()?;
    let cr = cairo::Context::new(&surface).ok()?;
    let half = pixels as f64 / 2.0;
    cr.arc(half, half, half, 0.0, 2.0 * PI);
    cr.clip();
    cr.set_source_pixbuf(&picture, 0.0, 0.0);
    cr.paint().ok()?;
    surface.set_device_scale(scale as f64, scale as f64);
    Some(gtk::Image::from_surface(Some(&surface)))
}

/// A picture covering width x height, with rounded corners.
fn rounded_picture(path: &Path, (width, height): (i32, i32), scale: i32) -> Option<ImageSurface> {
    let picture = Pixbuf::from_file(path).ok()?;
    let (w, h) = ((width * scale) as f64, (height * scale) as f64);
    let (pw, ph) = (picture.width() as f64, picture.height() as f64);
    let zoom = (w / pw).max(h / ph);
    let surface = ImageSurface::create(Format::ARgb32, width * scale, height * scale).ok()?;
    let cr = cairo::Context::new(&surface).ok()?;
    crate::theme::rounded_rect(&cr, 0.0, 0.0, w, h, 12.0 * scale as f64);
    cr.clip();
    cr.translate((w - pw * zoom) / 2.0, (h - ph * zoom) / 2.0);
    cr.scale(zoom, zoom);
    cr.set_source_pixbuf(&picture, 0.0, 0.0);
    cr.paint().ok()?;
    surface.set_device_scale(scale as f64, scale as f64);
    Some(surface)
}

/// Slim rounded bar in a calendar's colour, or in the text colour.
fn color_bar(color: &str, height: i32) -> gtk::DrawingArea {
    let area = middle(gtk::DrawingArea::new());
    area.set_size_request(4, height);
    let known = color.parse::<gdk::RGBA>().ok();
    area.connect_draw(move |area, cr| {
        let shade = known.unwrap_or_else(|| area.style_context().color(gtk::StateFlags::NORMAL));
        cr.set_source_rgba(shade.red(), shade.green(), shade.blue(), shade.alpha());
        let (r, h) = (area.allocated_width() as f64 / 2.0, area.allocated_height() as f64);
        cr.arc(r, r, r, PI, 0.0);
        cr.arc(r, h - r, r, 0.0, PI);
        cr.close_path();
        let _ = cr.fill();
        glib::Propagation::Proceed
    });
    area
}

fn thumbnail_path(id: &str) -> Option<PathBuf> {
    let valid = (6..=20).contains(&id.len()) && id.bytes().all(|b| b.is_ascii_alphanumeric() || b"_-".contains(&b));
    valid.then(|| account::cache_dir().join("thumbs").join(format!("{id}.jpg")))
}

/// Download a video thumbnail; blocks. True if the file is there afterwards.
fn fetch_thumbnail(id: &str, path: &Path) -> bool {
    use std::os::unix::fs::DirBuilderExt;
    let Some(folder) = path.parent() else { return false };
    if std::fs::DirBuilder::new().recursive(true).mode(0o700).create(folder).is_err() {
        return false;
    }
    let partial = path.with_extension(format!("{}.part", std::process::id()));
    let fetched = std::process::Command::new("curl")
        .args(["-q", "-sf", "--proto", "=https", "--max-time", "10", "--max-filesize", "1048576", "-A", "Dmon", "-o"])
        .arg(&partial)
        .arg(format!("https://i.ytimg.com/vi/{id}/mqdefault.jpg"))
        .status();
    let stored = fetched.is_ok_and(|s| s.success()) && std::fs::rename(&partial, path).is_ok();
    if !stored {
        let _ = std::fs::remove_file(&partial);
    }
    stored
}

fn section(title: &str, action: Option<&gtk::Button>) -> gtk::Box {
    let head = row_box(8, "");
    head.pack_start(&text(title, "acct-section"), true, true, 0);
    if let Some(action) = action {
        head.pack_end(action, false, false, 0);
    }
    head
}

/// Two lines: what it is, and something about it.
fn titled(title: &str, detail: &str) -> gtk::Box {
    let lines = column(2, "");
    lines.pack_start(&text(title, "acct-item-title"), false, false, 0);
    if !detail.is_empty() {
        lines.pack_start(&text(detail, "acct-item-meta"), false, false, 0);
    }
    lines
}

fn chip(content: &str, live: bool) -> gtk::Label {
    let chip = middle(text(content, "acct-chip"));
    set_class(&chip, "live", live);
    chip
}

impl Hub {
    /// User card and next-event chip from the last account sync.
    pub fn fill_identity(self: &Rc<Self>) {
        let account = account::cached();
        let data = account.clone().unwrap_or(Value::Null);
        empty(&self.identity);
        empty(&self.next_event);
        let user = glib::user_name().to_string_lossy().into_owned();
        let name = Some(s(&data, "name")).filter(|n| !n.trim().is_empty()).unwrap_or(&user);
        let name = name.split_whitespace().next().unwrap_or("?").to_string();
        let content = row_box(10, "");
        content.pack_start(&self.avatar(account.is_some(), &name, 38, "avatar"), false, false, 0);
        let names = middle(column(1, ""));
        let email = Some(s(&data, "email")).filter(|e| !e.is_empty()).unwrap_or("Dmon Desktop");
        let second = match data["mail"]["unread"].as_i64().unwrap_or(0) {
            0 => email.to_string(),
            unread => format!("{unread} unread · {email}"),
        };
        names.pack_start(&flexible(&name, "user-name"), false, false, 0);
        names.pack_start(&flexible(&second, "secondary"), false, false, 0);
        content.pack_start(&names, true, true, 0);
        let entry = self.button("Google account", &content, &["account"], Self::show_account);
        if account.is_some() {
            entry.set_tooltip_text(Some(email));
        }
        self.identity.pack_start(&entry, true, true, 0);
        entry.show_all();

        let (events, now) = (account::events(&data), account::now());
        let soon = |e: &Event| ["Now", "Today", "Tomorrow"].iter().any(|d| account::describe(e, &now).starts_with(d));
        let button = if let Some(meeting) = account::joinable(&events, &now) {
            let title = text(&format!("Join  {}", meeting.title), "");
            title.set_max_width_chars(34);
            self.button("Join meeting", &title, &["event-chip"], move |hub| hub.open_link(&meeting.meet))
        } else if let Some(next) = account::upcoming(&events, &now).first().filter(|e| soon(e)) {
            let title = text(&format!("{}  {}", account::describe(next, &now), next.title), "");
            title.set_max_width_chars(34);
            self.button("Next event", &title, &["event-chip"], Self::show_account)
        } else {
            return;
        };
        self.next_event.pack_start(&button, false, false, 0);
        button.show_all();
    }

    fn avatar(&self, signed_in: bool, name: &str, size: i32, class: &str) -> gtk::Widget {
        let picture = account::avatar().filter(|_| signed_in).and_then(|p| photo(&p, size, self.scale));
        let initial = || centered(&name.chars().take(1).collect::<String>().to_uppercase(), class).upcast();
        middle(picture.map_or_else(initial, |p| p.upcast()))
    }

    /// Refresh the account in the background; the hub never waits for it.
    pub fn sync_account(self: &Rc<Self>, force: bool) {
        if account::cached().is_some_and(|a| force || account::is_stale(&a)) {
            let hub = self.clone();
            glib::spawn_future_local(async move {
                if Self::output(&[&dmon(), "account", "sync"]).await.is_ok() {
                    hub.account_changed();
                }
            });
        }
    }

    fn account_changed(self: &Rc<Self>) {
        if self.handle.is_open() {
            self.fill_identity();
            if self.page.get() == "account" {
                self.show_account();
            }
        }
    }

    /// Run a `dmon account` action in the background, then redraw the page.
    fn account_run(self: &Rc<Self>, args: &[&str]) {
        let args: Vec<String> = args.iter().map(|a| a.to_string()).collect();
        let hub = self.clone();
        glib::spawn_future_local(async move {
            let dmon = dmon();
            let argv: Vec<&str> = [dmon.as_str(), "account"].into_iter().chain(args.iter().map(String::as_str)).collect();
            let result = Self::output(&argv).await;
            hub.account_changed();
            if let (Err(message), true) = (result, hub.handle.is_open()) {
                // after the redraw, which hides the previous notice
                if let Some(line) = message.lines().last() {
                    hub.error(line);
                }
            }
        });
    }

    fn save_account_setting(&self, name: &str, value: Value) {
        if let Err(e) = account::save_setting(name, value) {
            self.error(&e.to_string());
        }
    }

    fn connect_account(self: &Rc<Self>) {
        let hint = "Run 'dmon account connect' in a terminal.";
        self.run_in_terminal("Dmon account", CONNECT, hint, ("Google account", "dmon-clock"));
    }

    fn pick_photos(self: &Rc<Self>) {
        let hint = "Run 'dmon account photos' in a terminal.";
        self.run_in_terminal("Dmon Photos", PHOTOS, hint, ("Google Photos", "image-x-generic-symbolic"));
    }

    fn confirm_disconnect(self: &Rc<Self>) {
        let detail = "Removes the sign-in and cached events from this computer.";
        self.confirm("Disconnect this Google account?", detail, "Disconnect", Self::show_account, |hub| {
            let toast = ("Google account", "dmon-clock", "Disconnecting");
            hub.run_checked(&[&dmon(), "account", "disconnect"], Some(toast), None);
        });
    }

    fn show_account_tab(self: &Rc<Self>, tab: &'static str) {
        self.account_tab.set(tab);
        self.show_account();
    }

    pub fn show_account(self: &Rc<Self>) {
        self.reset("account");
        self.account_generation.set(self.account_generation.get() + 1);
        let back = self.page_header("Google account");
        let Some(account) = account::cached() else {
            let hero = column(10, "acct-card");
            hero.pack_start(&text("Bring Google to your desktop", "acct-name"), false, false, 0);
            for line in [
                "Calendar and one-click meeting joins, Tasks, Gmail (sender and subject only),",
                "YouTube from your subscriptions, Drive, Contacts and Photos wallpapers.",
            ] {
                hero.pack_start(&text(line, "secondary"), false, false, 0);
            }
            self.add(&hero);
            let detail = "Opens a terminal that guides you";
            let item = Item::new("", "Connect Google account", detail, "dmon-plus", "lime", "");
            self.add(&self.row(&item, true, Self::connect_account));
            return back.grab_focus();
        };
        let has = |need: &str| need.is_empty() || account::granted(&account, need);
        if !TABS.iter().any(|t| t.0 == self.account_tab.get() && has(t.2)) {
            self.account_tab.set("overview");
        }
        let tab = self.account_tab.get();
        let bar = row_box(6, "acct-tabs");
        for (key, title, _) in TABS.into_iter().filter(|t| has(t.2)) {
            let chip = self.button(title, &text(title, ""), &["acct-tab"], move |hub| hub.show_account_tab(key));
            set_class(&chip, "active", key == tab);
            bar.pack_start(&chip, false, false, 0);
        }
        self.add(&bar);
        match tab {
            "youtube" => self.account_youtube(&account),
            "mail" => self.account_mail(&account),
            "drive" => self.account_drive(&account),
            "settings" => self.account_settings(&account),
            _ => {
                self.add(&self.account_hero(&account));
                self.account_overview(&account);
            }
        }
        back.grab_focus();
    }

    fn account_hero(self: &Rc<Self>, account: &Value) -> gtk::Box {
        let (events, now) = (account::events(account), account::now());
        let card = column(14, "acct-hero");
        let top = row_box(14, "");
        top.pack_start(&self.avatar(true, s(account, "name"), 58, "acct-avatar"), false, false, 0);
        let who = middle(column(4, ""));
        who.pack_start(&text(s(account, "name"), "acct-name"), false, false, 0);
        who.pack_start(&text(s(account, "email"), "secondary"), false, false, 0);
        let status = account::status(&events, &now);
        let pill = text(&format!("●  {status}"), "acct-pill");
        set_class(&pill, if status.starts_with("In ") { "busy" } else { "free" }, true);
        let holder = row_box(0, "");
        holder.pack_start(&pill, false, false, 0);
        who.pack_start(&holder, false, false, 4);
        top.pack_start(&who, true, true, 0);
        if let Some(meeting) = account::joinable(&events, &now) {
            let inner = row_box(8, "");
            inner.pack_start(&self.symbol("dmon-video", 16, ""), false, false, 0);
            inner.pack_start(&text("Join", ""), false, false, 0);
            let title = meeting.title.clone();
            let join = self.button(&format!("Join {title}"), &inner, &["acct-join"], move |hub| hub.open_link(&meeting.meet));
            join.set_tooltip_text(Some(&title));
            top.pack_end(&middle(join), false, false, 0);
        }
        card.pack_start(&top, false, false, 0);

        let is_today = |e: &&Event| ["Now", "Today"].iter().any(|d| account::describe(e, &now).starts_with(d));
        let today = account::upcoming(&events, &now).iter().take(50).filter(is_today).count();
        let unread = account["mail"]["unread"].as_i64().unwrap_or(0);
        let tiles = [
            ("", "dmon-clock", today.to_string(), "events today", "overview"),
            ("tasks", "dmon-check", list(account, "tasks").len().to_string(), "open tasks", "overview"),
            ("gmail", "dmon-mail", compact(unread), "unread", "mail"),
            ("youtube", "dmon-play", list(&account["youtube"], "videos").len().to_string(), "new videos", "youtube"),
            ("drive", "dmon-drive", compact(list(account, "drive").len() as i64), "recent files", "drive"),
        ];
        let grid = gtk::Grid::new();
        grid.set_column_spacing(8);
        grid.set_column_homogeneous(true);
        let shown = tiles.into_iter().filter(|t| t.0.is_empty() || account::granted(account, t.0));
        for (at, (_, symbol, value, caption, tab)) in shown.enumerate() {
            let inner = column(2, "");
            let head = row_box(8, "");
            head.pack_start(&self.symbol(symbol, 15, ""), false, false, 0);
            head.pack_start(&text(&value, "acct-stat-value"), false, false, 0);
            inner.pack_start(&head, false, false, 0);
            inner.pack_start(&text(caption, "acct-stat-caption"), false, false, 0);
            let name = format!("{value} {caption}");
            let tile = self.button(&name, &inner, &["acct-stat"], move |hub| hub.show_account_tab(tab));
            grid.attach(&tile, at as i32, 0, 1, 1);
        }
        card.pack_start(&grid, false, false, 0);
        card
    }

    fn account_attention(self: &Rc<Self>, account: &Value) {
        let missing: Vec<&str> =
            account::ADDONS.iter().filter(|a| !account::granted(account, a.0)).map(|a| a.2).collect();
        if !missing.is_empty() {
            let detail = format!("Reconnect to allow: {}", missing.join(", "));
            let item = Item::new("", "Turn on more add-ons", &detail, "dmon-plus", "blue", "");
            self.add(&self.row(&item, true, Self::connect_account));
        }
        for (name, error) in account["errors"].as_object().into_iter().flatten() {
            let (summary, link) = account::explain_error(error.as_str().unwrap_or(""));
            let mut named = name.clone();
            if let Some(first) = named.get_mut(..1) {
                first.make_ascii_uppercase();
            }
            let detail = match link.as_str() {
                "" => &named,
                _ => "Click to open, press Enable, then Sync now (allow a few minutes)",
            };
            let item = Item::new("", &summary, detail, "dialog-information-symbolic", "amber", "");
            self.add(&self.row(&item, !link.is_empty(), move |hub| hub.open_link(&link)));
        }
    }

    fn account_overview(self: &Rc<Self>, account: &Value) {
        self.account_attention(account);
        let has = |addon: &str| account::granted(account, addon);
        let columns = gtk::Grid::new();
        columns.set_column_spacing(12);
        columns.set_column_homogeneous(true);
        let (now, agenda) = (account::now(), column(4, "acct-card"));
        agenda.pack_start(&section("Up next", None), false, false, 2);
        let events = account::upcoming(&account::events(account), &now);
        if events.is_empty() {
            agenda.pack_start(&text("Nothing coming up. Enjoy the quiet.", "secondary"), false, false, 6);
        }
        for event in events.into_iter().take(5) {
            let line = row_box(10, "");
            line.pack_start(&color_bar(&event.color, 36), false, false, 0);
            line.pack_start(&titled(&event.title, &account::describe(&event, &now)), true, true, 0);
            if !event.meet.is_empty() {
                line.pack_end(&chip("Join", true), false, false, 0);
            }
            let link = if event.meet.is_empty() { event.link } else { event.meet };
            let row = self.button(&event.title, &line, &["acct-line"], move |hub| hub.open_link(&link));
            agenda.pack_start(&row, false, false, 0);
        }
        if has("calendar_write") {
            let entry = self.account_entry("Add event: Lunch with Sam Fri 1pm", ["event", "add"]);
            agenda.pack_start(&entry, false, false, 4);
        }
        columns.attach(&agenda, 0, 0, 1, 1);

        if has("tasks") {
            let (todo, tasks) = (column(4, "acct-card"), list(account, "tasks"));
            let title = if tasks.is_empty() { "Tasks".into() } else { format!("Tasks · {}", tasks.len()) };
            todo.pack_start(&section(&title, None), false, false, 2);
            if tasks.is_empty() {
                todo.pack_start(&text("All done. Nice.", "secondary"), false, false, 6);
            }
            for task in tasks.iter().take(6) {
                todo.pack_start(&self.task_row(task), false, false, 0);
            }
            if tasks.len() > 6 {
                let more = format!("+ {} more in Google Tasks", tasks.len() - 6);
                todo.pack_start(&text(&more, "acct-item-meta"), false, false, 4);
            }
            todo.pack_start(&self.account_entry("Add a task", ["tasks", "add"]), false, false, 4);
            columns.attach(&todo, 1, 0, 1, 1);
        }
        self.add(&columns);

        let more = |name: &str, tab: &'static str| {
            self.button(name, &text(name, "acct-link"), &["acct-more"], move |hub| hub.show_account_tab(tab))
        };
        let videos = list(&account["youtube"], "videos");
        if has("youtube") && !videos.is_empty() {
            self.add(&section("New on YouTube", Some(&more("See all", "youtube"))));
            self.add(&self.video_grid(&videos[..videos.len().min(3)]));
        }
        if has("gmail") {
            let mail = &account["mail"];
            let title = format!("Inbox · {} unread", thousands(mail["unread"].as_i64().unwrap_or(0)));
            self.add(&section(&title, Some(&more("Open", "mail"))));
            let card = column(2, "acct-card");
            for message in list(mail, "recent").iter().take(3) {
                card.pack_start(&self.mail_row(message), false, false, 0);
            }
            self.add(&card);
        }
        if has("photos") {
            let (title, detail) =
                ("Wallpaper from Google Photos", "Pick photos in your browser; the first becomes your wallpaper");
            let inner = row_box(12, "");
            inner.pack_start(&self.symbol("image-x-generic-symbolic", 22, ""), false, false, 0);
            inner.pack_start(&titled(title, detail), true, true, 0);
            inner.pack_end(&self.symbol("go-next-symbolic", 14, ""), false, false, 0);
            self.add(&self.button(title, &inner, &["acct-banner"], Self::pick_photos));
        }
    }

    fn account_youtube(self: &Rc<Self>, account: &Value) {
        let (videos, limit) = (list(&account["youtube"], "videos"), self.youtube_limit.get());
        self.add(&section("From your subscriptions · last 14 days", None));
        if videos.is_empty() {
            return self.add(&text("No new uploads from your subscriptions.", "secondary"));
        }
        self.add(&self.video_grid(&videos[..videos.len().min(limit)]));
        if videos.len() > limit {
            let (all, title) = (videos.len(), format!("Show {} more", videos.len() - limit));
            self.add(&self.button("Show more", &centered(&title, ""), &["acct-wide"], move |hub| {
                hub.youtube_limit.set(all);
                hub.show_account();
            }));
        }
    }

    fn account_mail(self: &Rc<Self>, account: &Value) {
        let mail = &account["mail"];
        let head = row_box(12, "acct-card");
        let big = column(0, "");
        big.pack_start(&text(&thousands(mail["unread"].as_i64().unwrap_or(0)), "acct-big"), false, false, 0);
        big.pack_start(&text("unread in your inbox", "secondary"), false, false, 0);
        head.pack_start(&big, true, true, 0);
        let inbox = format!("https://mail.google.com/mail/u/?authuser={}#inbox", quoted(s(account, "email")));
        let open = self.button("Open Gmail", &text("Open Gmail", ""), &["acct-join"], move |hub| hub.open_link(&inbox));
        head.pack_end(&middle(open), false, false, 0);
        self.add(&head);
        self.add(&section("Latest", None));
        let (card, recent) = (column(2, "acct-card"), list(mail, "recent"));
        for message in recent {
            card.pack_start(&self.mail_row(message), false, false, 0);
        }
        if recent.is_empty() {
            card.pack_start(&text("Inbox zero.", "secondary"), false, false, 6);
        }
        self.add(&card);
        self.add(&text("Dmon sees sender and subject only, never message text.", "acct-item-meta"));
    }

    fn account_drive(self: &Rc<Self>, account: &Value) {
        let files: Rc<Vec<Value>> = Rc::new(list(account, "drive").to_vec());
        let entry = gtk::SearchEntry::new();
        entry.set_placeholder_text(Some(&format!("Search {} recent files", files.len())));
        set_class(&entry, "account-entry", true);
        self.add(&entry);
        let (chips, holder) = (row_box(6, ""), column(0, ""));
        self.add(&chips);
        self.add(&holder);
        for group in DRIVE_GROUPS {
            let count = files.iter().filter(|f| in_group(group, s(f, "mime"))).count();
            if count == 0 && group != "All" {
                continue;
            }
            let (files, entry, holder) = (files.clone(), entry.clone(), holder.clone());
            let chip = self.button(group, &text(&format!("{group} {count}"), ""), &["acct-tab"], move |hub| {
                hub.drive_group.set(group);
                hub.fill_drive(&holder, &files, &entry.text());
            });
            let siblings = chips.clone();
            chip.connect_clicked(move |chosen| {
                for other in siblings.children() {
                    set_class(&other, "active", other == *chosen);
                }
            });
            set_class(&chip, "active", group == self.drive_group.get());
            chips.pack_start(&chip, false, false, 0);
        }
        chips.show_all();
        self.fill_drive(&holder, &files, "");
        let hub = Rc::downgrade(self);
        entry.connect_search_changed(move |entry| {
            if let Some(hub) = hub.upgrade() {
                hub.fill_drive(&holder, &files, &entry.text());
            }
        });
    }

    fn fill_drive(self: &Rc<Self>, holder: &gtk::Box, files: &[Value], query: &str) {
        empty(holder);
        let query = query.to_lowercase();
        let named = |f: &&Value| query.split_whitespace().all(|w| s(f, "name").to_lowercase().contains(w));
        let grid = gtk::Grid::new();
        grid.set_column_spacing(8);
        grid.set_row_spacing(8);
        grid.set_column_homogeneous(true);
        let group = self.drive_group.get();
        let mut count = 0;
        for file in files.iter().filter(|f| in_group(group, s(f, "mime"))).filter(named).take(24) {
            grid.attach(&self.drive_tile(file), count % 2, count / 2, 1, 1);
            count += 1;
        }
        if count == 0 {
            grid.attach(&text("No matching files.", "secondary"), 0, 0, 1, 1);
        }
        holder.pack_start(&grid, false, false, 0);
        holder.show_all();
    }

    fn account_settings(self: &Rc<Self>, account: &Value) {
        let options = account::settings();
        let minutes = options["reminder_minutes"].as_i64().unwrap_or(5);
        self.add(&section("Notifications", None));
        let card = column(2, "acct-card");
        let reminders = format!("{minutes} minutes before, with Join");
        let rows = [
            ("meeting_reminders", "Meeting reminders", reminders.as_str(), "dmon-bell", ""),
            ("dnd_in_meetings", "Do Not Disturb in meetings", "Silences notifications while a meeting runs", "dmon-moon", ""),
            ("mail_notifications", "New mail", "Sender and subject of new messages", "dmon-mail", "gmail"),
        ];
        for (name, title, detail, symbol, need) in rows {
            if need.is_empty() || account::granted(account, need) {
                let mark = self.symbol(symbol, 18, "");
                let row = self.switch_row(&mark, title, detail, options[name] == true, move |hub, on| {
                    hub.save_account_setting(name, json!(on));
                });
                card.pack_start(&row, false, false, 0);
            }
        }
        let lead = row_box(6, "");
        lead.pack_start(&text("Remind me", "acct-item-meta"), false, false, 6);
        for choice in [1, 5, 10, 15] {
            let name = format!("{choice} minutes");
            let chip = self.button(&name, &text(&format!("{choice} min"), ""), &["acct-tab"], move |hub| {
                hub.save_account_setting("reminder_minutes", json!(choice));
                hub.show_account();
            });
            set_class(&chip, "active", minutes == choice);
            lead.pack_start(&chip, false, false, 0);
        }
        card.pack_start(&lead, false, false, 6);
        self.add(&card);

        let calendars = list(account, "calendars");
        if !calendars.is_empty() {
            self.add(&section(&format!("Calendars · {}", calendars.len()), None));
            let card = column(2, "acct-card");
            for calendar in calendars {
                let (id, detail) = (s(calendar, "id").to_string(), if calendar["primary"] == true { "Primary" } else { "" });
                let bar = color_bar(s(calendar, "color"), 26);
                let shown = calendar["hidden"] != true;
                let row = self.switch_row(&bar, s(calendar, "name"), detail, shown, move |hub, on| {
                    hub.account_run(&["calendars", if on { "show" } else { "hide" }, &id]);
                });
                card.pack_start(&row, false, false, 0);
            }
            self.add(&card);
        }
        if account::granted(account, "contacts") {
            let hint = "Contacts: type a name in the launcher (Super+D) to copy their address.";
            self.add(&text(hint, "acct-item-meta"));
        }
        self.account_attention(account);
        let actions = row_box(8, "");
        let sync = self.button("Sync now", &text("Sync now", ""), &["acct-tab"], |hub| hub.sync_account(true));
        actions.pack_start(&sync, false, false, 0);
        let open = self.button("Open Google Calendar", &text("Open Calendar", ""), &["acct-tab"], |hub| {
            hub.open_link("https://calendar.google.com/");
        });
        actions.pack_start(&open, false, false, 0);
        let leave = self.button("Disconnect", &text("Disconnect", ""), &["danger"], Self::confirm_disconnect);
        actions.pack_end(&leave, false, false, 0);
        self.add(&actions);
    }

    // ---- rows and tiles ----

    fn account_entry(self: &Rc<Self>, placeholder: &str, command: [&'static str; 2]) -> gtk::Box {
        let row = row_box(8, "");
        let entry = gtk::Entry::new();
        entry.set_placeholder_text(Some(placeholder));
        set_class(&entry, "account-entry", true);
        entry.set_hexpand(true);
        row.pack_start(&entry, true, true, 0);
        let field = entry.clone();
        let submit = move |hub: &Rc<Self>| {
            let content = field.text().trim().to_string();
            if !content.is_empty() && field.is_sensitive() {
                field.set_sensitive(false);
                hub.account_run(&[command[0], command[1], &content]);
            }
        };
        let add = self.button("Add", &text("Add", ""), &[], submit);
        let pressed = add.clone();
        entry.connect_activate(move |_| pressed.clicked());
        row.pack_start(&add, false, false, 0);
        row
    }

    fn task_row(self: &Rc<Self>, task: &Value) -> gtk::Button {
        let line = row_box(10, "");
        let mark = middle(self.symbol("dmon-circle", 18, ""));
        line.pack_start(&mark, false, false, 0);
        let title = text(s(task, "title"), "acct-item-title");
        line.pack_start(&title, true, true, 0);
        let due = due_text(s(task, "due"));
        if !due.is_empty() {
            line.pack_end(&chip(&due, ["Overdue", "Today"].contains(&due.as_str())), false, false, 0);
        }
        let (id, name, done) = (s(task, "id").to_string(), s(task, "title").to_string(), Cell::new(false));
        let label = format!("Complete {name}");
        let row = self.button(&label, &line, &["acct-line"], move |hub| {
            if done.replace(true) {
                return;
            }
            title.set_markup(&format!("<s>{}</s>", glib::markup_escape_text(&name)));
            set_class(&title, "secondary", true);
            mark.set_from_surface(hub.symbol_surface("dmon-check", 18, "lime").as_ref());
            hub.account_run(&["tasks", "done", &id]);
        });
        row.set_tooltip_text(Some("Click to mark as done"));
        row
    }

    fn mail_row(self: &Rc<Self>, message: &Value) -> gtk::Button {
        let line = row_box(12, "");
        let sender = Some(s(message, "from")).filter(|f| !f.is_empty()).unwrap_or("?");
        let initial = sender.trim_matches('"').chars().next().unwrap_or('?').to_uppercase().to_string();
        line.pack_start(&middle(centered(&initial, "acct-letter")), false, false, 0);
        let subject = Some(s(message, "subject")).filter(|t| !t.is_empty()).unwrap_or("(no subject)");
        line.pack_start(&titled(sender, subject), true, true, 0);
        let time = &message["time"];
        let time = time.as_f64().or_else(|| time.as_str()?.parse().ok()).filter(|t| *t > 0.0);
        let when = ago(time.and_then(|t| DateTime::from_unix_local(t as i64).ok()));
        if !when.is_empty() {
            line.pack_end(&text(&when, "acct-item-meta"), false, false, 0);
        }
        let link = s(message, "link").to_string();
        self.button(sender, &line, &["acct-line"], move |hub| hub.open_link(&link))
    }

    fn video_grid(self: &Rc<Self>, videos: &[Value]) -> gtk::Grid {
        let grid = gtk::Grid::new();
        grid.set_column_spacing(10);
        grid.set_row_spacing(12);
        grid.set_column_homogeneous(true);
        let width = ((self.panel_width - 188 - 120) / 3).max(160);
        for (n, video) in videos.iter().enumerate() {
            grid.attach(&self.video_card(video, width), n as i32 % 3, n as i32 / 3, 1, 1);
        }
        grid
    }

    fn video_card(self: &Rc<Self>, video: &Value, width: i32) -> gtk::Button {
        let height = width * 9 / 16;
        let card = column(7, "");
        let thumb = gtk::Image::new();
        thumb.set_size_request(width, height);
        set_class(&thumb, "acct-thumb", true);
        card.pack_start(&thumb, false, false, 0);
        self.load_thumbnail(s(video, "id"), thumb, (width, height));
        let title = flexible(s(video, "title"), "acct-vtitle");
        title.set_line_wrap(true);
        title.set_line_wrap_mode(pango::WrapMode::WordChar);
        title.set_lines(2);
        card.pack_start(&title, false, false, 0);
        let (channel, when) = (s(video, "channel"), ago(account::when(s(video, "published"))));
        let meta = if when.is_empty() { channel.to_string() } else { format!("{channel} · {when}") };
        card.pack_start(&text(&meta, "acct-item-meta"), false, false, 0);
        let link = s(video, "link").to_string();
        let button = self.button(s(video, "title"), &card, &["acct-video"], move |hub| hub.open_link(&link));
        button.set_tooltip_text(Some(s(video, "title")));
        button
    }

    fn load_thumbnail(self: &Rc<Self>, id: &str, image: gtk::Image, size: (i32, i32)) {
        let Some(path) = thumbnail_path(id) else { return };
        if path.exists() {
            return image.set_from_surface(rounded_picture(&path, size, self.scale).as_deref());
        }
        let (hub, id, generation) = (self.clone(), id.to_string(), self.account_generation.get());
        glib::spawn_future_local(async move {
            let file = path.clone();
            let there = gio::spawn_blocking(move || fetch_thumbnail(&id, &file)).await.unwrap_or(false);
            if there && hub.handle.is_open() && generation == hub.account_generation.get() {
                image.set_from_surface(rounded_picture(&path, size, hub.scale).as_deref());
            }
        });
    }

    fn drive_tile(self: &Rc<Self>, file: &Value) -> gtk::Button {
        let kind = account::drive_kind(s(file, "mime"));
        let symbol = match kind.as_str() {
            "Folder" => "folder-symbolic",
            "JPEG" | "PNG" => "image-x-generic-symbolic",
            "MP4" => "dmon-play",
            "Slides" => "dmon-screen",
            "Sheet" => "view-grid-symbolic",
            _ => "dmon-file",
        };
        let line = row_box(10, "");
        let mark = self.symbol(symbol, 18, "");
        set_class(&mark, "icon-chip", true);
        line.pack_start(&mark, false, false, 0);
        let seen = ["viewed", "modified"].into_iter().map(|k| s(file, k)).find(|t| !t.is_empty()).unwrap_or("");
        let seen = ago(account::when(seen));
        let detail = if seen.is_empty() { kind } else { format!("{kind} · {seen}") };
        line.pack_start(&titled(s(file, "name"), &detail), true, true, 0);
        let link = s(file, "link").to_string();
        let tile = self.button(s(file, "name"), &line, &["acct-tile"], move |hub| hub.open_link(&link));
        tile.set_tooltip_text(Some(s(file, "name")));
        tile
    }

    fn switch_row(
        self: &Rc<Self>, mark: &impl IsA<gtk::Widget>, title: &str, detail: &str, active: bool,
        changed: impl Fn(&Rc<Self>, bool) + 'static,
    ) -> gtk::Box {
        let line = row_box(12, "acct-switch-row");
        line.pack_start(mark, false, false, 0);
        line.pack_start(&middle(titled(title, detail)), true, true, 0);
        let toggle = middle(gtk::Switch::new());
        toggle.set_active(active);
        ui::accessible_name(&toggle, title);
        let hub = Rc::downgrade(self);
        toggle.connect_active_notify(move |toggle| {
            if let Some(hub) = hub.upgrade() {
                changed(&hub, toggle.is_active());
            }
        });
        line.pack_end(&toggle, false, false, 0);
        line
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numbers() {
        assert_eq!([compact(999), compact(2000), compact(15_260)], ["999", "2k", "15.3k"]);
        assert_eq!([thousands(7), thousands(1234), thousands(1_000_000)], ["7", "1,234", "1,000,000"]);
    }

    #[test]
    fn only_plain_video_ids_become_files_and_urls() {
        assert!(thumbnail_path("dQw4w9WgXcQ").is_some());
        assert!(["", "../../etc", "abc", "a/b/c/d/e"].iter().all(|id| thumbnail_path(id).is_none()));
        assert_eq!(quoted("a.b+c@x.y"), "a.b%2Bc%40x.y");
    }

    #[test]
    fn drive_groups() {
        assert!(in_group("Sheets", "application/vnd.google-apps.spreadsheet") && in_group("All", ""));
        assert!(!in_group("PDFs", "image/png") && in_group("Images", "image/png"));
    }
}
