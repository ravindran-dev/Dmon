"""User preferences: ~/.config/ai-usage/config.json (created with defaults)."""
import json

from common import CONFIG_FILE

DEFAULTS = {
    "show_claude": True,
    "show_codex": True,
    "show_antigravity": True,
    "warn_percent": 20,          # notify when remaining <= this
    "critical_percent": 5,
    "notifications": True,
    "stale_after_minutes": 180,  # mark data as stale after this
    "tick_seconds": 10,          # countdown/stale refresh (files are watched)
    "claude_live": True,         # ask Anthropic for live numbers (Claude Code's token)
    "antigravity_live": True,    # ask Cloud Code for live Antigravity quota (agy's token)
    "live_interval_seconds": 180, # while a session / the popup is active
    "idle_interval_seconds": 600,
}


def load():
    cfg = dict(DEFAULTS)
    try:
        cfg.update(json.loads(CONFIG_FILE.read_text()))
    except (OSError, ValueError):
        pass
    return cfg


def save(cfg):
    CONFIG_FILE.parent.mkdir(parents=True, exist_ok=True)
    tmp = CONFIG_FILE.with_suffix(".tmp")
    tmp.write_text(json.dumps({k: cfg[k] for k in DEFAULTS if k in cfg}, indent=2) + "\n")
    tmp.replace(CONFIG_FILE)


def ensure():
    if not CONFIG_FILE.exists():
        save(dict(DEFAULTS))
