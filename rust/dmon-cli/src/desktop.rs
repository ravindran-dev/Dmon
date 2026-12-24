//! Status, checks, configuration, backups and the other everyday commands.
use crate::conf::{self, VERSION, data, theme_out};
use crate::out::{self, become_program, dmon_run, fail, have, head, info, line, ok, paint, pgrep, quoted, run, warn};
use crate::{theme, util};
use serde_json::{Value, json};
use std::fs::{self, File};
use std::io;
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Component, Path, PathBuf};
use std::process::Command;
use toml::Table;

// ---- status and doctor ----------------------------------------------------

fn components() -> [(&'static str, bool); 6] {
    [
        ("panel (waybar)", pgrep(&["-x", "waybar"])),
        ("notifications (mako)", pgrep(&["-x", "mako"])),
        ("idle (swayidle)", pgrep(&["-x", "swayidle"])),
        ("wallpaper (awww)", pgrep(&["-x", "awww-daemon"]) || pgrep(&["-x", "swww-daemon"])),
        ("popup servers", pgrep(&["-f", "dmon-popups serve"])),
        ("power daemon (graphite-powerd)", pgrep(&["-f", "graphite-powerd"])),
    ]
}

struct Splash {
    installed: bool,
    theme: Option<String>,
    present: bool,
    on_cmdline: bool,
}

fn splash() -> Splash {
    let conf = util::read_trim("/etc/plymouth/plymouthd.conf");
    Splash {
        installed: have("plymouth") || Path::new("/usr/bin/plymouthd").exists(),
        theme: conf.lines().find_map(|l| l.strip_prefix("Theme=")).map(|t| t.trim().to_string()),
        present: Path::new("/usr/share/plymouth/themes/dmon").is_dir(),
        on_cmdline: util::read_trim("/proc/cmdline").split_whitespace().any(|w| w.starts_with("splash")),
    }
}

impl Splash {
    fn json(&self) -> Value {
        json!({"installed": self.installed, "theme": self.theme, "dmon_theme_present": self.present,
               "splash_on_cmdline": self.on_cmdline})
    }
}

pub fn status(as_json: bool) -> i32 {
    let cfg = conf::load();
    let (mut compositor, mut version) = ("none", None);
    if theme::sway_running() {
        let answer: Value = serde_json::from_str(&run(&["swaymsg", "-t", "get_version"]).out).unwrap_or_default();
        version = answer["human_readable"].as_str().map(String::from);
        compositor = if theme::is_swayfx() { "swayfx" } else { "sway" };
    }
    let os = util::read_trim("/etc/os-release");
    let host = os.lines().find_map(|l| l.strip_prefix("PRETTY_NAME=")).map_or("unknown", |n| n.trim_matches('"'));
    let kernel = util::read_trim("/proc/sys/kernel/osrelease");
    let session = std::env::var("XDG_SESSION_TYPE").unwrap_or_else(|_| "unknown".into());
    let (components, splash) = (components(), splash());
    let (theme_id, motion) = (theme::active(&cfg), conf::text(&cfg, "appearance", "motion"));
    let autolock = conf::flag(&cfg, "lock", "autolock");
    if as_json {
        let running: serde_json::Map<String, Value> = components.iter().map(|(k, v)| (k.to_string(), json!(v))).collect();
        out::json(&json!({
            "dmon": VERSION, "data": data(), "config": conf::conf_file(), "theme": theme_id, "motion": motion,
            "autolock": autolock, "compositor": compositor, "compositor_version": version, "session": session,
            "host_os": host, "kernel": kernel, "components": running, "boot_splash": splash.json(),
        }));
        return 0;
    }
    head(format!("Dmon Desktop {VERSION}"));
    let lock = if autolock { "on" } else { "off" };
    line(format!("  theme       {}   motion {motion}   autolock {lock}", theme::load(theme_id).name));
    line(format!("  compositor  {compositor} {} on {session}", version.unwrap_or_default()));
    line(format!("  host        {host}, kernel {kernel}"));
    line("  components");
    for (name, up) in components {
        line(format!("    {} {name}", if up { paint(out::GREEN, "●") } else { paint("2", "○") }));
    }
    let boot = match splash.installed {
        true => format!("plymouth theme {}", splash.theme.as_deref().unwrap_or("None")),
        false => "plymouth not installed".into(),
    };
    line(format!("  boot        {boot}{}", if splash.on_cmdline { "" } else { ", splash not on kernel cmdline" }));
    0
}

struct Check {
    name: String,
    ok: bool,
    level: &'static str,
    fix: String,
}

/// Exit code 3 means problems were found.
pub fn doctor(as_json: bool) -> i32 {
    let mut checks: Vec<Check> = Vec::new();
    let mut add = |name: &str, ok: bool, fix: &str, level: &'static str| {
        checks.push(Check { name: name.into(), ok, level, fix: fix.into() });
    };
    let problems = conf::problems(&conf::load());
    for problem in &problems {
        add("config valid", false, problem, "error");
    }
    if problems.is_empty() {
        add("config valid", true, "", "error");
    }
    for name in ["sway", "waybar", "mako", "wofi", "swayidle", "grim", "slurp", "wl-copy", "jq", "curl"] {
        let package = match name {
            "wl-copy" => "wl-clipboard",
            other => other,
        };
        add(&format!("command: {name}"), have(name), &format!("sudo pacman -S --needed {package}"), "error");
    }
    add("command: hyprlock (Dmon Lock)", have("hyprlock"), "sudo pacman -S hyprlock", "warn");
    let fonts = run(&["fc-list", ":", "family"]).out;
    let font = "JetBrainsMono Nerd Font";
    add(&format!("font: {font}"), fonts.contains(font), "sudo pacman -S ttf-jetbrains-mono-nerd", "error");
    let rendered = ["colors.css", "tokens.json"].iter().all(|f| theme_out().join(f).exists());
    add("theme rendered", rendered, "dmon reload", "error");
    let sway = fs::read_to_string(util::config_home().join("sway/config")).unwrap_or_default();
    add("sway includes dmon-theme.conf", sway.contains("dmon-theme.conf"), "./install-dmon.sh", "error");
    let unlinked = theme::gtk_style_dirs().into_iter().find(|d| !d.join("dmon-colors.css").exists());
    let fix = unlinked.as_ref().map_or(String::new(), |d| format!("dmon reload  (missing in {})", d.display()));
    add("GTK stylesheets linked to theme", unlinked.is_none(), &fix, "error");
    if have("sway") {
        let valid = theme::sway_config_errors().is_empty();
        add("sway config validates", valid, "sway --validate to see errors", "error");
    }
    let programs = util::config_home().join("sway/dmon-run.sh");
    add("desktop programs run", run(&[&*programs.to_string_lossy(), "list"]).ok, "./install-dmon.sh", "error");
    if Path::new("/usr/lib/dmon/dmon-core").exists() {
        let up = crate::ipc::socket_path().exists();
        add("Dmon Core IPC running", up, "systemctl --user start dmon-core", "warn");
    }
    let boot = splash();
    add("boot splash: plymouth installed", boot.installed, "dmon boot install", "warn");
    if boot.installed {
        let active = boot.theme.as_deref() == Some("dmon");
        add("boot splash: Dmon Awakening active", active, "dmon boot install", "warn");
        let fix = "dmon boot install (regenerates grub.cfg)";
        add("boot splash: 'splash' on kernel cmdline", boot.on_cmdline, fix, "warn");
    }
    let failed = |level: &str| checks.iter().filter(|c| !c.ok && c.level == level).count();
    let bad = failed("error");
    if as_json {
        let rows = checks.iter().map(|c| json!({"check": c.name, "ok": c.ok, "level": c.level, "fix": c.fix}));
        out::json(&json!({"ok": bad == 0, "checks": rows.collect::<Value>()}));
    } else {
        head("Dmon Doctor");
        for c in &checks {
            if c.ok {
                ok(&c.name);
            } else {
                let mark = if c.level == "warn" { paint(out::YELLOW, "!") } else { paint(out::RED, "✗") };
                line(format!("  {mark} {}  →  {}", c.name, c.fix));
            }
        }
        line(format!("\n  {bad} problem(s), {} warning(s)", failed("warn")));
    }
    if bad > 0 { 3 } else { 0 }
}

