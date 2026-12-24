//! Pictures of windows and screens straight from the compositor, hidden windows
//! included. The window switcher, the recorder and the magnifier share it.
use memmap2::MmapMut;
use std::collections::HashMap;
use std::io;
use std::os::fd::{AsFd, AsRawFd};
use std::time::{Duration, Instant};
use wayland_client::globals::{GlobalListContents, registry_queue_init};
pub use wayland_client::protocol::wl_output::Transform;
use wayland_client::protocol::{wl_buffer, wl_output, wl_registry, wl_shm, wl_shm_pool};
use wayland_client::{Connection, Dispatch, EventQueue, Proxy, QueueHandle, WEnum, delegate_noop, event_created_child};
use wayland_protocols::ext::foreign_toplevel_list::v1::client::{
    ext_foreign_toplevel_handle_v1::{self, ExtForeignToplevelHandleV1},
    ext_foreign_toplevel_list_v1::{self, ExtForeignToplevelListV1},
};
use wayland_protocols::ext::image_capture_source::v1::client::{
    ext_foreign_toplevel_image_capture_source_manager_v1::ExtForeignToplevelImageCaptureSourceManagerV1,
    ext_image_capture_source_v1::ExtImageCaptureSourceV1,
    ext_output_image_capture_source_manager_v1::ExtOutputImageCaptureSourceManagerV1,
};
use wayland_protocols::ext::image_copy_capture::v1::client::{
    ext_image_copy_capture_frame_v1::{self, ExtImageCopyCaptureFrameV1},
    ext_image_copy_capture_manager_v1::{ExtImageCopyCaptureManagerV1, Options},
    ext_image_copy_capture_session_v1::{self, ExtImageCopyCaptureSessionV1},
};

#[derive(Clone, Debug)]
pub enum Target {
    /// `foreign_toplevel_identifier` in sway's tree.
    Window(String),
    /// Output name, such as eDP-1.
    Screen(String),
}

#[derive(Default)]
struct State {
    windows: Vec<(ExtForeignToplevelHandleV1, String)>,
    screens: HashMap<String, wl_output::WlOutput>,
    size: (u32, u32),
    formats: Vec<wl_shm::Format>,
    /// The compositor has said what a buffer must look like.
    described: bool,
    ready: bool,
    /// Quarter turns of the screen, and whether it is mirrored.
    turned: Option<wl_output::Transform>,
    failed: Option<&'static str>,
    ended: bool,
}

impl Dispatch<wl_registry::WlRegistry, GlobalListContents> for State {
    fn event(_: &mut Self, _: &wl_registry::WlRegistry, _: wl_registry::Event, _: &GlobalListContents, _: &Connection, _: &QueueHandle<Self>) {}
}

impl Dispatch<wl_output::WlOutput, ()> for State {
    fn event(state: &mut Self, output: &wl_output::WlOutput, event: wl_output::Event, _: &(), _: &Connection, _: &QueueHandle<Self>) {
        if let wl_output::Event::Name { name } = event {
            state.screens.insert(name, output.clone());
        }
    }
}

impl Dispatch<ExtForeignToplevelListV1, ()> for State {
    fn event(state: &mut Self, _: &ExtForeignToplevelListV1, event: ext_foreign_toplevel_list_v1::Event, _: &(), _: &Connection, _: &QueueHandle<Self>) {
        if let ext_foreign_toplevel_list_v1::Event::Toplevel { toplevel } = event {
            state.windows.push((toplevel, String::new()));
        }
    }
    event_created_child!(State, ExtForeignToplevelListV1, [
        ext_foreign_toplevel_list_v1::EVT_TOPLEVEL_OPCODE => (ExtForeignToplevelHandleV1, ()),
    ]);
}

