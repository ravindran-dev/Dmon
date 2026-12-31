//! Sticky Notes inside Dmon Tools: quick capture, today's notes, checklists,
//! and live sync state shared atomically with `dmon-notes` and the phone.
use crate::host::Handle;
use crate::pagekit::{self, Page, button};
use crate::ui::{self, boxed, text};
use gtk::prelude::*;
use serde_json::{Value, json};
use std::cell::{Cell, RefCell};
use std::fs;
use std::path::PathBuf;
use std::rc::Rc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

fn data_dir() -> PathBuf {
    if let Ok(xdg) = std::env::var("XDG_DATA_HOME")
        && !xdg.is_empty()
    {
        return PathBuf::from(xdg).join("dmon-notes");
    }
    let home = std::env::var("HOME").unwrap_or_else(|_| "/tmp".into());
    PathBuf::from(home).join(".local/share/dmon-notes")
}

fn notes_path() -> PathBuf {
    data_dir().join("notes.json")
}

fn status_path() -> PathBuf {
    data_dir().join("sync-status.json")
}

fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

fn today_iso() -> String {
    // Use local system date via libc localtime_r for zero extra dependencies
    unsafe {
        let mut t: libc::time_t = 0;
        libc::time(&mut t);
        let mut tm: libc::tm = std::mem::zeroed();
        libc::localtime_r(&t, &mut tm);
        format!("{:04}-{:02}-{:02}", tm.tm_year + 1900, tm.tm_mon + 1, tm.tm_mday)
    }
}

fn new_id(prefix: &str) -> String {
    format!("{prefix}-{}-{}", now_ms(), std::process::id())
}

fn load_store() -> Value {
    let path = notes_path();
    if let Ok(raw) = fs::read_to_string(&path)
        && let Ok(val) = serde_json::from_str::<Value>(&raw)
        && val.is_object()
    {
        return val;
    }
    json!({
        "version": 2,
        "updatedAt": now_ms(),
        "headings": ["General", "Work", "Ideas", "Errands"],
        "notes": [],
        "tombstones": {}
    })
}

fn save_store(store: &mut Value) -> Result<(), String> {
    let dir = data_dir();
    fs::create_dir_all(&dir).map_err(|e| format!("Could not create folder: {e}"))?;
    let path = notes_path();
    if path.exists() {
        let _ = fs::copy(&path, dir.join("notes.json.bak"));
    }
    if let Some(obj) = store.as_object_mut() {
        obj.insert("version".into(), json!(2));
        obj.insert("updatedAt".into(), json!(now_ms()));
    }
    let tmp = dir.join(".notes.json.tmp");
    let body = serde_json::to_string_pretty(store).map_err(|e| e.to_string())?;
    fs::write(&tmp, body).map_err(|e| format!("Could not save note: {e}"))?;
    fs::rename(&tmp, &path).map_err(|e| format!("Could not commit note: {e}"))?;
    Ok(())
}

pub fn summary() -> (usize, String) {
    let store = load_store();
    let today = today_iso();
    let count = store
        .get("notes")
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .filter(|n| {
                    !n.get("archived").and_then(Value::as_bool).unwrap_or(false)
                        && n.get("date").and_then(Value::as_str) == Some(today.as_str())
                })
                .count()
        })
        .unwrap_or(0);
    let sync = fs::read_to_string(status_path())
        .ok()
        .and_then(|raw| serde_json::from_str::<Value>(&raw).ok())
        .and_then(|v| {
            let live = v.get("duplex").and_then(Value::as_bool).unwrap_or(false);
            let s = v.get("status").and_then(Value::as_str).unwrap_or("");
            if live && !s.is_empty() {
                Some(s.to_string())
            } else {
                None
            }
        });
    let detail = match (count, sync) {
        (0, Some(s)) => format!("No notes today · {s}"),
        (1, Some(s)) => format!("1 note today · {s}"),
        (n, Some(s)) => format!("{n} notes today · {s}"),
        (0, None) => "Dates, headings & phone sync".into(),
        (1, None) => "1 note today · dates & headings".into(),
        (n, None) => format!("{n} notes today · dates & headings"),
    };
    (count, detail)
}

