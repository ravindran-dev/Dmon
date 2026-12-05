"""Search and persistent preferences for Dmon Command Hub."""
from dataclasses import dataclass
import json
from pathlib import Path
import tempfile
import unicodedata


@dataclass(frozen=True)
class Item:
    id: str
    title: str
    description: str
    icon: str
    tone: str = ""
    keywords: str = ""


def normalized(text):
    return "".join(ch for ch in unicodedata.normalize("NFKD", text.casefold())
                   if not unicodedata.combining(ch))


def match(term, title, details):
    if term == title:
        return 0
    if title.startswith(term):
        return 10
    if term in title:
        return 20 + title.index(term)
    if term in details:
        return 48
    start, end = -1, -1
    for char in term:
        end = title.find(char, end + 1)
        if end < 0:
            return None
        if start < 0:
            start = end
    return 64 + (end - start - len(term) + 1) + start


def search(items, query, limit=32):
    terms = normalized(query).split()
    ranked = []
    for item in items:
        title = normalized(item.title)
        details = normalized(f"{item.description} {item.keywords} {item.id}")
        scores = [match(term, title, details) for term in terms]
        if None not in scores:
            ranked.append((sum(scores), title, item.id, item))
    return [row[-1] for row in sorted(ranked, key=lambda row: row[:3])[:limit]]


def load_json(path):
    try:
        value = json.loads(path.read_text(encoding="utf-8"))
        return value if isinstance(value, dict) else {}
    except (OSError, ValueError):
        return {}


def write_json(path, data):
    path.parent.mkdir(mode=0o700, parents=True, exist_ok=True)
    with tempfile.NamedTemporaryFile(mode="w", encoding="utf-8", dir=path.parent,
                                     prefix=".hub-", delete=False) as output:
        temporary = Path(output.name)
        try:
            json.dump(data, output, indent=2)
            output.write("\n")
            output.close()
            temporary.replace(path)
        finally:
            temporary.unlink(missing_ok=True)


def ids(value):
    if not isinstance(value, list):
        return []
    return list(dict.fromkeys(entry for entry in value if isinstance(entry, str)))


class Preferences:
    def __init__(self, config_path, recent_path, defaults):
        self.config_path = config_path
        self.recent_path = recent_path
        settings = load_json(config_path)
        self.pins = ids(settings.get("pins", defaults))
        self.show_recent = settings.get("show_recent") is True
        self.confirm_power = settings.get("confirm_power") is not False
        self.recent = ids(load_json(recent_path).get("recent"))[:12] if self.show_recent else []

    def save(self, *, pins=None, show_recent=None):
        pins = self.pins if pins is None else pins
        show_recent = self.show_recent if show_recent is None else show_recent
        write_json(self.config_path, {
            "pins": pins, "show_recent": show_recent, "confirm_power": self.confirm_power,
        })
        self.pins, self.show_recent = pins, show_recent

    def remember(self, item_id):
        if not self.show_recent:
            return
        recent = [item_id, *(value for value in self.recent if value != item_id)][:12]
        write_json(self.recent_path, {"recent": recent})
        self.recent = recent
