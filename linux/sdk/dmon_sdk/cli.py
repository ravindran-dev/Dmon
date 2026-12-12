"""dmon sdk - build widgets, themes, services and apps for Dmon.

    dmon sdk init [DIR] [--type T] [--id ID]    start a project in DIR (default: .)
    dmon sdk new widget|theme|service|app NAME  scaffold ./NAME from a template
    dmon sdk validate [DIR]                     check manifest, files, theme contrast
    dmon sdk test [DIR]                         validate, then run DIR/tests against a private Dmon Core
    dmon sdk preview [DIR]                      theme: swatches + HTML; widget: run it for a few updates
    dmon sdk build [DIR]                        dist/<id>-<version>.dmonext (+ .sha256)
    dmon sdk package [DIR]                      dist/pkg/PKGBUILD for a pacman package
    dmon sdk install FILE.dmonext|DIR           install for this user (asks for consent)
    dmon sdk list | uninstall ID                installed extensions
    dmon sdk panel-snippet ID                   Waybar module definition for an installed widget

Extensions run as you, with your permissions: they are not sandboxed.
Declared permissions are shown before installing and are enforced on the
Dmon Core IPC socket for extensions that Core starts (see extensions.md).
"""
from __future__ import annotations

import argparse
import hashlib
import html
import io
import json
import os
import re
import shutil
import subprocess
import sys
import tarfile
import tempfile
import time
from pathlib import Path

from . import manifest as mf

SDK_VERSION = "1.0.0"
HERE = Path(__file__).resolve().parent
_share = [HERE.parent / "templates", Path("/usr/share/dmon/sdk/templates")]
TEMPLATES = next((p for p in _share if p.is_dir()), _share[-1])
HOME = Path.home()
DATA = Path(os.environ.get("XDG_DATA_HOME") or HOME / ".local/share")
CONFIG = Path(os.environ.get("XDG_CONFIG_HOME") or HOME / ".config")
EXT_DIR = DATA / "dmon/extensions"
THEME_DIR = CONFIG / "dmon/themes"
EXCLUDE = re.compile(r"(^|/)(\.git|__pycache__|dist|\.venv|node_modules)(/|$)|\.pyc$")


def fail(msg: str, code: int = 1):
    print(f"dmon sdk: {msg}", file=sys.stderr)
    raise SystemExit(code)


def slug(name: str) -> str:
    s = re.sub(r"[^a-z0-9]+", "-", name.lower()).strip("-")
    if not s or not s[0].isalpha():
        fail("name must start with a letter")
    return s


def render_template(kind: str, dest: Path, values: dict) -> None:
    src = TEMPLATES / kind
    if not src.is_dir():
        fail(f"no template {kind!r} in {TEMPLATES}")
    if dest.exists() and any(dest.iterdir()):
        fail(f"{dest} exists and is not empty")
    for f in sorted(src.rglob("*")):
        rel = f.relative_to(src)
        if f.is_dir() or "__pycache__" in rel.parts:
            continue
        out = dest / str(rel).replace("{{slug}}", values["slug"])
        out.parent.mkdir(parents=True, exist_ok=True)
        text = f.read_text()
        for k, v in values.items():
            text = text.replace("{{" + k + "}}", v)
        out.write_text(text)
        out.chmod(f.stat().st_mode & 0o777)


def cmd_new(a) -> int:
    kind = a.kind
    s = slug(a.name)
    dest = Path(a.dir or s).resolve()
    values = {"name": a.name, "slug": s, "id": a.id or f"local.{getpass_user()}.{s}",
              "author": a.author or getpass_user(), "year": time.strftime("%Y")}
    if not mf.ID_RE.match(values["id"]):
        fail(f"id {values['id']!r} is not reverse-DNS style")
    render_template(kind, dest, values)
    print(f"created {kind} project {dest}")
    print(f"next: cd {dest.name} && dmon sdk validate && dmon sdk preview")
    return 0


def getpass_user() -> str:
    return re.sub(r"[^a-z0-9]", "", os.environ.get("USER", "dev").lower()) or "dev"


def cmd_init(a) -> int:
    a.dir = a.dir or "."
    a.name = a.name or Path(a.dir).resolve().name
    a.kind = a.type
    dest = Path(a.dir).resolve()
    if (dest / mf.MANIFEST).exists():
        fail(f"{dest} already has a {mf.MANIFEST}")
    return cmd_new(a)


