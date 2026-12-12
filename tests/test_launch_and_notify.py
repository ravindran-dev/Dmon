"""Unit tests for Dmon Launch toast matching/spawning and notification chime."""
from __future__ import annotations

import importlib.util
import os
import subprocess
import struct
import sys
import tempfile
import time
import unittest
import wave
from pathlib import Path
from unittest.mock import Mock, patch

REPO = Path(__file__).resolve().parent.parent
sys.path.insert(0, str(REPO / "core/lib"))
sys.path.insert(0, str(REPO / "tests"))

import dmon_launch  # noqa: E402
from test_dmon import Env  # noqa: E402


def _load(name: str, rel: str):
    spec = importlib.util.spec_from_file_location(name, REPO / rel)
    mod = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(mod)
    return mod


DAEMON = REPO / "rust/dmon-daemon/target/release/dmon-daemon"


class LaunchToastTests(unittest.TestCase):
    def test_announce_spawns_detached_toast_for_desktop_app(self):
        with tempfile.TemporaryDirectory() as tmp:
            toast = Path(tmp) / "dmon-run.sh"
            toast.write_text("#!/bin/sh\n")
            app = Mock()
            app.get_id.return_value = "brave-browser.desktop"
            app.get_startup_wm_class.return_value = "brave-browser"
            app.get_executable.return_value = "/usr/bin/brave"
            app.get_commandline.return_value = "brave %U"
            app.get_name.return_value = "Brave"
            app.get_display_name.return_value = "Brave"
            icon = Mock()
            icon.to_string.return_value = "brave-desktop"
            app.get_icon.return_value = icon

            with patch.dict(os.environ, {"WAYLAND_DISPLAY": "wayland-1"}), \
                 patch.object(dmon_launch, "RUNNER", toast), \
                 patch.object(dmon_launch, "_window_snapshot", return_value=("10,20", 10)), \
                 patch.object(dmon_launch.subprocess, "Popen") as popen:
                dmon_launch.announce(app)

            popen.assert_called_once()
            argv = popen.call_args.args[0]
            kwargs = popen.call_args.kwargs
            self.assertEqual(argv[:4], [str(toast), "launch-toast", "--icon", "brave-desktop"])
            self.assertIn("brave-browser", argv[5])
            self.assertEqual(argv[-2:], ["--", "Brave"])
            self.assertEqual(argv[argv.index("--before-ids") + 1], "10,20")
            self.assertEqual(argv[argv.index("--before-focus") + 1], "10")
            self.assertTrue(kwargs["start_new_session"])
            self.assertTrue(kwargs["close_fds"])

    def test_window_snapshot_captures_focus_before_activation(self):
        tree = '{"id":1,"type":"root","nodes":[{"id":3,"type":"workspace","nodes":[{"id":41,"type":"con"}],"floating_nodes":[{"id":42,"type":"floating_con","focused":true}]}]}'
        with patch.dict(os.environ, {"WAYLAND_DISPLAY": "wayland-1"}), \
             patch.object(dmon_launch.shutil, "which", return_value="/usr/bin/swaymsg"), \
             patch.object(dmon_launch.subprocess, "check_output", return_value=tree):
            ids, focused = dmon_launch._window_snapshot()
        self.assertEqual(set(ids.split(",")), {"41", "42"})
        self.assertEqual(focused, 42)

    def test_announce_action_passes_pid_sub_done_and_delay(self):
        with tempfile.TemporaryDirectory() as tmp:
            toast = Path(tmp) / "dmon-run.sh"
            toast.write_text("#!/bin/sh\n")
            with patch.dict(os.environ, {"WAYLAND_DISPLAY": "wayland-1"}), \
                 patch.object(dmon_launch, "RUNNER", toast), \
                 patch.object(dmon_launch.subprocess, "Popen") as popen:
                dmon_launch.announce_action("Applying theme", icon="applications-graphics-symbolic", pid=4321, sub="Applying", done="Done", delay=0.12)

            popen.assert_called_once()
            argv = popen.call_args.args[0]
            self.assertEqual(argv[:2], [str(toast), "launch-toast"])
            self.assertEqual(argv[-2:], ["--", "Applying theme"])
            self.assertIn("--pid", argv)
            self.assertEqual(argv[argv.index("--pid") + 1], "4321")
            self.assertEqual(argv[argv.index("--sub") + 1], "Applying")
            self.assertEqual(argv[argv.index("--done") + 1], "Done")
            self.assertEqual(argv[argv.index("--delay") + 1], "0.12")

