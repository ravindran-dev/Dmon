"""Persistent Dmon library entries and read-only installed game discovery."""
from contextlib import closing
from dataclasses import dataclass
import fcntl
import json
from itertools import chain
import os
from pathlib import Path
import re
import sqlite3
import tempfile
import time
from urllib.parse import parse_qs, urlencode, urlsplit

import dmon_gaming_native as native


TOKENS = re.compile(r'//[^\n]*|"(?:\\.|[^"\\])*"|[{}]')
GENRES = {
    "ActionGame": "Action", "AdventureGame": "Adventure", "ArcadeGame": "Arcade",
    "BoardGame": "Board", "CardGame": "Card", "PuzzleGame": "Puzzle", "RolePlaying": "RPG",
    "Shooter": "FPS", "Simulation": "Simulation", "SportsGame": "Sports", "StrategyGame": "Strategy",
    "KidsGame": "Kids", "LogicGame": "Puzzle", "BlocksGame": "Puzzle",
}
APP_ID = re.compile(r"[A-Za-z0-9][A-Za-z0-9_.-]{0,127}")
HEROIC_PROVIDERS = {"legendary": ("epic", "Epic Games"), "gog": ("gog", "GOG")}
ACHIEVEMENTS = (
    ("First Launch", "Launch a game from Dmon.", "media-playback-start-symbolic"),
    ("Collector", "Favorite three games.", "starred-symbolic"),
    ("Game Hopper", "Launch three different games from Dmon.", "view-grid-symbolic"),
    ("Player One", "Connect a controller while using the hub.", "input-gaming-symbolic"),
)


def keyvalues(path):
    """Read Steam's quoted KeyValues objects, failing closed on incomplete writes."""
    try:
        with path.open(encoding="utf-8-sig", errors="replace") as stream:
            text = stream.read(4 * 1024 * 1024 + 1)
    except OSError:
        return {}
    if len(text) > 4 * 1024 * 1024:
        return {}
    stack = [{}]
    key = None
    end = 0
    for match in TOKENS.finditer(text):
        token = match[0]
        if text[end:match.start()].strip():
            return {}
        end = match.end()
        if token.startswith("//"):
            continue
        if token == "{":
            if key is None or len(stack) >= 24:
                return {}
            obj = {}
            stack[-1][key] = obj
            stack.append(obj)
            key = None
        elif token == "}":
            if key is not None or len(stack) == 1:
                return {}
            stack.pop()
        else:
            quoted = re.sub(r'\\(["\\])', r'\1', token[1:-1])
            if key is None:
                key = quoted.casefold()
            else:
                stack[-1][key] = quoted
                key = None
    return stack[0] if key is None and len(stack) == 1 and not text[end:].strip() else {}


def integer(values, key):
    try:
        return max(0, int(values.get(key, 0)))
    except (ValueError, TypeError):
        return 0


@dataclass(frozen=True)
class SteamTitle:
    appid: str
    name: str
    installed: bool
    size: int
    last_played: int
    downloaded: int
    to_download: int
    staged: int
    to_stage: int
    patching: bool
    cover: Path | None
    banner: Path | None
    location: Path | None = None

    @property
    def downloading(self):
        return (self.downloaded < self.to_download or self.patching) and bool(self.to_download or self.to_stage)


def steam_roots(home=None):
    home = Path.home() if home is None else home
    data = Path(os.environ.get("XDG_DATA_HOME") or home / ".local/share")
    roots = [
        data / "Steam", home / ".steam/steam", home / ".steam/root",
        home / ".var/app/com.valvesoftware.Steam/.local/share/Steam",
    ]
    return list(dict.fromkeys(root.resolve() for root in roots if (root / "steamapps").is_dir()))


def art(root, appid, names):
    cache = root / "appcache/librarycache"
    for name in names:
        for path in (cache / appid / name, cache / f"{appid}_{name}"):
            if path.is_file():
                return path
        # Newer clients store some covers one directory deeper under a cache hash.
        for path in sorted((cache / appid).glob(f"*/{name}")):
            if path.is_file():
                return path
    return None


def steam_titles(roots=None):
    roots = steam_roots() if roots is None else list(roots)
    data = native.request("steam_titles", roots=roots, timeout=4)
    if isinstance(data, list):
        titles = [_native_title(SteamTitle, row, ("cover", "banner", "location")) for row in data]
        return sorted(titles, key=lambda title: title.name.casefold())
    return _python_steam_titles(roots)


