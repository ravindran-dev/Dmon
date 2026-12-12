#!/usr/bin/env python3
"""Stage the Dmon repository into per-package filesystem trees.

    linux/build/stage.py REPO OUTDIR [--keyring DIR] [--repo-url URL]

Each package of the split PKGBUILD (linux/packages/dmon/PKGBUILD) copies one
OUTDIR/<package>/ tree into its $pkgdir, so everything a package owns is decided
here, in one testable place, and the PKGBUILD stays declarative.

Rules this follows (Dmon Linux spec sections 6 and 21):
  * package-owned defaults live in /usr/share/dmon, executables in /usr/bin and
    /usr/lib/dmon; nothing is written into anyone's home directory;
  * the desktop's per-user config tree is shipped as read-only defaults under
    /usr/share/dmon/desktop/config and seeded by `dmon-seed` on first login;
  * pieces that only make sense on the author's machine (AI usage widgets,
    OpenWhispr dictation, the ~/dotfiles hotspot backend, the NVIDIA hybrid
    include) are stripped from those defaults;
  * the author's home directory is replaced by the @HOME@ placeholder, which
    dmon-seed substitutes with the real home of whoever logs in.
"""
from __future__ import annotations

import argparse
import hashlib
import json
import os
import re
import shutil
import stat
import struct
import subprocess
import sys
import zlib
from pathlib import Path

AUTHOR_HOME = "/home/ravi"
HOME_TOKEN = "@HOME@"
DESKTOP_SCHEMA = 1

# Desktop pieces that depend on software or files only the author has.
SWAY_DROP = re.compile(
    r"open-?whispr|ai-usage|openwhispr|/nvidia\.conf|dotfiles/hotspot|popup\.sh hotspot", re.I)
WAYBAR_DROP_MODULES = ("group/ai-usage", "custom/hotspot")
SWAY_SCRIPTS_SKIP = {"__pycache__"}
POPUPS = ("wifi-popup", "bluetooth-popup", "volume-popup", "calendar-popup", "wallpaper-popup",
          "notifications-popup", "media-popup", "power-popup", "netspeed-popup", "hub-popup",
          "launcher-popup", "gpu-popup", "clipboard-popup")
# waybar/scripts that drive author-only integrations
WAYBAR_SCRIPTS_SKIP = re.compile(r"openwhispr|hotspot|ai-usage", re.I)


