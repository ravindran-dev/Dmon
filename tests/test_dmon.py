"""Dmon test suite (stdlib unittest; no root, never touches the live session).

    python3 -m unittest discover -s tests -v

Every test runs the CLI against a temporary XDG tree, so nothing in
~/.config is read or written.
"""
from __future__ import annotations

import json
import os
import re
import runpy
import shutil
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path
from unittest.mock import Mock, patch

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

    def test_official_themes(self):
        self.assertEqual(THEMES, ["amoled", "aurora", "carbon", "clay", "cyberpunk", "ember", "frost",
                                  "minimal", "mono", "void"])

    def test_tokens_complete_and_hex(self):
        for t in THEMES:
            c = json.loads((REPO / f"branding/themes/{t}.json").read_text())["colors"]
            self.assertEqual(set(c), self.REQUIRED, t)
            for k, v in c.items():
                self.assertRegex(v, r"^#[0-9A-Fa-f]{6}$", f"{t}.{k}")

    def test_frost_text_is_readable(self):
        c = json.loads((REPO / "branding/themes/frost.json").read_text())["colors"]

        def luminance(value):
            parts = (int(value[i:i + 2], 16) / 255 for i in (1, 3, 5))
            r, g, b = (v / 12.92 if v <= 0.04045 else ((v + 0.055) / 1.055) ** 2.4 for v in parts)
            return 0.2126 * r + 0.7152 * g + 0.0722 * b

        for ink in ("fg", "fg2", "fg3", "accent", "success", "warning", "error", "info", "magenta", "cyan"):
            for paper in ("bg0", "surface", "elevated"):
                high, low = sorted((luminance(c[ink]), luminance(c[paper])), reverse=True)
                self.assertGreaterEqual((high + 0.05) / (low + 0.05), 4.5, f"{ink} on {paper}")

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
            mark = (e.cfg / "dmon/theme/panel-mark.svg").read_text()
            self.assertEqual(set(re.findall(r'fill="(#[0-9A-F]+)"', mark)),
                             {tok["colors"]["fg"], tok["colors"]["accent"]})

    def test_gtk_css_parses_with_every_stylesheet(self):
        try:
            import gi
            gi.require_version("Gtk", "3.0")
            from gi.repository import Gtk
        except (ImportError, ValueError):
            self.skipTest("GTK3 bindings not available")
        e = Env()
        installed_bar = e.cfg / "sway/waybar"
        shutil.copytree(REPO / "waybar", installed_bar, ignore=shutil.ignore_patterns("__pycache__"))
        sheets = [installed_bar / "style.css", installed_bar / "popup.css",
                  *sorted(installed_bar.glob("*-popup/styles.css"))]
        for sheet in (REPO / "ai-usage").rglob("*.css"):
            if "dmon-colors.css" in sheet.read_text():
                dest = e.data / "ai-usage" / sheet.relative_to(REPO / "ai-usage")
                dest.parent.mkdir(parents=True, exist_ok=True)
                shutil.copy(sheet, dest)
                sheets.append(dest)
        errors = []
        for theme in THEMES:
            e.run("theme", "set", theme, "--no-reload")
            for sheet in sheets:
                prov = Gtk.CssProvider()
                prov.connect("parsing-error", lambda _p, _sec, err: errors.append(f"{theme}: {sheet}: {err.message}"))
                prov.load_from_path(str(sheet))
        self.assertEqual(errors, [])

    def test_no_hardcoded_hex_left_in_stylesheets(self):
        allowed = {"d98a5f", "c4673c", "a4481c", "f0a27a", "f2bb9c"}   # Claude provider brand colours (ai-usage)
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

    def test_sway_ripple_uses_the_active_theme_accent(self):
        e = Env()
        for theme, accent in (("mono", "#CFCFD2"), ("clay", "#A33D00")):
            with self.subTest(theme=theme):
                e.run("theme", "set", theme, "--no-reload")
                conf = (e.cfg / "sway/dmon-theme.conf").read_text()
                self.assertIn(f"set $dmon_ripple_accent {accent}", conf.splitlines())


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
                     ("config", "show", "--json"), ("boot", "status", "--json"),
                     ("autolock", "status", "--json")):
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

    def test_autolock_toggle_and_helper_script(self):
        e = Env()
        e.run("init")
        self.assertEqual(e.run("autolock").stdout.strip(), "on")
        self.assertTrue(json.loads(e.run("autolock", "status", "--json").stdout)["autolock"])
        helper = REPO / "sway" / "autolock-enabled.sh"
        self.assertEqual(subprocess.run([str(helper)], env=e.env).returncode, 0)

        e.run("autolock", "off")
        self.assertEqual(e.run("autolock").stdout.strip(), "off")
        self.assertEqual(e.run("config", "get", "lock.autolock").stdout.strip(), "false")
        self.assertEqual(subprocess.run([str(helper)], env=e.env).returncode, 1)

        out = json.loads(e.run("autolock", "toggle", "--json").stdout)
        self.assertTrue(out["autolock"])
        self.assertEqual(e.run("autolock").stdout.strip(), "on")
        self.assertEqual(subprocess.run([str(helper)], env=e.env).returncode, 0)

        self.assertEqual(e.run("config", "set", "lock.autolock", "maybe", check=False).returncode, 2)

    def test_reload_components_skips_usr2_after_sway_reload(self):
        mod = runpy.run_path(str(CLI))
        calls = []

        def fake_run(cmd, **_kw):
            calls.append(cmd)
            return Mock(returncode=0, stdout="", stderr="")

        with patch.dict(mod["reload_components"].__globals__,
                        sway_running=lambda: True, run=fake_run, have=lambda _c: False,
                        restart_popups=lambda: "restarted"):
            res = mod["reload_components"](quiet=True)

        self.assertEqual(res["sway"], "reloaded")
        self.assertEqual(res["waybar"], "restarted")
        self.assertNotIn(["pkill", "-USR2", "-x", "waybar"], calls)

        calls.clear()
        with patch.dict(mod["reload_components"].__globals__,
                        sway_running=lambda: False, run=fake_run, have=lambda _c: False,
                        restart_popups=lambda: "restarted"):
            res = mod["reload_components"](quiet=True)

        self.assertEqual(res["waybar"], "reloaded")
        self.assertIn(["pkill", "-USR2", "-x", "waybar"], calls)

    def test_reload_syncs_apps_for_light_theme_and_sway_respects_tokens(self):
        mod = runpy.run_path(str(CLI))
        seen = []
        args = Mock(json=True)
        with patch.dict(
            mod["cmd_reload"].__globals__,
            load_config=lambda: {"appearance": {"theme": "frost", "motion": "full"}},
            validate_config=lambda _c: [],
            load_theme=lambda _n: {"id": "frost", "mode": "light"},
            render_theme=lambda _n: [],
            reload_components=lambda quiet=False: {"sway": "reloaded"},
            match_cli_schemes=lambda mode, quiet=False: seen.append(("cli", mode, quiet)),
            match_apps=lambda mode, quiet=False: seen.append(("apps", mode, quiet)),
            emit_json=lambda _r: None,
        ):
            self.assertEqual(mod["cmd_reload"](args), 0)
        self.assertEqual(seen, [("cli", "light", True), ("apps", "light", True)])

        sway_cfg = (REPO / "sway/config").read_text()
        self.assertNotIn("exec_always gsettings set org.gnome.desktop.interface color-scheme prefer-dark\n", sway_cfg)
        self.assertIn("prefer-$mode", sway_cfg)


