//! Presentation policy for Dmon Camera. The Qt adapter owns widgets and media objects.

#[repr(C)]
pub struct CameraLayout {
    /// The studio inspector sits beside the viewfinder instead of over it.
    pub wide: i32,
    pub compact: i32,
    pub rail_width: i32,
    pub studio_width: i32,
    /// The inspector starts open until the user chooses otherwise.
    pub studio_open: i32,
    pub show_filmstrip: i32,
}

#[unsafe(no_mangle)]
pub extern "C" fn dmon_camera_layout(
    width: i32,
    height: i32,
    fullscreen: bool,
    compact_preference: bool,
) -> CameraLayout {
    let wide = width >= 1050 && !fullscreen;
    CameraLayout {
        wide: i32::from(wide),
        compact: i32::from(compact_preference || width < 680),
        rail_width: if compact_preference || width < 680 { 52 } else { 60 },
        studio_width: if width >= 1600 {
            336
        } else if width >= 1250 {
            304
        } else {
            280
        },
        studio_open: i32::from(width >= 1200 && !fullscreen),
        show_filmstrip: i32::from(!fullscreen && height >= 560),
    }
}

pub const PHOTO_TOOLS: u32 = 1;
pub const VIDEO_TOOLS: u32 = 2;
pub const PORTRAIT_TOOLS: u32 = 4;
pub const SCAN_TOOLS: u32 = 8;
pub const QR_TOOLS: u32 = 16;

#[unsafe(no_mangle)]
pub extern "C" fn dmon_camera_mode_tools(mode: i32) -> u32 {
    match mode {
        0 => PHOTO_TOOLS,
        1 => VIDEO_TOOLS,
        2 => PHOTO_TOOLS | PORTRAIT_TOOLS,
        3 => SCAN_TOOLS,
        4 => QR_TOOLS,
        _ => 0,
    }
}

#[repr(i32)]
#[derive(Debug, PartialEq)]
pub enum StandbyState {
    Ready,
    Starting,
    Unavailable,
    Failed,
    Live,
}

#[unsafe(no_mangle)]
pub extern "C" fn dmon_camera_standby(
    ready: bool,
    requested: bool,
    available: bool,
    failed: bool,
) -> StandbyState {
    if ready {
        StandbyState::Live
    } else if failed {
        StandbyState::Failed
    } else if !available {
        StandbyState::Unavailable
    } else if requested {
        StandbyState::Starting
    } else {
        StandbyState::Ready
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn does_not_present_capture_while_starting() {
        assert_eq!(
            dmon_camera_standby(false, true, true, false),
            StandbyState::Starting
        );
        assert_eq!(
            dmon_camera_standby(false, false, false, true),
            StandbyState::Failed
        );
        assert_eq!(
            dmon_camera_standby(true, true, true, false),
            StandbyState::Live
        );
    }

    #[test]
    fn layout_gives_small_windows_to_the_preview() {
        let small = dmon_camera_layout(800, 600, false, false);
        assert_eq!((small.wide, small.studio_open), (0, 0));
        assert_eq!(small.show_filmstrip, 1);
        let medium = dmon_camera_layout(1120, 720, false, false);
        assert_eq!((medium.wide, medium.studio_open), (1, 0));
        let desktop = dmon_camera_layout(1920, 1080, false, false);
        assert_eq!((desktop.studio_open, desktop.studio_width), (1, 336));
        assert_eq!(dmon_camera_layout(1920, 1080, true, false).studio_open, 0);
    }

    #[test]
    fn modes_only_expose_their_actual_tools() {
        assert_eq!(dmon_camera_mode_tools(2), PHOTO_TOOLS | PORTRAIT_TOOLS);
        assert_eq!(dmon_camera_mode_tools(4), QR_TOOLS);
        assert_eq!(dmon_camera_mode_tools(5), 0);
    }
}
