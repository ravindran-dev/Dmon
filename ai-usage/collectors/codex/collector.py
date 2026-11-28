"""OpenAI Codex usage collector (local data only).

Codex CLI writes rollout logs to ~/.codex/sessions/YYYY/MM/DD/*.jsonl. Every
`event_msg` of payload.type == "token_count" carries:
    payload.rate_limits = {limit_id, plan_type,
                           primary|secondary: {used_percent, window_minutes, resets_at} | null}
    payload.info.last_token_usage.total_tokens
Window lengths come from window_minutes (a free plan has ONE 30-day window,
paid plans 5-hour + weekly) - labels are derived from them, never assumed.
Snapshots exist per limit family (e.g. "codex", "premium"); families without
any window are ignored. Logs can be tens of MB: limits are read newest-first
from the END of the newest files, tokens incrementally by byte offset.
"""
import os
from pathlib import Path

from common import HOME, IncrementalJsonl, now, parse_iso, today_start, window_label, tail_records
from collectors.claude.collector import finalize

CODEX_DIR = HOME / ".codex"
SESSIONS = CODEX_DIR / "sessions"
PREFERRED_FAMILY = "codex"
NOT_IN_USE_AFTER = 30 * 86400        # no session for 30 days -> hide


class CodexCollector:
    name = "codex"
    title = "Codex"

    def __init__(self):
        self.reader = IncrementalJsonl()
        self.day = None
        self.tokens = {"input": 0, "cached_input": 0, "output": 0, "reasoning": 0, "total": 0}
        self.events_today = 0
        self._snap_key = None
        self._snap = None
        self.last_session = None

    def _session_files(self):
        if not SESSIONS.is_dir():
            return []
        files = []
        for p in SESSIONS.rglob("*.jsonl"):
            try:
                files.append((p.stat().st_mtime, p))
            except OSError:
                pass
        return sorted(files, reverse=True)

    def _snapshot(self, files):
        """Newest token_count rate-limit snapshot that has real windows."""
        key = tuple((str(p), m) for m, p in files[:3])
        if key == self._snap_key:
            return self._snap
        self._snap_key = key
        best = None
        for _m, path in files[:6]:              # newest files first
            for rec in tail_records(path, needle=b'"used_percent"'):
                pl = rec.get("payload") or {}
                rl = pl.get("rate_limits") if pl.get("type") == "token_count" else None
                if not isinstance(rl, dict) or not (rl.get("primary") or rl.get("secondary")):
                    continue
                cand = {"ts": parse_iso(rec.get("timestamp")), "rl": rl}
                fam = rl.get("limit_id")
                if best is None or (fam == PREFERRED_FAMILY and best["rl"].get("limit_id") != PREFERRED_FAMILY):
                    best = cand
                if fam == PREFERRED_FAMILY:
                    break
            if best and best["rl"].get("limit_id") == PREFERRED_FAMILY:
                break
        self._snap = best
        return best

    def _scan_today(self, files):
        start = today_start()
        if self.day != start:
            self.day = start
            self.reader = IncrementalJsonl()
            self.tokens = dict.fromkeys(self.tokens, 0)
            self.events_today = 0
        for mtime, path in files:
            if mtime < start:
                break
            for rec in self.reader.new_records(path):
                pl = rec.get("payload") or {}
                if pl.get("type") != "token_count":
                    continue
                ts = parse_iso(rec.get("timestamp"))
                if ts is None or ts < start:
                    continue
                u = ((pl.get("info") or {}).get("last_token_usage")) or {}
                self.tokens["input"] += int(u.get("input_tokens") or 0)
                self.tokens["cached_input"] += int(u.get("cached_input_tokens") or 0)
                self.tokens["output"] += int(u.get("output_tokens") or 0)
                self.tokens["reasoning"] += int(u.get("reasoning_output_tokens") or 0)
                self.tokens["total"] += int(u.get("total_tokens") or 0)
                self.events_today += 1

    def collect(self):
        configured = CODEX_DIR.is_dir()
        files = self._session_files()
        snap = self._snapshot(files) if files else None
        self._scan_today(files)
        last_session = files[0][0] if files else None
        windows = []
        plan = None
        if snap:
            rl = snap["rl"]
            plan = rl.get("plan_type")
            for slot in ("primary", "secondary"):
                w = rl.get(slot)
                if isinstance(w, dict) and w.get("used_percent") is not None:
                    windows.append({"id": slot, "label": window_label(w.get("window_minutes")),
                                    "minutes": w.get("window_minutes"), "used": w.get("used_percent"),
                                    "resets_at": float(w["resets_at"]) if w.get("resets_at") else None,
                                    "severity": None})
            windows.sort(key=lambda w: w["minutes"] or 0)    # shortest window = outer ring
        fin = finalize(windows, snap["ts"] if snap else None)
        recent = last_session is not None and now() - last_session < NOT_IN_USE_AFTER
        all_expired = bool(fin) and all(w["expired"] for w in fin)
        return {
            "available": bool(fin) and recent and not (all_expired and now() - last_session > 86400),
            "configured": configured,
            "fetched_at": snap["ts"] if snap else None,
            "plan": plan,
            "windows": fin,
            "tokens_today": dict(self.tokens) if self.events_today else None,
            "session": ({"last_activity": last_session, "active": now() - last_session < 600}
                        if last_session else None),
            "data_dir": str(CODEX_DIR),
        }