def _native_title(model, values, paths):
    return model(**{key: Path(value) if key in paths and value else value for key, value in values.items()})


def _python_steam_titles(roots):
    titles = {}
    for root in roots:
        libraries = {root}
        data = keyvalues(root / "steamapps/libraryfolders.vdf").get("libraryfolders", {})
        if isinstance(data, dict):
            for key, entry in data.items():
                path = entry.get("path") if isinstance(entry, dict) else entry
                if key.isdecimal() and isinstance(path, str) and Path(path).is_absolute():
                    libraries.add(Path(path))
        for library in sorted(libraries):
            folder = library / "steamapps"
            for manifest in folder.glob("appmanifest_*.acf"):
                appid = manifest.stem.removeprefix("appmanifest_")
                if not appid.isascii() or not appid.isdecimal() or len(appid) > 10:
                    continue
                values = keyvalues(manifest).get("appstate", {})
                if not isinstance(values, dict) or values.get("appid") != appid:
                    continue
                name = values.get("name")
                if not isinstance(name, str) or not name:
                    continue
                flags = integer(values, "stateflags")
                directory = values.get("installdir", "")
                location = folder / "common" / directory if directory and Path(directory).name == directory else None
                item = SteamTitle(
                    appid, name, bool(flags & 4), integer(values, "sizeondisk"), integer(values, "lastplayed"),
                    integer(values, "bytesdownloaded"), integer(values, "bytestodownload"),
                    integer(values, "bytesstaged"), integer(values, "bytestostage"),
                    (folder / "downloading" / appid).is_dir(),
                    art(root, appid, ("library_600x900.jpg", "library_600x900_2x.jpg", "header.jpg")),
                    art(root, appid, ("library_hero.jpg", "library_hero.png", "header.jpg")),
                    location if flags & 4 and location and location.is_dir() else None,
                )
                existing = titles.get(appid)
                if existing is None or (item.installed and not existing.installed) or item.downloading:
                    titles[appid] = item
    return sorted(titles.values(), key=lambda title: title.name.casefold())


@dataclass(frozen=True)
class LocalTitle:
    key: str
    name: str
    source: str
    location: Path | None = None
    uri: str = ""
    runner: str = ""
    description: str = ""
    cover: Path | None = None
    version: str = ""
    size: int = 0
    executable: Path | None = None


def manifest(path):
    try:
        with path.open("rb") as stream:
            data = stream.read(16 * 1024 * 1024 + 1)
        if len(data) <= 16 * 1024 * 1024:
            return json.loads(data)
    except (OSError, ValueError):
        pass
    return None


def local_directory(value):
    if isinstance(value, str) and "\0" not in value:
        path = Path(value)
        if path.is_absolute() and path.is_dir():
            return path
    return None


def legendary_titles(config, via_heroic=False):
    rows = manifest(config / "installed.json")
    if not isinstance(rows, dict):
        return
    for appid, entry in rows.items():
        if not APP_ID.fullmatch(appid) or not isinstance(entry, dict) or entry.get("is_dlc"):
            continue
        name = entry.get("title")
        location = local_directory(entry.get("install_path"))
        if not isinstance(name, str) or not name.strip() or not location:
            continue
        uri = heroic_uri("legendary", appid) if via_heroic else ""
        yield LocalTitle(f"epic:{appid}", name.strip(), "Epic Games", location, uri,
                         "Heroic" if via_heroic else "Legendary",
                         version=str(entry.get("version") or ""), size=integer(entry, "install_size"))


def heroic_uri(runner, appid):
    return "heroic://launch?" + urlencode({"appName": appid, "runner": runner})


def heroic_gog_titles(config):
    data = manifest(config / "gog_store/installed.json")
    if not isinstance(data, dict) or not isinstance(data.get("installed"), list):
        return
    cache = manifest(config / "store_cache/gog_library.json")
    entries = cache.get("games") if isinstance(cache, dict) else None
    if not isinstance(entries, list):
        entries = []
    cached = {entry["app_name"]: entry for entry in entries
              if isinstance(entry, dict) and isinstance(entry.get("app_name"), str)}
    for entry in data["installed"]:
        if not isinstance(entry, dict):
            continue
        appid = entry.get("appName")
        if not isinstance(appid, str) or not APP_ID.fullmatch(appid):
            continue
        location = local_directory(entry.get("install_path") or entry.get("instapp_path"))
        if not location or (location / ".gogdl-resume").exists():
            continue
        details = cached.get(appid, {})
        name = details.get("title") or entry.get("title") or location.name
        if not isinstance(name, str) or not name.strip():
            continue
        description = details.get("description")
        yield LocalTitle(f"gog:{appid}", name.strip(), "GOG", location, heroic_uri("gog", appid), "Heroic",
                         description if isinstance(description, str) else "",
                         version=str(entry.get("version") or ""), size=integer(entry, "install_size_bytes"))


