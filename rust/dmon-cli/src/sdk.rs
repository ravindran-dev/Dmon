//! `dmon sdk` (also installed as `dmon-sdk`): build widgets, themes, services and
//! apps for Dmon.
//!
//! Extensions run as the user, with their permissions: they are not sandboxed.
use crate::{conf, out, util};
use clap::{CommandFactory, Parser, Subcommand};
use regex::Regex;
use serde_json::{Map, Value, json};
use sha2::{Digest, Sha256};
use std::ffi::OsString;
use std::fs::{self, File};
use std::io::{IsTerminal, Read, Write};
use std::os::unix::fs::PermissionsExt;
use std::os::unix::process::CommandExt;
use std::path::{Component, Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::LazyLock;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

pub const PROGRAM: &str = "dmon-sdk";
const MANIFEST: &str = "dmon-extension.json";
const TYPES: [&str; 4] = ["theme", "widget", "service", "app"];
const SCOPES: [&str; 9] = ["theme.read", "theme.write", "config.read", "sway.read", "sway.command", "system.read", "notify", "task", "events"];
const THEME_KEYS: [&str; 20] = ["bg0", "bg1", "surface", "elevated", "border", "faint", "fg", "fg2", "fg3", "accent", "accent_hover",
                                "on_accent", "success", "warning", "error", "info", "magenta", "cyan", "overlay", "shadow"];
const FIELDS: [&str; 15] = ["manifest_version", "id", "name", "version", "type", "api", "description", "author", "license", "entry",
                            "theme", "permissions", "panel", "desktop", "homepage"];

const EXAMPLES: &str = "Extensions run as you, with your permissions: they are not sandboxed.
Declared permissions are shown before installing and are enforced on the
Dmon Core IPC socket for extensions that Core starts (see extensions.md).";

/// A message, and the code to exit with.
struct Failure(i32, String);

type Outcome = Result<i32, Failure>;

fn fail<T>(why: impl Into<String>) -> Result<T, Failure> {
    Err(Failure(1, why.into()))
}

fn about(path: &Path) -> impl Fn(std::io::Error) -> Failure + '_ {
    move |why| Failure(1, format!("{}: {why}", path.display()))
}

fn pattern(text: &str) -> Regex {
    Regex::new(text).expect("a valid pattern")
}

/// reverse-DNS style
static ID: LazyLock<Regex> = LazyLock::new(|| pattern(r"^[a-z][a-z0-9]*(\.[a-z0-9][a-z0-9-]*)+$"));
static VERSION: LazyLock<Regex> = LazyLock::new(|| pattern(r"^[0-9]+\.[0-9]+\.[0-9]+(?:-[0-9A-Za-z.-]+)?$"));
static API: LazyLock<Regex> = LazyLock::new(|| pattern(r"^(>=)?1(\.[0-9]+)?$"));
static HEX: LazyLock<Regex> = LazyLock::new(|| pattern("^#[0-9A-Fa-f]{6}$"));
static THEME_ID: LazyLock<Regex> = LazyLock::new(|| pattern("^[a-z][a-z0-9-]{1,31}$"));
static NOT_SLUG: LazyLock<Regex> = LazyLock::new(|| pattern("[^a-z0-9]+"));
static EXCLUDED: LazyLock<Regex> = LazyLock::new(|| pattern(r"(^|/)(\.git|dist|target|\.venv|node_modules)(/|$)"));

fn extensions_dir() -> PathBuf {
    util::data_home().join("dmon/extensions")
}

fn themes_dir() -> PathBuf {
    util::config_home().join("dmon/themes")
}

fn templates() -> PathBuf {
    let here = conf::repo().map(|r| r.join("linux/sdk/templates"));
    here.filter(|p| p.is_dir()).unwrap_or_else(|| "/usr/share/dmon/sdk/templates".into())
}

/// The `dmon-sdk` crate that new projects depend on.
fn library() -> PathBuf {
    let here = conf::repo().map(|r| r.join("linux/sdk/rust"));
    here.filter(|p| p.is_dir()).unwrap_or_else(|| "/usr/share/dmon/sdk/rust".into())
}

fn absolute(path: &str) -> PathBuf {
    let path = std::path::absolute(path).unwrap_or_else(|_| path.into());
    path.canonicalize().unwrap_or(path)
}

fn shown(path: &Path, base: &Path) -> String {
    path.strip_prefix(base).unwrap_or(path).to_string_lossy().into_owned()
}

fn text<'a>(object: &'a Value, key: &str) -> &'a str {
    object[key].as_str().unwrap_or_default()
}

fn hex(digest: impl AsRef<[u8]>) -> String {
    digest.as_ref().iter().map(|b| format!("{b:02x}")).collect()
}

fn sha256(path: &Path) -> Result<String, Failure> {
    let mut hash = Sha256::new();
    let mut file = File::open(path).map_err(about(path))?;
    let mut block = [0; 65536];
    loop {
        match file.read(&mut block).map_err(about(path))? {
            0 => return Ok(hex(hash.finalize())),
            n => hash.update(&block[..n]),
        }
    }
}

/// Everything below a folder, sorted; links are listed, never followed.
fn walk(dir: &Path) -> Vec<PathBuf> {
    let mut entries: Vec<PathBuf> = fs::read_dir(dir).into_iter().flatten().flatten().map(|e| e.path()).collect();
    entries.sort();
    let mut all = Vec::new();
    for path in entries {
        let is_dir = path.symlink_metadata().is_ok_and(|m| m.is_dir());
        all.push(path.clone());
        if is_dir {
            all.extend(walk(&path));
        }
    }
    all
}

// ---- manifest and theme checks

fn read_json(path: &Path) -> Result<Value, String> {
    let data = fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))?;
    serde_json::from_str(&data).map_err(|e| format!("{}: invalid JSON ({e})", path.display()))
}

