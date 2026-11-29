"""Waybar JSON for the AI usage modules (shared by the module and the daemon).

Supports both the combined bar render() and per-provider logo button
render_provider(state, key) for Claude Code, Codex, and Antigravity.
"""
import html
import time

PROVIDERS = ("claude", "codex", "antigravity")
ACCENT = {"claude": "#d98a5f", "codex": "#6b9be8", "antigravity": "#a855f7"}
NAME = {"claude": "Claude", "codex": "Codex", "antigravity": "Antigravity"}


def _fmt_reset(ts):
    if not ts:
        return "reset time unknown"
    d = ts - time.time()
    if d <= 0:
        return "reset"
    h, m = int(d // 3600), int(d % 3600 // 60)
    return f"resets in {h // 24}d {h % 24}h" if h >= 24 else f"resets in {h}h {m:02d}m"


def as_of(ts):
    """'15:46' today, 'Nov 22 16:31' otherwise."""
    lt = time.localtime(ts)
    return time.strftime("%H:%M" if lt[:3] == time.localtime()[:3] else "%b %d %H:%M", lt)


def _provider_summary(state, key):
    cfg = state.get("config", {})
    stale_s = cfg.get("stale_after_minutes", 180) * 60
    p = (state.get("providers") or {}).get(key) or {}
    wins = p.get("windows") or []
    known = [w for w in wins if w.get("remaining") is not None]
    worst = min(known, key=lambda w: w["remaining"]) if known else None
    stale = bool(p.get("fetched_at") and time.time() - p["fetched_at"] > stale_s)

    severity = None
    if worst:
        if worst["remaining"] <= cfg.get("critical_percent", 5):
            severity = "critical"
        elif worst["remaining"] <= cfg.get("warn_percent", 20):
            severity = "warning"

    src = "live" if p.get("source") == "live" else "as of"
    lines = [
        f"{p.get('title', NAME[key])}" + (f"  ·  {src} {as_of(p['fetched_at'])}" if p.get("fetched_at") else "")
    ]
    if wins:
        for w in wins:
            rem = "unknown (window reset since last data)" if w.get("expired") else \
                  ("—" if w.get("remaining") is None else f"{w['remaining']:.0f}% left")
            lines.append(f"  {w['label']}: {rem} · {_fmt_reset(w.get('resets_at'))}")
    elif p.get("live_error"):
        lines.append(f"  {p['live_error']}")
    else:
        lines.append("  No usage quota data yet")
    if stale:
        lines.append("  * data is older than %d min" % (stale_s // 60))
    return p, worst, stale, severity, "\n".join(lines)


def render_provider(state, key):
    """Waybar JSON for an individual provider logo button."""
    title = NAME.get(key, key.title())
    if not state:
        return {
            "text": " ",
            "class": ["offline"],
            "tooltip": f"{title}\nAI usage monitor is not running\n\nClick: details  ·  Right-click: refresh",
        }
    cfg = state.get("config", {})
    if not cfg.get(f"show_{key}", True):
        return {"text": "", "class": ["hidden"], "tooltip": ""}

    p, _worst, _stale, severity, tip = _provider_summary(state, key)
    if not p.get("available"):
        cls = ["empty"]
    elif severity:
        cls = [severity]
    else:
        cls = ["ok"]
    return {
        "text": " ",
        "class": cls,
        "tooltip": html.escape(tip) + "\n\nClick: details  ·  Right-click: refresh",
    }


def render(state):
    if not state:
        return {"text": "<span color='#7d7d83'>●</span> AI —", "class": "offline",
                "tooltip": "AI usage monitor is not running"}
    cfg = state.get("config", {})
    parts, tips, classes = [], [], set()
    for key in PROVIDERS:
        p, worst, stale, severity, tip = _provider_summary(state, key)
        if not cfg.get(f"show_{key}", True) or not p.get("available"):
            continue
        val = f"{worst['remaining']:.0f}%" if worst else "—"
        if severity:
            classes.add(severity)
        dot = f"<span color='{ACCENT[key]}'>●</span>"
        label = f"{NAME[key]} {val}" + ("<span size='small' rise='3000'>*</span>" if stale else "")
        parts.append(f"{dot} {label}")
        tips.append(tip)
    if not parts:
        return {"text": "<span color='#7d7d83'>●</span> AI —", "class": "empty",
                "tooltip": "No Claude Code / Codex / Antigravity usage data available"}
    return {"text": "  ".join(parts), "class": sorted(classes) or ["ok"],
            "tooltip": html.escape("\n\n".join(tips)) + "\n\nClick: details  ·  Right-click: refresh"}
