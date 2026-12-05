"""Dmon test suite (stdlib unittest; no root, never touches the live session).

    python3 -m unittest discover -s tests -v

Every test runs the CLI against a temporary XDG tree, so nothing in
~/.config is read or written.
"""
from __future__ import annotations

import json
import os
import re
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

REPO = Path(__file__).resolve().parent.parent
CLI = REPO / "cli" / "dmon"
THEMES = sorted(p.stem for p in (REPO / "branding/themes").glob("*.json"))


def lum(h):
    c = [int(h.lstrip("#")[i:i + 2], 16) / 255 for i in (0, 2, 4)]
    c = [x / 12.92 if x <= 0.03928 else ((x + 0.055) / 1.055) ** 2.4 for x in c]
    return 0.2126 * c[0] + 0.7152 * c[1] + 0.0722 * c[2]


def contrast(a, b):
    la, lb = sorted([lum(a), lum(b)], reverse=True)
    return (la + 0.05) / (lb + 0.05)


class Env:
    def __init__(self):
        self.tmp = tempfile.TemporaryDirectory()
        root = Path(self.tmp.name)
        self.cfg, self.data, self.state = root / "config", root / "data", root / "state"
        for d in (self.cfg, self.data, self.state):
            d.mkdir()
        self.env = {**os.environ, "XDG_CONFIG_HOME": str(self.cfg), "XDG_DATA_HOME": str(self.data),
                    "XDG_STATE_HOME": str(self.state), "NO_COLOR": "1"}
        self.env.pop("SWAYSOCK", None)

    def run(self, *args, check=True, stdin=None):
        r = subprocess.run([sys.executable, str(CLI), *args], env=self.env, capture_output=True,
                           text=True, input=stdin)
        if check and r.returncode != 0:
            raise AssertionError(f"dmon {' '.join(args)} -> {r.returncode}\n{r.stdout}\n{r.stderr}")
        return r


class ThemeTokens(unittest.TestCase):
    REQUIRED = {"bg0", "bg1", "surface", "elevated", "border", "faint", "fg", "fg2", "fg3", "accent",
                "accent_hover", "on_accent", "success", "warning", "error", "info", "magenta", "cyan",
                "overlay", "shadow"}

    def test_seven_official_themes(self):
        self.assertEqual(THEMES, ["amoled", "aurora", "carbon", "ember", "frost", "mono", "void"])

    def test_tokens_complete_and_hex(self):
        for t in THEMES:
            c = json.loads((REPO / f"branding/themes/{t}.json").read_text())["colors"]
            self.assertEqual(set(c), self.REQUIRED, t)
            for k, v in c.items():
                self.assertRegex(v, r"^#[0-9A-Fa-f]{6}$", f"{t}.{k}")

    def test_void_matches_brand_spec(self):
        c = json.loads((REPO / "branding/themes/void.json").read_text())["colors"]
        spec = {"bg0": "#090B0E", "bg1": "#101419", "surface": "#181D24", "elevated": "#222831",
                "accent": "#B8F53D", "accent_hover": "#CCFF65", "fg": "#F4F6F8", "fg2": "#A4ADB8",
                "fg3": "#747E8A", "border": "#2A323C", "success": "#48D597", "warning": "#F5C451",
                "error": "#F87171", "info": "#79AAFF"}
        for k, v in spec.items():
            self.assertEqual(c[k].upper(), v, k)

    def test_wcag_aa_text_contrast(self):
        for t in THEMES:
            c = json.loads((REPO / f"branding/themes/{t}.json").read_text())["colors"]
            for k in ("fg", "fg2"):
                self.assertGreaterEqual(contrast(c[k], c["bg1"]), 4.5, f"{t}: {k} on bg1")
            # muted text: AA on the primary background. The brand-specified Void
            # muted (#747E8A) is 4.48:1 on bg1 - documented in docs/design-system.md.
            self.assertGreaterEqual(contrast(c["fg3"], c["bg0"]), 4.5, f"{t}: fg3 on bg0")
            self.assertGreaterEqual(contrast(c["fg3"], c["bg1"]), 4.4, f"{t}: fg3 on bg1")
            self.assertGreaterEqual(contrast(c["on_accent"], c["accent"]), 4.5, f"{t}: on_accent")
            self.assertGreaterEqual(contrast(c["accent"], c["bg1"]), 3.0, f"{t}: accent as UI colour")


