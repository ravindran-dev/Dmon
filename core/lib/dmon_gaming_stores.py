"""Account library imports and installation commands for Dmon Gaming Hub."""
import json
from concurrent.futures import ThreadPoolExecutor
from dataclasses import dataclass
import os
from pathlib import Path
import re
import signal
import subprocess
import tempfile
from urllib.error import HTTPError, URLError
from urllib.parse import urlencode
from urllib.request import HTTPRedirectHandler, Request, build_opener

import dmon_gaming_native as native


STEAM_LIBRARY = "https://api.steampowered.com/IPlayerService/GetOwnedGames/v1/"
STEAM_KEY_PAGE = "https://steamcommunity.com/dev/apikey"
STEAM_BROWSER_LIBRARY = "https://store.steampowered.com/dynamicstore/userdata/"
STEAM_APP_DETAILS = "https://store.steampowered.com/api/appdetails"
LEGENDARY_SETUP = "https://github.com/legendary-gl/legendary#installation"
EPIC_CATALOG = "https://store.epicgames.com/graphql"
MAX_LIBRARY_RESPONSE = 8 * 1024 * 1024
STEAM_ID = re.compile(r"[0-9]{17}")
STEAM_APP = re.compile(r"[0-9]{1,10}")
EPIC_APP = re.compile(r"[a-zA-Z0-9][a-zA-Z0-9_.-]{0,127}")
FLATPAK_APP = re.compile(r"[A-Za-z_][A-Za-z0-9_]*(?:\.[A-Za-z_][A-Za-z0-9_]*)+(?:\.[A-Za-z_][A-Za-z0-9_-]*)")
EPIC_SLUG = re.compile(r"[a-zA-Z0-9][a-zA-Z0-9-]{0,159}")
DOWNLOAD_PERCENT = re.compile(rb"Progress:\s*(\d{1,3}(?:\.\d+)?)%")
DOWNLOAD_SESSION = b"\n--- Dmon download session ---\n"


class NoRedirect(HTTPRedirectHandler):
    """Keep Steam credentials on the fixed Valve API host."""

    def redirect_request(self, request, fp, code, msg, headers, newurl):
        return None


def clean_games(games, app_pattern):
    if not isinstance(games, dict):
        return {}
    return {appid: title.strip() for appid, title in games.items()
            if isinstance(appid, str) and app_pattern.fullmatch(appid)
            and isinstance(title, str) and title.strip()}


def browser_steam_library(path):
    """Read the ownership IDs from Steam Store JSON exported in the browser."""
    try:
        with path.open("rb") as stream:
            raw = stream.read(MAX_LIBRARY_RESPONSE + 1)
    except OSError:
        raise ValueError("Could not read the selected Steam library file.") from None
    if len(raw) > MAX_LIBRARY_RESPONSE:
        raise ValueError("The Steam library file exceeded the supported size.")
    try:
        exported = json.loads(raw)
    except (UnicodeError, ValueError):
        raise ValueError("Choose the JSON you saved from Steam's library page.") from None
    owned = exported.get("rgOwnedApps") if isinstance(exported, dict) else None
    if not isinstance(owned, list):
        raise ValueError("The selected JSON does not contain a Steam Store library.")
    ids = list(dict.fromkeys(str(value) for value in owned if type(value) is int and STEAM_APP.fullmatch(str(value))
                             and value > 0))
    if not ids:
        raise ValueError("Steam returned no owned apps. Check that Firefox is signed into the Steam Store.")
    return ids


def steam_placeholder(appid):
    return f"Steam app {appid}"