class NotificationSoundTests(unittest.TestCase):
    def test_build_notify_sound_creates_smooth_stereo_wav(self):
        bs = _load("build_notify_sound", "scripts/build-notify-sound.py")
        with tempfile.TemporaryDirectory() as tmp:
            wav_path = Path(tmp) / "dmon-notify.wav"
            bs.build(wav_path)
            with wave.open(str(wav_path), "rb") as wf:
                self.assertEqual(wf.getnchannels(), 2)
                self.assertEqual(wf.getsampwidth(), 2)
                self.assertEqual(wf.getframerate(), 48000)
                frames = wf.readframes(wf.getnframes())
            samples = struct.unpack(f"<{len(frames) // 2}h", frames)
            self.assertEqual(samples[0], 0)
            self.assertEqual(samples[-1], 0)
            self.assertLessEqual(max(abs(s) for s in samples), int(0.35 * 32767))

    def test_mako_template_renders_sound_and_silences_dnd(self):
        e = Env()
        e.run("theme", "set", "frost", "--no-reload")
        mako = (e.cfg / "mako/config").read_text()
        self.assertIn("on-notify=exec pw-play", mako)
        self.assertIn("assets/sounds/dmon-notify.wav", mako)
        dnd_section = mako.split("[mode=do-not-disturb]", 1)[1]
        self.assertIn("on-notify=none", dnd_section)


class ScreenshotSoundTests(unittest.TestCase):
    def test_dmon_config_sound_screenshot_defaults_and_toggles(self):
        e = Env()
        self.assertEqual(e.run("config", "get", "sound.screenshot").stdout.strip(), "true")
        e.run("config", "set", "sound.screenshot", "false")
        self.assertEqual(e.run("config", "get", "sound.screenshot").stdout.strip(), "false")
        self.assertIn("screenshot = false", e.run("config", "show").stdout)
        e.run("config", "set", "sound.screenshot", "true")
        self.assertEqual(e.run("config", "get", "sound.screenshot").stdout.strip(), "true")
        bad = subprocess.run(
            [str(REPO / "cli/dmon"), "config", "set", "sound.screenshot", "maybe"],
            env=e.env, text=True, capture_output=True,
        )
        self.assertNotEqual(bad.returncode, 0)

    @unittest.skipUnless(DAEMON.is_file(), "build rust/dmon-daemon first")
    def test_screenshot_script_plays_shutter_when_enabled_only(self):
        script = REPO / "sway/screenshot.sh"
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            home = root / "home"
            cfg = home / ".config/dmon"
            bin_dir = root / "bin"
            home.mkdir()
            cfg.mkdir(parents=True)
            bin_dir.mkdir()
            log = root / "pw-play.log"
            (bin_dir / "grim").write_text("#!/bin/sh\nfor last; do :; done\nprintf image > \"$last\"\n")
            (bin_dir / "pw-play").write_text(f"#!/bin/sh\nprintf '%s\\n' \"$1\" > \"{log}\"\n")
            (bin_dir / "grim").chmod(0o755)
            (bin_dir / "pw-play").chmod(0o755)
            (bin_dir / "slurp").write_text("#!/bin/sh\necho '0,0 10x10'\n")
            (bin_dir / "slurp").chmod(0o755)
            (bin_dir / "wl-copy").write_text("#!/bin/sh\ncat >/dev/null\n")
            (bin_dir / "wl-copy").chmod(0o755)
            (bin_dir / "notify-send").write_text("#!/bin/sh\nexit 0\n")
            (bin_dir / "notify-send").chmod(0o755)
            env = {**os.environ, "HOME": str(home), "XDG_CONFIG_HOME": str(home / ".config"),
                   "DMON_DAEMON": str(DAEMON), "PATH": f"{bin_dir}:{os.environ.get('PATH', '')}"}

            res = subprocess.run(["sh", str(script), "clip"], env=env, capture_output=True, text=True, check=True)
            self.assertEqual(res.returncode, 0)
            deadline = time.monotonic() + 2.0
            while not log.exists() and time.monotonic() < deadline:
                time.sleep(0.02)
            self.assertTrue(log.exists(), "expected pw-play to be invoked")
            self.assertIn("camera-shutter.oga", log.read_text())

            log.unlink()
            (cfg / "config.toml").write_text("[sound]\nscreenshot = false\n")
            subprocess.run(["sh", str(script), "clip"], env=env, capture_output=True, text=True, check=True)
            time.sleep(0.15)
            self.assertFalse(log.exists(), "pw-play should not run when sound.screenshot is false")

