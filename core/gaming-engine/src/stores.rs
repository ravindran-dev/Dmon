use crate::{platform, state};
use regex::Regex;
use reqwest::blocking::{Client, Response};
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};
use std::fs::{self, File, OpenOptions};
use std::io::{Read, Write};
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::LazyLock;
use std::time::Duration;
use url::Url;

pub static EPIC_ID: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^[A-Za-z0-9][A-Za-z0-9_.-]{0,127}$").unwrap());
pub static STEAM_ID: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^[0-9]{1,10}$").unwrap());
pub static FLATPAK_ID: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"^[A-Za-z_][A-Za-z0-9_]*(?:\.[A-Za-z_][A-Za-z0-9_]*)+(?:\.[A-Za-z_][A-Za-z0-9_-]*)$",
    )
    .unwrap()
});
static EPIC_SLUG: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^[A-Za-z0-9][A-Za-z0-9-]{0,159}$").unwrap());
const MAX: u64 = 8 * 1024 * 1024;
pub type Titles = BTreeMap<String, String>;

fn client(seconds: u64) -> Result<Client, String> {
    Client::builder()
        .timeout(Duration::from_secs(seconds))
        .redirect(reqwest::redirect::Policy::none())
        .user_agent("Dmon Gaming Hub")
        .build()
        .map_err(|_| "Could not initialize the store connection.".into())
}
fn limited(reader: impl Read, max: u64) -> Option<Vec<u8>> {
    let mut bytes = Vec::new();
    reader.take(max + 1).read_to_end(&mut bytes).ok()?;
    (bytes.len() as u64 <= max).then_some(bytes)
}
fn decode(response: Response, max: u64) -> Option<Value> {
    if !response.status().is_success() {
        return None;
    }
    serde_json::from_slice(&limited(response, max)?).ok()
}
fn answer(row: &Value, key: &str) -> Option<String> {
    let text = row[key].as_str()?.trim();
    (!text.is_empty()).then(|| text.to_owned())
}
pub fn legendary() -> Option<PathBuf> {
    platform::which("legendary")
}

pub fn epic_owned() -> Result<Titles, String> {
    let exe = legendary().ok_or("Install Legendary to connect Epic Games.")?;
    let out = Command::new("timeout")
        .arg("60")
        .arg(exe)
        .args(["list-games", "--json"])
        .stdin(Stdio::null())
        .output()
        .map_err(|_| "Could not start Legendary.")?;
    if !out.status.success() {
        return Err("Legendary could not read the Epic library. Sign in and try again.".into());
    }
    let rows: Vec<Value> = serde_json::from_slice(&out.stdout)
        .map_err(|_| "Legendary returned an unreadable game list.")?;
    Ok(rows
        .iter()
        .filter_map(|row| {
            let id = row["app_name"].as_str()?;
            if !EPIC_ID.is_match(id) || row["is_dlc"] == true {
                return None;
            }
            Some((id.into(), answer(row, "app_title")?))
        })
        .collect())
}
pub fn steam_file(path: &Path) -> Result<Titles, String> {
    let file = File::open(path).map_err(|_| "Could not read the selected Steam library file.")?;
    let bytes = limited(file, MAX).ok_or("The Steam library file exceeded the supported size.")?;
    let data: Value = serde_json::from_slice(&bytes)
        .map_err(|_| "Choose the JSON you saved from Steam's library page.")?;
    let ids = data["rgOwnedApps"]
        .as_array()
        .ok_or("The selected JSON does not contain a Steam Store library.")?;
    let games: Titles = ids
        .iter()
        .filter_map(|value| {
            let id = value.as_u64()?.to_string();
            (id != "0" && STEAM_ID.is_match(&id)).then(|| (id.clone(), format!("Steam app {id}")))
        })
        .collect();
    if games.is_empty() {
        return Err(
            "Steam returned no owned apps. Check that Firefox is signed into the Steam Store."
                .into(),
        );
    }
    Ok(games)
}
pub fn steam_titles(ids: Vec<String>) -> Titles {
    let Ok(client) = client(4) else {
        return Titles::new();
    };
    let mut result = Titles::new();
    let mut ids = ids.into_iter().filter(|id| STEAM_ID.is_match(id)).take(18);
    loop {
        let batch: Vec<_> = ids.by_ref().take(3).collect();
        if batch.is_empty() {
            break;
        }
        std::thread::scope(|scope| {
            let workers: Vec<_> = batch
                .into_iter()
                .map(|id| {
                    let client = client.clone();
                    scope.spawn(move || {
                        let response = client
                            .get("https://store.steampowered.com/api/appdetails")
                            .query(&[("appids", id.as_str()), ("filters", "basic")])
                            .send()
                            .ok()?;
                        let data = decode(response, 512 * 1024)?;
                        let name = answer(&data[&id]["data"], "name")?;
                        Some((id, name))
                    })
                })
                .collect();
            result.extend(
                workers
                    .into_iter()
                    .filter_map(|thread| thread.join().ok().flatten()),
            );
        });
    }
    result
}
pub fn steam_owned(id: &str, key: &str) -> Result<Titles, String> {
    if id.len() != 17 || !id.bytes().all(|b| b.is_ascii_digit()) {
        return Err("Enter your 17-digit SteamID64.".into());
    }
    if key.len() != 32 || !key.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err("Enter your Steam Web API key.".into());
    }
    let response = client(12)?
        .get("https://api.steampowered.com/IPlayerService/GetOwnedGames/v1/")
        .query(&[
            ("steamid", id),
            ("key", key),
            ("include_appinfo", "1"),
            ("include_played_free_games", "1"),
        ])
        .send()
        .map_err(|_| "Could not reach Steam. Check your connection and try again.")?;
    let status = response.status();
    if !status.is_success() {
        return Err(match status.as_u16() {
            401 | 403 => "Steam rejected the API key or access to this account.".into(),
            _ => format!(
                "Steam returned HTTP {}. Try syncing again later.",
                status.as_u16()
            ),
        });
    }
    let data = decode(response, MAX).ok_or("Steam returned an unreadable library response.")?;
    let library = &data["response"];
    let count = library["game_count"].as_u64().ok_or(
        "Steam withheld this library. Check your SteamID64 and your Game Details privacy setting.",
    )?;
    let mut titles = Titles::new();
    if let Some(rows) = library["games"].as_array() {
        for row in rows {
            if let (Some(id), Some(name)) = (row["appid"].as_u64(), answer(row, "name")) {
                titles.insert(id.to_string(), name);
            }
        }
    }
    if count > 0 && titles.is_empty() {
        return Err("Steam returned an incomplete game list.".into());
    }
    Ok(titles)
}