def steam_public_titles(appids):
    """Resolve a small batch using public Valve metadata. Ignore unavailable titles."""
    def title(appid):
        request = Request(f"{STEAM_APP_DETAILS}?{urlencode({'appids': appid, 'filters': 'basic'})}",
                          headers={"Accept": "application/json"})
        try:
            with build_opener(NoRedirect()).open(request, timeout=4) as response:
                result = json.loads(response.read(512 * 1024))
            name = result.get(appid, {}).get("data", {}).get("name")
        except HTTPError as error:
            error.close()
            return appid, ""
        except (OSError, ValueError, AttributeError):
            return appid, ""
        return appid, name.strip() if isinstance(name, str) else ""

    safe = [appid for appid in appids[:18] if isinstance(appid, str) and STEAM_APP.fullmatch(appid)]
    with ThreadPoolExecutor(max_workers=3) as workers:
        return {appid: name for appid, name in workers.map(title, safe) if name}


def owned_steam_library(steamid, key):
    if not STEAM_ID.fullmatch(steamid):
        raise ValueError("Enter your 17-digit SteamID64.")
    if not re.fullmatch(r"[a-fA-F0-9]{32}", key):
        raise ValueError("Enter your Steam Web API key.")
    query = urlencode(dict(key=key, steamid=steamid, include_appinfo=1, include_played_free_games=1))
    req = Request(STEAM_LIBRARY + "?" + query, headers={"Accept": "application/json"})
    try:
        with build_opener(NoRedirect()).open(req, timeout=12) as response:
            data = response.read(MAX_LIBRARY_RESPONSE + 1)
        if len(data) > MAX_LIBRARY_RESPONSE:
            raise ValueError("The Steam library response exceeded the supported size.")
        payload = json.loads(data)
    except HTTPError as error:
        code = error.code
        error.close()
        if code in (401, 403):
            raise ValueError("Steam rejected the API key or access to this account.") from None
        raise ValueError(f"Steam returned HTTP {code}. Try syncing again later.") from None
    except (OSError, URLError):
        raise ValueError("Could not reach Steam. Check your connection and try again.") from None
    except (UnicodeError, json.JSONDecodeError):
        raise ValueError("Steam returned an unreadable library response.") from None
    result = payload.get("response") if isinstance(payload, dict) else None
    if not isinstance(result, dict) or not isinstance(result.get("game_count"), int):
        raise ValueError("Steam withheld this library. Check the SteamID64 and your Game Details privacy setting.")
    rows = result.get("games", [])
    if not isinstance(rows, list) or (not rows and result["game_count"] > 0):
        raise ValueError("Steam returned an incomplete game list.")
    return clean_games({str(game.get("appid")): game.get("name") for game in rows if isinstance(game, dict)}, STEAM_APP)


def _legendary_list(legendary, command, title_key):
    if not legendary:
        raise ValueError("Install Legendary to connect Epic Games.")
    try:
        result = subprocess.run([legendary, command, "--json"], stdin=subprocess.DEVNULL, capture_output=True,
                                timeout=60, check=False)
    except subprocess.TimeoutExpired:
        raise ValueError("Legendary did not respond. Try refreshing the Epic library again.") from None
    except OSError:
        raise ValueError("Could not start Legendary.") from None
    if result.returncode != 0 or not result.stdout:
        raise ValueError("Legendary could not read the Epic library. Sign in and try again.")
    try:
        rows = json.loads(result.stdout)
    except (UnicodeError, ValueError):
        raise ValueError("Legendary returned an unreadable game list.") from None
    if not isinstance(rows, list):
        raise ValueError("Legendary returned an unexpected game list.")
    return clean_games({item["app_name"]: item.get(title_key) for item in rows if isinstance(item, dict)
                        and isinstance(item.get("app_name"), str) and not item.get("is_dlc")}, EPIC_APP)


def epic_owned(legendary):
    return _legendary_list(legendary, "list-games", "app_title")


def epic_installed(legendary):
    return _legendary_list(legendary, "list-installed", "title")


def epic_install_command(legendary, appid):
    if not legendary or not EPIC_APP.fullmatch(appid):
        raise ValueError("This Epic game cannot be handed to Legendary.")
    return [legendary, "--yes", "install", appid, "--skip-sdl"]


def epic_uninstall_command(legendary, appid):
    if not legendary or not EPIC_APP.fullmatch(appid):
        raise ValueError("This Epic game cannot be handed to Legendary.")
    return [legendary, "--yes", "uninstall", appid]