// ---- config -----------------------------------------------------------------

pub fn config(action: &str, key: Option<&str>, value: Option<&str>, yes: bool, as_json: bool) -> i32 {
    let file = conf::conf_file();
    if action == "path" {
        line(file.display());
        return 0;
    }
    if action == "reset" {
        // before loading: this is the way out of a file that does not parse
        if !yes && !out::confirm(&format!("Reset {} to defaults? A backup is kept.", file.display())) {
            return 1;
        }
        if file.exists() {
            let backup = file.with_extension(format!("toml.bak-{}", out::stamp()));
            fs::copy(&file, backup).unwrap_or_else(|e| fail(format!("backup failed, nothing changed: {e}"), 1));
        }
        conf::save(&conf::defaults());
        ok("config reset to defaults");
        return 0;
    }
    let _editing = (action == "set").then(conf::editing);
    let cfg = conf::load();
    let name = key.unwrap_or("");
    let (section, item) = name.split_once('.').unwrap_or((name, ""));
    match action {
        "get" => match conf::get(&cfg, section, item) {
            Some(toml::Value::String(text)) => line(text),
            Some(value) => line(conf::shown(value)),
            None => fail(format!("no such key {}", quoted(name)), 2),
        },
        "set" => {
            let defaults = conf::defaults();
            let Some(default) = conf::get(&defaults, section, item) else {
                let known = defaults.iter().flat_map(|(s, t)| t.as_table().into_iter().flatten().map(move |(k, _)| format!("{s}.{k}")));
                fail(format!("unknown key {}; known: {}", quoted(name), known.collect::<Vec<_>>().join(", ")), 2)
            };
            let Some(value) = value else { fail(format!("usage: dmon config set {name} <value>"), 2) };
            let value: toml::Value = match (default, value) {
                (toml::Value::Boolean(_), "true") => true.into(),
                (toml::Value::Boolean(_), "false") => false.into(),
                (toml::Value::Boolean(_), _) => fail(format!("{name} takes true or false"), 2),
                (_, text) => text.into(),
            };
            let mut new = cfg;
            conf::set(&mut new, section, item, value.clone());
            let problems = conf::problems(&new);
            if !problems.is_empty() {
                fail(problems.join("; "), 2);
            }
            conf::save(&new);
            ok(format!("{name} = {}   (run `dmon reload` to apply)", conf::shown(&value)));
        }
        _ if as_json => out::json(&conf::to_json(&cfg)),
        _ => match fs::read_to_string(&file) {
            Ok(text) => line(text),
            Err(_) => line(format!("(defaults - no config file yet)\n{}", out::pretty(&conf::to_json(&cfg)))),
        },
    }
    0
}