class FirefoxThemeTests(unittest.TestCase):
    def test_render_firefox_applies_active_theme_and_supports_webext_vars(self):
        e = Env()
        prof = e.cfg / "mozilla/firefox/test.default"
        prof.mkdir(parents=True)
        (prof / "prefs.js").write_text("")
        e.run("theme", "set", "mono", "--no-reload")
        chrome_css = (prof / "chrome/userChrome.css").read_text()
        self.assertIn("--dmon-bg0: #0A0A0B;", chrome_css)
        self.assertNotIn("@media (prefers-color-scheme:", chrome_css)
        self.assertIn(":root[lwtheme]", chrome_css)
        self.assertIn("--dmon-bg0: var(--lwt-accent-color, #0A0A0B);", chrome_css)
        self.assertIn("--dmon-bg1: var(--toolbar-background-color, #111112);", chrome_css)
        self.assertIn("--dmon-field-focus-text: var(--toolbar-field-text-color-focus,", chrome_css)
        self.assertNotIn("var(--toolbar-bgcolor,", chrome_css)
        self.assertNotIn("var(--toolbar-field-color,", chrome_css)
        self.assertIn("#urlbar-input::placeholder", chrome_css)

    def test_browser_xpi_packs_live_theme_background_script(self):
        import json as _json
        import zipfile as _zipfile
        with tempfile.TemporaryDirectory() as tmp:
            out = Path(tmp) / "dmon-newtab.xpi"
            subprocess.run(["python3", str(REPO / "browser/build.py"), str(out)], check=True, capture_output=True)
            with _zipfile.ZipFile(out) as zf:
                names = set(zf.namelist())
                self.assertIn("bg.js", names)
                self.assertIn("download-progress.js", names)
                manifest = _json.loads(zf.read("manifest.json"))
                self.assertIn("theme", manifest["permissions"])
                self.assertIn("downloads", manifest["permissions"])
                self.assertEqual(manifest["background"]["scripts"], ["bg.js", "download-progress.js"])


class CliSchemeTests(unittest.TestCase):
    def test_match_cli_schemes_handles_lowercase_and_titlecase(self):
        import importlib.machinery as _mach
        loader = _mach.SourceFileLoader("dmon_cli", str(REPO / "cli/dmon"))
        spec = importlib.util.spec_from_loader("dmon_cli", loader)
        cli = importlib.util.module_from_spec(spec)
        loader.exec_module(cli)
        with tempfile.TemporaryDirectory() as tmp:
            home = Path(tmp)
            conf = home / ".gemini/antigravity-cli/settings.json"
            conf.parent.mkdir(parents=True)
            with patch.object(cli, "HOME", home):
                conf.write_text('{"colorScheme": "GitHub Light"}\n')
                cli.match_cli_schemes("dark", quiet=True)
                self.assertEqual(conf.read_text().strip(), '{\n  "colorScheme": "GitHub Dark"\n}')
                cli.match_cli_schemes("light", quiet=True)
                self.assertEqual(conf.read_text().strip(), '{\n  "colorScheme": "GitHub Light"\n}')
                conf.write_text('{"colorScheme": "light"}\n')
                cli.match_cli_schemes("dark", quiet=True)
                self.assertEqual(conf.read_text().strip(), '{\n  "colorScheme": "dark"\n}')


if __name__ == "__main__":
    unittest.main()