#[derive(Clone)]
pub struct Offer {
    pub name: String,
    pub namespace: String,
    pub items: BTreeSet<String>,
    pub url: String,
    pub slug: String,
}
impl Offer {
    pub fn matches(&self, name: &str, metadata: &Value) -> bool {
        let slug = name
            .to_ascii_lowercase()
            .split(|c: char| !c.is_ascii_alphanumeric())
            .filter(|s| !s.is_empty())
            .collect::<Vec<_>>()
            .join("-");
        metadata["namespace"].as_str() == Some(self.namespace.as_str())
            && (metadata["id"]
                .as_str()
                .is_some_and(|id| self.items.contains(id))
                || self.name.eq_ignore_ascii_case(name)
                || (!self.slug.is_empty() && self.slug == slug))
    }
}
pub fn epic_search(term: &str) -> Result<Vec<Offer>, String> {
    let query = "query DmonSearch($keywords: String!) { Catalog { searchStore(keywords: $keywords, count: 16, locale: \"en-US\") { elements { title namespace productSlug urlSlug offerType items { id } } } } }";
    let variables =
        json!({"keywords":term.trim().chars().take(120).collect::<String>()}).to_string();
    let failure = "Epic Store search is unavailable. You can still search your library.";
    let data = client(10)?
        .get("https://store.epicgames.com/graphql")
        .query(&[("query", query), ("variables", &variables)])
        .send()
        .ok()
        .and_then(|r| decode(r, 1024 * 1024))
        .ok_or(failure)?;
    parse_offers(&data).ok_or_else(|| failure.to_owned())
}

