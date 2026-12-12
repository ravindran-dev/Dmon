from contextlib import closing
import json
from pathlib import Path
import sqlite3
import subprocess
import sys
import tempfile
import unittest
from unittest.mock import MagicMock, patch
from urllib.error import HTTPError
from urllib.parse import parse_qs, urlsplit

ROOT = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(ROOT / "core/lib"))

import dmon_gaming as gaming
import dmon_gaming_art as art
import dmon_gaming_library as library
import dmon_gaming_stores as stores
from dmon_gaming_diagnostics import session_log


class GamingTests(unittest.TestCase):
    def test_local_install_discovery_tracks_manifests_and_launch_identity(self):
        with tempfile.TemporaryDirectory() as tmp, patch.dict("os.environ", {"LEGENDARY_CONFIG_PATH": ""}):
            home = Path(tmp)
            config, data = home / ".config", home / ".local/share"
            games = home / "Games"
            location = games / "Test game"
            location.mkdir(parents=True)
            launcher = location / "Portable.AppImage"
            launcher.write_bytes(b"\x7fELF\x00\x00\x00\x00AI\x02")
            launcher.chmod(0o700)
            unregistered = location / "utility"
            unregistered.touch()
            unregistered.chmod(0o700)
            epic = config / "legendary/installed.json"
            epic.parent.mkdir(parents=True)
            epic.write_text(json.dumps({
                "EpicTitle": {"title": "Epic title", "install_path": str(location), "version": "1.2"},
                "DLC": {"title": "Extra", "install_path": str(location), "is_dlc": True},
                "Missing": {"title": "Missing", "install_path": str(location / "missing")},
            }))
            heroic = home / ".var/app/com.heroicgameslauncher.hgl/config/heroic"
            heroic_epic = heroic / "legendaryConfig/legendary/installed.json"
            heroic_epic.parent.mkdir(parents=True)
            heroic_epic.write_text(json.dumps({
                "HeroicTitle": {"title": "Heroic title", "install_path": str(location)},
                "EpicTitle": {"title": "Duplicate", "install_path": str(location)},
            }))
            gog = heroic / "gog_store/installed.json"
            gog.parent.mkdir()
            gog.write_text(json.dumps({"installed": [{"appName": "42", "title": "GOG title",
                                                      "install_path": str(location), "install_size_bytes": 123}]}))
            lutris = home / ".var/app/net.lutris.Lutris/data/lutris"
            lutris.mkdir(parents=True)
            banners = lutris / "banners"
            banners.mkdir()
            cover = banners / "native.jpg"
            cover.touch()
            with closing(sqlite3.connect(lutris / "pga.db")) as db, db:
                db.execute("CREATE TABLE games (id INTEGER, name TEXT, slug TEXT, runner TEXT, directory TEXT, installed INTEGER)")
                db.executemany("INSERT INTO games VALUES (?, ?, ?, ?, ?, ?)", [
                    (1, "Native title", "native", "linux", str(location), 1),
                    (2, "Uninstalled", "missing", "wine", str(location), 0),
                ])

            found = library.installed_titles(home, config, data)
            self.assertEqual(set(found), {"epic:EpicTitle", "epic:HeroicTitle", "gog:42", "lutris-flatpak:1",
                                          f"appimage:{launcher}"})
            self.assertEqual(found["epic:EpicTitle"].runner, "Legendary")
            self.assertEqual(found["epic:EpicTitle"].version, "1.2")
            self.assertEqual(found["epic:HeroicTitle"].uri, "heroic://launch?appName=HeroicTitle&runner=legendary")
            self.assertEqual(found["gog:42"].size, 123)
            self.assertEqual(found["lutris-flatpak:1"].cover, cover)
            self.assertEqual(found[f"appimage:{launcher}"].executable, launcher)
            epic.unlink()
            found = library.installed_titles(home, config, data)
            self.assertEqual(found["epic:EpicTitle"].runner, "Heroic")
            location.rename(games / "Removed")
            self.assertEqual(len(library.installed_titles(home, config, data)), 1)

    def test_launcher_shortcuts_resolve_to_existing_game_keys(self):
        self.assertEqual(library.shortcut_game_key("steam -applaunch 570"), "steam:570")
        self.assertEqual(library.shortcut_game_key("steam steam://rungameid/730"), "steam:730")
        self.assertEqual(library.shortcut_game_key("flatpak run net.lutris.Lutris lutris:rungameid/18"), "lutris-flatpak:18")
        self.assertEqual(library.shortcut_game_key('xdg-open "heroic://launch?appName=123&runner=gog"'), "gog:123")
        self.assertIsNone(library.shortcut_game_key("heroic://launch?appName=../bad&runner=gog"))

    def test_epic_artwork_prefers_portrait_covers_and_separate_banners(self):
        tall = "https://cdn1.epicgames.com/item/poster"
        wide = "https://cdn2.unrealengine.com/item/banner"
        metadata = {"keyImages": [
            {"type": "DieselGameBoxTall", "url": "https://example.com/untrusted"},
            {"type": "DieselGameBox", "url": wide},
            {"type": "DieselGameBoxTall", "url": tall},
        ]}
        with patch.object(art, "epic_metadata", return_value=metadata):
            self.assertEqual(art.candidates("epic", "Eider", "cover"), [tall, wide])
            self.assertEqual(art.candidates("epic", "Eider", "banner"), [wide, tall])
        self.assertIsNone(art.cache_path("epic", "../outside", "cover"))
        self.assertFalse(art.trusted_url("https://cdn1.epicgames.com@other.example/image.png"))

    def test_artwork_fetch_caches_images_and_rejects_html(self):
        with tempfile.TemporaryDirectory() as tmp, patch.dict("os.environ", {"XDG_CACHE_HOME": tmp}):
            opener = MagicMock()
            response = opener.open.return_value.__enter__.return_value
            response.read.side_effect = [b"<!doctype html>", b"\xff\xd8\xffsample"]
            with patch.object(art, "build_opener", return_value=opener):
                path = art.download_art("steam", "730", "cover")
                self.assertEqual(path.read_bytes(), b"\xff\xd8\xffsample")
                self.assertEqual(art.download_art("steam", "730", "cover"), path)
            self.assertEqual(opener.open.call_count, 2)

    def test_sway_gaming_views_keep_modals_and_workspace_ownership(self):
        app = {"app_id": "org.dmon.Gaming", "pid": 123}
        main = dict(app, id=1, name="Dmon Gaming Hub")
        dialog = dict(app, id=2, name="Connect Steam")
        foreign = dict(app, id=3, pid=321)
        three = {"type": "workspace", "name": "3", "floating_nodes": [main, dialog, foreign]}
        one = {"type": "workspace", "name": "1", "nodes": []}
        tree = {"nodes": [{"type": "output", "nodes": [one, three]}]}
        self.assertEqual(gaming.sway_app_views(tree, app["app_id"], 123),
                         [(main, three, True), (dialog, three, True)])

    def test_firefox_steam_import_uses_only_valid_owned_app_ids(self):
        with tempfile.TemporaryDirectory() as tmp:
            path = Path(tmp) / "userdata.json"
            path.write_text('{"rgOwnedApps":[730,570,730,0,true,"12"],"rgWishlist":[10],"token":"unused"}')
            self.assertEqual(stores.browser_steam_library(path), ["730", "570"])
            path.write_text('{"rgOwnedApps":[]}')
            with self.assertRaisesRegex(ValueError, "signed into"):
                stores.browser_steam_library(path)

    def test_gaming_diagnostics_record_a_failure_locally(self):
        with tempfile.TemporaryDirectory() as tmp:
            directory = Path(tmp)
            with self.assertRaisesRegex(ValueError, "startup fixture"):
                with session_log(directory):
                    raise ValueError("startup fixture")
            logfile = directory / "gaming.log"
            self.assertIn("ValueError: startup fixture", logfile.read_text())
            self.assertEqual(logfile.stat().st_mode & 0o777, 0o600)

    def test_gamepad_logo_has_transparent_padding_and_uses_theme_accent(self):
        master = ROOT / "assets/gaming/gamepad-master.png"
        try:
            icon = gaming.themed_logo(master, "#CF39DD")
        except ImportError as error:
            self.skipTest(str(error))
        self.assertEqual((icon.get_width(), icon.get_height()), (256, 256))
        pixels = icon.get_pixels()
        self.assertEqual(pixels[3], 0)
        covered = [(x, y) for y in range(256) for x in range(256)
                   if pixels[y * icon.get_rowstride() + 4 * x + 3] > 127]
        left, right = min(x for x, _ in covered), max(x for x, _ in covered)
        self.assertGreater(right - left + 1, 185)
        self.assertLessEqual(right - left + 1, 208)
        x, y = covered[len(covered) // 2]
        position = y * icon.get_rowstride() + 4 * x
        self.assertEqual(pixels[position:position + 3], bytes.fromhex("CF39DD"))

    def test_available_profiles_follow_the_service(self):
        self.assertEqual(
            gaming.parse_profiles("  performance:\n    Driver: platform\n* balanced:\n  power-saver:\n"),
            ("balanced", ["performance", "balanced", "power-saver"]),
        )
        self.assertEqual(gaming.parse_profiles(""), (None, []))

    def test_launch_prefix_holds_profile_then_offloads_and_instruments(self):
        devices = [
            gaming.GPU("Intel", Path("/0000:00:02.0"), "0x8086", "i915", True),
            gaming.GPU("NVIDIA", Path("/0000:01:00.0"), "0x10de", "nvidia", False),
        ]
        with patch.object(gaming.shutil, "which", return_value="/tool"):
            argv = gaming.launch_prefix(performance=True, discrete=True, boost=True, hud=True,
                                        devices=devices, available_profiles=["performance"])
        self.assertEqual(argv, [
            "powerprofilesctl", "launch", "--profile", "performance",
            "--appid", "org.dmon.Gaming", "--reason", "Dmon Gaming Hub", "--",
            "env", "__NV_PRIME_RENDER_OFFLOAD=1", "__GLX_VENDOR_LIBRARY_NAME=nvidia",
            "__VK_LAYER_NV_optimus=NVIDIA_only", "gamemoderun", "mangohud",
        ])

    def test_explicit_options_report_missing_capabilities(self):
        with self.assertRaisesRegex(ValueError, "performance"):
            gaming.launch_prefix(performance=True, available_profiles=["balanced"])
        with self.assertRaisesRegex(ValueError, "offload"):
            gaming.launch_prefix(discrete=True, devices=[])
        with patch.object(gaming.shutil, "which", return_value=None):
            with self.assertRaisesRegex(ValueError, "GameMode"):
                gaming.launch_prefix(boost=True)
            with self.assertRaisesRegex(ValueError, "MangoHud"):
                gaming.launch_prefix(hud=True)

    def test_fps_cap_initializes_mangohud_and_can_hide_the_overlay(self):
        with patch.object(gaming.shutil, "which", return_value="/usr/bin/mangohud"):
            self.assertEqual(gaming.launch_prefix(fps=120),
                             ["env", "MANGOHUD_CONFIG=read_cfg,fps_limit=120,no_display", "mangohud"])
            self.assertEqual(gaming.launch_prefix(fps=60, hud=True),
                             ["env", "MANGOHUD_CONFIG=read_cfg,fps_limit=60", "mangohud"])
            with self.assertRaisesRegex(ValueError, "FPS"):
                gaming.launch_prefix(fps=123)

    def test_mesa_offload_uses_the_secondary_pci_address(self):
        integrated = gaming.GPU("Integrated", Path("/0000:00:02.0"), "0x8086", "i915", True)
        discrete = gaming.GPU("Radeon", Path("/0000:04:00.0"), "0x1002", "amdgpu", False)
        self.assertEqual(gaming.offload([integrated, discrete]), ["env", "DRI_PRIME=pci-0000_04_00_0"])
        self.assertEqual(gaming.offload([discrete]), [])

    def test_telemetry_uses_cpu_deltas_and_available_ram(self):
        with tempfile.TemporaryDirectory() as tmp:
            proc = Path(tmp)
            stat = proc / "stat"
            stat.write_text("cpu 10 0 10 80 0 0 0 0 5 0\n")
            (proc / "meminfo").write_text("MemTotal: 1000 kB\nMemAvailable: 400 kB\n")
            metrics = gaming.Telemetry(proc=proc, hwmon=proc)
            self.assertIsNone(metrics.cpu_load())
            stat.write_text("cpu 20 0 15 105 5 0 0 0 50 0\n")
            self.assertAlmostEqual(metrics.cpu_load(), 1 / 3)
            self.assertEqual(metrics.memory(), (600, 1000))
            self.assertIsNone(metrics.cpu_temp())

    @unittest.skipUnless((ROOT / "rust/dmon-cli/target/release/dmon").is_file(), "build rust/dmon-cli first")
    def test_cli_passes_exact_arguments_and_preserves_exit_status(self):
        argument = "two words; $(not a shell command)"
        result = subprocess.run(
            [str(ROOT / "rust/dmon-cli/target/release/dmon"), "gaming", "run", "--", sys.executable, "-c",
             "import sys; print(sys.argv[1]); sys.exit(7)", argument],
            cwd=ROOT, text=True, capture_output=True,
        )
        self.assertEqual(result.returncode, 7, result.stderr)
        self.assertEqual(result.stdout.rstrip("\n"), argument)

    def test_local_steam_library_reads_external_libraries_and_downloads(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp) / "Steam"
            other = Path(tmp) / "Extra Library"
            (root / "steamapps").mkdir(parents=True)
            (other / "steamapps/downloading/20").mkdir(parents=True)
            (root / "steamapps/libraryfolders.vdf").write_text(
                f'"libraryfolders" {{ "1" {{ "PATH" "{other}" }} }}'
            )
            (root / "steamapps/appmanifest_10.acf").write_text(
                r'"AppState" { "appid" "10" "name" "The \"First\" Game" "StateFlags" "4" "SizeOnDisk" "456" }'
            )
            (other / "steamapps/appmanifest_20.acf").write_text(
                '"AppState" { "appid" "20" "name" "Updating Game" "StateFlags" "6" '
                '"BytesToDownload" "800" "BytesDownloaded" "250" }'
            )
            (other / "steamapps/appmanifest_30.acf").write_text('"AppState" { "appid" "30" ')
            title, download = library.steam_titles([root])
            self.assertEqual(title.name, 'The "First" Game')
            self.assertTrue(title.installed)
            self.assertFalse(title.downloading)
            self.assertEqual(title.size, 456)
            self.assertTrue(download.downloading)
            self.assertEqual((download.downloaded, download.to_download), (250, 800))

    def test_favorites_and_recent_activity_persist_milestones(self):
        with tempfile.TemporaryDirectory() as tmp:
            path = Path(tmp) / "gaming.json"
            state = library.LibraryState(path)
            for number in range(3):
                state.toggle_favorite(f"test:{number}")
                state.record_launch(f"test:{number}", f"Game {number}")
            state.unlock(controller=True)
            state.save()
            state = library.LibraryState(path)
            self.assertEqual(state.data["recent"][0]["name"], "Game 2")
            self.assertEqual(set(state.data["milestones"]), {name for name, _, _ in library.ACHIEVEMENTS})
            state.toggle_favorite("test:1")
            self.assertNotIn("test:1", state.data["favorites"])
            self.assertIn("Collector", state.data["milestones"])

    def test_hp_fan_modes_require_the_hp_wmi_driver(self):
        with tempfile.TemporaryDirectory() as tmp:
            hwmon = Path(tmp)
            device = hwmon / "hwmon3/device"
            device.mkdir(parents=True)
            driver = device / "driver"
            driver.symlink_to(hwmon / "asus-wmi")
            control = device.parent / "pwm1_enable"
            control.write_text("2")
            self.assertIsNone(gaming.hp_fan_control(hwmon))
            driver.unlink()
            driver.symlink_to(hwmon / "hp-wmi")
            self.assertEqual(gaming.hp_fan_payload(control, "max"), "0\n")
            self.assertEqual(gaming.hp_fan_payload(control, "auto"), "2\n")
            with self.assertRaises(ValueError):
                gaming.hp_fan_payload(control, "manual")

    def test_steam_library_only_uses_valves_endpoint_and_valid_app_ids(self):
        opener = MagicMock()
        response = opener.open.return_value.__enter__.return_value
        response.read.return_value = (
            b'{"response":{"game_count":2,"games":[{"appid":10,"name":"First"},'
            b'{"appid":"invalid","name":"Other"}]}}'
        )
        with patch.object(stores, "build_opener", return_value=opener):
            self.assertEqual(stores.owned_steam_library("76561198000000000", "ab" * 16), {"10": "First"})
        url = opener.open.call_args.args[0].full_url
        parsed = urlsplit(url)
        self.assertEqual((parsed.scheme, parsed.hostname), ("https", "api.steampowered.com"))
        self.assertEqual(parse_qs(parsed.query)["include_appinfo"], ["1"])

    def test_steam_error_does_not_include_the_key_or_clear_the_library(self):
        opener = MagicMock()
        secret = "ab" * 16
        opener.open.side_effect = HTTPError(stores.STEAM_LIBRARY + "?key=" + secret, 403, "Denied", {}, None)
        with patch.object(stores, "build_opener", return_value=opener):
            with self.assertRaises(ValueError) as error:
                stores.owned_steam_library("76561198000000000", secret)
        self.assertNotIn(secret, str(error.exception))
        self.assertIn("rejected", str(error.exception))

    def test_legendary_uses_game_titles_and_safe_install_arguments(self):
        fixture = (b'[{"app_name":"EpicTitle_1","app_title":"Game One"},'
                   b'{"app_name":"Bad/Name","app_title":"Not a game"},'
                   b'{"app_name":"DLC","app_title":"Extra","is_dlc":true}]')
        with patch.object(stores.subprocess, "run",
                          return_value=subprocess.CompletedProcess([], 0, fixture, b"")) as run:
            self.assertEqual(stores.epic_owned("legendary"), {"EpicTitle_1": "Game One"})
            self.assertEqual(run.call_args.args[0], ["legendary", "list-games", "--json"])
        self.assertEqual(stores.epic_install_command("legendary", "EpicTitle_1"),
                         ["legendary", "--yes", "install", "EpicTitle_1", "--skip-sdl"])
        with self.assertRaises(ValueError):
            stores.epic_install_command("legendary", "--repair")
        self.assertEqual(stores.epic_uninstall_command("legendary", "EpicTitle_1"),
                         ["legendary", "--yes", "uninstall", "EpicTitle_1"])
        with self.assertRaises(ValueError):
            stores.epic_uninstall_command("legendary", "--keep-files")
        with tempfile.TemporaryDirectory() as tmp:
            log = Path(tmp) / "download.log"
            log.write_text("Progress: 12%\nProgress: 53.41%\n")
            self.assertEqual(stores.epic_download_progress(log), 53.41)
            with log.open("ab") as stream:
                stream.write(stores.DOWNLOAD_SESSION)
            self.assertIsNone(stores.epic_download_progress(log))
            with log.open("ab") as stream:
                stream.write(b"Progress: 3.5%\nFinished installation process in 2.0 seconds.\n")
            self.assertEqual(stores.epic_download_progress(log), 3.5)
            self.assertTrue(stores.epic_install_completed(log))

    def test_flatpak_uninstall_targets_one_app_without_deleting_app_data(self):
        self.assertEqual(stores.flatpak_uninstall_command("flatpak", "org.example.Game"),
                         ["flatpak", "uninstall", "--app", "--no-related", "--noninteractive", "--assumeyes",
                          "org.example.Game"])
        for invalid in ("--all", "org.example", "app/org.example.Game/x86_64/stable"):
            with self.assertRaises(ValueError):
                stores.flatpak_uninstall_command("flatpak", invalid)

    def test_epic_cleanup_only_removes_uninstalled_games_installation_artifacts(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            config = root / "legendary"
            cache = root / "gaming-downloads"
            for folder in (cache, config / "metadata", config / "tmp", config / "manifests"):
                folder.mkdir(parents=True)
            registry = config / "installed.json"
            registry.write_text('{"Game": {}}')
            artifacts = [config / "manifests/Game_Windows_build.manifest", config / "tmp/Game.resume",
                         config / "tmp/Game.json", cache / "Game.log"]
            keep = [config / "metadata/Game.json", config / "metadata/Game_Windows_Extra.json",
                    config / "manifests/Game_Windows_Extra_Windows_build.manifest", root / "Game.save"]
            for path in artifacts + keep:
                path.write_text("fixture")
            with self.assertRaises(ValueError):
                library.clean_legendary_leftovers(config, cache, "Game")
            registry.write_text("{}")
            self.assertEqual(library.clean_legendary_leftovers(config, cache, "Game"), len(artifacts))
            self.assertTrue(all(not path.exists() for path in artifacts))
            self.assertTrue(all(path.is_file() for path in keep))

    def test_epic_download_intent_survives_restart_and_can_be_cleared(self):
        with tempfile.TemporaryDirectory() as tmp:
            directory = Path(tmp)
            stores.save_epic_download_intent(directory, "TestGame", "Test title", "pause")
            (directory / "broken.intent.json").write_text("not JSON")
            self.assertEqual(stores.epic_download_intents(directory), {"TestGame": ("Test title", "pause")})
            stores.save_epic_download_intent(directory, "TestGame", "Test title", "cancel")
            self.assertEqual(stores.epic_download_intents(directory), {"TestGame": ("Test title", "cancel")})
            stores.save_epic_download_intent(directory, "TestGame", "", "")
            self.assertEqual(stores.epic_download_intents(directory), {})

    def test_epic_catalog_search_filters_addons_and_uses_safe_product_links(self):
        rows = [
            {"title": "Renamed Game", "namespace": "ns", "productSlug": "game-one",
             "offerType": "BASE_GAME", "items": [{"id": "item1"}]},
            {"title": "Renamed Game", "namespace": "ns", "productSlug": "game-one"},
            {"title": "Extra", "namespace": "ns", "offerType": "DLC"},
            {"title": "Invite", "namespace": "ns", "offerType": "OTHERS"},
            {"title": "Game Two", "namespace": "ns2", "urlSlug": "../outside"},
        ]
        opener = MagicMock()
        response = opener.open.return_value.__enter__.return_value
        response.read.return_value = json.dumps({"data": {"Catalog": {"searchStore": {"elements": rows}}}}).encode()
        with patch.object(stores, "build_opener", return_value=opener):
            offers = stores.epic_catalog_search(" Game ")
        self.assertEqual([(offer.title, offer.items) for offer in offers],
                         [("Renamed Game", frozenset({"item1"})), ("Game Two", frozenset())])
        self.assertTrue(offers[0].matches("Game One", {"namespace": "ns", "id": "old-item"}))
        self.assertFalse(offers[0].matches("Game One", {"namespace": "other", "id": "item1"}))
        self.assertEqual(offers[0].url, "https://store.epicgames.com/en-US/p/game-one")
        self.assertEqual(offers[1].url, "https://store.epicgames.com/en-US/browse?q=Game+Two")
        request = opener.open.call_args.args[0]
        url = urlsplit(request.full_url)
        self.assertEqual(url.hostname, "store.epicgames.com")
        self.assertEqual(json.loads(parse_qs(url.query)["variables"][0]), {"keywords": "Game"})

    def test_epic_download_recovery_matches_command_and_open_log(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            log_dir = root / "logs"
            log_dir.mkdir()
            log = log_dir / "Fortnite.log"
            log.touch()
            client = "/example/bin/legendary"
            args = b"/example/bin/python\0/example/bin/legendary\0--yes\0install\0Fortnite\0--skip-sdl\0"
            for pid in ("100", "101", "102", "103"):
                process = root / pid
                (process / "fd").mkdir(parents=True)
                (process / "cmdline").write_bytes(args if pid != "100" else args.replace(b"--skip-sdl", b"--repair"))
                (process / "fd/1").symlink_to(log if pid != "101" else root / "different.log")
            self.assertEqual(stores.active_epic_installs(client, log_dir, root), {"Fortnite": (root / "102", log)})