def project(a) -> tuple[Path, dict]:
    p = Path(getattr(a, "dir", None) or ".").resolve()
    try:
        return p, mf.load(p)
    except ValueError as e:
        fail(str(e))


def report(errs: list[str], quiet: bool = False) -> int:
    if errs:
        for e in errs:
            print(f"  ✗ {e}")
        return 3
    if not quiet:
        print("  ✓ valid")
    return 0


def cmd_validate(a) -> int:
    p, m = project(a)
    print(f"{m.get('id', '?')} {m.get('version', '?')} ({m.get('type', '?')})")
    return report(mf.validate(p, m))


def files_of(p: Path) -> list[Path]:
    return sorted(f for f in p.rglob("*") if f.is_file() and not EXCLUDE.search(f.relative_to(p).as_posix()))


def cmd_build(a) -> int:
    p, m = project(a)
    if report(mf.validate(p, m), quiet=True):
        return 3
    dist = p / "dist"
    dist.mkdir(exist_ok=True)
    out = dist / f"{m['id']}-{m['version']}.dmonext"
    sums = []
    files = files_of(p)
    for f in files:
        sums.append(f"{hashlib.sha256(f.read_bytes()).hexdigest()}  {f.relative_to(p).as_posix()}")
    with tarfile.open(out, "w:gz", format=tarfile.PAX_FORMAT) as tar:
        for f in files:
            info = tar.gettarinfo(f, arcname=f.relative_to(p).as_posix())
            info.uid = info.gid = 0
            info.uname = info.gname = ""
            info.mtime = int(os.environ.get("SOURCE_DATE_EPOCH", info.mtime))
            with f.open("rb") as fh:
                tar.addfile(info, fh)
        data = ("\n".join(sums) + "\n").encode()
        info = tarfile.TarInfo("SHA256SUMS")
        info.size, info.mode = len(data), 0o644
        tar.addfile(info, io.BytesIO(data))
    digest = hashlib.sha256(out.read_bytes()).hexdigest()
    (dist / (out.name + ".sha256")).write_text(f"{digest}  {out.name}\n")
    print(f"built {out.relative_to(p)} ({len(files)} files, sha256 {digest[:16]}…)")
    return 0


PKGBUILD_TMPL = """# Generated by dmon sdk package. Review before publishing.
pkgname={pkgname}
pkgver={pkgver}
pkgrel=1
pkgdesc={desc}
arch=('any')
license=('{license}')
depends=('dmon-core')
source=("{archive}")
sha256sums=('{sha}')
noextract=("{archive}")

package() {{
  local dest="$pkgdir/usr/share/dmon/extensions/{id}"
  install -d "$dest"
  bsdtar -xf "$srcdir/{archive}" -C "$dest"
  rm -f "$dest/SHA256SUMS"
  chmod -R u=rwX,go=rX "$dest"
}}
"""


def cmd_package(a) -> int:
    rc = cmd_build(a)
    if rc:
        return rc
    p, m = project(a)
    archive = f"{m['id']}-{m['version']}.dmonext"
    pkgdir = p / "dist/pkg"
    pkgdir.mkdir(parents=True, exist_ok=True)
    shutil.copy2(p / "dist" / archive, pkgdir / archive)
    sha = hashlib.sha256((pkgdir / archive).read_bytes()).hexdigest()
    pkgname = "dmon-ext-" + re.sub(r"[^a-z0-9]+", "-", m["id"].split(".")[-1])
    desc = "'" + m.get("description", m["name"]).replace("'", "") + "'"
    (pkgdir / "PKGBUILD").write_text(PKGBUILD_TMPL.format(
        pkgname=pkgname, pkgver=m["version"].replace("-", "_"), desc=desc, license=m["license"],
        archive=archive, sha=sha, id=m["id"]))
    print(f"wrote {(pkgdir / 'PKGBUILD').relative_to(p)}; build with: cd dist/pkg && makepkg")
    return 0