fn parse_offers(data: &Value) -> Option<Vec<Offer>> {
    let rows = data["data"]["Catalog"]["searchStore"]["elements"]
        .as_array()
        ?;
    let mut seen = BTreeSet::new();
    Some(rows
        .iter()
        .filter_map(|row| {
            let name = answer(row, "title")?;
            let namespace = row["namespace"].as_str()?;
            let kind = row["offerType"].as_str().unwrap_or_default();
            let product = row["productSlug"].as_str().unwrap_or_default();
            if matches!(
                kind,
                "ADD_ON"
                    | "CONSUMABLE"
                    | "DLC"
                    | "EXPERIENCE"
                    | "SUBSCRIPTION"
                    | "VIRTUAL_CURRENCY"
            ) || kind == "OTHERS" && product.is_empty()
            {
                return None;
            }
            if !seen.insert((namespace, name.to_lowercase())) {
                return None;
            }
            let slug = if !product.is_empty() {
                product
            } else {
                row["urlSlug"].as_str().unwrap_or_default()
            };
            let url = if EPIC_SLUG.is_match(slug) {
                format!("https://store.epicgames.com/en-US/p/{slug}")
            } else {
                let mut url = Url::parse("https://store.epicgames.com/en-US/browse").ok()?;
                url.query_pairs_mut().append_pair("q", &name);
                url.into()
            };
            let items = row["items"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|r| answer(r, "id"))
                .collect();
            Some(Offer {
                name,
                namespace: namespace.into(),
                items,
                url,
                slug: if kind == "BASE_GAME" {
                    product.into()
                } else {
                    String::new()
                },
            })
        })
        .collect())
}

pub fn metadata(id: &str) -> Value {
    if !EPIC_ID.is_match(id) {
        return Value::Null;
    }
    let user = platform::config();
    let flatpak = platform::home().join(".var/app/com.heroicgameslauncher.hgl/config");
    for root in [
        platform::legendary_path(),
        user.join("heroic/legendaryConfig/legendary"),
        flatpak.join("heroic/legendaryConfig/legendary"),
        flatpak.join("legendary"),
    ] {
        let data = platform::read_json(root.join("metadata").join(format!("{id}.json")));
        if data["metadata"].is_object() {
            return data["metadata"].clone();
        }
    }
    Value::Null
}
fn trusted_art(url: &Url) -> bool {
    url.scheme() == "https"
        && url.username().is_empty()
        && url.password().is_none()
        && url.port().is_none_or(|port| port == 443)
        && matches!(
            url.host_str(),
            Some(
                "cdn1.epicgames.com"
                    | "cdn2.epicgames.com"
                    | "cdn1.unrealengine.com"
                    | "cdn2.unrealengine.com"
                    | "shared.fastly.steamstatic.com"
                    | "shared.cloudflare.steamstatic.com"
                    | "shared.steamstatic.com"
                    | "cdn.cloudflare.steamstatic.com"
            )
        )
}
pub fn artwork(provider: &str, id: &str, role: &str) -> Option<PathBuf> {
    let url: Vec<Url> = match (provider, role) {
        ("epic", "cover" | "banner") if EPIC_ID.is_match(id) => {
            let data = metadata(id);
            let kinds = if role == "cover" {
                [
                    "DieselGameBoxTall",
                    "OfferImageTall",
                    "DieselGameBox",
                    "Thumbnail",
                ]
            } else {
                [
                    "DieselGameBox",
                    "OfferImageWide",
                    "Featured",
                    "DieselGameBoxTall",
                ]
            };
            let images = data["keyImages"].as_array()?;
            kinds
                .iter()
                .flat_map(|kind| images.iter().filter(move |row| row["type"] == *kind))
                .filter_map(|row| Url::parse(row["url"].as_str()?).ok())
                .filter(trusted_art)
                .collect()
        }
        ("steam", "cover" | "banner") if STEAM_ID.is_match(id) => {
            let names = if role == "cover" {
                ["library_600x900.jpg", "header.jpg"]
            } else {
                ["library_hero.jpg", "header.jpg"]
            };
            [
                format!("https://shared.fastly.steamstatic.com/store_item_assets/steam/apps/{id}"),
                format!("https://cdn.cloudflare.steamstatic.com/steam/apps/{id}"),
            ]
            .iter()
            .flat_map(|base| {
                names
                    .iter()
                    .filter_map(move |name| Url::parse(&format!("{base}/{name}")).ok())
            })
            .collect()
        }
        _ => return None,
    };
    let folder = platform::cache().join("gaming-art");
    let path = folder.join(format!("{provider}-{id}-{role}"));
    if path.is_file() {
        return Some(path);
    }
    let client = Client::builder()
        .timeout(Duration::from_secs(6))
        .redirect(reqwest::redirect::Policy::custom(|attempt| {
            if attempt.previous().len() < 5 && trusted_art(attempt.url()) {
                attempt.follow()
            } else {
                attempt.stop()
            }
        }))
        .build()
        .ok()?;
    for url in url {
        let Some(bytes) = client
            .get(url)
            .send()
            .ok()
            .filter(|r| r.status().is_success())
            .and_then(|r| limited(r, 10 * 1024 * 1024))
        else {
            continue;
        };
        if !(bytes.starts_with(b"\xff\xd8\xff")
            || bytes.starts_with(b"\x89PNG\r\n\x1a\n")
            || bytes.starts_with(b"RIFF") && bytes.get(8..12) == Some(b"WEBP"))
        {
            continue;
        }
        fs::create_dir_all(&folder).ok()?;
        let mut temp = tempfile::NamedTempFile::new_in(&folder).ok()?;
        temp.write_all(&bytes).ok()?;
        temp.persist(&path).ok()?;
        return Some(path);
    }
    None
}