pub fn autolock(action: &str, as_json: bool) -> i32 {
    let editing = matches!(action, "on" | "off" | "toggle").then(conf::editing);
    let mut cfg = conf::load();
    let now = conf::flag(&cfg, "lock", "autolock");
    let word = |on: bool| if on { "on" } else { "off" };
    let new = match action {
        "on" => true,
        "off" => false,
        "toggle" => !now,
        _ if as_json => {
            out::json(&json!({"autolock": now}));
            return 0;
        }
        _ => {
            line(word(now));
            return 0;
        }
    };
    conf::set(&mut cfg, "lock", "autolock", new.into());
    conf::save(&cfg);
    drop(editing);
    let applied = theme::apply_autolock();
    if as_json {
        out::json(&json!({"autolock": new, "applied": applied}));
    } else {
        ok(format!("automatic screen lock → {} ({applied})", word(new)));
    }
    0
}

pub fn init() -> i32 {
    head("Dmon init");
    let file = conf::conf_file();
    if file.exists() {
        info(format!("kept existing {}", file.display()));
    } else {
        conf::save(&conf::defaults());
        ok(format!("wrote {}", file.display()));
    }
    let t = theme::load(theme::active(&conf::load()));
    ok(format!("rendered {} ({} files)", t.name, theme::render_all(&t.id, false).len()));
    let cache = util::env_path("XDG_CACHE_HOME").unwrap_or_else(|| util::home().join(".cache"));
    for dir in [conf::state_dir(), cache.join("dmon")] {
        let _ = fs::create_dir_all(dir);
    }
    info("next: `dmon doctor` to check the rest of the desktop");
    0
}

// ---- backup and restore -------------------------------------------------------

const BACKUP_PATHS: [&str; 12] = [
    "dmon", "sway", "mako", "wofi", "swaylock", "foot", "kitty/kitty.conf", "kitty/dmon.conf", "kitty/dmon-theme.conf",
    "btop/btop.conf", "btop/themes/dmon.theme", "fastfetch/dmon.jsonc",
];

fn backup_dir() -> PathBuf {
    conf::state_dir().join("backups")
}

type Archive = tar::Builder<flate2::write::GzEncoder<File>>;

