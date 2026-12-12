"""Public storefront artwork and the local cache used by Gaming Hub."""
import json
import os
from pathlib import Path
import tempfile
from urllib.error import URLError
from urllib.parse import urlsplit
from urllib.request import HTTPRedirectHandler, Request, build_opener

from dmon_gaming_library import legendary_configs
from dmon_gaming_stores import EPIC_APP, STEAM_APP


MAX_IMAGE_BYTES = 10 * 1024 * 1024
EPIC_IMAGE_TYPES = {
    "cover": ("DieselGameBoxTall", "OfferImageTall", "DieselGameBox", "Thumbnail"),
    "banner": ("DieselGameBox", "OfferImageWide", "Featured", "DieselGameBoxTall"),
}
STEAM_IMAGE_TYPES = {
    "cover": ("library_600x900.jpg", "header.jpg"),
    "banner": ("library_hero.jpg", "library_hero.png", "header.jpg"),
}
ART_HOSTS = {
    "cdn1.epicgames.com", "cdn2.epicgames.com", "cdn1.unrealengine.com", "cdn2.unrealengine.com",
    "shared.fastly.steamstatic.com", "shared.cloudflare.steamstatic.com", "shared.steamstatic.com",
    "cdn.cloudflare.steamstatic.com",
}


def trusted_url(url):
    if not isinstance(url, str):
        return False
    try:
        parsed = urlsplit(url)
        return (parsed.scheme == "https" and parsed.hostname in ART_HOSTS
                and parsed.username is None and parsed.port in (None, 443))
    except ValueError:
        return False


class ArtworkRedirect(HTTPRedirectHandler):
    def redirect_request(self, request, fp, code, msg, headers, newurl):
        if trusted_url(newurl):
            return super().redirect_request(request, fp, code, msg, headers, newurl)
        return None


def epic_metadata(appid):
    if not EPIC_APP.fullmatch(appid):
        return {}
    home = Path.home()
    config = Path(os.environ.get("XDG_CONFIG_HOME") or home / ".config")
    for root, _ in legendary_configs(home, config):
        try:
            with (root / "metadata" / f"{appid}.json").open("rb") as stream:
                raw = stream.read(2 * 1024 * 1024 + 1)
            if len(raw) > 2 * 1024 * 1024:
                continue
            data = json.loads(raw)
        except (OSError, ValueError):
            continue
        metadata = data.get("metadata") if isinstance(data, dict) else None
        if isinstance(metadata, dict):
            return metadata
    return {}


def candidates(provider, appid, role):
    if provider == "epic" and role in EPIC_IMAGE_TYPES:
        entries = epic_metadata(appid).get("keyImages")
        if not isinstance(entries, list):
            return []
        return list(dict.fromkeys(item["url"] for kind in EPIC_IMAGE_TYPES[role] for item in entries
                                  if isinstance(item, dict) and item.get("type") == kind
                                  and trusted_url(item.get("url"))))
    if provider == "steam" and STEAM_APP.fullmatch(appid) and role in STEAM_IMAGE_TYPES:
        themed = f"https://shared.fastly.steamstatic.com/store_item_assets/steam/apps/{appid}"
        legacy = f"https://cdn.cloudflare.steamstatic.com/steam/apps/{appid}"
        return [f"{base}/{name}" for name in STEAM_IMAGE_TYPES[role] for base in (themed, legacy)]
    return []


def cache_path(provider, appid, role):
    ids = {"epic": EPIC_APP, "steam": STEAM_APP}
    if provider not in ids or not ids[provider].fullmatch(appid) or role not in ("cover", "banner"):
        return None
    cache = Path(os.environ.get("XDG_CACHE_HOME") or Path.home() / ".cache")
    return cache / "dmon" / "gaming-art" / f"{provider}-{appid}-{role}"


def cached_art(provider, appid, role):
    path = cache_path(provider, appid, role)
    return path if path is not None and path.is_file() else None


def download_art(provider, appid, role):
    existing = cached_art(provider, appid, role)
    if existing:
        return existing
    destination = cache_path(provider, appid, role)
    if destination is None:
        return None
    opener = build_opener(ArtworkRedirect())
    for url in candidates(provider, appid, role):
        try:
            with opener.open(Request(url, headers={"User-Agent": "Dmon Gaming Hub"}), timeout=6) as response:
                data = response.read(MAX_IMAGE_BYTES + 1)
        except (OSError, URLError) as error:
            if hasattr(error, "close"):
                error.close()
            continue
        image = (data.startswith((b"\xff\xd8\xff", b"\x89PNG\r\n\x1a\n")) or
                 data.startswith(b"RIFF") and data[8:12] == b"WEBP")
        if not image or len(data) > MAX_IMAGE_BYTES:
            continue
        destination.parent.mkdir(parents=True, exist_ok=True)
        with tempfile.NamedTemporaryFile(dir=destination.parent, delete=False) as stream:
            temporary = Path(stream.name)
            try:
                stream.write(data)
                stream.close()
                temporary.replace(destination)
            finally:
                temporary.unlink(missing_ok=True)
        return destination
    return None
