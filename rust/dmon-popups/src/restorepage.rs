//! Restore points: the system's packages as they were before an update.
use crate::host::Handle;
use crate::pagekit::{self, Page, button, card, work};
use crate::restore::{Plan, Store};
use crate::{ui, util};
use gtk::glib;
use gtk::prelude::*;
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::rc::Rc;

const HELPER: &str = "/usr/local/libexec/dmon-restore";
const POINTS: &str = "/var/lib/dmon/restore";
/// It outlives the popup and this program: pacman must never lose its output.
const SCRIPT: &str = r#"
exec 9>"$1.lock"; flock -n 9 || exit 1
LC_ALL=C systemd-inhibit --what=sleep:shutdown:idle:handle-lid-switch --who=Dmon --why="Going back to a restore point" \
  pkexec "$2" undo "$3" >"$1" 2>&1 9>&-
case $? in
  0) notify-send -a "Dmon" -i system-software-update-symbolic "Back at the restore point" "Restart the computer to use it everywhere." ;;
  126|127) ;;
  *) notify-send -a "Dmon" -u critical -i dialog-warning-symbolic "Going back did not finish" "$(tail -n 2 "$1")" ;;
esac
"#;

struct Point {
    id: String,
    reason: String,
    plan: Option<Plan>,
}

pub fn installed() -> bool {
    std::path::Path::new(HELPER).is_file()
}

fn log() -> PathBuf {
    util::runtime_dir().join("dmon-restore.log")
}

fn busy() -> bool {
    let lock = log().with_extension("log.lock");
    lock.exists() && util::single_instance(&lock).is_none()
}

fn points() -> Vec<Point> {
    let store = Store::real();
    let read = |id: &str| util::read_trim(format!("{POINTS}/{id}/reason"));
    store.points().into_iter().map(|id| Point { reason: read(&id), plan: store.plan(&id).ok(), id }).collect()
}

fn describe(plan: &Plan) -> String {
    let count = |n: usize, what: &str| (n > 0).then(|| format!("{n} {what}"));
    let parts: Vec<String> =
        [count(plan.change.len(), "changed"), count(plan.remove.len(), "new"), count(plan.back.len(), "removed")].into_iter().flatten().collect();
    if parts.is_empty() { "The same as now".into() } else { format!("Since then: {}", parts.join(", ")) }
}

fn when(id: &str) -> String {
    let time = id.parse().ok().and_then(|t| glib::DateTime::from_unix_local(t).ok());
    time.and_then(|t| t.format("%a %e %b, %H:%M").ok()).map_or(id.to_string(), |t| t.replace("  ", " "))
}

/// Ask the root helper. The words for the note when it did not work.
fn helper(args: &[&str]) -> Result<(), String> {
    let out = Command::new("pkexec").arg(HELPER).args(args).stdin(Stdio::null()).output().map_err(|e| e.to_string())?;
    match out.status.code() {
        Some(0) => Ok(()),
        Some(126 | 127) => Err("Nothing was changed: the password was not confirmed.".into()),
        _ => Err(String::from_utf8_lossy(&out.stderr).trim().trim_start_matches("dmon-restore: ").to_string()),
    }
}

fn fill(handle: Handle, page: &Rc<Page>, save: &gtk::Button) {
    let (page, save) = (page.clone(), save.clone());
    work(handle, || (points(), busy()), move |(points, busy)| {
        ui::empty(&page.list);
        if !installed() {
            save.set_sensitive(false);
            page.note.set_text("Not installed yet. In a terminal, run:  sudo ~/dmon/install-root.sh");
            return;
        }
        if busy {
            page.note.set_text("Going back right now. Don't switch the computer off; you'll be told when it is done.");
        } else if points.is_empty() {
            page.note.set_text("One is saved before every update. You can also save one now.");
        } else {
            page.note.set_text("Going back changes programs, not your files. Settings in /etc stay as they are; a copy is kept with each point.");
        }
        for point in points {
            let title = when(&point.id);
            let detail = |state: String| format!("{}\n{state}", point.reason);
            let Some(plan) = &point.plan else { continue };
            let missing = plan.missing.len();
            let state = if missing > 0 { format!("Not possible: package files are gone ({}{})", plan.missing[0], if missing > 1 { format!(" and {} more", missing - 1) } else { String::new() }) } else { describe(plan) };
            let (undo, remove) = (button("Go back", &format!("Go back to {title}"), false), button("✕", &format!("Delete {title}"), false));
            undo.set_sensitive(!busy && missing == 0 && *plan != Plan::default());
            remove.set_sensitive(!busy);
            let (id, view, save_) = (point.id.clone(), page.clone(), save.clone());
            pagekit::sure(&undo, "Sure?", move || {
                util::spawn_detached(Command::new("setsid").args(["sh", "-c", SCRIPT, "dmon-restore"]).arg(log()).args([HELPER, &id]));
                view.note.set_text("Confirm the password. You'll be told when it is done.");
                let (view, save) = (view.clone(), save_.clone());
                glib::timeout_add_local_once(std::time::Duration::from_secs(1), move || if handle.is_open() { fill(handle, &view, &save) });
            });
            let (id, view, save_) = (point.id.clone(), page.clone(), save.clone());
            pagekit::sure(&remove, "Delete?", move || {
                let (id, view, save) = (id.clone(), view.clone(), save_.clone());
                work(handle, move || helper(&["remove", &id]), move |done| finish(handle, &view, &save, done));
            });
            page.list.pack_start(&card("\u{F02DA}", &title, &detail(state), &[undo.upcast_ref(), remove.upcast_ref()]), false, false, 0);
        }
        page.list.show_all();
    });
}

fn finish(handle: Handle, page: &Rc<Page>, save: &gtk::Button, done: Result<(), String>) {
    match done {
        Ok(()) => fill(handle, page, save),
        Err(why) => page.note.set_text(&why),
    }
}

pub fn page(handle: Handle, back: Rc<dyn Fn()>) -> (gtk::Box, Rc<dyn Fn()>) {
    let page = Rc::new(pagekit::page("Restore points", back));
    let save = button("Save now", "Save a restore point now", true);
    page.head.pack_end(&save, false, false, 0);
    save.show();
    let (view, again) = (page.clone(), save.clone());
    save.connect_clicked(move |save| {
        save.set_sensitive(false);
        view.note.set_text("Saving…");
        let (view, save) = (view.clone(), save.clone());
        work(handle, || helper(&["create"]), move |done| {
            save.set_sensitive(true);
            finish(handle, &view, &save, done);
        });
    });
    (page.root.clone(), Rc::new(move || fill(handle, &page, &again)))
}
