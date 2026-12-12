"""JSON interface to the Rust Gaming Hub engine."""
import json
from pathlib import Path
import subprocess


def engine_path():
    here = Path(__file__).resolve().parent
    for path in (
        here / "dmon-gaming-engine",
        here.parent / "gaming-engine/target/release/dmon-gaming-engine",
        Path("/usr/lib/dmon/dmon-gaming-engine"),
    ):
        if path.is_file():
            return path
    return None


def request(operation, *, timeout=1, **arguments):
    engine = engine_path()
    if engine is None:
        return None
    try:
        result = subprocess.run(
            [str(engine)], input=json.dumps({"operation": operation, **arguments}, default=str),
            capture_output=True, text=True, check=True, timeout=timeout,
        )
        return json.loads(result.stdout)
    except (OSError, ValueError, subprocess.SubprocessError):
        return None
