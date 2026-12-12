//! Progress toasts for the file-operation windows of Thunar and archive tools,
//! read through the accessibility bus.
use crate::{launch, sway, util};
use glib::translate::from_glib_full;
use gtk::gio;
use gtk::glib;
use serde_json::{Value, json};
use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};
use std::ffi::{CStr, CString, c_char, c_int, c_uint, c_void};
use std::io::Write;
use std::process::{Child, Command, Stdio};
use std::ptr;
use std::rc::Rc;
use std::time::Duration;

/// The few calls needed from libatspi, which GTK already loads.
mod ffi {
    use super::*;
    pub type Error = *mut glib::ffi::GError;
    pub type Raw = glib::gobject_ffi::GObject;
    pub const ROLE_PROGRESS_BAR: c_int = 42;
    pub const STATE_DEFUNCT: c_int = 6;

    #[repr(C)]
    pub struct Event {
        pub kind: *const c_char,
        pub source: *mut Raw,
    }

    #[link(name = "atspi")]
    unsafe extern "C" {
        pub fn atspi_init() -> c_int;
        pub fn atspi_set_timeout(value: c_int, startup: c_int);
        pub fn atspi_get_desktop(index: c_int) -> *mut Raw;
        pub fn atspi_accessible_get_name(o: *mut Raw, e: *mut Error) -> *mut c_char;
        pub fn atspi_accessible_get_role(o: *mut Raw, e: *mut Error) -> c_int;
        pub fn atspi_accessible_get_child_count(o: *mut Raw, e: *mut Error) -> c_int;
        pub fn atspi_accessible_get_child_at_index(o: *mut Raw, index: c_int, e: *mut Error) -> *mut Raw;
        pub fn atspi_accessible_get_application(o: *mut Raw, e: *mut Error) -> *mut Raw;
        pub fn atspi_accessible_get_process_id(o: *mut Raw, e: *mut Error) -> c_uint;
        pub fn atspi_accessible_get_state_set(o: *mut Raw) -> *mut Raw;
        pub fn atspi_state_set_contains(set: *mut Raw, state: c_int) -> glib::ffi::gboolean;
        pub fn atspi_accessible_get_value_iface(o: *mut Raw) -> *mut Raw;
        pub fn atspi_value_get_minimum_value(o: *mut Raw, e: *mut Error) -> f64;
        pub fn atspi_value_get_maximum_value(o: *mut Raw, e: *mut Error) -> f64;
        pub fn atspi_value_get_current_value(o: *mut Raw, e: *mut Error) -> f64;
        pub fn atspi_event_get_type() -> glib::ffi::GType;
        pub fn atspi_event_listener_new(
            callback: extern "C" fn(*mut Event, *mut c_void),
            data: *mut c_void,
            destroyed: *const c_void,
        ) -> *mut Raw;
        pub fn atspi_event_listener_register(listener: *mut Raw, kind: *const c_char, e: *mut Error) -> glib::ffi::gboolean;
    }
}

/// Runs a call that reports a GError; `None` if it did.
fn checked<T>(call: impl FnOnce(*mut ffi::Error) -> T) -> Option<T> {
    let mut error: ffi::Error = ptr::null_mut();
    let value = call(&mut error);
    if error.is_null() {
        return Some(value);
    }
    // SAFETY: a GError handed to us by the call above.
    unsafe { glib::ffi::g_error_free(error) };
    None
}

/// An object on the accessibility bus. The library hands out one object per
/// widget, so comparing them compares the widgets.
#[derive(Clone, PartialEq, Eq, Hash)]
struct Node(glib::Object);

// SAFETY (all calls below): `raw` is a live AtspiAccessible and every returned
// object or string is owned by the caller, as documented by libatspi.
impl Node {
    fn own(raw: *mut ffi::Raw) -> Option<Self> {
        (!raw.is_null()).then(|| Node(unsafe { from_glib_full(raw) }))
    }

    fn raw(&self) -> *mut ffi::Raw {
        glib::translate::ToGlibPtr::to_glib_none(&self.0).0
    }

    fn desktop() -> Option<Self> {
        Self::own(unsafe { ffi::atspi_get_desktop(0) })
    }

    fn name(&self) -> Option<String> {
        let text = checked(|e| unsafe { ffi::atspi_accessible_get_name(self.raw(), e) })?;
        (!text.is_null()).then(|| unsafe { from_glib_full::<_, glib::GString>(text) }.to_string())
    }

    fn children(&self, limit: i32) -> Option<Vec<Node>> {
        let count = checked(|e| unsafe { ffi::atspi_accessible_get_child_count(self.raw(), e) })?;
        let child = |i| checked(|e| unsafe { ffi::atspi_accessible_get_child_at_index(self.raw(), i, e) });
        Some((0..count.min(limit)).filter_map(|i| Self::own(child(i)?)).collect())
    }

    fn application(&self) -> Option<Self> {
        Self::own(checked(|e| unsafe { ffi::atspi_accessible_get_application(self.raw(), e) })?)
    }