fn quick_add(raw: &str) -> Result<(), String> {
    let mut text = raw.trim().to_string();
    if text.is_empty() {
        return Ok(());
    }
    let mut heading = "General".to_string();
    if text.starts_with('#')
        && let Some(space) = text.find(' ')
        && space > 1
    {
        heading = text[1..space].trim().to_string();
        text = text[space + 1..].trim().to_string();
    }
    if text.is_empty() {
        return Ok(());
    }
    let ts = now_ms();
    let mut checklist = Vec::new();
    let title;
    let body;
    if let Some(item) = text.strip_prefix("- [ ] ").or_else(|| text.strip_prefix("[ ] ")) {
        let clean = item.trim();
        checklist.push(json!({
            "id": new_id("chk"),
            "text": clean,
            "done": false,
            "updatedAt": ts,
            "deleted": false
        }));
        title = clean.to_string();
        body = String::new();
    } else if text.chars().count() <= 54 {
        title = text;
        body = String::new();
    } else {
        let head: String = text.chars().take(48).collect();
        title = format!("{}...", head.trim());
        body = text;
    }

    let mut store = load_store();
    if let Some(headings) = store.get_mut("headings").and_then(Value::as_array_mut) {
        let exists = headings
            .iter()
            .any(|h| h.as_str().is_some_and(|s| s.eq_ignore_ascii_case(&heading)));
        if !exists {
            headings.push(json!(heading));
        }
    }
    let note = json!({
        "id": new_id("tool"),
        "date": today_iso(),
        "heading": heading,
        "title": title,
        "body": body,
        "color": "default",
        "pinned": false,
        "archived": false,
        "checklist": checklist,
        "conflicts": [],
        "rev": 1,
        "updatedBy": "dmon-tools",
        "createdAt": ts,
        "updatedAt": ts
    });
    if let Some(notes) = store.get_mut("notes").and_then(Value::as_array_mut) {
        notes.insert(0, note);
    }
    save_store(&mut store)
}

fn toggle_pin(note_id: &str) -> Result<(), String> {
    let mut store = load_store();
    let ts = now_ms();
    if let Some(notes) = store.get_mut("notes").and_then(Value::as_array_mut) {
        for n in notes.iter_mut() {
            if n.get("id").and_then(Value::as_str) == Some(note_id)
                && let Some(obj) = n.as_object_mut()
            {
                let cur = obj.get("pinned").and_then(Value::as_bool).unwrap_or(false);
                let rev = obj.get("rev").and_then(Value::as_i64).unwrap_or(1);
                obj.insert("pinned".into(), json!(!cur));
                obj.insert("rev".into(), json!(rev + 1));
                obj.insert("updatedBy".into(), json!("dmon-tools"));
                obj.insert("updatedAt".into(), json!(ts));
                break;
            }
        }
    }
    save_store(&mut store)
}

fn toggle_check(note_id: &str, item_id: &str) -> Result<(), String> {
    let mut store = load_store();
    let ts = now_ms();
    if let Some(notes) = store.get_mut("notes").and_then(Value::as_array_mut) {
        for n in notes.iter_mut() {
            if n.get("id").and_then(Value::as_str) == Some(note_id)
                && let Some(obj) = n.as_object_mut()
            {
                if let Some(items) = obj.get_mut("checklist").and_then(Value::as_array_mut) {
                    for it in items.iter_mut() {
                        if it.get("id").and_then(Value::as_str) == Some(item_id)
                            && let Some(iobj) = it.as_object_mut()
                        {
                            let cur = iobj.get("done").and_then(Value::as_bool).unwrap_or(false);
                            iobj.insert("done".into(), json!(!cur));
                            iobj.insert("updatedAt".into(), json!(ts));
                        }
                    }
                }
                let rev = obj.get("rev").and_then(Value::as_i64).unwrap_or(1);
                obj.insert("rev".into(), json!(rev + 1));
                obj.insert("updatedBy".into(), json!("dmon-tools"));
                obj.insert("updatedAt".into(), json!(ts));
                break;
            }
        }
    }
    save_store(&mut store)
}