/// Add files, folders and links; skip caches, logs and sockets.
fn add(tar: &mut Archive, root: &Path, name: &Path) -> io::Result<()> {
    let label = name.file_name().unwrap_or_default().to_string_lossy();
    if label.contains("__pycache__") || label.ends_with(".log") {
        return Ok(());
    }
    let path = root.join(name);
    let kind = path.symlink_metadata()?.file_type();
    if kind.is_dir() {
        tar.append_path_with_name(&path, name)?;
        let mut inside: Vec<_> = fs::read_dir(&path)?.flatten().map(|e| e.file_name()).collect();
        inside.sort();
        return inside.iter().try_for_each(|child| add(tar, root, &name.join(child)));
    }
    if kind.is_file() || kind.is_symlink() { tar.append_path_with_name(&path, name) } else { Ok(()) }
}

pub fn backup(dry: bool) -> i32 {
    let root = util::config_home();
    let present: Vec<&str> = BACKUP_PATHS.into_iter().filter(|p| root.join(p).exists()).collect();
    let stamp = out::stamp();
    // never overwrite: restore takes a safety backup in the same second
    let names = std::iter::once(String::new()).chain((2..).map(|n| format!("-{n}")));
    let mut free = names.map(|n| backup_dir().join(format!("dmon-{stamp}{n}.tar.gz"))).filter(|p| !p.exists());
    let path = free.next().expect("endless names");
    if dry {
        head(format!("dry run: would archive to {}", path.display()));
        present.iter().for_each(|p| info(root.join(p).display()));
        return 0;
    }
    let write = || -> io::Result<u64> {
        fs::create_dir_all(backup_dir())?;
        // configuration can hold private things: only the user may read it
        let file = File::options().write(true).create_new(true).mode(0o600).open(&path)?;
        let mut tar = tar::Builder::new(flate2::write::GzEncoder::new(file, flate2::Compression::default()));
        tar.follow_symlinks(false);
        for name in &present {
            add(&mut tar, &root, Path::new(name))?;
        }
        let file = tar.into_inner()?.finish()?;
        file.sync_all()?;
        Ok(file.metadata()?.len())
    };
    match write() {
        Ok(size) => ok(format!("backup written: {} ({} KiB)", path.display(), size / 1024)),
        Err(e) => {
            let _ = fs::remove_file(&path); // never leave half a backup
            fail(format!("backup failed: {e}"), 1)
        }
    }
    0
}

fn open_archive(path: &Path) -> io::Result<tar::Archive<flate2::read::GzDecoder<File>>> {
    Ok(tar::Archive::new(flate2::read::GzDecoder::new(File::open(path)?)))
}

/// The top folders in an archive, or why it must not be unpacked.
fn inspect(archive: &Path) -> Result<Vec<String>, String> {
    let unreadable = |e: io::Error| format!("{}: not a readable backup ({e})", archive.display());
    let mut tops = Vec::new();
    for entry in open_archive(archive).and_then(|mut a| {
        a.entries()?.map(|e| e?.path().map(|p| p.into_owned())).collect::<io::Result<Vec<PathBuf>>>()
    }).map_err(unreadable)? {
        let plain = entry.components().all(|c| matches!(c, Component::Normal(_)));
        let top = entry.components().next().map(|c| c.as_os_str().to_string_lossy().into_owned());
        match top {
            Some(top) if plain => tops.push(top),
            _ => return Err(format!("{} contains the unsafe path {}; refusing", archive.display(), entry.display())),
        }
    }
    tops.sort();
    tops.dedup();
    let known = |name: &String| BACKUP_PATHS.iter().any(|p| p.split('/').next() == Some(name));
    let unknown: Vec<String> = tops.iter().filter(|n| !known(n)).cloned().collect();
    if !unknown.is_empty() {
        let unknown = unknown.join(", ");
        return Err(format!("{} contains paths dmon did not back up ({unknown}); refusing", archive.display()));
    }
    Ok(tops)
}

/// Links may only point inside the configuration folder.
fn safe_link(root: &Path, link: &Path, target: &Path) -> bool {
    let mut at = if target.is_absolute() { PathBuf::new() } else { root.join(link.parent().unwrap_or(Path::new(""))) };
    for part in target.components() {
        match part {
            Component::ParentDir => {
                at.pop();
            }
            Component::CurDir => {}
            other => at.push(other),
        }
    }
    at.starts_with(root)
}

