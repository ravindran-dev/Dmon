"""dmon-install - the Dmon Linux installer.

    dmon-install                       guided installation (live environment, as root)
    dmon-install --dry-run             walk through everything; print commands, change nothing
    dmon-install --image disk.img      offer a disk image file as a target (VM fixtures, tests)
    dmon-install --list-disks [--json] show disks, partitions and free space (read-only)
    dmon-install --hardware [--json]   show detected hardware (read-only)
    dmon-install --plan plan.json --check        validate a saved plan against this machine
    dmon-install --plan plan.json --secrets-fd 3 unattended install; secrets as JSON
                                                 {"user": ..., "root": ..., "luks": ...} on fd 3
"""
from __future__ import annotations

import argparse
import json
import logging
import os
import sys
from dataclasses import asdict
from pathlib import Path

from . import VERSION, executor, hardware, packages, storage
from .model import InstallPlan, Secrets, human


def setup_logging(verbose: bool) -> Path:
    log_dir = executor.LOG_DIR
    try:
        log_dir.mkdir(parents=True, exist_ok=True)
        os.chmod(log_dir, 0o700)
    except OSError:
        log_dir = Path(os.environ.get("XDG_CACHE_HOME") or Path.home() / ".cache") / "dmon-installer"
        log_dir.mkdir(parents=True, exist_ok=True)
        executor.LOG_DIR = log_dir
    path = log_dir / "install.log"
    handler = logging.FileHandler(path)
    handler.setFormatter(logging.Formatter("%(asctime)s %(levelname)s %(message)s"))
    root = logging.getLogger("dmon-installer")
    root.setLevel(logging.DEBUG)
    root.addHandler(handler)
    if verbose:
        sh = logging.StreamHandler(sys.stderr)
        sh.setLevel(logging.INFO)
        root.addHandler(sh)
    os.chmod(path, 0o600)
    return path


def print_disks(disks, as_json: bool) -> None:
    if as_json:
        print(json.dumps([asdict(d) for d in disks], indent=2))
        return
    for d in disks:
        flags = [f for f, on in (("LIVE MEDIUM", d.live_medium), ("external", d.external),
                                 ("read-only", d.readonly)) if on]
        print(f"{d.title()}  {d.pttype or 'no table'}  {' '.join(flags)}")
        for p in d.partitions:
            size = human(p.size * d.sector_size) if p.size else "?"
            print(f"   {p.path:<20} {size:>10}  {p.describe()}  {' '.join(p.mountpoints)}")
        for f in d.free:
            print(f"   {'unallocated':<20} {human(f.size * d.sector_size):>10}  (sector {f.start})")
        for h in d.holders:
            print(f"   ! {h}")


def main(argv=None) -> int:
    ap = argparse.ArgumentParser(prog="dmon-install", description="Dmon Linux installer",
                                 formatter_class=argparse.RawDescriptionHelpFormatter, epilog=__doc__)
    ap.add_argument("--version", action="version", version=f"dmon-install {VERSION}")
    ap.add_argument("-n", "--dry-run", action="store_true")
    ap.add_argument("--image", action="append", default=[], help="disk image file to offer as a target")
    ap.add_argument("--list-disks", action="store_true")
    ap.add_argument("--hardware", action="store_true")
    ap.add_argument("--json", action="store_true")
    ap.add_argument("--plan", type=Path)
    ap.add_argument("--check", action="store_true", help="with --plan: validate only")
    ap.add_argument("--secrets-fd", type=int)
    ap.add_argument("-v", "--verbose", action="store_true")
    a = ap.parse_args(argv)

    if a.list_disks or a.hardware:
        hw = hardware.detect(include_disks=True)
        disks = hw.disks + [hardware.read_image(p) for p in a.image]
        if a.hardware:
            info = asdict(hw)
            info.pop("disks")
            print(json.dumps(info, indent=2) if a.json else "\n".join(f"{k}: {v}" for k, v in info.items()))
        if a.list_disks:
            print_disks(disks, a.json)
        return 0

    log_path = setup_logging(a.verbose)
    logging.getLogger("dmon-installer").info("dmon-install %s (dry_run=%s)", VERSION, a.dry_run)
    hw = hardware.detect(include_disks=True)

    if a.plan:
        plan = InstallPlan.from_json(a.plan.read_text())
        plan.firmware = hw.firmware
        candidates = hw.disks + [hardware.read_image(p) for p in a.image]
        disk = next((d for d in candidates if d.path == plan.disk), None)
        if disk is None:
            print(f"dmon-install: disk {plan.disk} not found", file=sys.stderr)
            return 1
        if disk.identity() != plan.disk_identity:
            print(f"dmon-install: {plan.disk} does not match the identity saved in the plan", file=sys.stderr)
            return 1
        sp = storage.plan_storage(plan, disk, hw.firmware)
        for line in sp.summary():
            print(line)
        for w in sp.warnings:
            print(f"warning: {w}")
        if sp.errors:
            for e in sp.errors:
                print(f"error: {e}", file=sys.stderr)
            return 3
        if a.check:
            pkgs = packages.select(plan, cpu_vendor=hw.cpu_vendor, gpu_vendors=hw.gpu_vendors,
                                   firmware=hw.firmware, bluetooth=hw.bluetooth, laptop=hw.battery)
            print(f"plan is valid; {len(pkgs)} packages: {' '.join(pkgs)}")
            return 0
        if a.secrets_fd is None:
            print("dmon-install: unattended installs need --secrets-fd", file=sys.stderr)
            return 2
        with os.fdopen(a.secrets_fd) as fh:
            raw = json.load(fh)
        secrets = Secrets(raw.get("user", ""), raw.get("root", ""), raw.get("luks", ""))
        logging.getLogger("dmon-installer").addFilter(executor.Redactor(secrets))
        ex = executor.Executor(plan, sp, secrets, hw, runner=executor.Runner(dry_run=a.dry_run),
                               progress=lambda i, n, t: print(f"[{i}/{n}] {t}", flush=True))
        try:
            ex.run()
        except executor.InstallError as e:
            print(f"dmon-install: {e}\nlog: {log_path}", file=sys.stderr)
            ex.unmount()
            return 1
        if a.dry_run:
            for cmd in ex.r.history:
                print("  " + " ".join(cmd))
        return 0

    from .tui import Wizard
    wiz = Wizard(hw, images=a.image, dry_run=a.dry_run)
    wiz.welcome()
    if a.dry_run:
        print("  DRY RUN: commands are printed to the log, nothing is executed.\n")
    wiz.requirements()
    try:
        done = wiz.menu()
    except KeyboardInterrupt:
        print("\ncancelled; nothing was changed unless the installation had started")
        return 130
    print(f"log: {log_path}")
    return 0 if done else 1


if __name__ == "__main__":
    raise SystemExit(main())
