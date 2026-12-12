//! dmon-seed: give a user the Dmon Desktop defaults without clobbering theirs.
//!
//! Package-owned defaults live in /usr/share/dmon/desktop (MANIFEST.json lists
//! every file). This copies them into $XDG_CONFIG_HOME:
//!
//!   * a file the user does not have is created;
//!   * a file the user never edited (it matches what was last written, recorded in
//!     ~/.local/state/dmon/desktop-seed.json) is updated with the package;
//!   * any other file is left alone, and the new default is saved under
//!     ~/.local/state/dmon/pending/ for review.
//!
//! Runs as the user, never as root, and never during package installation.
use crate::out::{have, line, pretty, stamp};
use crate::{account, conf, util};
use clap::Parser;
use serde_json::{Map, Value, json};
use std::fs;
use std::io::{self, IsTerminal, Write};
use std::os::unix::fs::{PermissionsExt, symlink};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

const SCHEMA: u32 = 1;
const THUNAR: &str = "applications/thunar.desktop";

/// Give a user the Dmon Desktop defaults without clobbering theirs.
#[derive(Parser)]
#[command(name = "dmon-seed")]
struct Options {
    #[arg(short = 'n', long)]
    dry_run: bool,
    #[arg(short, long)]
    quiet: bool,
    /// show what a seed would do
    #[arg(long)]
    status: bool,
    #[arg(long)]
    json: bool,
    /// back up Dmon-managed files and reseed defaults
    #[arg(long)]
    reset: bool,
    #[arg(short, long)]
    yes: bool,
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum Action {
    Create,
    Update,
    Keep,
    Same,
}

struct Item {
    key: String,
    target: PathBuf,
    data: Vec<u8>,
    mode: u32,
    action: Action,
}

impl Item {
    /// Where this file goes below a backup or the pending folder.
    fn place(&self) -> String {
        self.key.replace("data:", "data/")
    }
}

fn sha(data: &[u8]) -> String {
    let mut sum = glib::Checksum::new(glib::ChecksumType::Sha256).expect("glib always has SHA-256");
    sum.update(data);
    sum.string().unwrap_or_default()
}

fn replace(data: Vec<u8>, token: &str, with: &str) -> Vec<u8> {
    let Some(first) = token.as_bytes().first() else { return data };
    let mut out = Vec::with_capacity(data.len());
    let mut rest = data.as_slice();
    while let Some(at) = rest.iter().position(|b| b == first) {
        out.extend_from_slice(&rest[..at]);
        rest = &rest[at..];
        if let Some(after) = rest.strip_prefix(token.as_bytes()) {
            out.extend_from_slice(with.as_bytes());
            rest = after;
        } else {
            out.push(*first);
            rest = &rest[1..];
        }
    }
    out.extend_from_slice(rest);
    out
}

fn plan(desktop: &Path, manifest: &Value, seeded: &Map<String, Value>) -> Result<Vec<Item>, String> {
    let token = manifest["home_token"].as_str().unwrap_or("");
    let mut files: Vec<(String, PathBuf, PathBuf)> = Vec::new();
    for name in manifest["files"].as_object().into_iter().flatten().map(|f| f.0) {
        files.push((name.clone(), desktop.join("config").join(name), util::config_home().join(name)));
    }
    if desktop.join("data").join(THUNAR).is_file() {
        files.push((format!("data:{THUNAR}"), desktop.join("data").join(THUNAR), util::data_home().join(THUNAR)));
    }
    let mut items = Vec::new();
    for (key, source, target) in files {
        let read = || Ok::<_, io::Error>((fs::read(&source)?, source.metadata()?.permissions().mode()));
        let (data, mode) = read().map_err(|e| format!("{}: {e}", source.display()))?;
        let data = replace(data, token, &util::home().to_string_lossy());
        let action = if target.symlink_metadata().is_err() {
            Action::Create
        } else {
            match fs::read(&target).map(|d| sha(&d)) {
                Ok(current) if current == sha(&data) => Action::Same,
                // never edited: safe to refresh
                Ok(current) if seeded.get(&key).is_some_and(|known| *known == current) => Action::Update,
                _ => Action::Keep,
            }
        };
        items.push(Item { key, target, data, mode: if mode & 0o111 != 0 { 0o755 } else { 0o644 }, action });
    }
    Ok(items)
}

fn create_parent(path: &Path) -> io::Result<()> {
    path.parent().map_or(Ok(()), fs::create_dir_all)
}

/// Returns how many new defaults wait for review.
fn apply(items: &[Item], seeded: &mut Map<String, Value>) -> Result<usize, String> {
    let mut pending = 0;
    for item in items {
        let failed = |e: io::Error| format!("{}: {e}", item.target.display());
        match item.action {
            Action::Create | Action::Update => {
                create_parent(&item.target).map_err(failed)?;
                let name = item.target.file_name().unwrap_or_default().to_string_lossy();
                let new = item.target.with_file_name(format!(".{name}.dmon-seed"));
                fs::write(&new, &item.data)
                    .and_then(|()| fs::set_permissions(&new, fs::Permissions::from_mode(item.mode)))
                    .and_then(|()| fs::rename(&new, &item.target))
                    .map_err(failed)?;
            }
            Action::Same => {}
            Action::Keep => {
                let waiting = conf::state_dir().join("pending").join(item.place());
                if !fs::read(&waiting).is_ok_and(|d| d == item.data) {
                    create_parent(&waiting).and_then(|()| fs::write(&waiting, &item.data)).map_err(failed)?;
                    pending += 1;
                }
                continue;
            }
        }
        seeded.insert(item.key.clone(), sha(&item.data).into());
    }
    Ok(pending)
}

fn move_file(from: &Path, to: &Path) -> io::Result<()> {
    create_parent(to)?;
    fs::rename(from, to).or_else(|_| {
        // another file system
        fs::copy(from, to)?;
        fs::remove_file(from)
    })
}

/// False when the user did not agree.
fn reset(items: &[Item], yes: bool) -> Result<bool, String> {
    let present: Vec<&Item> = items.iter().filter(|i| i.target.exists()).collect();
    if !yes {
        line(format!("This moves {} Dmon-managed files to a backup and restores the defaults.", present.len()));
        let mut answer = String::new();
        if io::stdin().is_terminal() {
            print!("Continue? [y/N] ");
            let _ = io::stdout().flush();
            let _ = io::stdin().read_line(&mut answer);
        }
        if !answer.trim().eq_ignore_ascii_case("y") {
            line("cancelled");
            return Ok(false);
        }
    }
    let backup = conf::state_dir().join("backups").join(format!("reset-{}", stamp()));
    for item in present {
        move_file(&item.target, &backup.join(item.place())).map_err(|e| format!("{}: {e}", item.target.display()))?;
    }
    line(format!("backup: {}", backup.display()));
    Ok(true)
}

/// Programs look for Dmon's data in ~/.local/share/dmon, where a per-user
/// install puts it. For a package install its entries link to the system's
/// folder; an existing per-user install is left alone.
fn link_data() -> io::Result<&'static str> {
    let system = util::env_path("DMON_SYSTEM_DATA").unwrap_or_else(|| "/usr/share/dmon".into());
    let user = util::data_home().join("dmon");
    if !system.is_dir() {
        return Ok("no-system-data");
    }
    let marker = user.join(".dmon-system-links");
    if user.exists() && !marker.exists() {
        return Ok("user-install");
    }
    fs::create_dir_all(&user)?;
    for entry in fs::read_dir(&system)? {
        let entry = entry?;
        let link = user.join(entry.file_name());
        let is_link = link.symlink_metadata().map(|m| m.is_symlink());
        if entry.file_name() == "desktop" || entry.file_name() == "sway.d" || is_link.as_ref().is_ok_and(|l| !l) {
            continue;
        }
        if is_link.is_ok() {
            if fs::read_link(&link)? == entry.path() {
                continue;
            }
            fs::remove_file(&link)?;
        }
        symlink(entry.path(), &link)?;
    }
    fs::write(&marker, "managed by dmon-seed: symlinks into /usr/share/dmon\n")?;
    Ok("linked")
}