class PopupPlacement(unittest.TestCase):
    def test_popup_handoff_closes_old_window_before_publishing_new_pid(self):
        present = runpy.run_path(str(REPO / "waybar/scripts/popup_warm.py"))["present"]
        with tempfile.TemporaryDirectory() as directory:
            old = Path(directory) / "calendar-popup.pid"
            new = Path(directory) / "power-popup.pid"
            old.write_text("100")

            def close(_pid, _signal):
                old.unlink()

            def show():
                self.assertFalse(old.exists())
                self.assertEqual(new.read_text(), str(os.getpid()))

            with patch.dict(present.__globals__, active_pid=lambda path: 100 if path.exists() else None):
                with patch("os.kill", side_effect=close) as kill:
                    present(Mock(show_animated=show), new)
            kill.assert_called_once()

    def test_right_edge_clamp_uses_logical_output_width(self):
        try:
            motion = runpy.run_path(str(REPO / "waybar/scripts/popup_motion.py"))
        except (ImportError, ValueError) as error:
            self.skipTest(str(error))
        margin = motion["_margin_end"]
        self.assertEqual(margin(1920, 1785, 412, 10), 10)
        self.assertEqual(margin(1280, 1145, 412, 10), 10)
        self.assertEqual(margin(1920, 1280, 400, 10), 440)
        self.assertEqual(margin(320, 280, 400, 10), 0)

    def test_clock_anchor_uses_live_bar_extent_without_probes(self):
        try:
            anchor = runpy.run_path(str(REPO / "waybar/scripts/bar_anchor.py"))
        except (ImportError, ValueError) as error:
            self.skipTest(str(error))
        center = anchor["button_center_x"]
        with patch.dict(center.__globals__, _text_width=lambda *_: 100, _ipc_query=lambda _: {}):
            with patch("subprocess.check_output") as probe:
                wide = center("calendar", 1920, extent={"x": 10, "width": 1900})
                scaled = center("calendar", 1280, extent={"x": 10, "width": 1260})
            probe.assert_not_called()
        self.assertEqual(wide, 1920 / 2 + 63)
        self.assertEqual(scaled, 1280 / 2 + 63)
        self.assertEqual(anchor["resolve_button_key"]("netspeed_popup.py"), "wifi")


