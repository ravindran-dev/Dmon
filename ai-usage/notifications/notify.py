"""Threshold notifications (20% warning, 5% critical) via notify-send.

One notification per (provider, window, reset period, threshold): the state is
keyed by the window's resets_at, so a new period starts fresh automatically.
"""
import json
import subprocess

from common import DATA_DIR

STATE = DATA_DIR / "notified.json"


def _load():
    try:
        return json.loads(STATE.read_text())
    except (OSError, ValueError):
        return {}


def _save(d):
    DATA_DIR.mkdir(parents=True, exist_ok=True)
    tmp = STATE.with_suffix(".tmp")
    tmp.write_text(json.dumps(d))
    tmp.replace(STATE)


def check(provider_title, provider_key, windows, warn, critical):
    sent = _load()
    changed = False
    live = set()
    for w in windows:
        rem = w.get("remaining")
        if rem is None:
            continue
        # minute resolution: live and cached data report the same reset a few
        # hundred ms apart - must not look like a new period (double notify)
        period = f"{provider_key}:{w['id']}:{round((w.get('resets_at') or 0) / 60)}"
        live.add(period)
        fired = sent.get(period, [])
        for level, limit, urgency in (("critical", critical, "critical"), ("warning", warn, "normal")):
            if rem <= limit and level not in fired:
                if level == "warning" and "critical" in fired:
                    continue
                subprocess.run(["notify-send", "-a", "AI Usage", "-u", urgency,
                                "-t", "15000" if level == "critical" else "10000",
                                # one card per provider: a newer alert replaces the old one
                                "-h", f"string:x-canonical-private-synchronous:ai-usage-{provider_key}",
                                "-i", "dialog-warning" if level == "warning" else "dialog-error",
                                f"{provider_title} usage is running low",
                                f"Only {rem:.0f}% of your {w['label'].lower()} limit remains."],
                               capture_output=True)
                fired = fired + [level]
                changed = True
                break                           # one notification per window per pass
        sent[period] = fired
    # forget periods that no longer exist (reset happened)
    for k in [k for k in sent if k.startswith(provider_key + ":") and k not in live]:
        del sent[k]
        changed = True
    if changed:
        _save(sent)
