//! Where Dmon keeps things, and ~/.config/dmon/config.toml.
use crate::out::{fail, quoted};
use crate::{theme, util};
use std::path::{Path, PathBuf};
use std::sync::LazyLock;
use toml::{Table, Value};

pub const VERSION: &str = env!("CARGO_PKG_VERSION");
pub const SYSTEM_DATA: &str = "/usr/share/dmon"; // dmon-core package

pub fn conf_dir() -> PathBuf {
    util::config_home().join("dmon")
}

pub fn conf_file() -> PathBuf {
    conf_dir().join("config.toml")
}

pub fn theme_out() -> PathBuf {
    conf_dir().join("theme")
}

pub fn state_dir() -> PathBuf {
    util::env_path("XDG_STATE_HOME").unwrap_or_else(|| util::home().join(".local/state")).join("dmon")
}

/// The repository this program was built in, if it still runs from there.
pub fn repo() -> Option<PathBuf> {
    let exe = std::env::current_exe().ok()?;
    let is_repo = |d: &&Path| d.join("branding/themes").is_dir() && d.join("install-dmon.sh").is_file();
    exe.ancestors().skip(1).find(is_repo).map(Path::to_path_buf)
}

/// Installed data: $DMON_DATA, the repository, ~/.local/share/dmon or /usr/share/dmon.
pub fn data() -> &'static Path {
    static DATA: LazyLock<PathBuf> = LazyLock::new(|| {
        if let Some(dir) = util::env_path("DMON_DATA").or_else(repo) {
            return dir;
        }
        // a per-user install (./install-dmon.sh) wins over the package
        let user = util::data_home().join("dmon");
        if user.join("branding/themes").is_dir() || !Path::new(SYSTEM_DATA).is_dir() {
            return user;
        }
        SYSTEM_DATA.into()
    });
    &DATA
}

/// Milliseconds of swayfx window animation for each motion level.
pub const MOTION: [(&str, u32); 3] = [("full", 220), ("reduced", 0), ("off", 0)];

pub fn defaults() -> Table {
    let theme = if Path::new("/etc/dmon/defaults.toml").exists() { "cyberpunk" } else { "void" };
    toml::from_str(&format!(
        "[appearance]\ntheme = \"{theme}\"\nmotion = \"full\"\n[panel]\nlogo = true\n\
         [lock]\nautolock = true\n[sound]\nscreenshot = true\n"
    ))
    .expect("valid defaults")
}

/// Lay the tables of `over` on top of `base`, key by key.
pub fn merge(base: &mut Table, over: &Table) {
    for (section, values) in over {
        let Value::Table(values) = values else { continue };
        let slot = base.entry(section.clone()).or_insert_with(|| Value::Table(Table::new()));
        if let Value::Table(slot) = slot {
            slot.extend(values.clone());
        }
    }
}

pub fn load() -> Table {
    let mut cfg = defaults();
    let file = conf_file();
    if file.exists() {
        let text = std::fs::read_to_string(&file).unwrap_or_else(|e| fail(format!("{}: {e}", file.display()), 1));
        match toml::from_str::<Table>(&text) {
            Ok(user) => merge(&mut cfg, &user),
            Err(e) => {
                let why = e.message().lines().next().unwrap_or("").to_string();
                let row = e.span().map_or(1, |s| text[..s.start.min(text.len())].matches('\n').count() + 1);
                let file = file.display();
                fail(format!("{file}: invalid TOML ({why}, line {row}); fix it or run `dmon config reset`"), 1)
            }
        }
    }
    cfg
}

pub fn get<'a>(cfg: &'a Table, section: &str, key: &str) -> Option<&'a Value> {
    cfg.get(section)?.get(key)
}

pub fn set(cfg: &mut Table, section: &str, key: &str, value: Value) {
    let slot = cfg.entry(section.to_string()).or_insert_with(|| Value::Table(Table::new()));
    if let Value::Table(slot) = slot {
        slot.insert(key.into(), value);
    }
}

pub fn text<'a>(cfg: &'a Table, section: &str, key: &str) -> &'a str {
    get(cfg, section, key).and_then(Value::as_str).unwrap_or("")
}

pub fn flag(cfg: &Table, section: &str, key: &str) -> bool {
    get(cfg, section, key).and_then(Value::as_bool).unwrap_or(false)
}

pub fn shown(value: &Value) -> String {
    match value {
        // always "quoted", so the file looks the same whatever the text is
        Value::String(s) => serde_json::to_string(s).unwrap_or_default(),
        other => other.to_string(),
    }
}

/// Hold this from `load` to `save`: two programs changing different settings at
/// once would otherwise undo each other. Never hold two: the second would wait
/// for the first.
pub fn editing() -> std::fs::File {
    crate::util::lock_within(&conf_dir().join("config.lock"), std::time::Duration::from_secs(5))
        .unwrap_or_else(|| fail("another program is still changing the settings; try again", 1))
}

pub fn save(cfg: &Table) {
    let mut text = String::from(
        "# Dmon Desktop configuration. Edit freely, or use `dmon config set`.\n# Schema: docs/configuration.md\n",
    );
    for (section, values) in cfg {
        let Value::Table(values) = values else { continue };
        text += &format!("\n[{section}]\n");
        for (key, value) in values {
            text += &format!("{key} = {}\n", shown(value));
        }
    }
    if let Err(e) = crate::out::write_changed(&conf_file(), &text) {
        fail(format!("{}: {e}", conf_file().display()), 1);
    }
}

pub fn problems(cfg: &Table) -> Vec<String> {
    let mut found = Vec::new();
    let name = text(cfg, "appearance", "theme");
    if !theme::ids().iter().any(|id| id == name) {
        let given = get(cfg, "appearance", "theme").and_then(Value::as_str).map_or("None".into(), quoted);
        found.push(format!("appearance.theme = {given} is not an installed theme"));
    }
    if !MOTION.iter().any(|(level, _)| *level == text(cfg, "appearance", "motion")) {
        found.push("appearance.motion must be one of full, reduced, off".into());
    }
    for (section, key) in [("panel", "logo"), ("lock", "autolock"), ("sound", "screenshot")] {
        if !matches!(get(cfg, section, key), Some(Value::Boolean(_))) {
            found.push(format!("{section}.{key} must be true or false"));
        }
    }
    found
}

pub fn to_json(cfg: &Table) -> serde_json::Value {
    serde_json::to_value(cfg).unwrap_or_default()
}