impl Dispatch<ExtForeignToplevelHandleV1, ()> for State {
    fn event(state: &mut Self, handle: &ExtForeignToplevelHandleV1, event: ext_foreign_toplevel_handle_v1::Event, _: &(), _: &Connection, _: &QueueHandle<Self>) {
        match event {
            ext_foreign_toplevel_handle_v1::Event::Identifier { identifier } => {
                if let Some(window) = state.windows.iter_mut().find(|w| w.0 == *handle) {
                    window.1 = identifier;
                }
            }
            ext_foreign_toplevel_handle_v1::Event::Closed => state.windows.retain(|w| w.0 != *handle),
            _ => {}
        }
    }
}

impl Dispatch<ExtImageCopyCaptureSessionV1, ()> for State {
    fn event(state: &mut Self, _: &ExtImageCopyCaptureSessionV1, event: ext_image_copy_capture_session_v1::Event, _: &(), _: &Connection, _: &QueueHandle<Self>) {
        use ext_image_copy_capture_session_v1::Event;
        // the first word of a new description, in whichever order it comes
        if state.described && matches!(event, Event::BufferSize { .. } | Event::ShmFormat { .. }) {
            state.formats.clear();
            state.described = false;
        }
        match event {
            Event::BufferSize { width, height } => state.size = (width, height),
            Event::ShmFormat { format: WEnum::Value(format) } => state.formats.push(format),
            Event::Done => state.described = true,
            Event::Stopped => state.ended = true,
            _ => {}
        }
    }
}

impl Dispatch<ExtImageCopyCaptureFrameV1, ()> for State {
    fn event(state: &mut Self, _: &ExtImageCopyCaptureFrameV1, event: ext_image_copy_capture_frame_v1::Event, _: &(), _: &Connection, _: &QueueHandle<Self>) {
        use ext_image_copy_capture_frame_v1::{Event, FailureReason};
        match event {
            Event::Ready => state.ready = true,
            Event::Transform { transform: WEnum::Value(transform) } => state.turned = Some(transform),
            Event::Failed { reason } => {
                state.failed = Some(match reason {
                    WEnum::Value(FailureReason::BufferConstraints) => "size",
                    WEnum::Value(FailureReason::Stopped) => "stopped",
                    _ => "unknown",
                });
            }
            _ => {}
        }
    }
}

delegate_noop!(State: ignore wl_shm::WlShm);
delegate_noop!(State: ignore wl_buffer::WlBuffer);
delegate_noop!(State: wl_shm_pool::WlShmPool);
delegate_noop!(State: ExtImageCaptureSourceV1);
delegate_noop!(State: ExtOutputImageCaptureSourceManagerV1);
delegate_noop!(State: ExtForeignToplevelImageCaptureSourceManagerV1);
delegate_noop!(State: ExtImageCopyCaptureManagerV1);

fn wrong(what: impl std::fmt::Display) -> io::Error {
    io::Error::other(what.to_string())
}

/// Handle events until `done`, at most until `end`.
fn wait(connection: &Connection, queue: &mut EventQueue<State>, state: &mut State, end: Instant, done: impl Fn(&State) -> bool) -> io::Result<bool> {
    loop {
        queue.dispatch_pending(state).map_err(wrong)?;
        if done(state) {
            return Ok(true);
        }
        // even with no time left, take what has already arrived
        let left = end.saturating_duration_since(Instant::now());
        connection.flush().map_err(wrong)?;
        let Some(guard) = queue.prepare_read() else { continue };
        let mut poll = libc::pollfd { fd: guard.connection_fd().as_raw_fd(), events: libc::POLLIN, revents: 0 };
        // SAFETY: one valid pollfd whose descriptor the guard keeps open.
        let found = unsafe { libc::poll(&mut poll, 1, left.as_micros().div_ceil(1000).min(1000) as i32) };
        if found > 0 {
            guard.read().map_err(wrong)?;
        } else if left.is_zero() {
            return Ok(false);
        }
    }
}

struct Buffer {
    size: (u32, u32),
    format: wl_shm::Format,
    map: MmapMut,
    buffer: wl_buffer::WlBuffer,
}