class Rendering(unittest.TestCase):
    def test_every_theme_renders_without_leftover_placeholders(self):
        e = Env()
        for t in THEMES:
            e.run("theme", "set", t, "--no-reload")
            for f in e.cfg.rglob("*"):
                if f.is_file():
                    self.assertNotIn("{{", f.read_text(), f"{t}: {f}")
            tok = json.loads((e.cfg / "dmon/theme/tokens.json").read_text())
            self.assertEqual(tok["id"], t)
            self.assertEqual(len(tok["ansi"]), 16)

    def test_gtk_css_parses_with_every_stylesheet(self):
        try:
            import gi
            gi.require_version("Gtk", "3.0")
            from gi.repository import Gtk
        except (ImportError, ValueError):
            self.skipTest("GTK3 bindings not available")
        e = Env()
        e.run("theme", "set", "frost", "--no-reload")
        colors = e.cfg / "dmon/theme/colors.css"
        sheets = [p for p in REPO.rglob("*.css") if "dmon-colors.css" in p.read_text() and "templates" not in p.parts]
        self.assertGreater(len(sheets), 10)
        errors = []
        with tempfile.TemporaryDirectory() as d:
            (Path(d) / "dmon-colors.css").symlink_to(colors)
            for sheet in sheets:
                (Path(d) / "s.css").write_text(sheet.read_text())
                prov = Gtk.CssProvider()
                prov.connect("parsing-error", lambda p, sec, err, s=sheet: errors.append(f"{s}: {err.message}"))
                prov.load_from_path(str(Path(d) / "s.css"))
        self.assertEqual(errors, [])

    def test_no_hardcoded_hex_left_in_stylesheets(self):
        allowed = {"d98a5f", "c4673c", "f0a27a", "f2bb9c"}   # Claude provider brand colours (ai-usage)
        for sheet in REPO.rglob("*.css"):
            if "colors.css" not in sheet.read_text() or "templates" in sheet.parts:
                continue
            for h in re.findall(r"#([0-9a-fA-F]{6})\b", sheet.read_text()):
                self.assertIn(h.lower(), allowed, f"{sheet}: #{h}")

    def test_wofi_stylesheets_import_theme_absolutely(self):
        # wofi loads CSS with gtk_css_provider_load_from_data: a relative
        # @import resolves against the CWD and silently drops every colour.
        for p in ("wofi/style.css", "applications/wofi/style.css", "waybar/network-popup.css"):
            text = (REPO / p).read_text()
            self.assertIn('@import url("file:///', text, p)
            self.assertNotIn('@import url("dmon-colors.css")', text, p)

    def test_panel_icons_follow_theme_and_keep_spacing(self):
        cfg = (REPO / "waybar/config").read_text()
        self.assertNotIn("#cfcfd2", cfg)          # icon colour comes from the theme
        # every icon span carries its own gap: "<glyph> </span>", never "</span> "
        self.assertNotRegex(cfg, r"Nerd Font' fgalpha='78%'>[^<]*[^ ]</span> ")

    def test_sway_theme_puts_accent_on_focused_window(self):
        e = Env()
        e.run("theme", "set", "void", "--no-reload")
        conf = (e.cfg / "sway/dmon-theme.conf").read_text()
        self.assertRegex(conf, r"client\.focused\s+#B8F53D")