fn unpack(archive: &Path, root: &Path) -> io::Result<()> {
    fs::create_dir_all(root)?;
    let mut archive = open_archive(archive)?;
    archive.set_overwrite(true);
    for entry in archive.entries()? {
        let mut entry = entry?;
        let name = entry.path()?.into_owned();
        let kind = entry.header().entry_type();
        let allowed = match entry.link_name()? {
            Some(target) if kind.is_symlink() => safe_link(root, &name, &target),
            _ => kind.is_file() || kind.is_dir(),
        };
        // unpack_in also refuses to write through a link that leaves the folder
        if !allowed || !entry.unpack_in(root)? {
            warn(format!("skipped {} (it points outside {})", name.display(), root.display()));
        }
    }
    Ok(())
}

pub fn restore(archive: Option<&str>, dry: bool, yes: bool) -> i32 {
    let Some(archive) = archive else {
        let files = fs::read_dir(backup_dir()).into_iter().flatten().flatten().map(|e| e.path());
        let mut backups: Vec<PathBuf> = files
            .filter(|p| p.file_name().is_some_and(|n| {
                let n = n.to_string_lossy();
                n.starts_with("dmon-") && n.ends_with(".tar.gz")
            }))
            .collect();
        backups.sort();
        if backups.is_empty() {
            line("no backups yet - create one with `dmon backup`");
            return 0;
        }
        head("backups (newest last)");
        backups.iter().for_each(|b| line(format!("  {}", b.display())));
        return 0;
    };
    let path = match archive.strip_prefix("~/") {
        Some(rest) => util::home().join(rest),
        None => PathBuf::from(archive),
    };
    if !path.exists() {
        fail(format!("{}: no such file", path.display()), 1);
    }
    let names = inspect(&path).unwrap_or_else(|why| fail(why, 1)).join(", ");
    let root = util::config_home();
    if dry {
        head(format!("dry run: would restore {names} into {}", root.display()));
        return 0;
    }
    let file = path.file_name().unwrap_or_default().to_string_lossy();
    if !yes && !out::confirm(&format!("Restore {names} from {file}? Current files are backed up first.")) {
        return 1;
    }
    backup(false);
    unpack(&path, &root).unwrap_or_else(|e| fail(format!("restore stopped: {e}"), 1));
    ok(format!("restored from {}", path.display()));
    info("run `dmon reload` to apply");
    0
}

// ---- logs, lock, GPU, wallpaper, boot --------------------------------------------

pub fn logs(component: Option<&str>, lines: usize, list: bool) -> i32 {
    let files = [
        ("session", util::data_home().join("sddm/wayland-session.log")), // sway + everything it spawns
        ("lock", util::runtime_dir().join("graphite-lock.log")),
        ("gaming", conf::state_dir().join("gaming.log")),
        ("gaming-crash", conf::state_dir().join("gaming-crash.log")),
    ];
    if list {
        for (name, path) in &files {
            line(format!("  {name:<8} {}{}", path.display(), if path.exists() { "" } else { "  (none yet)" }));
        }
        return 0;
    }
    let name = component.unwrap_or("session");
    let Some((_, path)) = files.iter().find(|(n, _)| *n == name) else {
        fail(format!("unknown log {}; try `dmon logs --list`", quoted(name)), 2)
    };
    match fs::read(path) {
        Ok(data) => {
            let text = String::from_utf8_lossy(&data);
            let all: Vec<&str> = text.lines().collect();
            line(all[all.len().saturating_sub(lines)..].join("\n"));
        }
        Err(e) if e.kind() == io::ErrorKind::NotFound => line(format!("(no log yet at {})", path.display())),
        Err(e) => fail(format!("{}: {e}", path.display()), 1),
    }
    0
}

pub fn lock() -> ! {
    let script = util::config_home().join("sway/lock.sh");
    if !script.exists() {
        fail(format!("{} missing - run ./install-dmon.sh", script.display()), 1);
    }
    become_program(&mut Command::new(script))
}

pub fn format_wheel(files: &[PathBuf]) -> ! {
    let args = dmon_run(&["format-wheel"]);
    become_program(Command::new(&args[0]).args(&args[1..]).args(files))
}

pub fn gpu(action: &str) -> ! {
    let command = dmon_run(&["gpu-status", &format!("--{action}")]);
    if !Path::new(&command[0]).is_file() {
        fail("Dmon GPU support is missing from the panel installation.", 1);
    }
    become_program(Command::new(&command[0]).args(&command[1..]))
}