fn load(project: &Path) -> Result<Value, Failure> {
    let path = project.join(MANIFEST);
    if !path.exists() {
        return fail(format!("{} not found (run `dmon sdk init` or `dmon sdk new ...`)", path.display()));
    }
    let data = read_json(&path).map_err(|why| Failure(1, why))?;
    if !data.is_object() {
        return fail(format!("{}: must be a JSON object", path.display()));
    }
    Ok(data)
}

/// Whether a path written in a manifest stays inside the project.
fn inside(project: &Path, relative: &str) -> bool {
    let path = Path::new(relative);
    let mut depth = 0i32;
    for part in path.components() {
        match part {
            Component::Normal(_) => depth += 1,
            Component::CurDir => {}
            Component::ParentDir if depth > 0 => depth -= 1,
            _ => return false,
        }
    }
    match (project.join(path).canonicalize(), project.canonicalize()) {
        (Ok(file), Ok(root)) => file.starts_with(root),
        _ => true, // it does not exist, which is reported separately
    }
}

fn validate(project: &Path, m: &Value) -> Vec<String> {
    let mut errors: Vec<String> = Vec::new();
    let mut unknown: Vec<&String> = m.as_object().into_iter().flat_map(Map::keys).filter(|k| !FIELDS.contains(&k.as_str())).collect();
    unknown.sort();
    errors.extend(unknown.iter().map(|k| format!("unknown field '{k}'")));
    let matches = |key: &str, rule: &Regex| m[key].as_str().is_some_and(|v| rule.is_match(v));
    let kind = text(m, "type");
    let permissions = m.get("permissions").is_none_or(|p| {
        p.as_array().is_some_and(|p| p.iter().all(|p| p.as_str().is_some_and(|p| SCOPES.contains(&p))))
    });
    for (ok, problem) in [
        (m["manifest_version"].as_f64() == Some(1.0), "manifest_version must be 1".to_string()),
        (matches("id", &ID), "id must be reverse-DNS style, e.g. org.example.weather".into()),
        ((1..=64).contains(&text(m, "name").chars().count()), "name is required (1-64 characters)".into()),
        (matches("version", &VERSION), "version must be semantic (1.2.3)".into()),
        (TYPES.contains(&kind), format!("type must be one of {}", TYPES.join(", "))),
        (matches("api", &API), "api must name Dmon Core API 1, e.g. \"1\" or \">=1.0\"".into()),
        (!text(m, "license").is_empty(), "license is required (SPDX identifier, e.g. MIT)".into()),
        (permissions, format!("permissions must be a list of: {}", SCOPES.join(", "))),
    ] {
        if !ok {
            errors.push(problem);
        }
    }
    if ["widget", "service", "app"].contains(&kind) {
        let entry = text(m, "entry");
        if entry.is_empty() {
            errors.push(format!("{kind} extensions need an entry file"));
        } else if !inside(project, entry) {
            errors.push("entry must be a relative path inside the project".into());
        } else if !project.join(entry).is_file() {
            let hint = if project.join("Cargo.toml").is_file() { " (run dmon sdk build)" } else { "" };
            errors.push(format!("entry file {entry} does not exist{hint}"));
        }
    }
    if kind == "theme" {
        let theme = text(m, "theme");
        if theme.is_empty() || !inside(project, theme) || !project.join(theme).is_file() {
            errors.push("theme extensions need a theme file inside the project".into());
        } else {
            let read = fs::read_to_string(project.join(theme)).map_err(|e| e.to_string());
            match read.and_then(|data| serde_json::from_str::<Value>(&data).map_err(|e| e.to_string())) {
                Ok(data) => errors.extend(validate_theme(&data).iter().map(|e| format!("{theme}: {e}"))),
                Err(why) => errors.push(format!("{theme}: invalid JSON ({why})")),
            }
        }
    }
    if kind == "widget" {
        let interval = &m["panel"]["interval"];
        if !(interval == "continuous" || interval.as_u64().is_some_and(|n| (1..=86400).contains(&n))) {
            errors.push("widget panel.interval must be seconds (1-86400) or \"continuous\"".into());
        }
    }
    if kind == "app" && text(&m["desktop"], "name").is_empty() {
        errors.push("app extensions need desktop.name".into());
    }
    for path in walk(project).iter().filter(|p| p.is_symlink() && !EXCLUDED.is_match(&shown(p, project))) {
        errors.push(format!("symlinks are not allowed in extensions: {}", shown(path, project)));
    }
    errors
}

fn luminance(colour: &str) -> f64 {
    let (r, g, b) = crate::theme::rgb(colour);
    let channel = |c| {
        let c = f64::from(c) / 255.0;
        if c <= 0.03928 { c / 12.92 } else { ((c + 0.055) / 1.055).powf(2.4) }
    };
    0.2126 * channel(r) + 0.7152 * channel(g) + 0.0722 * channel(b)
}

fn contrast(a: &str, b: &str) -> f64 {
    let (a, b) = (luminance(a), luminance(b));
    (a.max(b) + 0.05) / (a.min(b) + 0.05)
}