fn delete_note(note_id: &str) -> Result<(), String> {
    let mut store = load_store();
    let ts = now_ms();
    let mut removed_rev = 1i64;
    if let Some(notes) = store.get_mut("notes").and_then(Value::as_array_mut) {
        notes.retain(|n| {
            if n.get("id").and_then(Value::as_str) == Some(note_id) {
                removed_rev = n.get("rev").and_then(Value::as_i64).unwrap_or(1);
                false
            } else {
                true
            }
        });
    }
    if let Some(tombs) = store.get_mut("tombstones").and_then(Value::as_object_mut) {
        tombs.insert(
            note_id.into(),
            json!({ "at": ts, "rev": removed_rev + 1, "by": "dmon-tools" }),
        );
    }
    save_store(&mut store)
}

fn open_app(handle: Handle) {
    ui::spawn(&["dmon-notes"]);
    ui::close_later(handle);
}

struct View {
    handle: Handle,
    page: Page,
    show_all: Cell<bool>,
    snapshot: RefCell<String>,
}

impl View {
    fn refresh(self: &Rc<Self>) {
        let store = load_store();
        let today = today_iso();
        let show_all = self.show_all.get();
        let (_, status_detail) = summary();
        self.page.note.set_text(&status_detail);

        let mut items: Vec<Value> = store
            .get("notes")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default()
            .into_iter()
            .filter(|n| {
                if n.get("archived").and_then(Value::as_bool).unwrap_or(false) {
                    return false;
                }
                show_all || n.get("date").and_then(Value::as_str) == Some(today.as_str())
            })
            .collect();

        items.sort_by(|a, b| {
            let pa = a.get("pinned").and_then(Value::as_bool).unwrap_or(false);
            let pb = b.get("pinned").and_then(Value::as_bool).unwrap_or(false);
            pb.cmp(&pa).then_with(|| {
                let da = a.get("date").and_then(Value::as_str).unwrap_or("");
                let db = b.get("date").and_then(Value::as_str).unwrap_or("");
                db.cmp(da)
            })
        });

        let sig = serde_json::to_string(&(&show_all, &items)).unwrap_or_default();
        if *self.snapshot.borrow() == sig {
            return;
        }
        *self.snapshot.borrow_mut() = sig;

        ui::empty(&self.page.list);
        if items.is_empty() {
            self.page.list.pack_start(
                &text(
                    if show_all {
                        "No sticky notes yet. Add one above."
                    } else {
                        "No notes for today. Type #Work note text above."
                    },
                    &["tools-detail"],
                    0.0,
                    Some(40),
                ),
                false,
                false,
                6,
            );
            self.page.list.show_all();
            return;
        }

        for note in items.iter().take(18) {
            let id = note.get("id").and_then(Value::as_str).unwrap_or("").to_string();
            let heading = note.get("heading").and_then(Value::as_str).unwrap_or("General");
            let date = note.get("date").and_then(Value::as_str).unwrap_or("");
            let title = note.get("title").and_then(Value::as_str).unwrap_or("");
            let body = note.get("body").and_then(Value::as_str).unwrap_or("");
            let pinned = note.get("pinned").and_then(Value::as_bool).unwrap_or(false);

            let card = boxed(gtk::Orientation::Vertical, 4, &["grab-card"]);
            let top = boxed(gtk::Orientation::Horizontal, 6, &[]);
            let meta = if date == today {
                format!("#{heading}")
            } else {
                format!("#{heading} · {date}")
            };
            top.pack_start(&text(&meta, &["grab-time"], 0.0, None), true, true, 0);

            let pin_btn = button(if pinned { "★" } else { "☆" }, "Toggle pin", pinned);
            {
                let (view, id) = (self.clone(), id.clone());
                pin_btn.connect_clicked(move |_| {
                    let _ = toggle_pin(&id);
                    view.refresh();
                });
            }
            let del_btn = button("×", "Delete note", false);
            {
                let (view, id) = (self.clone(), id.clone());
                pagekit::sure(&del_btn, "Sure?", move || {
                    let _ = delete_note(&id);
                    view.refresh();
                });
            }
            top.pack_end(&del_btn, false, false, 0);
            top.pack_end(&pin_btn, false, false, 0);
            card.pack_start(&top, false, false, 0);

            if !title.is_empty() {
                card.pack_start(&text(title, &["check-title"], 0.0, Some(38)), false, false, 0);
            }
            if !body.is_empty() {
                let preview: String = body.chars().take(120).collect();
                card.pack_start(&text(&preview, &["tools-detail"], 0.0, Some(42)), false, false, 0);
            }
            if let Some(checks) = note.get("checklist").and_then(Value::as_array) {
                for ch in checks.iter().take(5) {
                    if ch.get("deleted").and_then(Value::as_bool).unwrap_or(false) {
                        continue;
                    }
                    let cid = ch.get("id").and_then(Value::as_str).unwrap_or("").to_string();
                    let label = ch.get("text").and_then(Value::as_str).unwrap_or("");
                    let done = ch.get("done").and_then(Value::as_bool).unwrap_or(false);
                    let cb = gtk::CheckButton::with_label(label);
                    cb.set_active(done);
                    let (view, nid) = (self.clone(), id.clone());
                    cb.connect_toggled(move |_| {
                        let _ = toggle_check(&nid, &cid);
                        view.refresh();
                    });
                    card.pack_start(&cb, false, false, 0);
                }
            }
            self.page.list.pack_start(&card, false, false, 0);
        }
        self.page.list.show_all();
    }
}