class Stager:
    def __init__(self, repo: Path, out: Path):
        self.repo = repo
        self.out = out

    # ------------------------------------------------------------- helpers
    def put(self, pkg: str, src: Path | str, dst: str, mode: int | None = None) -> Path:
        src = self.repo / src if not Path(src).is_absolute() else Path(src)
        if not src.is_file():
            raise FileNotFoundError(f"{pkg}: missing source {src}")
        target = self.out / pkg / dst.lstrip("/")
        target.parent.mkdir(parents=True, exist_ok=True)
        shutil.copyfile(src, target)
        if mode is None:
            mode = 0o755 if os.access(src, os.X_OK) else 0o644
        target.chmod(mode)
        return target

    def write(self, pkg: str, dst: str, text: str | bytes, mode: int = 0o644) -> Path:
        target = self.out / pkg / dst.lstrip("/")
        target.parent.mkdir(parents=True, exist_ok=True)
        if isinstance(text, str):
            target.write_text(text)
        else:
            target.write_bytes(text)
        target.chmod(mode)
        return target

    def link(self, pkg: str, program: str, dst: str) -> None:
        """Another name of a packaged program, which looks at the name it is called by."""
        target = self.out / pkg / dst.lstrip("/")
        target.parent.mkdir(parents=True, exist_ok=True)
        target.symlink_to(program)

    def tree(self, pkg: str, src: str, dst: str, skip=lambda p: False) -> None:
        base = self.repo / src
        if not base.is_dir():
            raise FileNotFoundError(f"{pkg}: missing source dir {base}")
        for path in sorted(base.rglob("*")):
            rel = path.relative_to(base)
            if "__pycache__" in rel.parts or path.suffix == ".pyc" or skip(rel):
                continue
            if path.is_symlink():
                raise ValueError(f"{pkg}: refusing to package symlink {path}")
            if path.is_file():
                self.put(pkg, path, f"{dst}/{rel}")

    # ------------------------------------------------------------- packages
    def core(self) -> None:
        p = "dmon-core"
        self.tree(p, "branding/themes", "/usr/share/dmon/branding/themes")
        self.tree(p, "branding/templates", "/usr/share/dmon/branding/templates")
        self.tree(p, "branding/profiles", "/usr/share/dmon/branding/profiles")
        self.put(p, "branding/logo.py", "/usr/share/dmon/branding/logo.py", 0o644)
        self.tree(p, "assets/brand", "/usr/share/dmon/assets/brand")
        self.tree(p, "assets/gaming", "/usr/share/dmon/assets/gaming")
        if (self.repo / "assets/sounds").is_dir():
            self.tree(p, "assets/sounds", "/usr/share/dmon/assets/sounds")
        self.tree(p, "cli/completions", "/usr/share/dmon/cli/completions")
        for lib in sorted((self.repo / "core/lib").glob("*.py")):
            self.put(p, lib, f"/usr/share/dmon/lib/{lib.name}", 0o644)
        # `dmon boot` keeps working for Dmon Desktop on an existing Arch system
        self.put(p, "boot/install-boot-splash.sh", "/usr/share/dmon/boot/install-boot-splash.sh", 0o755)
        self.tree(p, "boot/plymouth/dmon", "/usr/share/dmon/boot/plymouth/dmon")
        self.tree(p, "linux/schemas", "/usr/share/dmon/schemas")
        self.link(p, "/usr/bin/dmon", "/usr/lib/dmon/dmon-core")
        self.put(p, "linux/core/dmon_ipc.py", "/usr/share/dmon/lib/dmon_ipc.py", 0o644)
        self.put(p, "linux/core/dmon-core.service", "/usr/lib/systemd/user/dmon-core.service", 0o644)
        self.put(p, "cli/completions/dmon.bash", "/usr/share/bash-completion/completions/dmon", 0o644)
        self.put(p, "cli/completions/_dmon", "/usr/share/zsh/site-functions/_dmon", 0o644)
        self.put(p, "cli/completions/dmon.fish", "/usr/share/fish/vendor_completions.d/dmon.fish", 0o644)
        for s in (16, 24, 32, 48, 64, 128, 256, 512):
            self.put(p, f"assets/brand/png/app-icon/dmon-{s}.png",
                     f"/usr/share/icons/hicolor/{s}x{s}/apps/dmon.png", 0o644)
        self.put(p, "assets/brand/svg/dmon-app-icon.svg", "/usr/share/icons/hicolor/scalable/apps/dmon.svg", 0o644)
        self.put(p, "assets/brand/svg/dmon-symbolic.svg",
                 "/usr/share/icons/hicolor/symbolic/apps/dmon-symbolic.svg", 0o644)
        self.put(p, "LICENSE", "/usr/share/licenses/dmon-core/LICENSE", 0o644)

    def shell(self) -> None:
        p = "dmon-shell"
        cfg = "/usr/share/dmon/desktop/config"
        # sway: config + helpers (swayfx.conf always: Dmon Linux ships SwayFX)
        for path in sorted((self.repo / "sway").iterdir()):
            if path.name in SWAY_SCRIPTS_SKIP or path.is_dir() or path.suffix == ".pyc":
                continue
            self.put(p, path, f"{cfg}/sway/{path.name}")
        if (self.repo / "sway/scripts").is_dir():
            self.tree(p, "sway/scripts", f"{cfg}/sway/scripts")
        # waybar, sway-only copy
        w = f"{cfg}/sway/waybar"
        for name in ("config", "style.css", "popup.css", "network-popup.css", "media-visualizer-cava.conf"):
            self.put(p, f"waybar/{name}", f"{w}/{name}")
        for script in sorted((self.repo / "waybar/scripts").iterdir()):
            if script.is_file() and not WAYBAR_SCRIPTS_SKIP.search(script.name):
                self.put(p, script, f"{w}/scripts/{script.name}", 0o755)
        for d in POPUPS:
            self.put(p, f"waybar/{d}/styles.css", f"{w}/{d}/styles.css", 0o644)
        # lock, launcher, portal, terminals
        self.put(p, "lock/hyprlock.conf", f"{cfg}/sway/graphite/hyprlock.conf")
        self.put(p, "lock/lockinfo.sh", f"{cfg}/sway/graphite/lockinfo.sh", 0o755)
        for f in ("shell.qml", "Controller.qml", "Greeter.qml", "Petals.qml", "Orbitron.ttf", "Orbitron-OFL.txt"):
            self.put(p, f"lock/quickshell/{f}", f"{cfg}/quickshell/dmon-lock/{f}")
        for f in ("config", "style.css"):
            self.put(p, f"wofi/{f}", f"{cfg}/wofi/{f}")
        self.put(p, "portal/wlr-sway.conf", f"{cfg}/xdg-desktop-portal-wlr/sway")
        self.put(p, "kitty/dmon.conf", f"{cfg}/kitty/dmon.conf")
        self.put(p, "foot/foot.ini", f"{cfg}/foot/foot.ini")
        self.put(p, "xdg-terminals.list", f"{cfg}/xdg-terminals.list")
        self.put(p, "pipewire-clean-mic.conf", f"{cfg}/pipewire/pipewire.conf.d/60-graphite-clean-mic.conf")
        self.put(p, "applications/thunar.desktop", "/usr/share/dmon/desktop/data/applications/thunar.desktop")
        self.put(p, "applications/org.dmon.Gaming.desktop", "/usr/share/applications/org.dmon.Gaming.desktop")
        self.put(p, "assets/gaming/dmon-gaming.png", "/usr/share/icons/hicolor/256x256/apps/dmon-gaming.png")
        # the Orbitron face is used by the lock screen (OFL, licence alongside)
        self.put(p, "lock/quickshell/Orbitron.ttf", "/usr/share/fonts/dmon/Orbitron.ttf", 0o644)
        self.put(p, "lock/quickshell/Orbitron-OFL.txt", "/usr/share/licenses/dmon-shell/Orbitron-OFL.txt", 0o644)
        self.sanitize_desktop(self.out / p / cfg.lstrip("/"))
        self.put(p, "linux/session/fallback.conf", "/usr/share/dmon/desktop/fallback.conf", 0o644)
        self.put(p, "linux/session/sway.d/10-dmon-core.conf", "/usr/share/dmon/sway.d/10-dmon-core.conf", 0o644)
        # session entry and first-login seeding
        self.put(p, "linux/session/dmon-session", "/usr/bin/dmon-session", 0o755)
        self.link(p, "/usr/bin/dmon", "/usr/lib/dmon/dmon-seed")
        self.put(p, "linux/session/dmon.desktop", "/usr/share/wayland-sessions/dmon.desktop", 0o644)
        self.put(p, "LICENSE", "/usr/share/licenses/dmon-shell/LICENSE", 0o644)
        self.manifest(self.out / p / "usr/share/dmon/desktop")

    def sanitize_desktop(self, cfg: Path) -> None:
        sway = cfg / "sway/config"
        lines = [ln for ln in sway.read_text().splitlines() if not SWAY_DROP.search(ln)]
        lines += ["", "### DMON LINUX SYSTEM LAYER",
                  "# Package defaults, then administrator drop-ins (/etc/dmon/sway.d). Both are",
                  "# optional: sway skips an include whose glob matches nothing.",
                  "include /usr/share/dmon/sway.d/*", "include /etc/dmon/sway.d/*"]
        sway.write_text("\n".join(lines) + "\n")
        fx = cfg / "sway/swayfx.conf"
        fx.write_text("\n".join(ln for ln in fx.read_text().splitlines() if not SWAY_DROP.search(ln)) + "\n")
        bar = cfg / "sway/waybar/config"
        text = bar.read_text()
        for mod in WAYBAR_DROP_MODULES:
            # only list entries: "name": {...} is the module's definition, and cutting
            # its key out left invalid JSON (no bar at all on installed systems)
            text = re.sub(rf',\s*"{re.escape(mod)}"(?!\s*:)', "", text)
            text = re.sub(rf'"{re.escape(mod)}"\s*,\s*', "", text)
        bar.write_text(text)
        # author home -> placeholder in every text file
        for f in cfg.rglob("*"):
            if not f.is_file():
                continue
            try:
                data = f.read_text()
            except UnicodeDecodeError:
                continue
            if AUTHOR_HOME in data:
                f.write_text(data.replace(AUTHOR_HOME, HOME_TOKEN))

    def manifest(self, desktop: Path) -> None:
        files = {}
        for f in sorted((desktop / "config").rglob("*")):
            if f.is_file():
                files[str(f.relative_to(desktop / "config"))] = hashlib.sha256(f.read_bytes()).hexdigest()
        (desktop / "MANIFEST.json").write_text(json.dumps(
            {"schema": DESKTOP_SCHEMA, "home_token": HOME_TOKEN, "files": files}, indent=1, sort_keys=True) + "\n")

    def wallpapers(self) -> None:
        p = "dmon-wallpapers"
        dst = self.out / p / "usr/share/backgrounds/dmon"
        dst.mkdir(parents=True, exist_ok=True)
        if not shutil.which("rsvg-convert"):
            raise RuntimeError("dmon-wallpapers: rsvg-convert (librsvg) is required to render wallpapers")
        subprocess.run([sys.executable, "-I", str(self.repo / "scripts/build-wallpapers.py"), str(dst),
                        "--sizes", "1920x1080,2560x1440,3840x2160"], check=True,
                       stdout=subprocess.DEVNULL, env={**os.environ, "SWAYSOCK": ""})
        if not any(dst.iterdir()):
            raise RuntimeError("dmon-wallpapers: build-wallpapers.py produced nothing")
        self.put(p, "LICENSE", "/usr/share/licenses/dmon-wallpapers/LICENSE", 0o644)

    def grub_theme(self) -> None:
        p = "dmon-grub-theme"
        subprocess.run([sys.executable, "-I", str(self.repo / "boot/grub/genesis/validate.py"),
                        str(self.repo / "boot/grub/genesis/theme")], check=True, stdout=subprocess.DEVNULL)
        self.tree(p, "boot/grub/genesis/theme", "/usr/share/grub/themes/dmon-genesis")
        self.put(p, "boot/grub/genesis/theme/Inter-OFL.txt", "/usr/share/licenses/dmon-grub-theme/Inter-OFL.txt", 0o644)
        self.put(p, "linux/branding/dmon-grub-theme-sync", "/usr/lib/dmon/dmon-grub-theme-sync", 0o755)
        self.put(p, "linux/branding/dmon-grub-theme.hook", "/usr/share/libalpm/hooks/90-dmon-grub-theme.hook", 0o644)

    def plymouth(self) -> None:
        p = "dmon-plymouth"
        self.tree(p, "boot/plymouth/dmon", "/usr/share/plymouth/themes/dmon")
        self.put(p, "LICENSE", "/usr/share/licenses/dmon-plymouth/LICENSE", 0o644)

    def sddm_theme(self) -> None:
        p = "dmon-sddm-theme"
        self.tree(p, "session/sddm/dmon-gate", "/usr/share/sddm/themes/dmon-gate",
                  skip=lambda rel: rel.name.endswith(".example"))
        # Dmon Lofi takes a user-chosen wallpaper; ship an original gradient so
        # the theme works out of the box (the author's lofi art is not ours to ship).
        for f in ("Main.qml", "Petals.qml", "metadata.desktop", "theme.conf", "Orbitron.ttf", "Orbitron-OFL.txt"):
            self.put(p, f"session/sddm/dmon-lofi/{f}", f"/usr/share/sddm/themes/dmon-lofi/{f}", 0o644)
        self.write(p, "/usr/share/sddm/themes/dmon-lofi/wallpaper.png", gradient_png(1920, 1080))
        self.put(p, "LICENSE", "/usr/share/licenses/dmon-sddm-theme/LICENSE", 0o644)

    def branding(self) -> None:
        p = "dmon-branding"
        self.put(p, "linux/branding/os-release", "/usr/share/dmon/branding/os-release", 0o644)
        self.put(p, "linux/branding/dmon-os-release", "/usr/lib/dmon/dmon-os-release", 0o755)
        self.put(p, "linux/branding/dmon-os-release.hook", "/usr/share/libalpm/hooks/90-dmon-os-release.hook", 0o644)
        self.put(p, "linux/branding/dmon-os-release-remove.hook",
                 "/usr/share/libalpm/hooks/10-dmon-os-release-remove.hook", 0o644)
        self.put(p, "assets/brand/svg/dmon-app-icon.svg", "/usr/share/pixmaps/dmon-logo.svg", 0o644)
        self.put(p, "linux/branding/defaults.toml", "/etc/dmon/defaults.toml", 0o644)
        self.put(p, "LICENSE", "/usr/share/licenses/dmon-branding/LICENSE", 0o644)

    def keyring(self, keyring: Path | None) -> None:
        p = "dmon-keyring"
        if keyring is None:
            raise RuntimeError("dmon-keyring: pass --keyring DIR (see linux/build/keys.sh)")
        for name in ("dmon.gpg", "dmon-trusted", "dmon-revoked"):
            self.put(p, keyring / name, f"/usr/share/pacman/keyrings/{name}", 0o644)

    def mirrorlist(self, url: str | None) -> None:
        p = "dmon-mirrorlist"
        body = ["# Dmon Linux package repository.", "# Managed by the dmon-mirrorlist package; local edits are kept",
                "# as /etc/pacman.d/dmon-mirrorlist.pacnew on upgrade.", ""]
        if url:
            if not re.match(r"^(https://|file:///)[^\s]+$", url):
                raise ValueError("repo url must be https:// or file:///")
            body.append(f"Server = {url}")
        else:
            body.append("# No public Dmon repository has been published yet. Add a line such as")
            body.append("#   Server = https://example.invalid/dmon/$repo/$arch")
            body.append("# once one exists (see /usr/share/doc/dmon/repository.md).")
        self.write(p, "/etc/pacman.d/dmon-mirrorlist", "\n".join(body) + "\n")

    def installer(self) -> None:
        p = "dmon-installer"
        self.tree(p, "linux/installer/dmon_installer", "/usr/lib/dmon/installer/dmon_installer")
        self.put(p, "linux/installer/dmon-install", "/usr/bin/dmon-install", 0o755)
        self.put(p, "linux/installer/dmon-installer.desktop",
                 "/usr/share/applications/dmon-installer.desktop", 0o644)
        self.put(p, "LICENSE", "/usr/share/licenses/dmon-installer/LICENSE", 0o644)

    def recovery(self) -> None:
        p = "dmon-recovery"
        self.put(p, "linux/recovery/dmon-recovery", "/usr/bin/dmon-recovery", 0o755)
        self.put(p, "linux/recovery/dmon_recovery.py", "/usr/lib/dmon/recovery/dmon_recovery.py", 0o644)
        self.put(p, "LICENSE", "/usr/share/licenses/dmon-recovery/LICENSE", 0o644)

    def sdk(self) -> None:
        p = "dmon-sdk"
        self.tree(p, "linux/sdk/dmon_sdk", "/usr/lib/dmon/sdk/dmon_sdk")
        self.tree(p, "linux/sdk/templates", "/usr/share/dmon/sdk/templates")
        self.tree(p, "linux/sdk/examples", "/usr/share/dmon/sdk/examples")
        self.put(p, "linux/sdk/dmon-sdk", "/usr/bin/dmon-sdk", 0o755)
        for doc in sorted((self.repo / "linux/docs/sdk").glob("*.md")):
            self.put(p, doc, f"/usr/share/doc/dmon-sdk/{doc.name}", 0o644)
        self.put(p, "LICENSE", "/usr/share/licenses/dmon-sdk/LICENSE", 0o644)

    def docs(self) -> None:
        # Shipped with dmon-base so an installed system documents itself.
        p = "dmon-base"
        for doc in sorted((self.repo / "linux/docs").rglob("*.md")):
            self.put(p, doc, f"/usr/share/doc/dmon/{doc.relative_to(self.repo / 'linux/docs')}", 0o644)