fn validate_theme(theme: &Value) -> Vec<String> {
    let mut errors: Vec<String> = Vec::new();
    if !theme.is_object() {
        return vec!["theme must be a JSON object".into()];
    }
    if !theme["id"].as_str().is_some_and(|id| THEME_ID.is_match(id)) {
        errors.push("id must be 2-32 lowercase letters, digits or '-'".into());
    }
    if text(theme, "name").is_empty() {
        errors.push("name is required".into());
    }
    if !["dark", "light"].contains(&text(theme, "mode")) {
        errors.push("mode must be dark or light".into());
    }
    let Some(colors) = theme["colors"].as_object() else {
        errors.push("colors is required".into());
        return errors;
    };
    let missing: Vec<&str> = THEME_KEYS.into_iter().filter(|k| !colors.contains_key(*k)).collect();
    if !missing.is_empty() {
        errors.push(format!("colors missing: {}", missing.join(", ")));
    }
    let is_colour = |v: &Value| v.as_str().is_some_and(|v| HEX.is_match(v));
    for (key, value) in colors {
        if !THEME_KEYS.contains(&key.as_str()) {
            errors.push(format!("unknown colour token '{key}'"));
        } else if !is_colour(value) {
            errors.push(format!("{key} must be #RRGGBB"));
        }
    }
    if missing.is_empty() && THEME_KEYS.iter().all(|k| is_colour(&colors[*k])) {
        for (front, back) in [("fg", "bg0"), ("fg", "surface"), ("fg2", "bg0"), ("on_accent", "accent")] {
            let ratio = contrast(colors[front].as_str().unwrap_or_default(), colors[back].as_str().unwrap_or_default());
            if ratio < 4.5 {
                errors.push(format!("contrast {front} on {back} is {ratio:.2}:1; WCAG AA needs 4.5:1"));
            }
        }
    }
    let wallpaper = &theme["wallpaper"];
    let gradient = wallpaper.as_array().is_some_and(|stops| (2..=4).contains(&stops.len()) && stops.iter().all(is_colour));
    if !(wallpaper.is_null() || wallpaper == "original" || gradient) {
        errors.push("wallpaper must be \"original\" or 2-4 #RRGGBB gradient stops".into());
    }
    errors
}

/// Print the problems; tells whether there were none.
fn report(errors: &[String], quiet: bool) -> bool {
    errors.iter().for_each(|e| out::line(format!("  ✗ {e}")));
    if errors.is_empty() && !quiet {
        out::line("  ✓ valid");
    }
    errors.is_empty()
}

// ---- scaffolding

fn user_name() -> String {
    let user = std::env::var("USER").unwrap_or_else(|_| "dev".into()).to_lowercase();
    let kept: String = user.chars().filter(|c| c.is_ascii_lowercase() || c.is_ascii_digit()).collect();
    if kept.is_empty() { "dev".into() } else { kept }
}

fn slug(name: &str) -> Result<String, Failure> {
    let slug = NOT_SLUG.replace_all(&name.to_lowercase(), "-").trim_matches('-').to_string();
    if !slug.starts_with(|c: char| c.is_ascii_lowercase()) {
        return fail("name must start with a letter");
    }
    Ok(slug)
}

/// The current year, without a date library.
fn year() -> i64 {
    let now = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs()) as libc::time_t;
    // SAFETY: localtime_r only fills in the local structure
    unsafe {
        let mut parts: libc::tm = std::mem::zeroed();
        libc::localtime_r(&now, &mut parts);
        i64::from(parts.tm_year) + 1900
    }
}

struct Project<'a> {
    kind: &'a str,
    name: &'a str,
    dir: Option<&'a str>,
    id: Option<&'a str>,
    author: Option<&'a str>,
}

fn create(new: &Project) -> Outcome {
    let slug = slug(new.name)?;
    let destination = absolute(new.dir.unwrap_or(&slug));
    let user = user_name();
    let id = new.id.map_or_else(|| format!("local.{user}.{slug}"), String::from);
    let values = [("name", new.name.to_string()), ("slug", slug.clone()), ("id", id.clone()),
                  ("author", new.author.map_or(user, String::from)), ("year", year().to_string()),
                  ("sdk", library().to_string_lossy().into_owned())];
    if !ID.is_match(&id) {
        return fail(format!("id '{id}' is not reverse-DNS style"));
    }
    let source = templates().join(new.kind);
    if !source.is_dir() {
        return fail(format!("no template '{}' in {} (is the Dmon SDK installed? sudo pacman -S dmon-sdk)", new.kind, templates().display()));
    }
    if fs::read_dir(&destination).is_ok_and(|mut d| d.next().is_some()) {
        return fail(format!("{} exists and is not empty", destination.display()));
    }
    for file in walk(&source).iter().filter(|f| f.is_file()) {
        let relative = shown(file, &source);
        if EXCLUDED.is_match(&relative) {
            continue;
        }
        let target = destination.join(relative.replace("{{slug}}", &slug));
        let mut body = fs::read_to_string(file).map_err(about(file))?;
        for (key, value) in &values {
            body = body.replace(&format!("{{{{{key}}}}}"), value);
        }
        fs::create_dir_all(target.parent().unwrap_or(&destination)).map_err(about(&target))?;
        fs::write(&target, body).map_err(about(&target))?;
        let mode = file.metadata().map_err(about(file))?.permissions().mode() & 0o777;
        fs::set_permissions(&target, fs::Permissions::from_mode(mode)).map_err(about(&target))?;
    }
    out::line(format!("created {} project {}", new.kind, destination.display()));
    let folder = destination.file_name().unwrap_or_default().to_string_lossy();
    let then = if new.kind == "theme" { "validate && dmon sdk preview" } else { "test && dmon sdk build" };
    out::line(format!("next: cd {folder} && dmon sdk {then}"));
    Ok(0)
}

fn project(dir: Option<&str>) -> Result<(PathBuf, Value), Failure> {
    let path = absolute(dir.unwrap_or("."));
    let manifest = load(&path)?;
    Ok((path, manifest))
}

// ---- building

/// Compile a Cargo project and put its program where the manifest's `entry` says.
/// This runs the project's code, so it is never part of `install` or `validate`.
fn compile(root: &Path, m: &Value) -> Result<(), Failure> {
    let entry = text(m, "entry");
    if !root.join("Cargo.toml").is_file() || entry.is_empty() {
        return Ok(());
    }
    let Some(name) = Path::new(entry).file_name().filter(|_| inside(root, entry)) else {
        return fail("entry must be a relative path inside the project");
    };
    let target = root.join("target");
    let status = Command::new("cargo").args(["build", "--release"]).current_dir(root).env("CARGO_TARGET_DIR", &target)
        .status().or_else(|e| fail(format!("cargo: {e} (install Rust to build this project)")))?;
    if !status.success() {
        return fail("cargo build failed");
    }
    let built = target.join("release").join(name);
    let placed = root.join(entry);
    fs::create_dir_all(placed.parent().unwrap_or(root)).map_err(about(&placed))?;
    let _ = fs::remove_file(&placed); // it may be running
    fs::copy(&built, &placed).map_err(about(&built))?;
    Ok(())
}