def flatpak_uninstall_command(flatpak, appid):
    if not flatpak or not FLATPAK_APP.fullmatch(appid):
        raise ValueError("This game could not be identified as a Flatpak app.")
    return [flatpak, "uninstall", "--app", "--no-related", "--noninteractive", "--assumeyes", appid]


def epic_log_dir():
    state = Path(os.environ.get("XDG_STATE_HOME") or Path.home() / ".local/state")
    return state / "dmon" / "gaming-downloads"


def epic_process_log(process, legendary, directory):
    """Match only Dmon's Legendary install command and its open output file."""
    try:
        if process.stat().st_uid != os.getuid():
            return None
        args = [os.fsdecode(arg) for arg in (process / "cmdline").read_bytes().split(b"\0") if arg]
        for offset in (0, 1):
            tail = args[offset:]
            if (len(tail) == 5 and tail[0] == legendary and tail[1:3] == ["--yes", "install"]
                    and tail[4] == "--skip-sdl" and EPIC_APP.fullmatch(tail[3])):
                log = directory / f"{tail[3]}.log"
                if os.path.samefile(process / "fd/1", log):
                    return tail[3], log
    except OSError:
        pass
    return None


def epic_install_processes(legendary, directory, proc=Path("/proc")):
    if not legendary or not directory.is_dir():
        return
    data = native.request("epic_processes", legendary=legendary, directory=directory, proc=proc)
    if isinstance(data, list):
        for process, appid, log in data:
            yield Path(process), appid, Path(log)
        return
    try:
        processes = sorted((path for path in proc.iterdir() if path.name.isdecimal()), key=lambda path: int(path.name))
    except OSError:
        return
    for process in processes:
        if found := epic_process_log(process, legendary, directory):
            yield process, *found


def active_epic_installs(legendary, directory, proc=Path("/proc")):
    active = {}
    for process, appid, log in epic_install_processes(legendary, directory, proc):
        active.setdefault(appid, (process, log))
    return active


def interrupt_epic_install(legendary, directory, appid, root):
    """Deliver Ctrl+C to this transfer's CLI and matching downloader workers."""
    expected = appid, directory / f"{appid}.log"
    handles = {}
    try:
        for process, found_appid, log in epic_install_processes(legendary, directory):
            if (found_appid, log) != expected:
                continue
            try:
                handle = os.pidfd_open(int(process.name))
            except ProcessLookupError:
                continue
            if epic_process_log(process, legendary, directory) == expected:
                handles[process] = handle
            else:
                os.close(handle)
        if root not in handles:
            raise ProcessLookupError("The download process has already exited.")
        signal.pidfd_send_signal(handles[root], signal.SIGINT)
        for process, handle in handles.items():
            if process != root:
                try:
                    signal.pidfd_send_signal(handle, signal.SIGINT)
                except ProcessLookupError:
                    pass
    finally:
        for handle in handles.values():
            os.close(handle)


def epic_download_intents(directory):
    intents = {}
    for path in directory.glob("*.intent.json"):
        appid = path.name.removesuffix(".intent.json")
        if not EPIC_APP.fullmatch(appid):
            continue
        try:
            with path.open("rb") as stream:
                data = json.loads(stream.read(4096))
            title, action = data["title"], data["action"]
        except (OSError, ValueError, TypeError, KeyError):
            continue
        if isinstance(title, str) and title.strip() and action in ("pause", "cancel"):
            intents[appid] = title.strip(), action
    return intents


def save_epic_download_intent(directory, appid, title, action):
    if not EPIC_APP.fullmatch(appid):
        raise ValueError("Invalid Epic game ID.")
    path = directory / f"{appid}.intent.json"
    if not action:
        path.unlink(missing_ok=True)
        return
    directory.mkdir(mode=0o700, parents=True, exist_ok=True)
    with tempfile.NamedTemporaryFile(mode="w", dir=directory, delete=False, encoding="utf-8") as file:
        temporary = Path(file.name)
        try:
            json.dump({"title": title, "action": action}, file)
            file.close()
            temporary.replace(path)
        finally:
            temporary.unlink(missing_ok=True)