class GpuPanel(unittest.TestCase):
    SCRIPT = REPO / "waybar/scripts/gpu-status.py"

    def test_status_reads_gpu_and_audio_without_starting_processes(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            for address, pci_class, state in (("0000:01:00.0", "0x030000", "suspended"),
                                              ("0000:01:00.1", "0x040300", "active")):
                device = root / address
                (device / "power").mkdir(parents=True)
                (device / "vendor").write_text("0x10de")
                (device / "class").write_text(pci_class)
                (device / "power/runtime_status").write_text(state)
                (device / "power/control").write_text("auto")
                (device / "driver").symlink_to(root / "nvidia")
            module = runpy.run_path(str(self.SCRIPT))
            with patch.dict(module["nvidia_gpu"].__globals__, PCI=root), patch("subprocess.run") as run:
                gpu = module["nvidia_gpu"]()
                value, css_class, tooltip = module["status"](gpu)
            self.assertEqual((value, css_class), ("sleep", "suspended"))
            self.assertIn("HDMI audio · active", tooltip)
            run.assert_not_called()

    def test_click_targets_gpu_helper_and_selected_pci_device(self):
        toggle = runpy.run_path(str(self.SCRIPT))["toggle_gpu"]
        gpu = Path("/sys/bus/pci/devices/0000:01:00.0")
        with tempfile.TemporaryDirectory() as directory:
            helper = Path(directory) / "dmon-gpu-control"
            helper.touch()
            with patch.dict(toggle.__globals__, HELPER=helper), patch("subprocess.run") as run:
                self.assertEqual(toggle(gpu), 0)
            run.assert_called_once_with(
                ["pkexec", "--disable-internal-agent", str(helper), gpu.name, "toggle"],
                capture_output=True, text=True, timeout=15, check=True,
            )

    def test_telemetry_runs_only_when_explicitly_awake(self):
        status = runpy.run_path(str(self.SCRIPT))["status"]
        with tempfile.TemporaryDirectory() as directory:
            gpu = Path(directory) / "0000:01:00.0"
            power = gpu / "power"
            power.mkdir(parents=True)
            (power / "runtime_status").write_text("active")
            (power / "control").write_text("auto")
            with patch("subprocess.run") as run:
                self.assertEqual(status(gpu)[:2], ("awake", "active"))
                run.assert_not_called()
                (power / "control").write_text("on")
                run.return_value.stdout = "8, 47\n"
                self.assertEqual(status(gpu)[:2], ("8% 47°C", "forced-on"))
                self.assertIn(f"--id={gpu.name}", run.call_args.args[0])

    def test_privileged_helper_toggles_only_valid_nvidia_display_function(self):
        set_policy = runpy.run_path(str(REPO / "nvidia/dmon-gpu-control"))["set_policy"]
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            gpu = root / "0000:01:00.0"
            (gpu / "power").mkdir(parents=True)
            control = gpu / "power/control"
            control.write_text("auto")
            (gpu / "vendor").write_text("0x10de")
            (gpu / "class").write_text("0x030000")
            (gpu / "driver").symlink_to(root / "nvidia")
            with patch.dict(set_policy.__globals__, PCI=root, LOCK_DIR=root), patch("subprocess.run") as run:
                run.return_value.returncode = 0
                self.assertEqual(set_policy(gpu.name, "toggle"), "on")
                self.assertEqual(control.read_text(), "on")
                self.assertEqual(set_policy(gpu.name, "toggle"), "auto")
                self.assertEqual(control.read_text(), "auto")
                (gpu / "class").write_text("0x040300")
                with self.assertRaises(ValueError):
                    set_policy(gpu.name, "on")
                with self.assertRaises(ValueError):
                    set_policy("../not-a-pci-device", "on")
            self.assertEqual([call.args[0][1] for call in run.call_args_list], ["is-active", "stop"])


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

    def test_shutdown_and_reboot_preview_dry_run_passes_mode(self):
        env = Env()
        for mode in ("shutdown", "reboot"):
            r = env.run("boot", "preview", "--mode", mode)
            self.assertIn(f"--preview={mode}", r.stdout)
            r = subprocess.run(
                ["bash", str(REPO / "boot/install-boot-splash.sh"), f"--preview={mode}", "--dry-run"],
                capture_output=True, text=True, check=True,
            )
            self.assertIn(f"preview Plymouth in {mode} mode", r.stdout)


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
