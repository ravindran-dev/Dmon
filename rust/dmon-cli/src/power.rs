use crate::out::become_program;
use std::ffi::OsString;
use std::process::Command;

pub fn performance_hold<'a>(app: &'a str, reason: &'a str) -> [&'a str; 9] {
    ["powerprofilesctl", "launch", "--profile", "performance", "--appid", app, "--reason", reason, "--"]
}

pub fn performance(command: &[OsString]) -> ! {
    let [program, args @ ..] = performance_hold("org.dmon.Performance", "Dmon workload");
    become_program(Command::new(program).args(args).args(command))
}