pub fn fetch() -> ! {
    if !have("fastfetch") {
        fail("fastfetch is not installed (sudo pacman -S fastfetch)", 1);
    }
    let conf = util::config_home().join("fastfetch/dmon.jsonc");
    if !conf.exists() {
        theme::render_all(theme::active(&conf::load()), false);
    }
    become_program(Command::new("fastfetch").arg("-c").arg(conf))
}

fn popup(name: &str) -> ! {
    let script = util::config_home().join("sway/waybar/scripts/popup.sh");
    if !script.exists() {
        fail("Dmon Hub is not installed for this user (log into the Dmon session once, or run dmon repair)", 1);
    }
    become_program(Command::new(script).arg(name))
}

pub fn hub() -> ! {
    popup("hub")
}

pub fn wallpaper(action: &str, path: Option<&str>, as_json: bool) -> i32 {
    let folder = util::home().join("Pictures/wallpapers/Dmon");
    if action == "pick" {
        popup("wallpaper");
    }
    if action == "set" {
        let Some(given) = path else { fail("usage: dmon wallpaper set <file|name>", 2) };
        let direct = given.strip_prefix("~/").map_or(PathBuf::from(given), |rest| util::home().join(rest));
        let Some(file) = [direct, folder.join(given)].into_iter().find_map(|p| p.canonicalize().ok()) else {
            fail(format!("{given}: not found (see `dmon wallpaper list`)"), 1)
        };
        let done = run(&dmon_run(&["wallpaper", "set", &file.to_string_lossy(), "--color"]));
        if !done.ok {
            let why = done.err.trim();
            fail(if why.is_empty() { "wallpaper backend failed" } else { why }, 1);
        }
        let name = file.file_name().unwrap_or_default().to_string_lossy();
        ok(format!("wallpaper → {name} (lock screen image regenerated)"));
        return 0;
    }
    let mut found: Vec<PathBuf> = fs::read_dir(&folder).into_iter().flatten().flatten().map(|e| e.path()).collect();
    found.retain(|p| p.extension().is_some_and(|e| e == "png" || e == "jpg"));
    found.sort_by_key(|p| (p.extension().is_some_and(|e| e == "jpg"), p.clone()));
    if as_json {
        out::json(&json!(found));
    } else {
        head(format!("Dmon wallpapers ({})", folder.display()));
        found.iter().for_each(|p| line(format!("  {}", p.file_name().unwrap_or_default().to_string_lossy())));
    }
    0
}

pub struct Boot<'a> {
    pub action: &'a str,
    pub mode: Option<&'a str>,
    pub still: bool,
    pub fast: bool,
    pub dry: bool,
    pub run: bool,
    pub json: bool,
}

pub fn boot(b: Boot) -> i32 {
    if b.mode.is_some() && b.action != "preview" {
        fail("--mode applies only to dmon boot preview", 2);
    }
    let mut args = vec![data().join("boot/install-boot-splash.sh").display().to_string()];
    match b.action {
        "install" => {}
        "uninstall" => args.push("--uninstall".into()),
        "preview" => args.push(format!("--preview={}", b.mode.unwrap_or("boot"))),
        _ => {
            let s = splash();
            if b.json {
                out::json(&s.json());
                return 0;
            }
            head("Dmon Awakening (boot splash)");
            line(format!("  plymouth installed   {}", s.installed));
            line(format!("  active theme         {}", s.theme.as_deref().unwrap_or("-")));
            line(format!("  dmon theme present   {}", s.present));
            line(format!("  splash on cmdline    {}", s.on_cmdline));
            return 0;
        }
    }
    for (wanted, flag) in [(b.still, "--static"), (b.fast, "--fast"), (b.dry, "--dry-run")] {
        if wanted {
            args.push(flag.into());
        }
    }
    if b.action != "preview" && !b.dry {
        line("This changes system boot files (Plymouth theme, mkinitcpio HOOKS, GRUB cmdline)");
        line("and rebuilds the initramfs. Every file is backed up first. It needs root:");
    }
    line(format!("  sudo {}", args.join(" ")));
    if !b.run {
        line("Re-run with --run to execute it now (sudo will ask for your password).");
        return 0;
    }
    become_program(Command::new("sudo").args(args))
}

pub fn completion(shell: &str) -> i32 {
    let name = match shell {
        "bash" => "dmon.bash",
        "zsh" => "_dmon",
        _ => "dmon.fish",
    };
    let path = data().join("cli/completions").join(name);
    line(fs::read_to_string(&path).unwrap_or_else(|e| fail(format!("{}: {e}", path.display()), 1)));
    0
}

