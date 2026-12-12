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


class LaunchToastTests(unittest.TestCase):
    def test_matches_window_handles_brave_chatgpt_title_and_initial_focus(self):
        lt = _load("launch_toast", "sway/launch-toast.py")
        tokens = ["brave", "brave-browser"]
        unrelated = {"change": "new", "container": {"id": 10, "app_id": "kitty", "window_properties": {}}}
        brave_x11 = {
            "change": "focus",
            "container": {"id": 22, "app_id": None, "window_properties": {"class": "Brave-browser", "instance": "brave-browser"}},
        }
        self.assertFalse(lt.matches_window(tokens, unrelated))
        self.assertFalse(lt.matches_window(tokens, brave_x11, initial_focus_id=22))
        self.assertTrue(lt.matches_window(tokens, brave_x11, initial_focus_id=99))
        self.assertTrue(lt.matches_window([], unrelated))

        chatgpt_chromium = {
            "change": "title",
            "container": {"id": 33, "app_id": "org.chromium.Chromium", "name": "ChatGPT", "window_properties": {}},
        }
        self.assertTrue(lt.matches_window(["chatgpt"], chatgpt_chromium, initial_focus_id=33))

    def test_announce_spawns_detached_toast_for_desktop_app(self):
        with tempfile.TemporaryDirectory() as tmp:
            toast = Path(tmp) / "launch-toast.py"
            toast.write_text("#!/usr/bin/env python3\n")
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
                 patch.object(dmon_launch, "TOAST", toast), \
                 patch.object(dmon_launch, "_window_snapshot", return_value=("10,20", 10)), \
                 patch.object(dmon_launch.subprocess, "Popen") as popen:
                dmon_launch.announce(app)

            popen.assert_called_once()
            argv = popen.call_args.args[0]
            kwargs = popen.call_args.kwargs
            self.assertEqual(argv[:4], ["python3", str(toast), "Brave", "--icon"])
            self.assertEqual(argv[4], "brave-desktop")
            self.assertIn("brave-browser", argv[6])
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

    def test_poll_stops_for_an_existing_single_instance_window(self):
        lt = _load("launch_toast", "sway/launch-toast.py")
        watcher = Mock(state="loading", before_ids={20, 41}, tokens=["gaming"], initial_focus_id=20)
        watcher.args.single_instance_id = "org.dmon.Gaming"
        watcher.args.pid = 0
        other = (20, {"id": 20, "app_id": "gaming-browser", "focused": True})
        gaming = (41, {"id": 41, "app_id": "org.dmon.Gaming", "focused": False})
        with patch.object(lt, "_tree_windows", side_effect=[[other], [other, gaming]]):
            self.assertTrue(lt.Toast.check_windows(watcher))
            watcher.finish.assert_not_called()
            self.assertFalse(lt.Toast.check_windows(watcher))
        watcher.finish.assert_called_once_with()

    def test_poll_recovers_focus_event_that_preceded_subscription(self):
        lt = _load("launch_toast", "sway/launch-toast.py")
        watcher = Mock(state="loading", before_ids={10, 20}, tokens=["brave"], initial_focus_id=10)
        watcher.args.single_instance_id = ""
        watcher.args.pid = 0
        focused = {"id": 20, "app_id": "brave-browser", "focused": True}
        with patch.object(lt, "_tree_windows", return_value=[(20, focused)]):
            self.assertFalse(lt.Toast.check_windows(watcher))
        watcher.finish.assert_called_once_with()

    def test_announce_action_passes_pid_sub_done_and_delay(self):
        with tempfile.TemporaryDirectory() as tmp:
            toast = Path(tmp) / "launch-toast.py"
            toast.write_text("#!/usr/bin/env python3\n")
            with patch.dict(os.environ, {"WAYLAND_DISPLAY": "wayland-1"}), \
                 patch.object(dmon_launch, "TOAST", toast), \
                 patch.object(dmon_launch.subprocess, "Popen") as popen:
                dmon_launch.announce_action("Applying theme", icon="applications-graphics-symbolic", pid=4321, sub="Applying", done="Done", delay=0.12)

            popen.assert_called_once()
            argv = popen.call_args.args[0]
            self.assertEqual(argv[:3], ["python3", str(toast), "Applying theme"])
            self.assertIn("--pid", argv)
            self.assertEqual(argv[argv.index("--pid") + 1], "4321")
            self.assertEqual(argv[argv.index("--sub") + 1], "Applying")
            self.assertEqual(argv[argv.index("--done") + 1], "Done")
            self.assertEqual(argv[argv.index("--delay") + 1], "0.12")

    def test_popups_compile_and_export_launch_helpers(self):
        hub = _load("hub_popup", "waybar/hub-popup/hub_popup.py")
        launcher = _load("launcher_popup", "waybar/launcher-popup/launcher_popup.py")
        self.assertTrue(callable(hub.announce))
        self.assertTrue(callable(hub.announce_action))
        self.assertTrue(callable(hub.announce_uri))
        self.assertTrue(callable(launcher.announce))
        self.assertTrue(callable(launcher.announce_cmd))
        self.assertTrue(callable(launcher.announce_uri))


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
                   "PATH": f"{bin_dir}:{os.environ.get('PATH', '')}"}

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

    def test_hub_exposes_screenshot_sound_setting(self):
        hub = _load("hub_popup", "waybar/hub-popup/hub_popup.py")
        ids = {item.id for item in hub.INTERNAL}
        self.assertIn("@screenshot-sound", ids)
        self.assertIn("camera-photo-symbolic", hub.SYMBOLS)
        with tempfile.TemporaryDirectory() as tmp:
            cfg_root = Path(tmp)
            with patch.object(hub, "CONFIG", cfg_root):
                self.assertTrue(hub.Hub.screenshot_sound_enabled(object()))
                (cfg_root / "dmon").mkdir()
                (cfg_root / "dmon/config.toml").write_text("[sound]\nscreenshot = false\n")
                self.assertFalse(hub.Hub.screenshot_sound_enabled(object()))
                (cfg_root / "dmon/config.toml").write_text("[sound]\nscreenshot = true\n")
                self.assertTrue(hub.Hub.screenshot_sound_enabled(object()))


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


