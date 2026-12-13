use regex::Regex;
use rusqlite::{Connection, OpenFlags};
use serde::Serialize;
use serde_json::{Map, Value};
use std::collections::{BTreeMap, BTreeSet};
use std::ffi::CString;
use std::fs::{self, File};
use std::io::Read;
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::sync::LazyLock;
use std::time::Duration;

const KEYVALUES_LIMIT: u64 = 4 * 1024 * 1024;
const MANIFEST_LIMIT: u64 = 16 * 1024 * 1024;
static TOKENS: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r#"//[^\n]*|"(?:\\.|[^"\\])*"|[{}]"#).unwrap());
static APP_ID: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^[A-Za-z0-9][A-Za-z0-9_.-]{0,127}$").unwrap());

fn read_limited(path: &Path, limit: u64) -> Option<Vec<u8>> {
    let mut bytes = Vec::new();
    File::open(path)
        .ok()?
        .take(limit + 1)
        .read_to_end(&mut bytes)
        .ok()?;
    (bytes.len() as u64 <= limit).then_some(bytes)
}

fn manifest(path: &Path) -> Option<Value> {
    serde_json::from_slice(&read_limited(path, MANIFEST_LIMIT)?).ok()
}

fn quoted_token(token: &str) -> String {
    let mut chars = token[1..token.len() - 1].chars().peekable();
    let mut value = String::new();
    while let Some(character) = chars.next() {
        if character == '\\' && chars.peek().is_some_and(|next| matches!(next, '"' | '\\')) {
            value.push(chars.next().unwrap());
        } else {
            value.push(character);
        }
    }
    value
}

fn parse_keyvalues(text: &str) -> Option<Value> {
    let text = text.trim_start_matches('\u{feff}');
    let mut stack = vec![(None, Map::new())];
    let mut pending = None;
    let mut end = 0;
    for matched in TOKENS.find_iter(text) {
        if !text[end..matched.start()].trim().is_empty() {
            return None;
        }
        end = matched.end();
        match matched.as_str() {
            token if token.starts_with("//") => {}
            "{" if stack.len() < 24 => stack.push((Some(pending.take()?), Map::new())),
            "}" if stack.len() > 1 && pending.is_none() => {
                let (key, object) = stack.pop()?;
                stack.last_mut()?.1.insert(key?, Value::Object(object));
            }
            "{" | "}" => return None,
            token => {
                let value = quoted_token(token);
                if let Some(key) = pending.take() {
                    stack.last_mut()?.1.insert(key, Value::String(value));
                } else {
                    pending = Some(value.to_lowercase());
                }
            }
        }
    }
    if stack.len() != 1 || pending.is_some() || !text[end..].trim().is_empty() {
        return None;
    }
    Some(Value::Object(stack.pop()?.1))
}

fn keyvalues(path: &Path) -> Option<Value> {
    parse_keyvalues(&String::from_utf8_lossy(&read_limited(
        path,
        KEYVALUES_LIMIT,
    )?))
}

fn entries(path: &Path) -> impl Iterator<Item = PathBuf> {
    fs::read_dir(path)
        .into_iter()
        .flatten()
        .filter_map(Result::ok)
        .map(|entry| entry.path())
}

fn string(value: &Value, key: &str) -> String {
    match value.get(key) {
        Some(Value::String(text)) => text.clone(),
        Some(Value::Number(number)) if number.as_i64() != Some(0) => number.to_string(),
        _ => String::new(),
    }
}

fn integer(value: &Value, key: &str) -> u64 {
    let Some(value) = value.get(key) else {
        return 0;
    };
    value
        .as_u64()
        .or_else(|| value.as_str().and_then(|text| text.trim().parse().ok()))
        .or_else(|| value.as_bool().map(u64::from))
        .or_else(|| value.as_f64().map(|number| number as u64))
        .unwrap_or(0)
}