    fn pid(&self) -> Option<i64> {
        checked(|e| unsafe { ffi::atspi_accessible_get_process_id(self.raw(), e) }).map(i64::from)
    }

    fn is_gone(&self) -> bool {
        unsafe {
            let states = ffi::atspi_accessible_get_state_set(self.raw());
            if states.is_null() {
                return true;
            }
            let gone = ffi::atspi_state_set_contains(states, ffi::STATE_DEFUNCT) != 0;
            glib::gobject_ffi::g_object_unref(states);
            gone
        }
    }

    /// `Some(Some(fraction))` for a progress bar that knows how far it is.
    fn progress(&self) -> Option<Option<f64>> {
        unsafe {
            let value = ffi::atspi_accessible_get_value_iface(self.raw());
            if value.is_null() {
                return None;
            }
            let range = (|| {
                let low = checked(|e| ffi::atspi_value_get_minimum_value(value, e))?;
                let high = checked(|e| ffi::atspi_value_get_maximum_value(value, e))?;
                let now = checked(|e| ffi::atspi_value_get_current_value(value, e))?;
                Some((high > low).then(|| (now - low) / (high - low)))
            })();
            glib::gobject_ffi::g_object_unref(value);
            range
        }
    }

    /// Every progress bar in this window; `None` when it cannot be read.
    fn progress_bars(&self) -> Option<Vec<Option<f64>>> {
        let (mut found, mut pending) = (Vec::new(), vec![self.clone()]);
        for _ in 0..160 {
            let Some(widget) = pending.pop() else { break };
            let role = checked(|e| unsafe { ffi::atspi_accessible_get_role(widget.raw(), e) })?;
            if role == ffi::ROLE_PROGRESS_BAR {
                found.extend(widget.progress());
            } else {
                pending.extend(widget.children(32)?);
            }
        }
        Some(found)
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct Operation {
    title: &'static str,
    subtitle: &'static str,
    icon: &'static str,
}

const ARCHIVE_APPS: [&str; 8] =
    ["archive manager", "file-roller", "org.gnome.fileroller", "ark", "org.kde.ark", "xarchiver", "engrampa", "org.mate.engrampa"];
const ARCHIVE_ACTIONS: [&str; 7] =
    ["extract", "compress", "progress", "add files", "adding files", "create archive", "creating archive"];

fn operation(app: &str, window: &str) -> Option<Operation> {
    let (app, window) = (app.to_lowercase(), window.to_lowercase());
    if app == "thunar" && window == "file operation progress" {
        return Some(Operation { title: "File operations", subtitle: "Thunar", icon: "system-file-manager-symbolic" });
    }
    (ARCHIVE_APPS.contains(&app.as_str()) && ARCHIVE_ACTIONS.iter().any(|a| window.contains(a))).then_some(Operation {
        title: "Archive operation",
        subtitle: "Working on archive",
        icon: "package-x-generic-symbolic",
    })
}

/// The toast of one operation; it leaves when its pipe closes.
struct Job {
    operation: Operation,
    toast: Option<Child>,
    previous: Value,
}

impl Job {
    fn update(&mut self, fraction: Option<f64>, message: &str) {
        let event = json!({"fraction": fraction, "message": message});
        if event == self.previous {
            return;
        }
        if self.toast.is_none() {
            let Operation { title, subtitle, icon } = self.operation;
            self.toast = Command::new(launch::own_program())
                .args(["launch-toast", "--icon", icon, "--sub", subtitle, "--progress-stdin", "--delay", "0.3", "--", title])
                .stdin(Stdio::piped())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .spawn()
                .ok();
        }
        if let Some(pipe) = self.toast.as_mut().and_then(|t| t.stdin.as_mut()) {
            let _ = writeln!(pipe, "{event}");
        }
        self.previous = event;
    }
}

impl Drop for Job {
    fn drop(&mut self) {
        if let Some(mut toast) = self.toast.take() {
            drop(toast.stdin.take());
            std::thread::spawn(move || toast.wait());
        }
    }
}

#[derive(Default)]
struct Watcher {
    jobs: RefCell<HashMap<Node, Job>>,
    refreshing: Cell<bool>,
    scans: RefCell<HashSet<i64>>,
}

impl Watcher {
    fn open(self: &Rc<Self>, window: Node, known: Option<Operation>) {
        if self.jobs.borrow().contains_key(&window) {
            return;
        }
        let found = known.or_else(|| operation(&window.application()?.name()?, &window.name()?));
        let Some(operation) = found else { return };
        self.jobs.borrow_mut().insert(window, Job { operation, toast: None, previous: Value::Null });
        if !self.refreshing.replace(true) {
            let view = self.clone();
            glib::timeout_add_local(Duration::from_millis(350), move || view.refresh());
        }
    }

    fn refresh(&self) -> glib::ControlFlow {
        let windows: Vec<Node> = self.jobs.borrow().keys().cloned().collect();
        for window in windows {
            // reading the bus can run other callbacks: hold no borrow meanwhile
            let bars = if window.is_gone() { None } else { window.progress_bars() };
            let mut jobs = self.jobs.borrow_mut();
            let Some(bars) = bars else {
                jobs.remove(&window);
                continue;
            };
            let Some(job) = jobs.get_mut(&window) else { continue };
            match bars[..] {
                [] => {}
                [one] => job.update(one.filter(|f| *f > 0.0 && *f <= 1.0), job.operation.subtitle),
                _ => job.update(None, &format!("{} operations", bars.len())),
            }
        }
        if self.jobs.borrow().is_empty() {
            self.refreshing.set(false);
            return glib::ControlFlow::Break;
        }
        glib::ControlFlow::Continue
    }

    /// Open the windows that exist already; with a pid only those of that app.
    fn scan(self: &Rc<Self>, only: Option<(i64, Operation)>) {
        for app in Node::desktop().and_then(|d| d.children(i32::MAX)).unwrap_or_default() {
            if only.is_some_and(|(pid, _)| app.pid() != Some(pid)) {
                continue;
            }
            for window in app.children(i32::MAX).unwrap_or_default() {
                self.open(window, only.map(|(_, operation)| operation));
            }
        }
    }

    /// Some GTK 4 archive tools map their progress window without telling the
    /// accessibility bus.
    async fn watch_sway(self: Rc<Self>) {
        let Ok(mut events) = sway::Events::subscribe("[\"window\"]") else { return };
        loop {
            let read = gio::spawn_blocking(move || {
                let event = events.next_event();
                (events, event)
            });
            let Ok((back, Ok(event))) = read.await else {
                if sway::session_gone() {
                    std::process::exit(0);
                }
                return;
            };
            events = back;
            let window = &event["container"];
            let app = window["app_id"].as_str().unwrap_or_default();
            let relevant = matches!(event["change"].as_str(), Some("new" | "title" | "focus"));
            if !relevant || !ARCHIVE_APPS.contains(&app.to_lowercase().as_str()) {
                continue;
            }
            let found = operation(app, window["name"].as_str().unwrap_or_default());
            let (Some(found), Some(pid)) = (found, window["pid"].as_i64()) else { continue };
            if self.scans.borrow_mut().insert(pid) {
                let view = self.clone();
                glib::timeout_add_local_once(Duration::from_millis(140), move || {
                    view.scans.borrow_mut().remove(&pid);
                    view.scan(Some((pid, found)));
                });
            }
        }
    }
}

extern "C" fn on_event(event: *mut ffi::Event, data: *mut c_void) {
    // SAFETY: `data` is the Rc leaked in main(); the event is ours to free.
    unsafe {
        let watcher = Rc::from_raw(data as *const Watcher);
        let view = watcher.clone();
        std::mem::forget(watcher);
        let closing = CStr::from_ptr((*event).kind).to_bytes() == b"window:destroy";
        let source = (*event).source;
        if !source.is_null() {
            glib::gobject_ffi::g_object_ref(source);
            if let Some(window) = Node::own(source) {
                if closing {
                    view.jobs.borrow_mut().remove(&window);
                } else {
                    view.open(window, None);
                }
            }
        }
        glib::gobject_ffi::g_boxed_free(ffi::atspi_event_get_type(), event.cast());
    }
}

pub fn main() -> i32 {
    if std::env::var_os("WAYLAND_DISPLAY").is_none() {
        return 0;
    }
    let Some(_lock) = util::single_instance(&util::runtime_dir().join("dmon-file-progress.lock")) else { return 0 };
    // SAFETY: library set-up, once and from the main thread.
    unsafe {
        if !matches!(ffi::atspi_init(), 0 | 1) {
            return 1;
        }
        ffi::atspi_set_timeout(500, 1000);
    }
    let watcher = Rc::new(Watcher::default());
    // SAFETY: the listener lives as long as the process, and so does its data.
    unsafe {
        let data = Rc::into_raw(watcher.clone()) as *mut c_void;
        let listener = ffi::atspi_event_listener_new(on_event, data, ptr::null());
        for kind in ["window:create", "window:activate", "window:destroy"] {
            let kind = CString::new(kind).expect("no NUL");
            checked(|e| ffi::atspi_event_listener_register(listener, kind.as_ptr(), e));
        }
    }
    watcher.scan(None);
    glib::spawn_future_local(watcher.clone().watch_sway());
    glib::MainLoop::new(None, false).run();
    0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_file_operations_get_a_toast() {
        assert_eq!(operation("Thunar", "File Operation Progress").unwrap().title, "File operations");
        assert_eq!(operation("thunar", "Downloads"), None);
        assert_eq!(operation("org.gnome.FileRoller", "Extracting files").unwrap().title, "Archive operation");
        assert_eq!(operation("kitty", "extract"), None);
    }
}