def private_core(sock: Path) -> subprocess.Popen | None:
    """Start a throwaway dmon-core on a private socket for tests/previews."""
    for cand in (HERE.parents[2] / "rust/dmon-cli/target/release/dmon", Path("/usr/bin/dmon")):
        if cand.is_file():
            proc = subprocess.Popen(["dmon-core", "--socket", str(sock)], executable=cand,
                                    stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
            for _ in range(50):
                if sock.exists():
                    return proc
                time.sleep(0.05)
            proc.terminate()
    return None


def ext_env(sock: Path, m: dict) -> dict:
    libs = [str(HERE.parent.parent / "core"), "/usr/share/dmon/lib", str(DATA / "dmon/lib")]
    return {**os.environ, "DMON_CORE_SOCKET": str(sock), "DMON_EXTENSION_ID": m.get("id", ""),
            "PYTHONPATH": os.pathsep.join([*libs, os.environ.get("PYTHONPATH", "")])}


def cmd_test(a) -> int:
    p, m = project(a)
    print("validate:")
    if report(mf.validate(p, m)):
        return 3
    tests = p / "tests"
    if not tests.is_dir():
        print("no tests/ directory; validation only")
        return 0
    with tempfile.TemporaryDirectory(prefix="dmon-sdk-") as tmp:
        sock = Path(tmp) / "core.sock"
        core = private_core(sock)
        if core is None:
            print("  ! dmon-core not found; IPC tests will be skipped by the template")
        try:
            rc = subprocess.run([sys.executable, "-m", "unittest", "discover", "-s", "tests", "-v"], cwd=p,
                                env=ext_env(sock, m)).returncode
        finally:
            if core:
                core.terminate()
                core.wait()
    return 0 if rc == 0 else 1


def swatch(hex_: str) -> str:
    r, g, b = (int(hex_[i:i + 2], 16) for i in (1, 3, 5))
    return f"\033[48;2;{r};{g};{b}m  \033[0m" if sys.stdout.isatty() else "  "


def cmd_preview(a) -> int:
    p, m = project(a)
    if m.get("type") == "theme":
        t = json.loads((p / m["theme"]).read_text())
        print(f"{t.get('name')} ({t.get('mode')})")
        for k in mf.THEME_KEYS:
            v = t.get("colors", {}).get(k, "#FF00FF")
            print(f"  {swatch(v)} {k:<13} {v}")
        c = t["colors"]
        page = f"""<!doctype html><meta charset=utf-8><title>{html.escape(t.get('name', ''))}</title>
<body style="margin:0;font:15px system-ui;background:{c['bg0']};color:{c['fg']}">
<div style="padding:32px"><h1 style="margin:0 0 4px">{html.escape(t.get('name', ''))}</h1>
<p style="color:{c['fg2']}">{html.escape(t.get('description', ''))}</p>
<div style="background:{c['surface']};border:1px solid {c['border']};border-radius:14px;padding:20px;max-width:520px">
<p>Surface text <span style="color:{c['fg3']}">· tertiary</span></p>
<button style="background:{c['accent']};color:{c['on_accent']};border:0;border-radius:8px;padding:8px 16px">Accent</button>
<span style="color:{c['success']}">● ok</span> <span style="color:{c['warning']}">● warn</span>
<span style="color:{c['error']}">● error</span> <span style="color:{c['cyan']}">● cyan</span>
<span style="color:{c['magenta']}">● magenta</span></div>
<div style="display:flex;flex-wrap:wrap;gap:6px;margin-top:20px">""" + "".join(
            f'<div style="width:84px"><div style="height:40px;border-radius:6px;background:{v};'
            f'border:1px solid {c["border"]}"></div><small>{k}</small></div>'
            for k, v in c.items()) + "</div></div>"
        out = p / "dist/preview.html"
        out.parent.mkdir(exist_ok=True)
        out.write_text(page)
        print(f"HTML preview: {out}")
        return 0
    if m.get("type") in ("widget", "service"):
        entry = p / m["entry"]
        with tempfile.TemporaryDirectory(prefix="dmon-sdk-") as tmp:
            sock = Path(tmp) / "core.sock"
            core = private_core(sock)
            cmd = [sys.executable, str(entry)] if entry.suffix == ".py" else [str(entry)]
            print(f"running {m['entry']} for {a.seconds}s against a private Dmon Core…")
            try:
                proc = subprocess.run(cmd, cwd=p, env=ext_env(sock, m), timeout=a.seconds,
                                      capture_output=True, text=True)
                output = proc.stdout + proc.stderr
            except subprocess.TimeoutExpired as e:
                output = (e.stdout or b"").decode() + (e.stderr or b"").decode() if isinstance(e.stdout, bytes) \
                    else (e.stdout or "") + (e.stderr or "")
            finally:
                if core:
                    core.terminate()
                    core.wait()
        for line in output.splitlines()[:40]:
            print(f"  | {line}")
        if m["type"] == "widget":
            bad = [ln for ln in output.splitlines() if ln.strip() and not _waybar_line(ln)]
            print("  ✓ every line is valid Waybar JSON" if not bad else f"  ✗ {len(bad)} lines are not Waybar JSON")
            return 3 if bad else 0
        return 0
    print("preview supports theme, widget and service projects")
    return 2


def _waybar_line(line: str) -> bool:
    try:
        obj = json.loads(line)
    except ValueError:
        return False
    return isinstance(obj, dict) and isinstance(obj.get("text"), str)


def _safe_members(tar: tarfile.TarFile) -> list[tarfile.TarInfo]:
    out = []
    for mem in tar.getmembers():
        name = Path(mem.name)
        if name.is_absolute() or ".." in name.parts or not (mem.isfile() or mem.isdir()):
            fail(f"unsafe archive member {mem.name!r}; refusing to install")
        out.append(mem)
    return out


def cmd_install(a) -> int:
    src = Path(a.source).resolve()
    if not src.exists():
        fail(f"{a.source} does not exist")
    with tempfile.TemporaryDirectory(prefix="dmon-sdk-") as tmp:
        root = Path(tmp) / "x"
        if src.is_dir():
            shutil.copytree(src, root, ignore=shutil.ignore_patterns("dist", ".git", "__pycache__"))
        else:
            with tarfile.open(src) as tar:
                tar.extractall(root, members=_safe_members(tar), filter="data")
            sums = root / "SHA256SUMS"
            if sums.is_file():
                for line in sums.read_text().splitlines():
                    digest, sep, rel = line.partition("  ")
                    path = Path(rel)
                    if (not sep or not re.fullmatch(r"[0-9a-f]{64}", digest) or path.is_absolute()
                            or ".." in path.parts or not (root / path).is_file()):
                        fail("invalid checksum entry in extension archive")
                    with (root / path).open("rb") as stream:
                        actual = hashlib.file_digest(stream, "sha256").hexdigest()
                    if actual != digest:
                        fail(f"checksum mismatch for {rel}; archive is corrupt or modified")
                sums.unlink()
        m = mf.load(root)
        errs = mf.validate(root, m)
        if errs:
            report(errs)
            fail("not installing an invalid extension", 3)
        print(f"{m['name']} {m['version']} ({m['id']}, {m['type']}) by {m.get('author', 'unknown')}")
        if m["type"] != "theme":
            print("  runs as your user with your files and network access (not sandboxed)")
        perms = m.get("permissions", [])
        print("  Dmon Core permissions: " + (", ".join(perms) if perms else "none"))
        if not a.yes and input("install? [y/N] ").strip().lower() != "y":
            print("cancelled")
            return 1
        if m["type"] == "theme":
            THEME_DIR.mkdir(parents=True, exist_ok=True)
            t = json.loads((root / m["theme"]).read_text())
            dest = THEME_DIR / f"{t['id']}.json"
            shutil.copy2(root / m["theme"], dest)
            print(f"installed theme {t['id']} -> {dest}\napply with: dmon theme set {t['id']}")
            return 0
        dest = EXT_DIR / m["id"]
        if dest.exists():
            shutil.rmtree(dest)
        dest.parent.mkdir(parents=True, exist_ok=True)
        shutil.copytree(root, dest)
        if m["type"] == "app":
            d = m["desktop"]
            app_dir = DATA / "applications"
            app_dir.mkdir(parents=True, exist_ok=True)
            entry = dest / m["entry"]
            (app_dir / f"dmon-ext-{m['id']}.desktop").write_text(
                "[Desktop Entry]\nType=Application\n"
                f"Name={d['name']}\nExec={sys.executable} {entry}\nIcon={d.get('icon', 'dmon')}\n"
                f"Categories={d.get('categories', 'Utility;')}\nX-Dmon-Extension={m['id']}\n")
        print(f"installed {m['id']} -> {dest}")
        if m["type"] == "service":
            print(f"start with: dmon ipc call extensions.start '{{\"id\": \"{m['id']}\"}}'")
        if m["type"] == "widget":
            print(f"add it to the panel: dmon sdk panel-snippet {m['id']}")
    return 0


def installed() -> list[dict]:
    out = []
    for f in sorted(EXT_DIR.glob(f"*/{mf.MANIFEST}")):
        try:
            out.append({**json.loads(f.read_text()), "path": str(f.parent)})
        except ValueError:
            continue
    return out


def cmd_list(a) -> int:
    rows = installed()
    for m in rows:
        print(f"  {m['id']:<36} {m.get('version', ''):<9} {m.get('type', ''):<8} {m.get('name', '')}")
    if THEME_DIR.is_dir():
        for t in sorted(THEME_DIR.glob("*.json")):
            print(f"  {t.stem:<36} {'':<9} theme    {t}")
    if not rows and not (THEME_DIR.is_dir() and any(THEME_DIR.iterdir())):
        print("  no extensions installed")
    return 0


def cmd_uninstall(a) -> int:
    dest = EXT_DIR / a.id
    if not mf.ID_RE.match(a.id) or not dest.is_dir():
        fail(f"{a.id} is not installed")
    shutil.rmtree(dest)
    desktop = DATA / "applications" / f"dmon-ext-{a.id}.desktop"
    desktop.unlink(missing_ok=True)
    print(f"removed {a.id}")
    return 0


def cmd_panel_snippet(a) -> int:
    m = next((x for x in installed() if x["id"] == a.id), None)
    if not m or m.get("type") != "widget":
        fail(f"{a.id} is not an installed widget")
    iv = m["panel"]["interval"]
    mod = {"exec": f"python3 {Path(m['path']) / m['entry']}", "return-type": "json"}
    if iv != "continuous":
        mod["interval"] = iv
    print(f'Add "custom/{a.id.split(".")[-1]}" to a modules list in ~/.config/sway/waybar/config, and:\n')
    print(f'"custom/{a.id.split(".")[-1]}": ' + json.dumps(mod, indent=2))
    return 0


def build_parser() -> argparse.ArgumentParser:
    ap = argparse.ArgumentParser(prog="dmon sdk", description=__doc__.splitlines()[0],
                                 formatter_class=argparse.RawDescriptionHelpFormatter, epilog=__doc__)
    ap.add_argument("--version", action="version", version=f"dmon sdk {SDK_VERSION} (Core API 1)")
    sub = ap.add_subparsers(dest="cmd", metavar="<command>")
    sp = sub.add_parser("init", help="start a project in a directory")
    sp.add_argument("dir", nargs="?")
    sp.add_argument("--type", choices=mf.TYPES, default="widget")
    sp.add_argument("--name")
    sp.add_argument("--id")
    sp.add_argument("--author")
    sp.set_defaults(fn=cmd_init)
    sp = sub.add_parser("new", help="scaffold a new project")
    sp.add_argument("kind", choices=mf.TYPES + ("extension",))
    sp.add_argument("name")
    sp.add_argument("--dir")
    sp.add_argument("--id")
    sp.add_argument("--author")
    sp.set_defaults(fn=lambda a: cmd_new(_alias(a)))
    for name, fn, h in (("validate", cmd_validate, "check a project"), ("build", cmd_build, "build .dmonext"),
                        ("package", cmd_package, "write a PKGBUILD"), ("test", cmd_test, "run project tests")):
        sp = sub.add_parser(name, help=h)
        sp.add_argument("dir", nargs="?")
        sp.set_defaults(fn=fn)
    sp = sub.add_parser("preview", help="preview a theme or run a widget")
    sp.add_argument("dir", nargs="?")
    sp.add_argument("--seconds", type=float, default=4.0)
    sp.set_defaults(fn=cmd_preview)
    sp = sub.add_parser("install", help="install for this user")
    sp.add_argument("source")
    sp.add_argument("-y", "--yes", action="store_true")
    sp.set_defaults(fn=cmd_install)
    sub.add_parser("list", help="installed extensions").set_defaults(fn=cmd_list)
    sp = sub.add_parser("uninstall", help="remove an installed extension")
    sp.add_argument("id")
    sp.set_defaults(fn=cmd_uninstall)
    sp = sub.add_parser("panel-snippet", help="Waybar module for a widget")
    sp.add_argument("id")
    sp.set_defaults(fn=cmd_panel_snippet)
    return ap


def _alias(a):
    if a.kind == "extension":       # spec name: an extension is a background service
        a.kind = "service"
    return a


def main(argv=None) -> int:
    ap = build_parser()
    a = ap.parse_args(argv)
    if not getattr(a, "fn", None):
        ap.print_help()
        return 0
    return a.fn(a) or 0


if __name__ == "__main__":
    raise SystemExit(main())