#[derive(Clone, PartialEq)]
pub struct Transfer {
    pub id: String,
    pub name: String,
    pub pid: Option<i32>,
    pub intent: String,
}
pub fn download_log(id: &str) -> PathBuf {
    platform::epic_logs().join(format!("{id}.log"))
}
fn intent_path(id: &str) -> PathBuf {
    platform::epic_logs().join(format!("{id}.intent.json"))
}
pub fn recover_downloads(exe: &Path) -> BTreeMap<String, Transfer> {
    let folder = platform::epic_logs();
    let mut plans = BTreeMap::new();
    for path in platform::dirs(&folder) {
        if let Some(id) = path
            .file_name()
            .and_then(|name| name.to_str())
            .and_then(|name| name.strip_suffix(".intent.json"))
            .filter(|id| EPIC_ID.is_match(id))
        {
            let data = platform::read_json(&path);
            if let (Some(name), Some(intent)) = (data["title"].as_str(), data["action"].as_str())
                && matches!(intent, "pause" | "cancel")
            {
                plans.insert(
                    id.to_owned(),
                    Transfer {
                        id: id.into(),
                        name: name.into(),
                        pid: None,
                        intent: intent.into(),
                    },
                );
            }
        }
    }
    for (path, id, _) in crate::downloads::epic_processes(exe, &folder, Path::new("/proc")) {
        let pid = path
            .file_name()
            .and_then(|v| v.to_str())
            .and_then(|v| v.parse().ok());
        let transfer = plans.entry(id.clone()).or_insert(Transfer {
            id: id.clone(),
            name: id,
            pid: None,
            intent: String::new(),
        });
        if transfer.pid.is_none() {
            transfer.pid = pid;
        }
    }
    plans.retain(|_, transfer| {
        transfer.pid.is_some()
            || transfer.intent == "pause"
                && !crate::downloads::download_status(&download_log(&transfer.id)).completed
    });
    plans
}
pub fn begin_download(id: &str, name: &str) -> Result<Transfer, String> {
    if !EPIC_ID.is_match(id) {
        return Err("Invalid Epic game ID.".into());
    }
    let exe = legendary().ok_or("Install Legendary to connect Epic Games.")?;
    fs::create_dir_all(platform::epic_logs()).map_err(|e| e.to_string())?;
    let mut log = OpenOptions::new()
        .append(true)
        .create(true)
        .mode(0o600)
        .open(download_log(id))
        .map_err(|e| e.to_string())?;
    log.write_all(b"\n--- Dmon download session ---\n")
        .map_err(|e| e.to_string())?;
    let child = Command::new(exe)
        .args(["--yes", "install", id, "--skip-sdl"])
        .stdin(Stdio::null())
        .stdout(log.try_clone().map_err(|e| e.to_string())?)
        .stderr(log)
        .spawn()
        .map_err(|e| e.to_string())?;
    let pid = child.id() as i32;
    std::thread::spawn(move || {
        let _ = child.wait_with_output();
    });
    let _ = fs::remove_file(intent_path(id));
    Ok(Transfer {
        id: id.into(),
        name: name.into(),
        pid: Some(pid),
        intent: String::new(),
    })
}
pub fn clear_intent(id: &str) {
    if EPIC_ID.is_match(id) {
        let _ = fs::remove_file(intent_path(id));
    }
}
pub fn stop_download(transfer: &Transfer, action: &str) -> Result<(), String> {
    if !EPIC_ID.is_match(&transfer.id) || !matches!(action, "pause" | "cancel") {
        return Err("Invalid download action.".into());
    }
    let Some(pid) = transfer.pid else {
        clear_intent(&transfer.id);
        return Ok(());
    };
    let exe = legendary().ok_or("Legendary is unavailable.")?;
    let found = crate::downloads::epic_processes(&exe, &platform::epic_logs(), Path::new("/proc"));
    let pids: Vec<i32> = found
        .into_iter()
        .filter(|(_, id, _)| id == &transfer.id)
        .filter_map(|(proc, _, _)| proc.file_name()?.to_str()?.parse().ok())
        .collect();
    if !pids.contains(&pid) {
        return Err("The download process has already exited.".into());
    }
    let saved = state::save(
        &intent_path(&transfer.id),
        json!({"title":transfer.name,"action":action}),
    );
    if saved["saved"] != true {
        return Err("Could not save the download state.".into());
    }
    for target in std::iter::once(pid).chain(pids.into_iter().filter(|other| *other != pid)) {
        // Verify the same user's Legendary process and its log before signaling it.
        if let Err(error) =
            crate::downloads::interrupt_process(&exe, &platform::epic_logs(), &transfer.id, target)
            && target == pid {
                clear_intent(&transfer.id);
                return Err(error.to_string());
            }
    }
    Ok(())
}