@dataclass(frozen=True)
class EpicOffer:
    title: str
    namespace: str
    items: frozenset[str]
    url: str
    base_slug: str = ""

    def matches(self, title, metadata):
        if metadata.get("namespace") != self.namespace:
            return False
        item = metadata.get("id")
        title_slug = re.sub(r"[^a-z0-9]+", "-", title.lower()).strip("-")
        return ((isinstance(item, str) and item in self.items)
                or title.casefold() == self.title.casefold()
                or bool(self.base_slug and self.base_slug == title_slug))


def epic_catalog_search(term):
    term = term.strip()[:120]
    if not term:
        return []
    query = """query DmonSearch($keywords: String!) {
      Catalog {
        searchStore(keywords: $keywords, count: 16, locale: "en-US") {
          elements { title namespace productSlug urlSlug offerType items { id } }
        }
      }
    }"""
    parameters = urlencode({"query": query, "variables": json.dumps({"keywords": term})})
    request = Request(EPIC_CATALOG + "?" + parameters,
                      headers={"Accept": "application/json", "User-Agent": "Dmon Gaming Hub"})
    try:
        with build_opener(NoRedirect()).open(request, timeout=10) as response:
            data = json.loads(response.read(1024 * 1024 + 1))
        rows = data["data"]["Catalog"]["searchStore"]["elements"]
        if not isinstance(rows, list):
            raise ValueError
    except HTTPError as error:
        error.close()
        raise ValueError("Epic Store search is unavailable. You can still search your library.") from None
    except (OSError, ValueError, KeyError, TypeError):
        raise ValueError("Epic Store search is unavailable. You can still search your library.") from None
    offers = []
    seen = set()
    for entry in rows:
        if not isinstance(entry, dict):
            continue
        title, namespace = entry.get("title"), entry.get("namespace")
        if not isinstance(title, str) or not title.strip() or not isinstance(namespace, str):
            continue
        offer_type = entry.get("offerType")
        if offer_type in ("ADD_ON", "CONSUMABLE", "DLC", "EXPERIENCE", "SUBSCRIPTION", "VIRTUAL_CURRENCY"):
            continue
        product_slug = entry.get("productSlug")
        if offer_type == "OTHERS" and not product_slug:
            continue
        fallback = "https://store.epicgames.com/en-US/browse?" + urlencode({"q": title})
        slug = product_slug or entry.get("urlSlug")
        url = "https://store.epicgames.com/en-US/p/" + slug if isinstance(slug, str) and EPIC_SLUG.fullmatch(slug) else fallback
        key = namespace, title.casefold()
        if key in seen:
            continue
        seen.add(key)
        raw_items = entry.get("items")
        if not isinstance(raw_items, list):
            raw_items = []
        items = frozenset(item["id"] for item in raw_items
                          if isinstance(item, dict) and isinstance(item.get("id"), str))
        base_slug = product_slug if offer_type == "BASE_GAME" and isinstance(product_slug, str) else ""
        offers.append(EpicOffer(title.strip(), namespace, items, url, base_slug))
    return offers


def epic_log_tail(path):
    try:
        with path.open("rb") as stream:
            size = stream.seek(0, 2)
            stream.seek(max(0, size - 8192))
            return stream.read(8192).rsplit(DOWNLOAD_SESSION, 1)[-1]
    except OSError:
        return b""


def epic_download_progress(path):
    data = native.request("download_status", log=path)
    if isinstance(data, dict):
        return data["progress"]
    matches = DOWNLOAD_PERCENT.findall(epic_log_tail(path))
    if not matches:
        return None
    return min(100.0, float(matches[-1]))


def epic_install_completed(path):
    data = native.request("download_status", log=path)
    if isinstance(data, dict):
        return data["completed"]
    return b"Finished installation process" in epic_log_tail(path)