fn art(root: &Path, appid: &str, names: &[&str]) -> Option<PathBuf> {
    let cache = root.join("appcache/librarycache");
    for name in names {
        for path in [
            cache.join(appid).join(name),
            cache.join(format!("{appid}_{name}")),
        ] {
            if path.is_file() {
                return Some(path);
            }
        }
        let mut nested: Vec<_> = entries(&cache.join(appid))
            .map(|path| path.join(name))
            .collect();
        nested.sort();
        if let Some(path) = nested.into_iter().find(|path| path.is_file()) {
            return Some(path);
        }
    }
    None
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct SteamTitle {
    pub appid: String,
    pub name: String,
    pub installed: bool,
    pub size: u64,
    pub last_played: u64,
    pub downloaded: u64,
    pub to_download: u64,
    pub staged: u64,
    pub to_stage: u64,
    pub patching: bool,
    pub cover: Option<PathBuf>,
    pub banner: Option<PathBuf>,
    pub location: Option<PathBuf>,
}

impl SteamTitle {
    pub fn downloading(&self) -> bool {
        (self.downloaded < self.to_download || self.patching)
            && (self.to_download != 0 || self.to_stage != 0)
    }
}

fn steam_library(root: &Path) -> BTreeSet<PathBuf> {
    let mut libraries = BTreeSet::from([root.to_owned()]);
    let Some(table) = keyvalues(&root.join("steamapps/libraryfolders.vdf")) else {
        return libraries;
    };
    let Some(rows) = table["libraryfolders"].as_object() else {
        return libraries;
    };
    for (key, row) in rows {
        if key.is_empty() || !key.bytes().all(|byte| byte.is_ascii_digit()) {
            continue;
        }
        if let Some(path) = row.as_str().or_else(|| row["path"].as_str()) {
            let path = PathBuf::from(path);
            if path.is_absolute() {
                libraries.insert(path);
            }
        }
    }
    libraries
}

fn steam_manifest(root: &Path, folder: &Path, path: &Path) -> Option<SteamTitle> {
    let appid = path
        .file_name()?
        .to_str()?
        .strip_prefix("appmanifest_")?
        .strip_suffix(".acf")?;
    if appid.is_empty() || appid.len() > 10 || !appid.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    let manifest = keyvalues(path)?;
    let values = &manifest["appstate"];
    if values["appid"].as_str()? != appid {
        return None;
    }
    let name = values["name"].as_str()?.to_owned();
    if name.is_empty() {
        return None;
    }
    let installed = integer(values, "stateflags") & 4 != 0;
    let location = if installed {
        values["installdir"]
            .as_str()
            .filter(|name| {
                Path::new(name)
                    .file_name()
                    .is_some_and(|basename| basename == *name)
            })
            .map(|name| folder.join("common").join(name))
            .filter(|path| path.is_dir())
    } else {
        None
    };
    Some(SteamTitle {
        appid: appid.to_owned(),
        name,
        installed,
        size: integer(values, "sizeondisk"),
        last_played: integer(values, "lastplayed"),
        downloaded: integer(values, "bytesdownloaded"),
        to_download: integer(values, "bytestodownload"),
        staged: integer(values, "bytesstaged"),
        to_stage: integer(values, "bytestostage"),
        patching: folder.join("downloading").join(appid).is_dir(),
        cover: art(
            root,
            appid,
            &[
                "library_600x900.jpg",
                "library_600x900_2x.jpg",
                "header.jpg",
            ],
        ),
        banner: art(
            root,
            appid,
            &["library_hero.jpg", "library_hero.png", "header.jpg"],
        ),
        location,
    })
}

pub fn steam_titles(roots: &[PathBuf]) -> Vec<SteamTitle> {
    let mut titles: BTreeMap<String, SteamTitle> = BTreeMap::new();
    for root in roots {
        for library in steam_library(root) {
            let folder = library.join("steamapps");
            for path in entries(&folder) {
                let Some(title) = steam_manifest(root, &folder, &path) else {
                    continue;
                };
                let keep = titles
                    .get(&title.appid)
                    .is_some_and(|old| (!title.installed || old.installed) && !title.downloading());
                if !keep {
                    titles.insert(title.appid.clone(), title);
                }
            }
        }
    }
    titles.into_values().collect()
}

#[derive(Debug, Default, PartialEq, Serialize)]
pub struct LocalTitle {
    pub key: String,
    pub name: String,
    pub source: &'static str,
    pub location: Option<PathBuf>,
    pub uri: String,
    pub runner: String,
    pub description: String,
    pub cover: Option<PathBuf>,
    pub version: String,
    pub size: u64,
    pub executable: Option<PathBuf>,
}

fn directory(value: &Value) -> Option<PathBuf> {
    let path = PathBuf::from(value.as_str()?);
    (path.is_absolute() && path.is_dir()).then_some(path)
}

fn heroic_uri(runner: &str, appid: &str) -> String {
    // Both fields are slug identifiers and contain only URI-safe characters.
    format!("heroic://launch?appName={appid}&runner={runner}")
}

fn legendary_titles(config: &Path, via_heroic: bool) -> Vec<LocalTitle> {
    let Some(Value::Object(entries)) = manifest(&config.join("installed.json")) else {
        return Vec::new();
    };
    entries
        .into_iter()
        .filter_map(|(appid, row)| {
            let dlc = !matches!(
                row.get("is_dlc"),
                None | Some(Value::Null | Value::Bool(false))
            ) && row["is_dlc"].as_i64() != Some(0)
                && row["is_dlc"].as_str() != Some("");
            if !APP_ID.is_match(&appid) || dlc {
                return None;
            }
            let name = row["title"].as_str()?.trim();
            let location = directory(&row["install_path"])?;
            if name.is_empty() {
                return None;
            }
            Some(LocalTitle {
                key: format!("epic:{appid}"),
                name: name.to_owned(),
                source: "Epic Games",
                location: Some(location),
                uri: if via_heroic {
                    heroic_uri("legendary", &appid)
                } else {
                    String::new()
                },
                runner: if via_heroic { "Heroic" } else { "Legendary" }.to_owned(),
                version: string(&row, "version"),
                size: integer(&row, "install_size"),
                ..LocalTitle::default()
            })
        })
        .collect()
}

fn gog_titles(config: &Path) -> Vec<LocalTitle> {
    let Some(data) = manifest(&config.join("gog_store/installed.json")) else {
        return Vec::new();
    };
    let Some(installed) = data["installed"].as_array() else {
        return Vec::new();
    };
    let cache = manifest(&config.join("store_cache/gog_library.json")).unwrap_or(Value::Null);
    let cached: BTreeMap<_, _> = cache["games"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|entry| entry["app_name"].as_str().map(|key| (key, entry)))
        .collect();
    installed
        .iter()
        .filter_map(|entry| {
            let appid = entry["appName"].as_str()?;
            if !APP_ID.is_match(appid) {
                return None;
            }
            let path = entry["install_path"]
                .as_str()
                .filter(|path| !path.is_empty())
                .map(|_| &entry["install_path"])
                .unwrap_or(&entry["instapp_path"]);
            let location = directory(path)?;
            if location.join(".gogdl-resume").exists() {
                return None;
            }
            let details = cached.get(appid).copied().unwrap_or(&Value::Null);
            let name = details["title"]
                .as_str()
                .filter(|name| !name.is_empty())
                .or_else(|| entry["title"].as_str().filter(|name| !name.is_empty()))
                .or_else(|| location.file_name().and_then(|name| name.to_str()))?
                .trim();
            if name.is_empty() {
                return None;
            }
            Some(LocalTitle {
                key: format!("gog:{appid}"),
                name: name.to_owned(),
                source: "GOG",
                location: Some(location.clone()),
                uri: heroic_uri("gog", appid),
                runner: "Heroic".to_owned(),
                description: details["description"]
                    .as_str()
                    .unwrap_or_default()
                    .to_owned(),
                version: string(entry, "version"),
                size: integer(entry, "install_size_bytes"),
                ..LocalTitle::default()
            })
        })
        .collect()
}

fn lutris_titles(root: &Path, prefix: &str) -> Vec<LocalTitle> {
    let database = root.join("pga.db");
    if !database.is_file() {
        return Vec::new();
    }
    let Ok(connection) = Connection::open_with_flags(database, OpenFlags::SQLITE_OPEN_READ_ONLY)
    else {
        return Vec::new();
    };
    let _ = connection.busy_timeout(Duration::from_millis(200));
    let Ok(mut query) = connection
        .prepare("SELECT id, name, slug, runner, directory FROM games WHERE installed = 1")
    else {
        return Vec::new();
    };
    let Ok(rows) = query.query_map([], |row| {
        Ok((
            row.get::<_, i64>(0)?,
            row.get::<_, String>(1)?,
            row.get::<_, Option<String>>(2).unwrap_or(None),
            row.get::<_, Option<String>>(3).unwrap_or(None),
            row.get::<_, Option<String>>(4).unwrap_or(None),
        ))
    }) else {
        return Vec::new();
    };
    rows.filter_map(Result::ok)
        .filter_map(|(id, name, slug, runner, dir)| {
            if id <= 0 || name.trim().is_empty() {
                return None;
            }
            let location = match dir.filter(|path| !path.is_empty()) {
                Some(dir) => Some(directory(&Value::String(dir))?),
                None => None,
            };
            let cover = slug
                .filter(|slug| APP_ID.is_match(slug))
                .map(|slug| root.join("banners").join(format!("{slug}.jpg")))
                .filter(|path| path.is_file());
            Some(LocalTitle {
                key: format!("{prefix}:{id}"),
                name: name.trim().to_owned(),
                source: "Lutris",
                uri: format!("lutris:rungameid/{id}"),
                runner: runner.unwrap_or_default(),
                location,
                cover,
                ..LocalTitle::default()
            })
        })
        .collect()
}

fn portable_title(path: PathBuf) -> Option<LocalTitle> {
    if !path.extension()?.to_str()?.eq_ignore_ascii_case("appimage") || !path.is_file() {
        return None;
    }
    let native_path = CString::new(path.as_os_str().as_bytes()).ok()?;
    // The CString is valid for the duration of this read-only access check.
    if unsafe { libc::access(native_path.as_ptr(), libc::X_OK) } != 0 {
        return None;
    }
    let mut file = File::open(&path).ok()?;
    let mut header = [0; 11];
    file.read_exact(&mut header).ok()?;
    if &header[..4] != b"\x7fELF" || !matches!(&header[8..], b"AI\x01" | b"AI\x02") {
        return None;
    }
    Some(LocalTitle {
        key: format!("appimage:{}", path.to_str()?),
        name: path.file_stem()?.to_str()?.to_owned(),
        source: "Portable",
        location: path.parent().map(Path::to_path_buf),
        runner: "AppImage".to_owned(),
        size: file.metadata().ok()?.len(),
        executable: Some(path),
        ..LocalTitle::default()
    })
}

pub fn installed_titles(
    home: &Path,
    config: &Path,
    data: &Path,
    legendary: &Path,
) -> BTreeMap<String, LocalTitle> {
    let mut games = BTreeMap::new();
    for title in legendary_titles(legendary, false) {
        games.insert(title.key.clone(), title);
    }
    let flatpak = home.join(".var/app");
    let heroic = [
        config.join("heroic"),
        flatpak.join("com.heroicgameslauncher.hgl/config/heroic"),
    ];
    for folder in &heroic {
        for epic in [
            folder.join("legendaryConfig/legendary"),
            folder.with_file_name("legendary"),
        ] {
            if epic != legendary {
                for title in legendary_titles(&epic, true) {
                    games.entry(title.key.clone()).or_insert(title);
                }
            }
        }
    }
    for folder in &heroic {
        for title in gog_titles(folder) {
            games.entry(title.key.clone()).or_insert(title);
        }
    }
    for (folder, prefix) in [
        (data.join("lutris"), "lutris"),
        (
            flatpak.join("net.lutris.Lutris/data/lutris"),
            "lutris-flatpak",
        ),
    ] {
        for title in lutris_titles(&folder, prefix) {
            games.insert(title.key.clone(), title);
        }
    }
    let directory = home.join("Games");
    let children: Vec<_> = entries(&directory).collect();
    for path in children
        .iter()
        .cloned()
        .chain(children.iter().flat_map(|child| entries(child)))
    {
        if let Some(title) = portable_title(path) {
            games.insert(title.key.clone(), title);
        }
    }
    games
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn incomplete_and_malformed_keyvalues_are_rejected() {
        assert!(parse_keyvalues(r#""AppState" { "Name" "A" "#).is_none());
        assert!(parse_keyvalues(r#""AppState" { "Name" "A" x }"#).is_none());
        let parsed = parse_keyvalues(
            r#"// comment
            "AppState" { "Name" "A \"quoted\" \\ path" }"#,
        )
        .unwrap();
        assert_eq!(parsed["appstate"]["name"], r#"A "quoted" \ path"#);
    }
}