class Cli(unittest.TestCase):
    def test_version_and_help(self):
        e = Env()
        self.assertIn("dmon", e.run("--version").stdout)
        self.assertIn("own your space", e.run("--help").stdout)

    def test_unknown_theme_is_usage_error(self):
        self.assertEqual(Env().run("theme", "set", "nope", check=False).returncode, 2)

    def test_config_validation(self):
        e = Env()
        e.run("init")
        self.assertEqual(e.run("config", "set", "appearance.motion", "wild", check=False).returncode, 2)
        self.assertEqual(e.run("config", "set", "bogus.key", "1", check=False).returncode, 2)
        e.run("config", "set", "appearance.motion", "reduced")
        self.assertEqual(e.run("config", "get", "appearance.motion").stdout.strip(), "reduced")

    def test_broken_toml_is_reported_not_crashing(self):
        e = Env()
        (e.cfg / "dmon").mkdir()
        (e.cfg / "dmon/config.toml").write_text("[appearance\ntheme=")
        r = e.run("theme", check=False)
        self.assertEqual(r.returncode, 1)
        self.assertIn("invalid TOML", r.stderr)

    def test_json_outputs_parse(self):
        e = Env()
        e.run("init")
        for args in (("theme", "list", "--json"), ("status", "--json"), ("doctor", "--json"),
                     ("config", "show", "--json"), ("boot", "status", "--json")):
            r = e.run(*args, check=False)
            json.loads(r.stdout)

    def test_backup_restore_roundtrip(self):
        e = Env()
        e.run("init")
        (e.cfg / "sway").mkdir(exist_ok=True)
        (e.cfg / "sway/config").write_text("original\n")
        e.run("backup")
        arc = sorted((e.state / "dmon/backups").glob("*.tar.gz"))[-1]
        self.assertEqual(oct(arc.stat().st_mode & 0o777), "0o600")
        (e.cfg / "sway/config").write_text("changed\n")
        e.run("restore", str(arc), "--yes")
        self.assertEqual((e.cfg / "sway/config").read_text(), "original\n")
        # restore keeps a backup of the state it replaced
        self.assertGreaterEqual(len(list((e.state / "dmon/backups").glob("*.tar.gz"))), 2)

    def test_restore_refuses_foreign_archive(self):
        import tarfile
        e = Env()
        evil = Path(e.tmp.name) / "evil.tar.gz"
        src = Path(e.tmp.name) / "ssh"
        src.mkdir()
        (src / "authorized_keys").write_text("x")
        with tarfile.open(evil, "w:gz") as t:
            t.add(src, arcname="ssh")
        r = e.run("restore", str(evil), "--yes", check=False)
        self.assertNotEqual(r.returncode, 0)
        self.assertFalse((e.cfg / "ssh").exists())

    def test_restore_without_tty_requires_yes(self):
        e = Env()
        e.run("init")
        e.run("backup")
        arc = sorted((e.state / "dmon/backups").glob("*.tar.gz"))[-1]
        r = e.run("restore", str(arc), check=False, stdin="")
        self.assertEqual(r.returncode, 1)


class BootSplash(unittest.TestCase):
    THEME = REPO / "boot/plymouth/dmon"

    def test_script_has_no_placeholders_and_images_exist(self):
        script = (self.THEME / "dmon.script").read_text()
        self.assertNotIn("@", re.sub(r"#.*", "", script))
        names = set(re.findall(r'img\("([a-z0-9-]+)"\)', script))
        for prefix in ("reveal", "sweep", "lines", "tile"):
            self.assertTrue(any(p.name.startswith(prefix) for p in self.THEME.glob("*.png")))
        for n in names:
            for pre in ("", "x2-"):
                self.assertTrue((self.THEME / f"{pre}{n}.png").exists(), f"{pre}{n}.png")

    def test_no_fabricated_progress(self):
        script = (self.THEME / "dmon.script").read_text()
        self.assertNotIn("SetBootProgressFunction", script)
        code = re.sub(r"#.*", "", script)
        self.assertNotRegex(code, r"%\s*\"|percent")

    def test_fast_boot_plan_keeps_a_rescue_image(self):
        sh = (REPO / "boot/install-boot-splash.sh").read_text()
        # the working image is copied and its GRUB entry written before the rebuild
        self.assertLess(sh.index('do_ install -Dm644 "$src" "$rescue_uki"'), sh.rindex("rebuild_initramfs\nif ((fast"))
        self.assertIn("restored the previous image", sh)
        self.assertTrue((REPO / "boot/plymouth/dmon/dmon-stub.bmp").read_bytes().startswith(b"BM"))
        self.assertIn("\nstub = 0;", (REPO / "boot/plymouth/dmon/dmon.script").read_text())

    def test_installer_dry_run_changes_nothing(self):
        r = subprocess.run(["bash", str(REPO / "boot/install-boot-splash.sh"), "--dry-run"],
                           capture_output=True, text=True)
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertIn("would run", r.stdout)


class Brand(unittest.TestCase):
    def test_master_svgs_and_png_sizes(self):
        b = REPO / "assets/brand"
        for name in ("dmon-mark", "dmon-mark-light", "dmon-mark-white", "dmon-mark-black", "dmon-mark-accent",
                     "dmon-symbolic", "dmon-app-icon", "dmon-lockup-horizontal", "dmon-lockup-vertical",
                     "dmon-wordmark", "dmon-awakening", "favicon"):
            self.assertTrue((b / "svg" / f"{name}.svg").exists(), name)
        for s in (16, 24, 32, 48, 64, 128, 256, 512, 1024):
            self.assertTrue((b / f"png/app-icon/dmon-{s}.png").exists(), s)

    def test_symbolic_icon_is_single_colour(self):
        svg = (REPO / "assets/brand/svg/dmon-symbolic.svg").read_text()
        self.assertEqual(set(re.findall(r'(?:fill|stroke)="([^"]+)"', svg)) - {"none"}, {"currentColor"})


if __name__ == "__main__":
    unittest.main()
