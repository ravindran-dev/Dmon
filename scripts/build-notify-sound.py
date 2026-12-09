#!/usr/bin/env python3
"""Generate Dmon Notify's smooth, developer-oriented notification chime."""
from __future__ import annotations

import math
from pathlib import Path
import struct
import sys
import wave

SAMPLE_RATE = 48000
DURATION_S = 0.42


def _pluck(t: float, freq: float, tau: float, attack: float = 0.011) -> float:
    if t < 0.0:
        return 0.0
    env = math.exp(-t / tau)
    if t < attack:
        env *= math.sin(0.5 * math.pi * (t / attack)) ** 2
    tone = (
        0.78 * math.sin(2.0 * math.pi * freq * t)
        + 0.15 * math.sin(2.0 * math.pi * (freq * 0.5) * t)
        + 0.07 * math.sin(2.0 * math.pi * (freq * 2.0) * t) * math.exp(-t / 0.038)
    )
    return env * tone


def synthesize() -> bytes:
    frames = int(SAMPLE_RATE * DURATION_S)
    tail_s = 0.04
    raw = []
    peak = 0.0
    for i in range(frames):
        t = i / SAMPLE_RATE
        # Warm two-note D5 -> A5 (perfect fifth) micro-chime
        n1 = _pluck(t, 587.33, 0.095, attack=0.010)
        n2 = _pluck(t - 0.068, 880.00, 0.130, attack=0.012)
        sample = 0.56 * n1 + 0.68 * n2
        if t > DURATION_S - tail_s:
            rem = max(0.0, (DURATION_S - t) / tail_s)
            sample *= math.sin(0.5 * math.pi * rem) ** 2
        peak = max(peak, abs(sample))
        raw.append(sample)

    scale = (0.28 * 32767.0) / (peak or 1.0)
    buf = bytearray()
    for sample in raw:
        v = max(-32767, min(32767, int(round(sample * scale))))
        buf += struct.pack("<hh", v, v)
    return bytes(buf)


def build(out: Path) -> Path:
    out.parent.mkdir(parents=True, exist_ok=True)
    pcm = synthesize()
    with wave.open(str(out), "wb") as wf:
        wf.setnchannels(2)
        wf.setsampwidth(2)
        wf.setframerate(SAMPLE_RATE)
        wf.writeframes(pcm)
    return out


def main() -> int:
    default = Path(__file__).resolve().parents[1] / "assets/sounds/dmon-notify.wav"
    out = Path(sys.argv[1]) if len(sys.argv) > 1 else default
    build(out)
    print(f"wrote {out}")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
