#!/usr/bin/env python3
"""Run the canonical Dmon Panel GPU module from a source checkout."""
from pathlib import Path
import runpy

runpy.run_path(str(Path(__file__).resolve().parents[1] / "waybar/scripts/gpu-status.py"),
               run_name="__main__")
