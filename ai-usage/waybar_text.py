"""Waybar JSON for the AI usage module (shared by the module and the daemon).

Shows each provider's MOST CONSTRAINED window (lowest remaining %) - the one
that will stop you first; the tooltip lists every window. Codex is omitted
when unavailable / not in use / hidden in settings. Unknown is shown as "—",
never as a made-up number.
"""
import html
import time

ACCENT = {"claude": "#d98a5f", "codex": "#6b9be8"}
NAME = {"claude": "Claude", "codex": "Codex"}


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


def render(state):
    if not state:
        return {"text": "<span color='#7d7d83'>●</span> AI —", "class": "offline",
                "tooltip": "AI usage monitor is not running"}
    cfg = state.get("config", {})
    stale_s = cfg.get("stale_after_minutes", 180) * 60
    parts, tips, classes = [], [], set()
    for key in ("claude", "codex"):
        p = (state.get("providers") or {}).get(key) or {}
        if not cfg.get(f"show_{key}", True) or not p.get("available"):
            continue
        wins = p.get("windows") or []
        known = [w for w in wins if w.get("remaining") is not None]
        worst = min(known, key=lambda w: w["remaining"]) if known else None
        val = f"{worst['remaining']:.0f}%" if worst else "—"
        stale = p.get("fetched_at") and time.time() - p["fetched_at"] > stale_s
        if worst and worst["remaining"] <= cfg.get("critical_percent", 5):
            classes.add("critical")
        elif worst and worst["remaining"] <= cfg.get("warn_percent", 20):
            classes.add("warning")
        dot = f"<span color='{ACCENT[key]}'>●</span>"
        label = f"{NAME[key]} {val}" + ("<span size='small' rise='3000'>*</span>" if stale else "")
        parts.append(f"{dot} {label}")
        src = "live" if p.get("source") == "live" else "as of"
        lines = [f"{p.get('title', NAME[key])}" + (f"  ·  {src} {as_of(p['fetched_at'])}"
                                                    if p.get("fetched_at") else "")]
        for w in wins:
            rem = "unknown (window reset since last data)" if w.get("expired") else \
                  ("—" if w.get("remaining") is None else f"{w['remaining']:.0f}% left")
            lines.append(f"  {w['label']}: {rem} · {_fmt_reset(w.get('resets_at'))}")
        if stale:
            lines.append("  * data is older than %d min" % (stale_s // 60))
        tips.append("\n".join(lines))
    if not parts:
        return {"text": "<span color='#7d7d83'>●</span> AI —", "class": "empty",
                "tooltip": "No Claude Code / Codex usage data available"}
    return {"text": "  ".join(parts), "class": sorted(classes) or ["ok"],
            "tooltip": html.escape("\n\n".join(tips)) + "\n\nClick: details  ·  Right-click: refresh"}