class DeviceMonitorTests(unittest.TestCase):
    def test_classify_and_coalesce_usb_devices_and_retain_remove_label(self):
        dm = _load("device_monitor", "sway/device-monitor.py")
        self.assertEqual(dm.usb_port_key("/devices/pci0000:00/usb1/1-2/1-2:1.0/host0/block/sda/sda1"), "1-2")
        self.assertEqual(dm.usb_port_key("/devices/pci0000:00/usb1/1-2/1-2.3/1-2.3:1.0/input/input9/event8"), "1-2.3")

        hub = {"ACTION": "add", "SUBSYSTEM": "usb", "DEVTYPE": "usb_device", "DEVPATH": "/devices/pci0/usb1/1-1",
               "ID_USB_INTERFACES": ":090000:", "ID_MODEL": "USB2.0 Hub"}
        self.assertIsNone(dm.classify_event(hub))

        emitted = []
        tracker = dm.DeviceTracker(emit=lambda *a, **kw: emitted.append((a, kw)))

        # Simulate pendrive plug-in: usb_device + disk + labeled partition within 100ms
        tracker.feed({"ACTION": "add", "SUBSYSTEM": "usb", "DEVTYPE": "usb_device",
                      "DEVPATH": "/devices/pci0/usb2/2-1", "ID_MODEL": "Ultra_Fit"}, now=10.0)
        tracker.feed({"ACTION": "add", "SUBSYSTEM": "block", "DEVTYPE": "disk", "ID_BUS": "usb",
                      "DEVPATH": "/devices/pci0/usb2/2-1/2-1:1.0/host1/block/sda", "ID_MODEL": "Ultra_Fit"}, now=10.05)
        tracker.feed({"ACTION": "add", "SUBSYSTEM": "block", "DEVTYPE": "partition", "ID_BUS": "usb",
                      "DEVPATH": "/devices/pci0/usb2/2-1/2-1:1.0/host1/block/sda/sda1",
                      "ID_FS_LABEL": "MY\\x20DRIVE"}, now=10.1)
        tracker.flush(now=10.2)
        self.assertEqual(emitted, [])
        tracker.flush(now=10.4)
        self.assertEqual(emitted, [])
        tracker.flush(now=11.0)
        self.assertEqual(emitted, [(("MY DRIVE", "Connected", "drive-removable-media"), {"warn": False})])

        # Simulate unplug where only usb_device remove lacks label
        emitted.clear()
        tracker.feed({"ACTION": "remove", "SUBSYSTEM": "usb", "DEVTYPE": "usb_device",
                      "DEVPATH": "/devices/pci0/usb2/2-1"}, now=20.0)
        tracker.flush(now=21.0)
        self.assertEqual(emitted, [(("MY DRIVE", "Disconnected", "drive-removable-media"), {"warn": True})])

    def test_classify_mouse_keyboard_ethernet_and_wired_carrier(self):
        dm = _load("device_monitor", "sway/device-monitor.py")
        hid_usb = {
            "ACTION": "add", "SUBSYSTEM": "usb", "DEVTYPE": "usb_device",
            "DEVPATH": "/devices/pci0/usb1/1-3", "ID_USB_INTERFACES": ":030102:",
            "ID_MODEL": "G304",
        }
        self.assertIsNone(dm.classify_event(hid_usb))

        # Also test sysfs bInterfaceClass fallback when ID_USB_INTERFACES is absent
        with tempfile.TemporaryDirectory() as sys_tmp:
            sys_root = Path(sys_tmp)
            usb_dir = sys_root / "devices/pci0/usb3/3-1"
            (usb_dir / "3-1:1.0").mkdir(parents=True)
            (usb_dir / "3-1:1.0/bInterfaceClass").write_text("03\n")
            hid_sysfs = {"ACTION": "add", "SUBSYSTEM": "usb", "DEVTYPE": "usb_device",
                         "DEVPATH": "/devices/pci0/usb3/3-1"}
            self.assertIsNone(dm.classify_event(hid_sysfs, sys_root))

        # Test seeding pre-existing mouse so unplug reports mouse name instead of USB Device
        emitted = []
        tracker = dm.DeviceTracker(emit=lambda *a, **kw: emitted.append((a, kw)))
        tracker.seed_from_export_db(
            "E: DEVPATH=/devices/pci0/usb3/3-1/3-1:1.0/0003/input/input36/event4\n"
            "E: DEVNAME=/dev/input/event4\n"
            "E: SUBSYSTEM=input\n"
            "E: ID_BUS=usb\n"
            "E: ID_INPUT_MOUSE=1\n"
            "E: NAME=\"SIGMACHIP Usb Mouse\"\n"
        )
        tracker.feed({"ACTION": "remove", "SUBSYSTEM": "input", "DEVNAME": "/dev/input/event4",
                      "DEVPATH": "/devices/pci0/usb3/3-1/3-1:1.0/0003/input/input36/event4",
                      "ID_BUS": "usb", "ID_INPUT_MOUSE": "1"}, now=30.0)
        tracker.feed({"ACTION": "remove", "SUBSYSTEM": "usb", "DEVTYPE": "usb_device",
                      "DEVPATH": "/devices/pci0/usb3/3-1"}, now=30.05)
        tracker.flush(now=31.0)
        self.assertEqual(emitted, [(("SIGMACHIP Usb Mouse", "Disconnected", "input-mouse"), {"warn": True})])

        mouse = dm.classify_event({
            "ACTION": "add", "SUBSYSTEM": "input", "DEVNAME": "/dev/input/event7",
            "ID_BUS": "usb", "ID_INPUT_MOUSE": "1", "ID_VENDOR": "Logitech", "ID_MODEL": "G304",
            "DEVPATH": "/devices/pci0/usb1/1-3/1-3:1.0/input/input7/event7",
        })
        self.assertEqual(mouse, ("usb:1-3", 3, "Logitech G304", "input-mouse"))

        kbd = dm.classify_event({
            "ACTION": "add", "SUBSYSTEM": "input", "DEVNAME": "/dev/input/event8",
            "ID_BUS": "bluetooth", "ID_INPUT_KEYBOARD": "1", "NAME": '"Keychron K2"',
            "UNIQ": "aa:bb:cc", "DEVPATH": "/devices/virtual/misc/uhid/input8/event8",
        })
        self.assertEqual(kbd, ("bt:aa:bb:cc", 3, "Keychron K2", "input-keyboard"))

        with tempfile.TemporaryDirectory() as tmp:
            net = Path(tmp)
            for name, dev, wifi, carrier in (("lo", False, False, "1"), ("wlo1", True, True, "1"), ("eno1", True, False, "1")):
                d = net / name
                d.mkdir()
                if dev:
                    (d / "device").mkdir()
                if wifi:
                    (d / "wireless").mkdir()
                (d / "carrier").write_text(carrier)
            self.assertEqual(dm.wired_carriers(net), {"eno1": 1})


if __name__ == "__main__":
    unittest.main()
