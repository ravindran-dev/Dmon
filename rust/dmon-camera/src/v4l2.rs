//! The few V4L2 ioctls the camera needs: listing devices, formats and controls.
use std::fs::{File, OpenOptions};
use std::os::fd::AsRawFd;
use std::os::unix::fs::{FileTypeExt, OpenOptionsExt};

const READ: u64 = 2;
const WRITE: u64 = 1;

const fn request(direction: u64, number: u64, size: usize) -> libc::c_ulong {
    ((direction << 30) | ((size as u64) << 16) | ((b'V' as u64) << 8) | number) as libc::c_ulong
}

#[repr(C)]
struct Capability { driver: [u8; 16], card: [u8; 32], bus: [u8; 32], version: u32, capabilities: u32, device_caps: u32, reserved: [u32; 3] }
#[repr(C)]
struct FormatDescription { index: u32, kind: u32, flags: u32, description: [u8; 32], pixelformat: u32, mbus_code: u32, reserved: [u32; 3] }
#[repr(C)]
struct FrameSize { index: u32, pixelformat: u32, kind: u32, values: [u32; 6], reserved: [u32; 2] }
#[repr(C)]
struct FrameInterval { index: u32, pixelformat: u32, width: u32, height: u32, kind: u32, values: [u32; 6], reserved: [u32; 2] }
#[repr(C)]
struct QueryControl { id: u32, kind: u32, name: [u8; 32], minimum: i32, maximum: i32, step: i32, default_value: i32, flags: u32, reserved: [u32; 2] }
#[repr(C)]
struct ControlValue { id: u32, value: i32 }

pub const BRIGHTNESS: u32 = 0x0098_0900;
pub const CONTRAST: u32 = 0x0098_0901;
pub const SATURATION: u32 = 0x0098_0902;
pub const AUTO_WHITE_BALANCE: u32 = 0x0098_090c;
pub const WHITE_BALANCE: u32 = 0x0098_091a;
pub const EXPOSURE_BIAS: u32 = 0x009a_0913;
pub const FOCUS: u32 = 0x009a_090a;
pub const AUTO_FOCUS: u32 = 0x009a_090c;
pub const ZOOM: u32 = 0x009a_090d;

#[derive(Clone, Copy, Debug)]
pub struct Control { pub minimum: i32, pub maximum: i32, pub step: i32, pub current: i32, pub default: i32 }

#[derive(Clone, Debug, PartialEq)]
pub struct Format { pub width: u32, pub height: u32, pub fps: f64, pub mjpeg: bool }

fn open(path: &str) -> Option<File> {
    let number = path.strip_prefix("/dev/video")?;
    if number.is_empty() || !number.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let file = OpenOptions::new().read(true).write(true).custom_flags(libc::O_NONBLOCK | libc::O_NOFOLLOW).open(path).ok()?;
    file.metadata().ok()?.file_type().is_char_device().then_some(file)
}

/// # Safety
/// `T` must be the struct the kernel expects for this request number.
unsafe fn call<T>(file: &File, direction: u64, number: u64, data: &mut T) -> bool {
    loop {
        let result = unsafe { libc::ioctl(file.as_raw_fd(), request(direction, number, size_of::<T>()), data as *mut T) };
        if result >= 0 {
            return true;
        }
        if std::io::Error::last_os_error().kind() != std::io::ErrorKind::Interrupted {
            return false;
        }
    }
}

fn zeroed<T>() -> T {
    // SAFETY: only used with the plain-integer structs above.
    unsafe { std::mem::zeroed() }
}

fn text(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes.split(|&b| b == 0).next().unwrap_or_default()).into_owned()
}

/// Capture devices as (node, name). Metadata-only nodes are skipped.
pub fn devices() -> Vec<(String, String)> {
    let mut nodes: Vec<u32> = std::fs::read_dir("/dev")
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| e.file_name().to_str()?.strip_prefix("video")?.parse().ok())
        .collect();
    nodes.sort();
    let mut found = Vec::new();
    for number in nodes {
        let path = format!("/dev/video{number}");
        let Some(file) = open(&path) else {
            continue;
        };
        let mut cap: Capability = zeroed();
        // SAFETY: VIDIOC_QUERYCAP takes a v4l2_capability.
        if !unsafe { call(&file, READ, 0, &mut cap) } {
            continue;
        }
        let caps = if cap.capabilities & 0x8000_0000 != 0 { cap.device_caps } else { cap.capabilities };
        if caps & 1 != 0 && !formats(&path).is_empty() {
            let name = text(&cap.card);
            found.push((path, name.split(": ").next().unwrap_or_default().to_string()));
        }
    }
    found
}

