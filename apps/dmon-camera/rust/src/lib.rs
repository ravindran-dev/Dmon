//! Presentation policy for Dmon Camera. The Qt adapter owns widgets and media objects.

#[repr(C)]
pub struct CameraLayout {
    pub wide: i32,
    pub compact: i32,
    pub rail_width: i32,
    pub studio_width: i32,
    pub standby_maximum: i32,
    pub show_filmstrip: i32,
}

#[unsafe(no_mangle)]
pub extern "C" fn dmon_camera_layout(
    width: i32,
    height: i32,
    fullscreen: bool,
    compact_preference: bool,
    live: bool,
) -> CameraLayout {
    let wide = width >= 1050 && !fullscreen;
    let roomy = width >= 1250;
    CameraLayout {
        wide: i32::from(wide),
        compact: i32::from(compact_preference || width < 680),
        rail_width: if roomy { 152 } else { 144 },
        studio_width: if roomy { 320 } else { 278 },
        standby_maximum: if live || fullscreen {
            i32::MAX
        } else {
            (height * 64 / 100).clamp(290, 610)
        },
        show_filmstrip: i32::from(!fullscreen && height >= if wide { 570 } else { 750 }),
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
    fn layout_reserves_height_for_live_capture() {
        let compact = dmon_camera_layout(640, 530, false, false, false);
        assert_eq!(compact.wide, 0);
        assert_eq!(compact.compact, 1);
        assert!(compact.standby_maximum < 530);
        let desktop = dmon_camera_layout(1920, 1080, false, false, true);
        assert_eq!(desktop.studio_width, 320);
        assert_eq!(desktop.show_filmstrip, 1);
        assert_eq!(desktop.standby_maximum, i32::MAX);
    }

    #[test]
    fn modes_only_expose_their_actual_tools() {
        assert_eq!(dmon_camera_mode_tools(2), PHOTO_TOOLS | PORTRAIT_TOOLS);
        assert_eq!(dmon_camera_mode_tools(4), QR_TOOLS);
        assert_eq!(dmon_camera_mode_tools(5), 0);
    }
}
