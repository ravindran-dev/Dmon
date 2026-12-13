#![no_std]

use core::ffi::{c_char, c_int};

unsafe extern "C" {
    fn dmon_camera_run_qt(argc: c_int, argv: *mut *mut c_char) -> c_int;
}

#[unsafe(no_mangle)]
unsafe extern "C" fn main(argc: c_int, argv: *mut *mut c_char) -> c_int {
    // The OS provides writable, null-terminated argv for the lifetime of Qt.
    unsafe { dmon_camera_run_qt(argc, argv) }
}