fn build(dir: Option<&str>) -> Outcome {
    let (root, m) = project(dir)?;
    compile(&root, &m)?;
    if !report(&validate(&root, &m), true) {
        return Ok(3);
    }
    let dist = root.join("dist");
    fs::create_dir_all(&dist).map_err(about(&dist))?;
    let name = format!("{}-{}.dmonext", text(&m, "id"), text(&m, "version"));
    let archive = dist.join(&name);
    let files: Vec<PathBuf> = walk(&root).into_iter().filter(|f| f.is_file() && !EXCLUDED.is_match(&shown(f, &root))).collect();
    let epoch = std::env::var("SOURCE_DATE_EPOCH").ok().and_then(|e| e.parse::<u64>().ok());
    let write = || -> std::io::Result<()> {
        let mut sums = String::new();
        let gzip = flate2::write::GzEncoder::new(File::create(&archive)?, flate2::Compression::best());
        let mut tar = tar::Builder::new(gzip);
        for file in &files {
            let data = fs::read(file)?;
            let relative = shown(file, &root);
            sums += &format!("{}  {relative}\n", hex(Sha256::digest(&data)));
            let meta = file.metadata()?;
            let modified = meta.modified()?.duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs());
            append(&mut tar, &relative, &data, meta.permissions().mode() & 0o7777, epoch.unwrap_or(modified))?;
        }
        append(&mut tar, "SHA256SUMS", sums.as_bytes(), 0o644, 0)?;
        tar.into_inner()?.finish()?.flush()
    };
    write().map_err(about(&archive))?;
    let digest = sha256(&archive)?;
    let sidecar = dist.join(format!("{name}.sha256"));
    fs::write(&sidecar, format!("{digest}  {name}\n")).map_err(about(&sidecar))?;
    out::line(format!("built dist/{name} ({} files, sha256 {}…)", files.len(), &digest[..16]));
    Ok(0)
}

fn append(tar: &mut tar::Builder<impl Write>, name: &str, data: &[u8], mode: u32, time: u64) -> std::io::Result<()> {
    let mut header = tar::Header::new_gnu();
    header.set_size(data.len() as u64);
    header.set_mode(mode);
    header.set_mtime(time);
    header.set_uid(0);
    header.set_gid(0);
    tar.append_data(&mut header, name, data)
}