pub fn page(handle: Handle, back: Rc<dyn Fn()>) -> (gtk::Box, Rc<dyn Fn()>) {
    let page = pagekit::page("Sticky Notes", back);
    let open_btn = button("Open app", "Open Dmon Notes desktop app", true);
    open_btn.connect_clicked(move |_| open_app(handle));
    let scope_btn = button("All", "Show all dates", false);
    page.head.pack_end(&open_btn, false, false, 0);
    page.head.pack_end(&scope_btn, false, false, 0);
    page.head.show_all();

    // Quick capture row right under the header
    let add_row = boxed(gtk::Orientation::Horizontal, 6, &[]);
    let entry = gtk::Entry::new();
    entry.set_placeholder_text(Some("#Heading note, or [ ] task…"));
    let add_btn = button("Add", "Save sticky note", true);
    add_row.pack_start(&entry, true, true, 0);
    add_row.pack_end(&add_btn, false, false, 0);
    add_row.show_all();
    page.root.pack_start(&add_row, false, false, 0);
    page.root.reorder_child(&add_row, 2);

    let root = page.root.clone();
    let view = Rc::new(View {
        handle,
        page,
        show_all: Cell::new(false),
        snapshot: RefCell::default(),
    });

    {
        let (view, entry, input) = (view.clone(), entry.clone(), entry);
        let submit = Rc::new(move || {
            let txt = entry.text().to_string();
            if txt.trim().is_empty() {
                return;
            }
            match quick_add(&txt) {
                Ok(()) => {
                    entry.set_text("");
                    view.refresh();
                }
                Err(why) => view.page.note.set_text(&why),
            }
        });
        let s1 = submit.clone();
        input.connect_activate(move |_| s1());
        add_btn.connect_clicked(move |_| submit());
    }
    {
        let (view, scope_btn) = (view.clone(), scope_btn.clone());
        scope_btn.connect_clicked(move |btn| {
            let next = !view.show_all.get();
            view.show_all.set(next);
            btn.set_label(if next { "Today" } else { "All" });
            view.refresh();
        });
    }

    let running = Cell::new(false);
    let start = move || {
        view.refresh();
        if running.replace(true) {
            return;
        }
        let weak = Rc::downgrade(&view);
        glib::timeout_add_local(Duration::from_secs(2), move || {
            let Some(view) = weak.upgrade().filter(|v| v.handle.is_open()) else {
                return glib::ControlFlow::Break;
            };
            if view.page.root.is_mapped() {
                view.refresh();
            }
            glib::ControlFlow::Continue
        });
    };
    (root, Rc::new(start))
}