/// Sizes and top frame rates, largest first. MJPEG is preferred where both exist.
pub fn formats(path: &str) -> Vec<Format> {
    let Some(file) = open(path) else { return Vec::new() };
    let mut found: Vec<Format> = Vec::new();
    for index in 0..32 {
        let mut description: FormatDescription = zeroed();
        description.index = index;
        description.kind = 1;
        // SAFETY: VIDIOC_ENUM_FMT takes a v4l2_fmtdesc.
        if !unsafe { call(&file, READ | WRITE, 2, &mut description) } {
            break;
        }
        for index in 0..64 {
            let mut size: FrameSize = zeroed();
            size.index = index;
            size.pixelformat = description.pixelformat;
            // SAFETY: VIDIOC_ENUM_FRAMESIZES takes a v4l2_frmsizeenum.
            if !unsafe { call(&file, READ | WRITE, 74, &mut size) } || size.kind != 1 {
                break;
            }
            let (width, height) = (size.values[0], size.values[1]);
            let mut fps = 0.0f64;
            for index in 0..64 {
                let mut interval: FrameInterval = zeroed();
                interval.index = index;
                interval.pixelformat = description.pixelformat;
                interval.width = width;
                interval.height = height;
                // SAFETY: VIDIOC_ENUM_FRAMEINTERVALS takes a v4l2_frmivalenum.
                if !unsafe { call(&file, READ | WRITE, 75, &mut interval) } {
                    break;
                }
                if interval.values[0] > 0 {
                    fps = fps.max(interval.values[1] as f64 / interval.values[0] as f64);
                }
                if interval.kind != 1 {
                    break;
                }
            }
            found.push(Format { width, height, fps, mjpeg: description.pixelformat == u32::from_le_bytes(*b"MJPG") });
        }
    }
    found.sort_by(|a, b| {
        (b.width * b.height).cmp(&(a.width * a.height)).then(b.fps.total_cmp(&a.fps)).then(b.mjpeg.cmp(&a.mjpeg))
    });
    found
}

fn query(file: &File, id: u32) -> Option<(QueryControl, i32)> {
    let mut control: QueryControl = zeroed();
    control.id = id;
    // SAFETY: VIDIOC_QUERYCTRL takes a v4l2_queryctrl.
    if !unsafe { call(file, READ | WRITE, 36, &mut control) } {
        return None;
    }
    // disabled, grabbed, read-only or inactive
    if control.flags & (0x01 | 0x02 | 0x04 | 0x10) != 0 {
        return None;
    }
    let mut value = ControlValue { id, value: 0 };
    // SAFETY: VIDIOC_G_CTRL takes a v4l2_control.
    unsafe { call(file, READ | WRITE, 27, &mut value) }.then_some((control, value.value))
}

pub fn control(path: &str, id: u32) -> Option<Control> {
    let (c, current) = query(&open(path)?, id)?;
    Some(Control { minimum: c.minimum, maximum: c.maximum, step: c.step.max(1), current, default: c.default_value })
}

pub fn set_control(path: &str, id: u32, value: i32) -> Result<(), &'static str> {
    let file = open(path).ok_or("This camera setting is unavailable.")?;
    match query(&file, id) {
        Some((c, _)) if value >= c.minimum && value <= c.maximum => {}
        _ => return Err("This camera setting is unavailable."),
    }
    let mut update = ControlValue { id, value };
    // SAFETY: VIDIOC_S_CTRL takes a v4l2_control.
    if unsafe { call(&file, READ | WRITE, 28, &mut update) } { Ok(()) } else { Err("The camera rejected the setting.") }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn request_numbers_match_the_kernel_headers() {
        assert_eq!(request(READ, 0, size_of::<Capability>()), 0x8068_5600);
        assert_eq!(request(READ | WRITE, 2, size_of::<FormatDescription>()), 0xc040_5602);
        assert_eq!(request(READ | WRITE, 27, size_of::<ControlValue>()), 0xc008_561b);
        assert_eq!(request(READ | WRITE, 36, size_of::<QueryControl>()), 0xc044_5624);
        assert_eq!(request(READ | WRITE, 74, size_of::<FrameSize>()), 0xc02c_564a);
        assert_eq!(request(READ | WRITE, 75, size_of::<FrameInterval>()), 0xc034_564b);
    }

    #[test]
    fn other_paths_are_never_opened() {
        assert!(open("/dev/sda").is_none());
        assert!(open("/dev/video0/../sda").is_none());
    }
}