def lutris_titles(root, key_prefix):
    database = root / "pga.db"
    if not database.is_file():
        return
    try:
        with closing(sqlite3.connect(database.as_uri() + "?mode=ro", uri=True, timeout=.2)) as connection:
            rows = connection.execute("SELECT id, name, slug, runner, directory FROM games WHERE installed = 1").fetchall()
    except sqlite3.Error:
        return
    for game_id, name, slug, runner, directory in rows:
        if not isinstance(game_id, int) or game_id < 1 or not isinstance(name, str) or not name.strip():
            continue
        location = local_directory(directory)
        if directory and not location:
            continue
        cover = root / "banners" / f"{slug}.jpg" if isinstance(slug, str) and APP_ID.fullmatch(slug) else None
        yield LocalTitle(f"{key_prefix}:{game_id}", name.strip(), "Lutris", location, f"lutris:rungameid/{game_id}",
                         runner if isinstance(runner, str) else "", cover=cover if cover and cover.is_file() else None)


def heroic_configs(home, config):
    return (config / "heroic", home / ".var/app/com.heroicgameslauncher.hgl/config/heroic")


def legendary_configs(home, config):
    native = Path(os.environ.get("LEGENDARY_CONFIG_PATH") or config / "legendary")
    yield native, False
    for heroic in heroic_configs(home, config):
        for root in (heroic / "legendaryConfig/legendary", heroic.with_name("legendary")):
            if root != native:
                yield root, True


def legendary_leftovers(config, downloads, appid):
    if not APP_ID.fullmatch(appid):
        return []
    paths = [config / "tmp" / f"{appid}.{suffix}" for suffix in ("json", "resume", "repair")]
    paths.extend((downloads / f"{appid}.log", downloads.with_name("gaming-launches") / f"{appid}.log"))
    installed = manifest(config / "installed.json")
    known_apps = {path.stem for path in (config / "metadata").glob("*.json")}
    if isinstance(installed, dict):
        known_apps.update(installed)
    longer_ids = tuple(f"{name}_" for name in known_apps if name.startswith(f"{appid}_"))
    for path in (config / "manifests").glob(f"{appid}_*.manifest"):
        suffix = path.name.removeprefix(f"{appid}_")
        if suffix.startswith(("Windows_", "Mac_", "Linux_")) and not path.name.startswith(longer_ids):
            paths.append(path)
    return [path for path in paths if not path.is_symlink() and path.is_file()]


def clean_legendary_leftovers(config, downloads, appid):
    if not APP_ID.fullmatch(appid):
        raise ValueError("Invalid Epic game ID.")
    lock = config / "installed.json.lock"
    with os.fdopen(os.open(lock, os.O_RDWR | os.O_CREAT | os.O_NOFOLLOW, 0o600), "rb+") as stream:
        fcntl.flock(stream, fcntl.LOCK_EX | fcntl.LOCK_NB)
        installed = manifest(config / "installed.json")
        if not isinstance(installed, dict) or appid in installed:
            raise ValueError("Legendary’s records do not confirm that this game was uninstalled.")
        paths = legendary_leftovers(config, downloads, appid)
        for path in paths:
            path.unlink(missing_ok=True)
        return len(paths)


def installed_titles(home=None, config=None, data=None):
    home = Path.home() if home is None else home
    config = config or Path(os.environ.get("XDG_CONFIG_HOME") or home / ".config")
    data = data or Path(os.environ.get("XDG_DATA_HOME") or home / ".local/share")
    legendary, _ = next(legendary_configs(home, config))
    result = native.request("installed_titles", home=home, config=config, data=data, legendary=legendary, timeout=4)
    if isinstance(result, dict):
        return {key: _native_title(LocalTitle, row, ("location", "cover", "executable")) for key, row in result.items()}
    return _python_installed_titles(home, config, data)