impl Drop for Buffer {
    fn drop(&mut self) {
        self.buffer.destroy();
    }
}

/// One frame, four bytes a pixel: three colours, then alpha or nothing of use.
pub struct Picture<'a> {
    pub size: (u32, u32),
    pub alpha: bool,
    /// Red, green, blue; otherwise blue, green, red as cairo has it.
    pub red_first: bool,
    /// How the screen is turned; the picture itself is not.
    pub turned: wl_output::Transform,
    pub data: &'a [u8],
}

/// A scaled picture in cairo's order, which threads may pass on.
pub struct Pixels {
    pub size: (i32, i32),
    data: Vec<u8>,
}

impl Pixels {
    pub fn surface(self) -> Option<gtk::cairo::ImageSurface> {
        gtk::cairo::ImageSurface::create_for_data(self.data, gtk::cairo::Format::ARgb32, self.size.0, self.size.1, self.size.0 * 4).ok()
    }
}

impl Picture<'_> {
    /// Part of the picture, scaled by `scale`, as cairo draws it. Each result
    /// pixel is the middle of what it covers, averaged when it covers several.
    pub fn scaled(&self, from: (u32, u32, u32, u32), scale: f64) -> Option<Pixels> {
        let (x0, y0, width, height) = from;
        if width == 0 || height == 0 || x0 + width > self.size.0 || y0 + height > self.size.1 || scale <= 0.0 {
            return None;
        }
        let size = |n: u32| ((f64::from(n) * scale).round() as usize).max(1);
        let (w, h) = (size(width), size(height));
        // up to 4×4 samples keep small text readable in a preview
        let taps = (1.0 / scale).ceil().clamp(1.0, 4.0) as usize;
        let row = self.size.0 as usize * 4;
        let places = |n: usize, start: u32, length: u32| -> Vec<usize> {
            let step = f64::from(length) / (n * taps) as f64;
            (0..n * taps).map(|i| start as usize + (((i as f64 + 0.5) * step) as usize).min(length as usize - 1)).collect()
        };
        let (columns, rows) = (places(w, x0, width), places(h, y0, height));
        let mut data = Vec::with_capacity(w * h * 4);
        let count = (taps * taps) as u32;
        for lines in rows.chunks(taps) {
            for across in columns.chunks(taps) {
                let mut sum = [0u32; 4];
                for line in lines {
                    for column in across {
                        let at = line * row + column * 4;
                        for (total, byte) in sum.iter_mut().zip(&self.data[at..at + 4]) {
                            *total += u32::from(*byte);
                        }
                    }
                }
                let mut pixel = sum.map(|s| (s / count) as u8);
                if self.red_first {
                    pixel.swap(0, 2);
                }
                if !self.alpha {
                    pixel[3] = 255;
                }
                data.extend_from_slice(&pixel);
            }
        }
        Some(Pixels { size: (w as i32, h as i32), data })
    }
}

/// The connection; streams are opened on it one after another.
pub struct Capture {
    connection: Connection,
    queue: EventQueue<State>,
    state: State,
    shm: wl_shm::WlShm,
    screens: ExtOutputImageCaptureSourceManagerV1,
    windows: Option<ExtForeignToplevelImageCaptureSourceManagerV1>,
    copier: ExtImageCopyCaptureManagerV1,
}

impl Capture {
    pub fn connect() -> io::Result<Self> {
        let connection = Connection::connect_to_env().map_err(wrong)?;
        let (globals, mut queue) = registry_queue_init::<State>(&connection).map_err(wrong)?;
        let handle = queue.handle();
        let shm = globals.bind(&handle, 1..=1, ()).map_err(wrong)?;
        let screens = globals.bind(&handle, 1..=1, ()).map_err(wrong)?;
        let copier = globals.bind(&handle, 1..=1, ()).map_err(wrong)?;
        let windows = globals.bind(&handle, 1..=1, ()).ok();
        let _list: Option<ExtForeignToplevelListV1> = globals.bind(&handle, 1..=1, ()).ok();
        globals.contents().with_list(|list| {
            for global in list.iter().filter(|g| g.interface == wl_output::WlOutput::interface().name && g.version >= 4) {
                globals.registry().bind::<wl_output::WlOutput, _, _>(global.name, 4, &handle, ());
            }
        });
        let mut state = State::default();
        // the lists, then what each entry says about itself
        for _ in 0..2 {
            queue.roundtrip(&mut state).map_err(wrong)?;
        }
        Ok(Capture { connection, queue, state, shm, screens, windows, copier })
    }