// ---- profiles, update, repair, uninstall --------------------------------------------

struct Profile {
    id: String,
    path: PathBuf,
    table: Table,
}

fn profiles() -> Vec<Profile> {
    let mut found: Vec<Profile> = Vec::new();
    for dir in [
        conf::conf_dir().join("profiles"),
        data().join("branding/profiles"),
        Path::new(conf::SYSTEM_DATA).join("branding/profiles"),
    ] {
        let mut files: Vec<PathBuf> = fs::read_dir(dir).into_iter().flatten().flatten().map(|e| e.path()).collect();
        files.retain(|p| p.extension().is_some_and(|e| e == "toml"));
        files.sort();
        for path in files {
            let id = path.file_stem().unwrap_or_default().to_string_lossy().into_owned();
            if found.iter().any(|p| p.id == id) {
                continue;
            }
            let text = fs::read_to_string(&path).unwrap_or_default();
            match toml::from_str(&text) {
                Ok(table) => found.push(Profile { id, path, table }),
                Err(e) => warn(format!("{}: {}", path.display(), e.message())),
            }
        }
    }
    found
}

pub fn profile(action: &str, name: Option<&str>, dry: bool, no_reload: bool, as_json: bool) -> i32 {
    let all = profiles();
    let about = |p: &Profile| p.table.get("description").and_then(|d| d.as_str()).unwrap_or("").to_string();
    if action == "list" {
        if as_json {
            out::json(&all.iter().map(|p| json!({"id": p.id, "description": about(p), "path": p.path})).collect());
        } else {
            all.iter().for_each(|p| line(format!("  {:<14} {}", p.id, paint("2", &about(p)))));
        }
        return 0;
    }
    let name = name.unwrap_or("");
    let Some(profile) = all.iter().find(|p| p.id == name) else {
        let known: Vec<&str> = all.iter().map(|p| p.id.as_str()).collect();
        fail(format!("unknown profile {}; available: {}", quoted(name), known.join(", ")), 2)
    };
    let mut changes = profile.table.clone();
    changes.retain(|_, v| v.is_table());
    let editing = (!dry).then(conf::editing);
    let mut cfg = conf::load();
    conf::merge(&mut cfg, &changes);
    let problems = conf::problems(&cfg);
    if !problems.is_empty() {
        fail(format!("profile {name} is invalid: {}", problems.join("; ")), 1);
    }
    if dry {
        out::json(&conf::to_json(&changes));
        return 0;
    }
    conf::save(&cfg);
    drop(editing);
    ok(format!("profile {name} applied to {}", conf::conf_file().display()));
    match conf::text(&changes, "appearance", "theme") {
        "" => 0,
        id => theme::set(id, false, no_reload),
    }
}

fn finished(command: &mut Command) -> i32 {
    let status = command.status();
    status.map_or_else(|e| fail(format!("{}: {e}", command.get_program().to_string_lossy()), 1), |s| s.code().unwrap_or(1))
}

const SEED: &str = "/usr/lib/dmon/dmon-seed";

/// System update through pacman, then the per-user config migration.
pub fn update(go: bool) -> i32 {
    head("Dmon update");
    if !go {
        info("Dmon Linux updates with pacman (full system upgrade, never partial):");
        line("    sudo pacman -Syu");
        info("re-run with --run to execute it now; afterwards your Dmon defaults are migrated");
        return 0;
    }
    let code = finished(Command::new("sudo").args(["pacman", "-Syu"]));
    if code != 0 {
        warn(format!("pacman exited with {code}; nothing else was changed"));
        return code;
    }
    if Path::new(SEED).exists() {
        finished(&mut Command::new(SEED));
    }
    let found = run(&["find", "/etc", "-name", "*.pacnew", "-newer", "/var/lib/pacman/local"]).out;
    let review: Vec<&str> = found.lines().collect();
    if !review.is_empty() {
        warn(format!("new default configs to review: {}  (pacdiff from pacman-contrib)", review.join(" ")));
    }
    init()
}