def _python_installed_titles(home, config, data):
    flatpak = home / ".var/app"
    games = {}
    for root, via_heroic in legendary_configs(home, config):
        for game in legendary_titles(root, via_heroic):
            games.setdefault(game.key, game)
    for heroic in heroic_configs(home, config):
        for game in heroic_gog_titles(heroic):
            games.setdefault(game.key, game)
    for root, prefix in ((data / "lutris", "lutris"), (flatpak / "net.lutris.Lutris/data/lutris", "lutris-flatpak")):
        for game in lutris_titles(root, prefix):
            games[game.key] = game
    for game in portable_titles(home / "Games"):
        games[game.key] = game
    return games


def portable_titles(root):
    for path in chain(root.glob("*"), root.glob("*/*")):
        if path.suffix.lower() != ".appimage" or not path.is_file() or not os.access(path, os.X_OK):
            continue
        try:
            with path.open("rb") as stream:
                header = stream.read(11)
            size = path.stat().st_size
        except OSError:
            continue
        if not header.startswith(b"\x7fELF") or header[8:] not in (b"AI\x01", b"AI\x02"):
            continue
        yield LocalTitle(f"appimage:{path}", path.stem, "Portable", path.parent,
                         runner="AppImage", size=size, executable=path)


def shortcut_game_key(command):
    """Resolve launcher-specific desktop shortcuts to their library entry."""
    match = re.search(r"(?:steam://(?:rungameid|run)/|\bsteam\s+-applaunch\s+)([0-9]{1,10})\b", command)
    if match:
        return f"steam:{match[1]}"
    match = re.search(r"lutris:(?://)?rungameid/([0-9]{1,12})\b", command)
    if match:
        prefix = "lutris-flatpak" if "net.lutris.Lutris" in command else "lutris"
        return f"{prefix}:{match[1]}"
    match = re.search(r"""heroic://launch\?[^\s"'<>]+""", command)
    if match:
        query = parse_qs(urlsplit(match[0]).query)
        runner, appid = query.get("runner", [""])[0], query.get("appName", [""])[0]
        if runner in HEROIC_PROVIDERS and APP_ID.fullmatch(appid):
            return f"{HEROIC_PROVIDERS[runner][0]}:{appid}"
    return None


class LibraryState:
    def __init__(self, path=None):
        config = Path(os.environ.get("XDG_CONFIG_HOME") or Path.home() / ".config")
        self.path = path or config / "dmon/gaming.json"
        snapshot = native.request("load_state", path=self.path)
        if isinstance(snapshot, dict):
            data = snapshot["data"]
        else:
            try:
                data = json.loads(self.path.read_text())
            except (OSError, ValueError):
                data = {}
        self.data = data if isinstance(data, dict) else {}
        for name, kind in (("favorites", list), ("custom", dict), ("recent", list), ("played", list),
                           ("options", dict), ("milestones", list), ("stores", dict)):
            if not isinstance(self.data.get(name), kind):
                self.data[name] = kind()

    def save(self):
        result = native.request("save_state", path=self.path, data=self.data)
        if isinstance(result, dict):
            if "error" in result:
                raise OSError(result["error"])
            return
        self.path.parent.mkdir(mode=0o700, parents=True, exist_ok=True)
        with tempfile.NamedTemporaryFile(mode="w", dir=self.path.parent, delete=False) as out:
            temp = Path(out.name)
            try:
                json.dump(self.data, out, indent=2, ensure_ascii=False)
                out.write("\n")
                out.close()
                temp.replace(self.path)
            finally:
                temp.unlink(missing_ok=True)

    def record_launch(self, key, title):
        recent = self.data["recent"]
        self.data["recent"] = [{"key": key, "name": title, "time": int(time.time())}] + recent[:49]
        if key not in self.data["played"]:
            self.data["played"].append(key)
        self.unlock()
        self.save()

    def toggle_favorite(self, key):
        favorites = self.data["favorites"]
        if key in favorites:
            favorites.remove(key)
        else:
            favorites.append(key)
        self.unlock()
        self.save()

    def unlock(self, controller=False):
        new = self.data["milestones"]
        for condition, (name, _, _) in zip(
            (self.data["played"], len(self.data["favorites"]) >= 3, len(self.data["played"]) >= 3, controller),
            ACHIEVEMENTS,
        ):
            if condition and name not in new:
                new.append(name)