    pub fn stream(&mut self, target: &Target, cursor: bool) -> io::Result<Stream<'_>> {
        let handle = self.queue.handle();
        let source = match target {
            Target::Screen(name) => {
                let output = self.state.screens.get(name).ok_or_else(|| wrong(format!("no screen {name}")))?;
                self.screens.create_source(output, &handle, ())
            }
            Target::Window(id) => {
                let window = self.state.windows.iter().find(|w| w.1 == *id).ok_or_else(|| wrong("the window is gone"))?;
                self.windows.as_ref().ok_or_else(|| wrong("windows cannot be captured here"))?.create_source(&window.0, &handle, ())
            }
        };
        let options = if cursor { Options::PaintCursors } else { Options::empty() };
        self.state.described = false;
        self.state.formats.clear();
        self.state.ended = false;
        let session = self.copier.create_session(&source, options, &handle, ());
        source.destroy();
        Ok(Stream { capture: self, session, buffer: None, pending: None })
    }
}

pub struct Stream<'a> {
    capture: &'a mut Capture,
    session: ExtImageCopyCaptureSessionV1,
    buffer: Option<Buffer>,
    /// Asked for; the compositor answers when the picture changes.
    pending: Option<ExtImageCopyCaptureFrameV1>,
}

impl Drop for Stream<'_> {
    fn drop(&mut self) {
        if let Some(frame) = self.pending.take() {
            frame.destroy();
        }
        self.session.destroy();
        let _ = self.capture.connection.flush();
    }
}

impl Stream<'_> {
    fn allocate(&mut self) -> io::Result<()> {
        let state = &self.capture.state;
        let (width, height) = state.size;
        let format = [wl_shm::Format::Xrgb8888, wl_shm::Format::Argb8888, wl_shm::Format::Xbgr8888, wl_shm::Format::Abgr8888]
            .into_iter()
            .find(|f| state.formats.contains(f))
            .ok_or_else(|| wrong(format!("no usable picture format in {:?}", state.formats)))?;
        if self.buffer.as_ref().is_some_and(|b| b.size == state.size && b.format == format) {
            return Ok(());
        }
        let length = u64::from(width) * u64::from(height) * 4;
        if length == 0 || length > 1 << 29 {
            return Err(wrong(format!("a picture of {width}×{height} is not possible")));
        }
        let file = tempfile::tempfile_in(crate::util::runtime_dir())?;
        file.set_len(length)?;
        // SAFETY: an unlinked file only we and the compositor know; it is never
        // made shorter, and it is read only between two frames.
        let map = unsafe { MmapMut::map_mut(&file)? };
        let handle = self.capture.queue.handle();
        let pool = self.capture.shm.create_pool(file.as_fd(), length as i32, &handle, ());
        let buffer = pool.create_buffer(0, width as i32, height as i32, width as i32 * 4, format, &handle, ());
        pool.destroy();
        self.buffer = Some(Buffer { size: (width, height), format, map, buffer });
        Ok(())
    }

    /// The next picture; `None` when nothing changed within `limit`.
    pub fn next(&mut self, limit: Duration) -> io::Result<Option<Picture<'_>>> {
        let end = Instant::now() + limit;
        for _ in 0..4 {
            if self.pending.is_none() {
                let c = &mut *self.capture;
                if !wait(&c.connection, &mut c.queue, &mut c.state, end, |s| s.described || s.ended)? {
                    return Ok(None);
                }
                if c.state.ended {
                    return Err(wrong("the window or screen is gone"));
                }
                self.allocate()?;
                let Some(buffer) = &self.buffer else { return Ok(None) };
                self.capture.state.ready = false;
                self.capture.state.failed = None;
                let frame = self.session.create_frame(&self.capture.queue.handle(), ());
                frame.attach_buffer(&buffer.buffer);
                frame.damage_buffer(0, 0, buffer.size.0 as i32, buffer.size.1 as i32);
                frame.capture();
                self.pending = Some(frame);
            }
            let c = &mut *self.capture;
            if !wait(&c.connection, &mut c.queue, &mut c.state, end, |s| s.ready || s.failed.is_some() || s.ended)? {
                return Ok(None);
            }
            if let Some(frame) = self.pending.take() {
                frame.destroy();
            }
            if self.capture.state.ready {
                return Ok(self.buffer.as_ref().map(|b| Picture { size: b.size, alpha: matches!(b.format, wl_shm::Format::Argb8888 | wl_shm::Format::Abgr8888),
                    red_first: matches!(b.format, wl_shm::Format::Xbgr8888 | wl_shm::Format::Abgr8888),
                    turned: self.capture.state.turned.unwrap_or(wl_output::Transform::Normal), data: &b.map }));
            }
            match self.capture.state.failed {
                // resized meanwhile: the new size has been or will be announced
                Some("size") if !self.capture.state.ended => {}
                Some("unknown") if !self.capture.state.ended => return Err(wrong("the picture could not be taken")),
                _ => return Err(wrong("the window or screen is gone")),
            }
        }
        Err(wrong("the size keeps changing"))
    }
}