pub fn repair(reset_desktop: bool, yes: bool) -> i32 {
    head("Dmon repair");
    let seeded = Path::new(SEED).exists();
    if reset_desktop {
        if !seeded {
            fail("desktop reset needs the dmon-shell package (dmon-seed)", 1);
        }
        return finished(Command::new(SEED).arg("--reset").args(yes.then_some("--yes")));
    }
    if seeded {
        finished(Command::new(SEED).arg("--status"));
    }
    if have("sway") && util::config_home().join("sway/config").exists() {
        let errors = theme::sway_config_errors();
        if errors.is_empty() {
            ok("sway config validates");
        } else {
            warn(format!("sway config: {} error(s)", errors.len()));
        }
        errors.iter().take(10).for_each(|e| line(format!("    {e}")));
    }
    let files = theme::render_all(theme::active(&conf::load()), false);
    ok(format!("theme re-rendered ({} files)", files.len()));
    info("still broken? `dmon repair --reset-desktop` backs up your config and restores the defaults;");
    info("system-level problems: boot the Dmon ISO and choose Recovery (docs: recovery.md)");
    0
}

pub fn uninstall() -> i32 {
    head("Dmon uninstall");
    if have("pacman") && run(&["pacman", "-Qq", "dmon-core"]).ok {
        let found = run(&["pacman", "-Qqs", "^(dmon-|swayfx$)"]).out;
        let packages: Vec<&str> =
            found.split_whitespace().filter(|p| !matches!(*p, "dmon-base" | "dmon-branding")).collect();
        info("Dmon Desktop was installed from packages. Remove it with pacman:");
        line(format!("    sudo pacman -Rns {}", packages.join(" ")));
        info("swayfx replaces sway: install sway first if you want to keep a Sway session.");
        let (sway, dmon) = (util::config_home().join("sway"), conf::conf_dir());
        info(format!("your configuration is never removed by packages: {}, {}", sway.display(), dmon.display()));
        return 0;
    }
    let script = conf::repo().map_or("install-dmon.sh".into(), |r| r.join("install-dmon.sh").display().to_string());
    info(format!("per-user install: run  {script} --uninstall"));
    0
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::{PermissionsExt, symlink};

    #[test]
    fn links_must_stay_in_the_folder() {
        let root = Path::new("/c");
        let safe = |link: &str, to: &str| safe_link(root, Path::new(link), Path::new(to));
        assert!(safe("sway/waybar/dmon-colors.css", "/c/dmon/theme/colors.css"));
        assert!(safe("sway/a", "../dmon/b"));
        assert!(!safe("sway/a", "../../etc/passwd"));
        assert!(!safe("sway/a", "/c/../etc/passwd"));
        assert!(!safe("sway/a", "/etc/passwd"));
    }

    #[test]
    fn archives_come_back_complete_and_cannot_escape() {
        let dir = tempfile::tempdir().unwrap();
        let (from, to, outside) = (dir.path().join("from"), dir.path().join("to"), dir.path().join("outside"));
        for d in [from.join("sway/sub/__pycache__"), outside.clone()] {
            fs::create_dir_all(d).unwrap();
        }
        fs::write(from.join("sway/config"), "original\n").unwrap();
        fs::set_permissions(from.join("sway/config"), fs::Permissions::from_mode(0o755)).unwrap();
        fs::write(from.join("sway/a.log"), "x").unwrap();
        symlink("../config", from.join("sway/sub/link")).unwrap();
        symlink(&outside, from.join("sway/out")).unwrap();
        let path = dir.path().join("a.tar.gz");
        let gz = flate2::write::GzEncoder::new(File::create(&path).unwrap(), flate2::Compression::fast());
        let mut tar = tar::Builder::new(gz);
        tar.follow_symlinks(false);
        add(&mut tar, &from, Path::new("sway")).unwrap();
        // a file that would be written through the link leading outside
        let mut header = tar::Header::new_gnu();
        header.set_size(1);
        header.set_mode(0o644);
        tar.append_data(&mut header, "sway/out/evil", &b"x"[..]).unwrap();
        tar.into_inner().unwrap().finish().unwrap();

        assert_eq!(inspect(&path).unwrap(), ["sway"]);
        symlink(&outside, to.join("nothing")).unwrap_err(); // `to` does not exist yet
        unpack(&path, &to).unwrap();
        unpack(&path, &to).unwrap(); // over existing files
        assert_eq!(fs::read_to_string(to.join("sway/sub/link")).unwrap(), "original\n");
        assert_eq!(to.join("sway/config").metadata().unwrap().permissions().mode() & 0o777, 0o755);
        assert!(!to.join("sway/a.log").exists() && !to.join("sway/sub/__pycache__").exists());
        assert!(!to.join("sway/out").is_symlink());
        assert_eq!(fs::read_dir(&outside).unwrap().count(), 0);
    }
}