fn seed(options: &Options) -> Result<i32, String> {
    let desktop = util::env_path("DMON_DESKTOP_DIR").unwrap_or_else(|| "/usr/share/dmon/desktop".into());
    let manifest = fs::read_to_string(desktop.join("MANIFEST.json")).map_err(|e| e.to_string());
    let manifest: Value = manifest
        .and_then(|t| serde_json::from_str(&t).map_err(|e| e.to_string()))
        .map_err(|e| format!("no Dmon desktop defaults ({e}); is dmon-shell installed?"))?;
    let record = conf::state_dir().join("desktop-seed.json");
    let earlier: Value = fs::read_to_string(&record).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default();
    let mut seeded = earlier["files"].as_object().cloned().unwrap_or_default();
    let mut items = plan(&desktop, &manifest, &seeded)?;
    if options.reset && !(options.dry_run || options.status) {
        if !reset(&items, options.yes)? {
            return Ok(1);
        }
        seeded.clear();
        items = plan(&desktop, &manifest, &seeded)?;
    }
    if options.status || options.dry_run {
        let of = |action| items.iter().filter(|i| i.action == action).map(|i| i.target.to_string_lossy()).collect::<Vec<_>>();
        let summary = [("create", of(Action::Create)), ("update", of(Action::Update)), ("keep", of(Action::Keep))];
        if options.json {
            let mut all = json!({"schema": SCHEMA});
            for (name, paths) in summary {
                all[name] = json!(paths);
            }
            line(pretty(&all));
        } else {
            for (name, paths) in summary {
                line(format!("{name:>6}: {}", paths.len()));
                for path in paths.iter().take(50) {
                    line(format!("        {path}"));
                }
            }
        }
        return Ok(0);
    }
    let pending = apply(&items, &mut seeded)?;
    let linked = link_data().map_err(|e| format!("linking the shared data: {e}"))?;
    seeded.sort_keys();
    let now = account::format(&account::now(), "%Y-%m-%dT%H:%M:%S");
    let new = json!({"files": seeded, "package_schema": manifest["schema"], "schema": SCHEMA, "seeded": now});
    create_parent(&record)
        .and_then(|()| util::write_atomic(&record, format!("{new:#}\n").as_bytes()))
        .map_err(|e| format!("{}: {e}", record.display()))?;

    let count = |action| items.iter().filter(|i| i.action == action).count();
    let [create, update, keep, same] = [Action::Create, Action::Update, Action::Keep, Action::Same].map(count);
    // Render the theme once, so the generated includes exist before sway starts.
    if (create > 0 || !conf::theme_out().join("tokens.json").exists()) && have("dmon") {
        let _ = Command::new("dmon").arg("init").stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).status();
    }
    let waiting = conf::state_dir().join("pending");
    let summary = format!("dmon-seed: {create} created, {update} updated, {keep} kept (yours; new defaults in {}), {same} unchanged", waiting.display());
    if options.json {
        line(json!({"create": create, "update": update, "keep": keep, "same": same, "pending": pending, "data": linked}));
    } else if !options.quiet {
        line(summary);
    } else if pending > 0 {
        eprintln!("{summary}");
    }
    Ok(0)
}

pub fn main() -> i32 {
    let options = Options::parse();
    if util::uid() == 0 && util::env_path("DMON_SEED_ALLOW_ROOT").is_none() {
        eprintln!("dmon-seed: run as the desktop user, not root");
        return 2;
    }
    seed(&options).unwrap_or_else(|why| {
        eprintln!("dmon-seed: {why}");
        1
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_home_token_is_replaced_in_any_bytes() {
        let replaced = |data: &[u8]| replace(data.to_vec(), "@H@", "/home/x");
        assert_eq!(replaced(b"a @H@/b @@H@ @H"), b"a /home/x/b @/home/x @H");
        assert_eq!(replaced(b"\xff@H@"), b"\xff/home/x");
        assert_eq!(replace(b"same".to_vec(), "", "x"), b"same");
        assert_eq!(sha(b""), "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855");
    }
}