/// `capture-check screen NAME | window ID`: how fast pictures arrive.
pub fn check(args: &[String]) -> i32 {
    let target = match args {
        [kind, name] if kind == "screen" => Target::Screen(name.clone()),
        [kind, id] if kind == "window" => Target::Window(id.clone()),
        _ => return 2,
    };
    let start = Instant::now();
    let result = Capture::connect().and_then(|mut capture| {
        let mut stream = capture.stream(&target, false)?;
        for _ in 0..5 {
            match stream.next(Duration::from_millis(400))? {
                Some(p) => {
                    println!("{:?} {} bytes, alpha {}, after {} ms", p.size, p.data.len(), p.alpha, start.elapsed().as_millis());
                    if let (Some(file), Some(small)) = (std::env::var_os("DMON_CAPTURE_PNG"), p.scaled((0, 0, p.size.0, p.size.1), 0.3).and_then(Pixels::surface)) {
                        println!("scaled after {} ms", start.elapsed().as_millis());
                        let _ = small.write_to_png(&mut std::fs::File::create(file)?);
                    }
                }
                None => println!("unchanged after {} ms", start.elapsed().as_millis()),
            }
        }
        Ok(())
    });
    if let Err(error) = result {
        eprintln!("capture: {error}");
        return 1;
    }
    0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scales_a_part_and_puts_the_colours_in_order() {
        // two pixels: red and blue, red first and without alpha
        let data = [255, 0, 0, 7, 0, 0, 255, 7];
        let picture = Picture { size: (2, 1), alpha: false, red_first: true, turned: wl_output::Transform::Normal, data: &data };
        let bytes = |p: Pixels| p.data[..4].to_vec();
        assert_eq!(bytes(picture.scaled((0, 0, 1, 1), 1.0).unwrap()), [0, 0, 255, 255]);
        assert_eq!(bytes(picture.scaled((1, 0, 1, 1), 4.0).unwrap()), [255, 0, 0, 255]);
        assert_eq!(bytes(picture.scaled((0, 0, 2, 1), 0.5).unwrap()), [127, 0, 127, 255]);
        assert!(picture.scaled((1, 0, 2, 1), 1.0).is_none() && picture.scaled((0, 0, 0, 1), 1.0).is_none());
    }
}