def gradient_png(w: int, h: int) -> bytes:
    """A small original Dmon Void gradient (no external imaging tools)."""
    top, bottom = (0x15, 0x1B, 0x22), (0x09, 0x0B, 0x0E)
    rows = bytearray()
    for y in range(h):
        t = y / max(1, h - 1)
        px = bytes(round(a + (b - a) * t) for a, b in zip(top, bottom))
        rows += b"\x00" + px * w

    def chunk(kind: bytes, data: bytes) -> bytes:
        return struct.pack(">I", len(data)) + kind + data + struct.pack(">I", zlib.crc32(kind + data) & 0xFFFFFFFF)

    return (b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", struct.pack(">IIBBBBB", w, h, 8, 2, 0, 0, 0))
            + chunk(b"IDAT", zlib.compress(bytes(rows), 9)) + chunk(b"IEND", b""))


ALL = ("core", "shell", "wallpapers", "grub_theme", "plymouth", "sddm_theme", "branding",
       "installer", "recovery", "sdk", "docs")


def main(argv=None) -> int:
    ap = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    ap.add_argument("repo", type=Path)
    ap.add_argument("out", type=Path)
    ap.add_argument("--keyring", type=Path, help="directory with dmon.gpg, dmon-trusted, dmon-revoked")
    ap.add_argument("--repo-url", help="Server line for dmon-mirrorlist (https:// or file:///)")
    ap.add_argument("--gaming-engine", type=Path, help="prebuilt Rust Gaming Hub engine")
    ap.add_argument("--cli", type=Path, help="prebuilt Rust dmon command")
    ap.add_argument("--daemon", type=Path, help="prebuilt Rust dmon-daemon")
    ap.add_argument("--popups", type=Path, help="prebuilt Rust popup host")
    ap.add_argument("--only", action="append", choices=ALL + ("keyring", "mirrorlist"))
    a = ap.parse_args(argv)
    repo, out = a.repo.resolve(), a.out.resolve()
    if out.exists():
        shutil.rmtree(out)
    st = Stager(repo, out)
    for name in a.only or ALL + ("keyring", "mirrorlist"):
        if name == "keyring":
            st.keyring(a.keyring)
        elif name == "mirrorlist":
            st.mirrorlist(a.repo_url)
        else:
            getattr(st, name)()
    if a.gaming_engine is not None and (not a.only or "core" in a.only):
        st.put("dmon-core", a.gaming_engine.resolve(), "/usr/lib/dmon/dmon-gaming-engine", 0o755)
    if a.cli is not None and (not a.only or "core" in a.only):
        st.put("dmon-core", a.cli.resolve(), "/usr/bin/dmon", 0o755)
    if a.daemon is not None and (not a.only or "shell" in a.only):
        st.put("dmon-shell", a.daemon.resolve(), "/usr/lib/dmon/dmon-daemon", 0o755)
    if a.popups is not None and (not a.only or "shell" in a.only):
        st.put("dmon-shell", a.popups.resolve(), "/usr/lib/dmon/dmon-popups", 0o755)
    # Normalise permissions: no group/world write anywhere in a package.
    for path in out.rglob("*"):
        if not path.is_symlink():
            path.chmod(stat.S_IMODE(path.stat().st_mode) & ~0o022)
    print(json.dumps({d.name: sum(1 for f in d.rglob("*") if f.is_file()) for d in sorted(out.iterdir())}))
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