fn package(dir: Option<&str>) -> Outcome {
    let code = build(dir)?;
    if code != 0 {
        return Ok(code);
    }
    let (root, m) = project(dir)?;
    let (id, version) = (text(&m, "id"), text(&m, "version"));
    let archive = format!("{id}-{version}.dmonext");
    let folder = root.join("dist/pkg");
    fs::create_dir_all(&folder).map_err(about(&folder))?;
    let copy = folder.join(&archive);
    fs::copy(root.join("dist").join(&archive), &copy).map_err(about(&copy))?;
    let sha = sha256(&copy)?;
    let suffix = NOT_SLUG.replace_all(id.rsplit('.').next().unwrap_or_default(), "-").into_owned();
    let description = m.get("description").and_then(Value::as_str).unwrap_or_else(|| text(&m, "name"));
    // makepkg runs this file as a script: nothing from the manifest may leave its quotes
    let quoted = |t: &str| t.replace('\'', "");
    let (description, licence, version) = (quoted(description), quoted(text(&m, "license")), version.replace('-', "_"));
    let pkgbuild = format!(
        "# Generated by dmon sdk package. Review before publishing.
pkgname=dmon-ext-{suffix}
pkgver={version}
pkgrel=1
pkgdesc='{description}'
arch=('any')
license=('{licence}')
depends=('dmon-core')
source=(\"{archive}\")
sha256sums=('{sha}')
noextract=(\"{archive}\")

package() {{
  local dest=\"$pkgdir/usr/share/dmon/extensions/{id}\"
  install -d \"$dest\"
  bsdtar -xf \"$srcdir/{archive}\" -C \"$dest\"
  rm -f \"$dest/SHA256SUMS\"
  chmod -R u=rwX,go=rX \"$dest\"
}}
");
    let target = folder.join("PKGBUILD");
    fs::write(&target, pkgbuild).map_err(about(&target))?;
    out::line("wrote dist/pkg/PKGBUILD; build with: cd dist/pkg && makepkg");
    Ok(0)
}

// ---- running

/// A throwaway dmon-core on a private socket, stopped when dropped.
struct Core(Child);

impl Core {
    fn start(socket: &Path) -> Option<Core> {
        let program = std::env::current_exe().ok()?;
        let mut command = Command::new(program);
        command.arg0("dmon-core").arg("--socket").arg(socket).stdout(Stdio::null()).stderr(Stdio::null());
        let core = Core(command.spawn().ok()?);
        for _ in 0..50 {
            if socket.exists() {
                return Some(core);
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        None
    }
}

impl Drop for Core {
    fn drop(&mut self) {
        // SAFETY: the process is our own child and has not been waited for
        unsafe { libc::kill(self.0.id() as libc::pid_t, libc::SIGTERM) };
        let _ = self.0.wait();
    }
}

/// Point an extension at the private Core.
fn extension_environment(command: &mut Command, socket: &Path, m: &Value) {
    command.env("DMON_CORE_SOCKET", socket).env("DMON_EXTENSION_ID", text(m, "id"));
}

fn private_folder() -> Result<tempfile::TempDir, Failure> {
    tempfile::Builder::new().prefix("dmon-sdk-").tempdir().or_else(|e| fail(format!("no temporary folder: {e}")))
}

fn test(dir: Option<&str>) -> Outcome {
    let (root, m) = project(dir)?;
    compile(&root, &m)?;
    out::line("validate:");
    if !report(&validate(&root, &m), false) {
        return Ok(3);
    }
    if !root.join("Cargo.toml").is_file() {
        out::line("no Cargo.toml; validation only");
        return Ok(0);
    }
    let folder = private_folder()?;
    let socket = folder.path().join("core.sock");
    let _core = Core::start(&socket);
    if _core.is_none() {
        out::line("  ! dmon-core not found; IPC tests will be skipped by the template");
    }
    let mut command = Command::new("cargo");
    command.args(["test", "--release"]).current_dir(&root).env("CARGO_TARGET_DIR", root.join("target"));
    extension_environment(&mut command, &socket, &m);
    let status = command.status().or_else(|e| fail(format!("cargo: {e}")))?;
    Ok(if status.success() { 0 } else { 1 })
}

/// Run a command for a while and return what it printed.
fn run_for(command: &mut Command, limit: Duration) -> Result<String, Failure> {
    let mut child = command.stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn()
        .or_else(|e| fail(format!("the entry could not be started: {e}")))?;
    fn drain(pipe: Option<impl Read + Send + 'static>) -> std::thread::JoinHandle<Vec<u8>> {
        std::thread::spawn(move || {
            let mut data = Vec::new();
            if let Some(pipe) = pipe {
                // a widget that prints without pause must not fill the memory
                let _ = pipe.take(1 << 20).read_to_end(&mut data);
            }
            data
        })
    }
    let (printed, errors) = (drain(child.stdout.take()), drain(child.stderr.take()));
    let end = Instant::now() + limit;
    while matches!(child.try_wait(), Ok(None)) && Instant::now() < end {
        std::thread::sleep(Duration::from_millis(50));
    }
    let _ = child.kill();
    let _ = child.wait();
    let mut all = printed.join().unwrap_or_default();
    all.extend(errors.join().unwrap_or_default());
    Ok(String::from_utf8_lossy(&all).into_owned())
}

fn waybar_line(line: &str) -> bool {
    serde_json::from_str::<Value>(line).is_ok_and(|v| v["text"].is_string())
}

fn escape(text: &str) -> String {
    text.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;").replace('\'', "&#x27;")
}

fn preview_theme(root: &Path, m: &Value) -> Outcome {
    let theme = read_json(&root.join(text(m, "theme"))).map_err(|why| Failure(1, why))?;
    let colors = theme["colors"].as_object();
    let valid = |key: &str| colors.and_then(|c| c.get(key)?.as_str()).filter(|v| HEX.is_match(v));
    out::line(format!("{} ({})", text(&theme, "name"), text(&theme, "mode")));
    for key in THEME_KEYS {
        let colour = valid(key).unwrap_or("#FF00FF");
        let swatch = if std::io::stdout().is_terminal() {
            let (r, g, b) = crate::theme::rgb(colour);
            format!("\x1b[48;2;{r};{g};{b}m  \x1b[0m")
        } else {
            "  ".into()
        };
        out::line(format!("  {swatch} {key:<13} {colour}"));
    }
    if let Some(key) = THEME_KEYS.iter().find(|k| valid(k).is_none()) {
        return fail(format!("no HTML preview: the colour '{key}' is missing or invalid (run dmon sdk validate)"));
    }
    let c = |key: &str| valid(key).unwrap_or_default();
    let tiles: String = THEME_KEYS.iter().map(|k| format!(
        "<div style=\"width:84px\"><div style=\"height:40px;border-radius:6px;background:{};border:1px solid {}\"></div><small>{k}</small></div>",
        c(k), c("border"))).collect();
    let (name, description) = (escape(text(&theme, "name")), escape(text(&theme, "description")));
    let page = format!(
        "<!doctype html><meta charset=utf-8><title>{name}</title>
<body style=\"margin:0;font:15px system-ui;background:{};color:{}\">
<div style=\"padding:32px\"><h1 style=\"margin:0 0 4px\">{name}</h1>
<p style=\"color:{}\">{description}</p>
<div style=\"background:{};border:1px solid {};border-radius:14px;padding:20px;max-width:520px\">
<p>Surface text <span style=\"color:{}\">· tertiary</span></p>
<button style=\"background:{};color:{};border:0;border-radius:8px;padding:8px 16px\">Accent</button>
<span style=\"color:{}\">● ok</span> <span style=\"color:{}\">● warn</span>
<span style=\"color:{}\">● error</span> <span style=\"color:{}\">● cyan</span>
<span style=\"color:{}\">● magenta</span></div>
<div style=\"display:flex;flex-wrap:wrap;gap:6px;margin-top:20px\">{tiles}</div></div>",
        c("bg0"), c("fg"), c("fg2"), c("surface"), c("border"), c("fg3"), c("accent"), c("on_accent"), c("success"), c("warning"),
        c("error"), c("cyan"), c("magenta"));
    let target = root.join("dist/preview.html");
    fs::create_dir_all(root.join("dist")).map_err(about(root))?;
    fs::write(&target, page).map_err(about(&target))?;
    out::line(format!("HTML preview: {}", target.display()));
    Ok(0)
}

fn preview(dir: Option<&str>, seconds: f64) -> Outcome {
    let (root, m) = project(dir)?;
    let kind = text(&m, "type");
    if kind == "theme" {
        return preview_theme(&root, &m);
    }
    if !["widget", "service"].contains(&kind) {
        out::line("preview supports theme, widget and service projects");
        return Ok(2);
    }
    let limit = Duration::try_from_secs_f64(seconds).or_else(|_| fail("--seconds must be a positive number"))?;
    compile(&root, &m)?;
    let entry = text(&m, "entry");
    if !inside(&root, entry) || !root.join(entry).is_file() {
        return fail(format!("entry file {entry} is not a file inside the project"));
    }
    let folder = private_folder()?;
    let socket = folder.path().join("core.sock");
    let _core = Core::start(&socket);
    let path = root.join(entry);
    let mut command = Command::new(&path);
    command.current_dir(&root);
    extension_environment(&mut command, &socket, &m);
    out::line(format!("running {entry} for {seconds:?}s against a private Dmon Core…"));
    let output = run_for(&mut command, limit)?;
    output.lines().take(40).for_each(|line| out::line(format!("  | {line}")));
    if kind == "widget" {
        let bad = output.lines().filter(|l| !l.trim().is_empty() && !waybar_line(l)).count();
        if bad > 0 {
            out::line(format!("  ✗ {bad} lines are not Waybar JSON"));
            return Ok(3);
        }
        out::line("  ✓ every line is valid Waybar JSON");
    }
    Ok(0)
}

// ---- installing

/// Unpack an archive that may come from anyone: plain files and folders only.
fn unpack(archive: &Path, into: &Path) -> Result<(), Failure> {
    let open = File::open(archive).map_err(about(archive))?;
    let mut tar = tar::Archive::new(flate2::read::GzDecoder::new(open));
    for entry in tar.entries().map_err(about(archive))? {
        let mut entry = entry.map_err(about(archive))?;
        let name = entry.path().map_err(about(archive))?.into_owned();
        let kind = entry.header().entry_type();
        let escapes = name.components().any(|p| !matches!(p, Component::Normal(_) | Component::CurDir));
        if escapes || !(kind.is_file() || kind.is_dir()) {
            return fail(format!("unsafe archive member '{}'; refusing to install", name.display()));
        }
        let target = into.join(&name);
        if kind.is_dir() {
            fs::create_dir_all(&target).map_err(about(&target))?;
            continue;
        }
        fs::create_dir_all(target.parent().unwrap_or(into)).map_err(about(&target))?;
        let executable = entry.header().mode().map_err(about(archive))? & 0o100 != 0;
        let mut file = File::create(&target).map_err(about(&target))?;
        std::io::copy(&mut entry, &mut file).map_err(about(&target))?;
        fs::set_permissions(&target, fs::Permissions::from_mode(if executable { 0o755 } else { 0o644 })).map_err(about(&target))?;
    }
    Ok(())
}

fn verify_checksums(root: &Path) -> Result<(), Failure> {
    let sums = root.join("SHA256SUMS");
    if !sums.is_file() {
        return Ok(());
    }
    for line in fs::read_to_string(&sums).map_err(about(&sums))?.lines() {
        let entry = line.split_once("  ").filter(|(digest, relative)| {
            digest.len() == 64 && digest.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
                && Path::new(relative).components().all(|p| matches!(p, Component::Normal(_) | Component::CurDir))
                && root.join(relative).is_file()
        });
        let Some((digest, relative)) = entry else { return fail("invalid checksum entry in extension archive") };
        if sha256(&root.join(relative))? != digest {
            return fail(format!("checksum mismatch for {relative}; archive is corrupt or modified"));
        }
    }
    fs::remove_file(&sums).map_err(about(&sums))
}

/// Copy a project folder; links are refused rather than followed.
fn copy_tree(from: &Path, to: &Path, skip: &[&str]) -> Result<(), Failure> {
    fs::create_dir_all(to).map_err(about(to))?;
    for entry in fs::read_dir(from).map_err(about(from))? {
        let entry = entry.map_err(about(from))?;
        let (source, target) = (entry.path(), to.join(entry.file_name()));
        let kind = entry.file_type().map_err(about(&source))?;
        if skip.iter().any(|s| entry.file_name() == *s) {
            continue;
        }
        if kind.is_dir() {
            copy_tree(&source, &target, skip)?;
        } else if kind.is_file() {
            fs::copy(&source, &target).map_err(about(&source))?;
        } else {
            return fail(format!("symlinks and special files are not allowed in extensions: {}", source.display()));
        }
    }
    Ok(())
}

/// A value in a .desktop file stays on its own line.
fn one_line(value: &str) -> String {
    value.chars().filter(|c| !c.is_control()).collect()
}

fn confirmed() -> bool {
    print!("install? [y/N] ");
    let _ = std::io::stdout().flush();
    let mut answer = String::new();
    std::io::stdin().read_line(&mut answer).is_ok() && answer.trim().eq_ignore_ascii_case("y")
}

fn desktop_entry(id: &str) -> PathBuf {
    util::data_home().join("applications").join(format!("dmon-ext-{id}.desktop"))
}

fn install(source: &str, yes: bool) -> Outcome {
    let from = absolute(source);
    if !from.exists() {
        return fail(format!("{source} does not exist"));
    }
    let folder = private_folder()?;
    let root = folder.path().join("x");
    if from.is_dir() {
        copy_tree(&from, &root, &["dist", ".git", "target"])?;
    } else {
        unpack(&from, &root)?;
        verify_checksums(&root)?;
    }
    let m = load(&root)?;
    let errors = validate(&root, &m);
    if !report(&errors, true) {
        return Err(Failure(3, "not installing an invalid extension".into()));
    }
    let (id, kind) = (text(&m, "id"), text(&m, "type"));
    let author = m.get("author").and_then(Value::as_str).unwrap_or("unknown");
    out::line(format!("{} {} ({id}, {kind}) by {author}", one_line(text(&m, "name")), text(&m, "version")));
    if kind != "theme" {
        out::line("  runs as your user with your files and network access (not sandboxed)");
    }
    let permissions: Vec<&str> = m["permissions"].as_array().into_iter().flatten().filter_map(Value::as_str).collect();
    out::line(format!("  Dmon Core permissions: {}", if permissions.is_empty() { "none".into() } else { permissions.join(", ") }));
    if !yes && !confirmed() {
        out::line("cancelled");
        return Ok(1);
    }
    if kind == "theme" {
        let file = root.join(text(&m, "theme"));
        let theme = read_json(&file).map_err(|why| Failure(1, why))?;
        let destination = themes_dir().join(format!("{}.json", text(&theme, "id")));
        fs::create_dir_all(themes_dir()).map_err(about(&destination))?;
        fs::copy(&file, &destination).map_err(about(&destination))?;
        let theme = text(&theme, "id");
        out::line(format!("installed theme {theme} -> {}\napply with: dmon theme set {theme}", destination.display()));
        return Ok(0);
    }
    let destination = extensions_dir().join(id);
    if destination.exists() {
        fs::remove_dir_all(&destination).map_err(about(&destination))?;
    }
    copy_tree(&root, &destination, &[])?;
    if kind == "app" {
        let desktop = &m["desktop"];
        let or = |key: &str, other: &str| one_line(desktop.get(key).and_then(Value::as_str).unwrap_or(other));
        let entry = format!(
            "[Desktop Entry]\nType=Application\nName={}\nExec={}\nIcon={}\nCategories={}\nX-Dmon-Extension={id}\n",
            or("name", id), destination.join(text(&m, "entry")).display(), or("icon", "dmon"), or("categories", "Utility;"));
        let target = desktop_entry(id);
        fs::create_dir_all(target.parent().unwrap_or(&destination)).map_err(about(&target))?;
        fs::write(&target, entry).map_err(about(&target))?;
    }
    out::line(format!("installed {id} -> {}", destination.display()));
    if kind == "service" {
        out::line(format!("start with: dmon ipc call extensions.start '{{\"id\": \"{id}\"}}'"));
    }
    if kind == "widget" {
        out::line(format!("add it to the panel: dmon sdk panel-snippet {id}"));
    }
    Ok(0)
}

/// Installed extensions: their folder and manifest.
fn installed() -> Vec<(PathBuf, Value)> {
    let mut folders: Vec<PathBuf> = fs::read_dir(extensions_dir()).into_iter().flatten().flatten().map(|e| e.path()).collect();
    folders.sort();
    folders.into_iter().filter_map(|f| read_json(&f.join(MANIFEST)).ok().map(|m| (f, m))).collect()
}

fn list() -> Outcome {
    let rows = installed();
    for (_, m) in &rows {
        out::line(format!("  {:<36} {:<9} {:<8} {}", text(m, "id"), text(m, "version"), text(m, "type"), text(m, "name")));
    }
    let mut themes: Vec<PathBuf> = fs::read_dir(themes_dir()).into_iter().flatten().flatten().map(|e| e.path()).collect();
    themes.sort();
    for theme in themes.iter().filter(|t| t.extension().is_some_and(|e| e == "json")) {
        let name = theme.file_stem().unwrap_or_default().to_string_lossy();
        out::line(format!("  {name:<36} {:<9} theme    {}", "", theme.display()));
    }
    if rows.is_empty() && themes.is_empty() {
        out::line("  no extensions installed");
    }
    Ok(0)
}

fn uninstall(id: &str) -> Outcome {
    let destination = extensions_dir().join(id);
    if !ID.is_match(id) || !destination.is_dir() {
        return fail(format!("{id} is not installed"));
    }
    fs::remove_dir_all(&destination).map_err(about(&destination))?;
    let _ = fs::remove_file(desktop_entry(id));
    out::line(format!("removed {id}"));
    Ok(0)
}

fn panel_snippet(id: &str) -> Outcome {
    let found = installed().into_iter().find(|(_, m)| text(m, "id") == id);
    let Some((folder, m)) = found.filter(|(_, m)| text(m, "type") == "widget") else {
        return fail(format!("{id} is not an installed widget"));
    };
    let mut module = json!({"exec": folder.join(text(&m, "entry")).display().to_string(), "return-type": "json"});
    let interval = &m["panel"]["interval"];
    if interval != "continuous" {
        module["interval"] = interval.clone();
    }
    let short = id.rsplit('.').next().unwrap_or(id);
    out::line(format!("Add \"custom/{short}\" to a modules list in ~/.config/sway/waybar/config, and:\n"));
    out::line(format!("\"custom/{short}\": {}", out::pretty(&module)));
    Ok(0)
}

// ---- command line

#[derive(Parser)]
#[command(name = "dmon sdk", bin_name = "dmon sdk", version = "1.0.0 (Core API 1)", disable_help_subcommand = true,
          about = "dmon sdk - build widgets, themes, services and apps for Dmon.", after_help = EXAMPLES)]
struct Cli {
    #[command(subcommand)]
    command: Option<Sdk>,
}

#[derive(Subcommand)]
enum Sdk {
    /// start a project in a directory
    Init {
        dir: Option<String>,
        #[arg(long = "type", value_parser = TYPES, default_value = "widget")]
        kind: String,
        #[arg(long)]
        name: Option<String>,
        #[arg(long)]
        id: Option<String>,
        #[arg(long)]
        author: Option<String>,
    },
    /// scaffold a new project
    New {
        /// an "extension" is a background service
        #[arg(value_parser = ["theme", "widget", "service", "app", "extension"])]
        kind: String,
        name: String,
        #[arg(long)]
        dir: Option<String>,
        #[arg(long)]
        id: Option<String>,
        #[arg(long)]
        author: Option<String>,
    },
    /// check a project: manifest, files, theme contrast
    Validate { dir: Option<String> },
    /// build dist/<id>-<version>.dmonext
    Build { dir: Option<String> },
    /// write dist/pkg/PKGBUILD for a pacman package
    Package { dir: Option<String> },
    /// validate, then run the project's tests against a private Dmon Core
    Test { dir: Option<String> },
    /// preview a theme or run a widget
    Preview {
        dir: Option<String>,
        #[arg(long, default_value_t = 4.0)]
        seconds: f64,
    },
    /// install for this user (asks for consent)
    Install {
        source: String,
        #[arg(short, long)]
        yes: bool,
    },
    /// installed extensions
    List,
    /// remove an installed extension
    Uninstall { id: String },
    /// Waybar module for a widget
    PanelSnippet { id: String },
}

fn dispatch(command: Sdk) -> Outcome {
    match command {
        Sdk::Init { dir, kind, name, id, author } => {
            let dir = dir.unwrap_or_else(|| ".".into());
            let path = absolute(&dir);
            if path.join(MANIFEST).exists() {
                return fail(format!("{} already has a {MANIFEST}", path.display()));
            }
            let name = name.unwrap_or_else(|| path.file_name().unwrap_or_default().to_string_lossy().into_owned());
            create(&Project { kind: &kind, name: &name, dir: Some(&dir), id: id.as_deref(), author: author.as_deref() })
        }
        Sdk::New { kind, name, dir, id, author } => {
            let kind = if kind == "extension" { "service" } else { &kind };
            create(&Project { kind, name: &name, dir: dir.as_deref(), id: id.as_deref(), author: author.as_deref() })
        }
        Sdk::Validate { dir } => {
            let (root, m) = project(dir.as_deref())?;
            let or = |key: &str| m.get(key).and_then(Value::as_str).unwrap_or("?");
            out::line(format!("{} {} ({})", or("id"), or("version"), or("type")));
            Ok(if report(&validate(&root, &m), false) { 0 } else { 3 })
        }
        Sdk::Build { dir } => build(dir.as_deref()),
        Sdk::Package { dir } => package(dir.as_deref()),
        Sdk::Test { dir } => test(dir.as_deref()),
        Sdk::Preview { dir, seconds } => preview(dir.as_deref(), seconds),
        Sdk::Install { source, yes } => install(&source, yes),
        Sdk::List => list(),
        Sdk::Uninstall { id } => uninstall(&id),
        Sdk::PanelSnippet { id } => panel_snippet(&id),
    }
}

/// Run `dmon sdk <args>` and return the exit code.
pub fn main(args: &[OsString]) -> i32 {
    let cli = Cli::parse_from(std::iter::once(OsString::from("dmon sdk")).chain(args.iter().cloned()));
    let Some(command) = cli.command else {
        let _ = Cli::command().print_help();
        return 0;
    };
    dispatch(command).unwrap_or_else(|Failure(code, why)| {
        eprintln!("dmon sdk: {why}");
        code
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn manifests_are_checked() {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("w.sh"), "").unwrap();
        let good = json!({"manifest_version": 1, "id": "org.example.w", "name": "W", "version": "1.0.0", "type": "widget", "api": ">=1.0",
                          "license": "MIT", "entry": "w.sh", "panel": {"interval": 5}, "permissions": ["notify"]});
        assert_eq!(validate(dir.path(), &good), Vec::<String>::new());
        for (key, value, problem) in [("id", json!("W"), "reverse-DNS"), ("version", json!("1"), "semantic"), ("api", json!("2"), "Core API 1"),
                                      ("permissions", json!(["root"]), "permissions must be"), ("extra", json!(1), "unknown field 'extra'"),
                                      ("entry", json!("../w.sh"), "inside the project"), ("entry", json!("/bin/sh"), "inside the project"),
                                      ("entry", json!("no.py"), "does not exist"), ("panel", json!({"interval": 0}), "interval")] {
            let mut bad = good.clone();
            bad[key] = value;
            assert!(validate(dir.path(), &bad).iter().any(|e| e.contains(problem)), "{key}: {problem}");
        }
        std::os::unix::fs::symlink("/etc/passwd", dir.path().join("link")).unwrap();
        assert!(validate(dir.path(), &good).iter().any(|e| e.contains("symlinks are not allowed")));
    }

    #[test]
    fn themes_need_contrast() {
        assert!((contrast("#000000", "#FFFFFF") - 21.0).abs() < 0.01);
        let colors: Map<String, Value> = THEME_KEYS.iter().map(|k| (k.to_string(), json!("#808080"))).collect();
        let errors = validate_theme(&json!({"id": "grey", "name": "Grey", "mode": "dim", "colors": colors, "wallpaper": ["#000000"]}));
        assert!(errors.iter().any(|e| e == "mode must be dark or light"));
        assert!(errors.iter().any(|e| e.starts_with("contrast fg on bg0 is 1.00:1")));
        assert!(errors.iter().any(|e| e.starts_with("wallpaper")));
    }

    #[test]
    fn archives_cannot_write_outside() {
        let dir = tempfile::tempdir().unwrap();
        for (name, kind) in [("../out", tar::EntryType::Regular), ("/abs", tar::EntryType::Regular), ("link", tar::EntryType::Symlink)] {
            let archive = dir.path().join("bad.dmonext");
            let gzip = flate2::write::GzEncoder::new(File::create(&archive).unwrap(), flate2::Compression::fast());
            let mut tar = tar::Builder::new(gzip);
            let mut header = tar::Header::new_gnu();
            header.set_entry_type(kind);
            header.set_size(0);
            header.set_mode(0o644);
            // written into the header directly: the builder refuses such names itself
            header.as_old_mut().name[..name.len()].copy_from_slice(name.as_bytes());
            header.set_cksum();
            tar.append(&header, std::io::empty()).unwrap();
            tar.into_inner().unwrap().finish().unwrap();
            let into = dir.path().join("in");
            assert!(unpack(&archive, &into).is_err_and(|f| f.1.contains("unsafe archive member")), "{name}");
            assert!(!dir.path().join("out").exists());
        }
    }
}
