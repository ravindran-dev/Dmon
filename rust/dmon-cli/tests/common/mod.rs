//! A throwaway home and stub programs, so no test reads or changes the real desktop.
#![allow(dead_code)]
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

pub fn repo() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..").canonicalize().unwrap()
}

pub fn read(path: impl AsRef<Path>) -> String {
    fs::read_to_string(&path).unwrap_or_else(|e| panic!("{}: {e}", path.as_ref().display()))
}

pub fn themes() -> Vec<String> {
    let mut ids: Vec<String> = fs::read_dir(repo().join("branding/themes"))
        .unwrap()
        .map(|e| e.unwrap().path())
        .filter(|p| p.extension().is_some_and(|e| e == "json"))
        .map(|p| p.file_stem().unwrap().to_str().unwrap().to_string())
        .collect();
    ids.sort();
    ids
}

/// Every file below a folder.
pub fn files(dir: &Path) -> Vec<PathBuf> {
    let mut found = Vec::new();
    for entry in fs::read_dir(dir).into_iter().flatten().flatten() {
        let path = entry.path();
        if entry.file_type().unwrap().is_dir() { found.extend(files(&path)) } else { found.push(path) }
    }
    found
}

pub struct Output {
    pub code: i32,
    pub out: String,
    pub err: String,
}

pub struct Home {
    pub dir: tempfile::TempDir,
    vars: Vec<(String, String)>,
}

impl Default for Home {
    fn default() -> Home {
        Home::new()
    }
}

impl Home {
    pub fn new() -> Home {
        let home = Home { dir: tempfile::tempdir().unwrap(), vars: Vec::new() };
        for dir in ["config", "data", "state", "cache", "run", "bin"] {
            fs::create_dir(home.path(dir)).unwrap();
        }
        // present, so every template is rendered; harmless, whatever is asked of them
        for name in ["mako", "kitty", "foot", "btop", "hyprlock", "swaylock", "fastfetch", "swaymsg", "pkill", "makoctl",
                     "gsettings", "xdg-open", "notify-send", "gtk-update-icon-cache", "plasma-apply-colorscheme", "busctl"] {
            home.stub(name, &format!("echo \"{name} $*\" >>\"{}\"", home.path("calls").display()));
        }
        home.stub("pgrep", "exit 1");
        home.stub("sway", "echo 'swayfx version 0.5'");
        home
    }

    pub fn path(&self, below: &str) -> PathBuf {
        self.dir.path().join(below)
    }

    pub fn stub(&self, name: &str, body: &str) {
        let path = self.path("bin").join(name);
        fs::write(&path, format!("#!/bin/sh\n{body}\n")).unwrap();
        fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).unwrap();
    }

    pub fn write(&self, below: &str, text: &str) -> PathBuf {
        let path = self.path(below);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, text).unwrap();
        path
    }

    pub fn set(&mut self, name: &str, value: impl AsRef<Path>) {
        self.vars.push((name.into(), value.as_ref().to_str().unwrap().into()));
    }

    /// Programs the desktop was asked to run.
    pub fn calls(&self) -> String {
        fs::read_to_string(self.path("calls")).unwrap_or_default()
    }

    pub fn command(&self, program: impl AsRef<Path>) -> Command {
        let mut command = Command::new(program.as_ref());
        command.env_clear().stdin(Stdio::null()).current_dir(self.dir.path());
        command.env("HOME", self.dir.path()).env("LANG", "C.UTF-8").env("NO_COLOR", "1").env("DMON_DATA", repo());
        command.env("PATH", format!("{}:/usr/bin:/bin", self.path("bin").display()));
        for (name, dir) in [("XDG_CONFIG_HOME", "config"), ("XDG_DATA_HOME", "data"), ("XDG_STATE_HOME", "state"),
                            ("XDG_CACHE_HOME", "cache"), ("XDG_RUNTIME_DIR", "run")] {
            command.env(name, self.path(dir));
        }
        command.envs(self.vars.iter().map(|(k, v)| (k, v)));
        command
    }

    pub fn finish(mut command: Command) -> Output {
        let done = command.output().unwrap();
        let text = |bytes: Vec<u8>| String::from_utf8(bytes).unwrap();
        Output { code: done.status.code().unwrap_or(-1), out: text(done.stdout), err: text(done.stderr) }
    }

    /// Run dmon, whatever its result.
    pub fn try_dmon(&self, args: &[&str]) -> Output {
        let mut command = self.command(env!("CARGO_BIN_EXE_dmon"));
        command.args(args);
        Home::finish(command)
    }

    /// Run dmon; it must succeed. Returns what it printed.
    pub fn dmon(&self, args: &[&str]) -> String {
        let done = self.try_dmon(args);
        assert_eq!(done.code, 0, "dmon {}\n{}{}", args.join(" "), done.out, done.err);
        done.out
    }
}