pub fn leftovers(id: &str) -> Vec<PathBuf> {
    leftovers_in(&platform::legendary_path(), &platform::epic_logs(), id)
}
fn leftovers_in(config: &Path, logs: &Path, id: &str) -> Vec<PathBuf> {
    if !EPIC_ID.is_match(id) {
        return Vec::new();
    }
    let known_data = platform::read_json(config.join("installed.json"));
    let known = platform::dirs(config.join("metadata"))
        .into_iter()
        .filter_map(|p| p.file_stem()?.to_str().map(str::to_owned))
        .chain(
            known_data
                .as_object()
                .into_iter()
                .flatten()
                .map(|(id, _)| id.clone()),
        );
    let longer: Vec<_> = known
        .filter(|name| name.starts_with(&format!("{id}_")))
        .map(|id| format!("{id}_"))
        .collect();
    let mut paths = vec![
        logs.join(format!("{id}.log")),
        logs.with_file_name("gaming-launches")
            .join(format!("{id}.log")),
    ];
    paths.extend(
        ["json", "resume", "repair"]
            .into_iter()
            .map(|suffix| config.join("tmp").join(format!("{id}.{suffix}"))),
    );
    for path in platform::dirs(config.join("manifests")) {
        let Some(name) = path.file_name().and_then(|f| f.to_str()) else {
            continue;
        };
        if name.strip_prefix(&format!("{id}_")).is_some_and(|suffix| {
            suffix.ends_with(".manifest")
                && ["Windows_", "Linux_", "Mac_"]
                    .iter()
                    .any(|prefix| suffix.starts_with(prefix))
        }) && !longer.iter().any(|prefix| name.starts_with(prefix))
        {
            paths.push(path);
        }
    }
    paths.retain(|path| !path.is_symlink() && path.is_file());
    paths
}
pub fn clean_leftovers(id: &str) -> Result<(), String> {
    clean_leftovers_in(&platform::legendary_path(), &platform::epic_logs(), id)
}
fn clean_leftovers_in(config: &Path, logs: &Path, id: &str) -> Result<(), String> {
    use std::os::fd::AsRawFd;
    if !EPIC_ID.is_match(id) {
        return Err("Invalid Epic game ID.".into());
    }
    let lock = OpenOptions::new()
        .create(true)
        .truncate(false)
        .read(true)
        .write(true)
        .mode(0o600)
        .custom_flags(libc::O_NOFOLLOW)
        .open(config.join("installed.json.lock"))
        .map_err(|e| e.to_string())?;
    // The open file remains live until the cache cleanup completes.
    if unsafe { libc::flock(lock.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) } != 0 {
        return Err("Legendary is using its installation data.".into());
    }
    let installed = platform::read_json(config.join("installed.json"));
    if installed
        .as_object()
        .is_none_or(|apps| apps.contains_key(id))
    {
        return Err("Legendary has not confirmed that this game was uninstalled.".into());
    }
    for path in leftovers_in(config, logs, id) {
        fs::remove_file(path)
            .or_else(|e| {
                if e.kind() == std::io::ErrorKind::NotFound {
                    Ok(())
                } else {
                    Err(e)
                }
            })
            .map_err(|e| e.to_string())?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cleanup_only_removes_an_uninstalled_games_install_files() {
        let root = tempfile::tempdir().unwrap();
        let config = root.path().join("legendary");
        let logs = root.path().join("gaming-downloads");
        for folder in [&logs, &config.join("metadata"), &config.join("tmp"), &config.join("manifests")] {
            fs::create_dir_all(folder).unwrap();
        }
        let registry = config.join("installed.json");
        fs::write(&registry, r#"{"Game": {}}"#).unwrap();
        let gone = [
            config.join("manifests/Game_Windows_build.manifest"),
            config.join("tmp/Game.resume"),
            config.join("tmp/Game.json"),
            logs.join("Game.log"),
        ];
        let kept = [
            config.join("metadata/Game.json"),
            config.join("metadata/Game_Windows_Extra.json"),
            config.join("manifests/Game_Windows_Extra_Windows_build.manifest"),
            root.path().join("Game.save"),
        ];
        for path in gone.iter().chain(&kept) {
            fs::write(path, "fixture").unwrap();
        }
        assert!(clean_leftovers_in(&config, &logs, "Game").is_err());
        assert!(gone.iter().all(|path| path.is_file()));
        fs::write(&registry, "{}").unwrap();
        clean_leftovers_in(&config, &logs, "Game").unwrap();
        assert!(gone.iter().all(|path| !path.exists()));
        assert!(kept.iter().all(|path| path.is_file()));
        assert!(clean_leftovers_in(&config, &logs, "../Game").is_err());
    }

    #[test]
    fn steam_import_keeps_only_owned_app_ids() {
        let file = tempfile::NamedTempFile::new().unwrap();
        fs::write(
            file.path(),
            r#"{"rgOwnedApps":[730,570,730,0,true,"12"],"rgWishlist":[10],"token":"unused"}"#,
        )
        .unwrap();
        let ids: Vec<_> = steam_file(file.path()).unwrap().into_keys().collect();
        assert_eq!(ids, ["570", "730"]);
        fs::write(file.path(), r#"{"rgOwnedApps":[]}"#).unwrap();
        assert!(steam_file(file.path()).unwrap_err().contains("signed into"));
    }

    #[test]
    fn a_bad_steam_key_is_refused_without_repeating_it() {
        let secret = "not-a-key-0123";
        let error = steam_owned("76561198000000000", secret).unwrap_err();
        assert!(!error.contains(secret));
        assert!(steam_owned("123", &"ab".repeat(16)).is_err());
    }

    #[test]
    fn artwork_comes_only_from_the_store_image_hosts() {
        let trusted = |url: &str| trusted_art(&Url::parse(url).unwrap());
        assert!(trusted("https://cdn1.epicgames.com/item/poster"));
        assert!(!trusted("http://cdn1.epicgames.com/item/poster"));
        assert!(!trusted("https://cdn1.epicgames.com@other.example/image.png"));
        assert!(!trusted("https://example.com/image.png"));
        assert!(artwork("epic", "../outside", "cover").is_none());
    }

    #[test]
    fn epic_search_drops_addons_and_builds_safe_links() {
        let data = json!({"data":{"Catalog":{"searchStore":{"elements":[
            {"title":"Game","namespace":"n","productSlug":"game","offerType":"BASE_GAME","items":[{"id":"i"}]},
            {"title":"Game","namespace":"n","productSlug":"game","offerType":"BASE_GAME"},
            {"title":"Extra","namespace":"n","productSlug":"extra","offerType":"ADD_ON"},
            {"title":"Odd","namespace":"n","urlSlug":"../x","offerType":"BASE_GAME"}
        ]}}}});
        let offers = parse_offers(&data).unwrap();
        let names: Vec<_> = offers.iter().map(|offer| offer.name.as_str()).collect();
        assert_eq!(names, ["Game", "Odd"]);
        assert_eq!(offers[0].url, "https://store.epicgames.com/en-US/p/game");
        assert!(offers[1].url.starts_with("https://store.epicgames.com/en-US/browse?q="));
    }

    #[test]
    fn only_full_flatpak_app_ids_are_accepted() {
        assert!(FLATPAK_ID.is_match("org.example.Game"));
        for invalid in ["--all", "org.example", "app/org.example.Game/x86_64/stable"] {
            assert!(!FLATPAK_ID.is_match(invalid));
        }
        assert!(!EPIC_ID.is_match("--keep-files"));
    }
}
