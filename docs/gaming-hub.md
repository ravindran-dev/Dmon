# Dmon Gaming Hub

Search for **Dmon Gaming Hub** in the app launcher or run `dmon gaming`.
`dmon gaming show supertuxkart.desktop` opens it on one installed game; the Archon
store uses this for the games it installs. **Get Games** in the library opens the
store's games when Archon's app is installed.
The dashboard follows Dmon’s active theme; its launcher icon stays lime. Use **Ctrl+K**
to focus the library search. On Sway, reopening the hub brings its window
and any open dialogs to the active workspace.

Minimize the hub to keep it running in Waybar’s system tray. The tray icon
menu has **Open Dmon Gaming Hub** and **Quit Gaming Hub**.

Use `dmon logs gaming` for startup and application errors and
`dmon logs gaming-crash` for crash backtraces. The logs are
stored locally in `$XDG_STATE_HOME/dmon` (usually `~/.local/state/dmon`).

The hub is a Rust and GTK 3 program in `core/gaming-engine`. From a checkout,
build it with
`cargo build --release --locked --manifest-path core/gaming-engine/Cargo.toml`.

## Library and activity

The library discovers system and Flatpak games registered with the desktop,
Steam games on all configured library disks, Epic games installed by
Legendary, and local Lutris and Heroic libraries. It also picks up executable
game AppImages in `~/Games` and its immediate subfolders. The library refreshes
automatically while the hub is open.

Select a card to see its artwork, source, and available details such as
installation location, version, or size. Choose **Play** to launch an installed
game or **Install** for a title available to download. Epic and Steam artwork
is cached locally. Use **Add Game** for a standalone executable without a
desktop or launcher entry, and add a cover if you have one.
Favorites, recent launches, local Dmon milestones, synced game lists, and launch options are
saved in `$XDG_CONFIG_HOME/dmon/gaming.json` (usually `~/.config/dmon/gaming.json`).

Fortnite’s **Play in browser** opens Xbox Cloud Gaming. For local play,
follow [Epic’s Fortnite Linux beta setup](https://www.epicgames.com/help/c-34254770/c-38015632/can-i-play-fortnite-on-linux-a22610900).
Epic launch failures report an error in Dmon and save the launcher output
under `$XDG_STATE_HOME/dmon/gaming-launches`.

Installed game details have an **Uninstall** action for Legendary and
Flatpak installs. Steam confirms removal in its client. Manage Heroic and
Lutris installs in those launchers. **Move to Trash** is available for
portable AppImages detected in `~/Games`. A successful Legendary uninstall
also clears cached install data and Dmon transfer logs for that game. Use
**Clean leftovers** on an uninstalled Epic game to clear an older cache.
The library keeps its store metadata and artwork.

### Connect Steam and Epic

Open **Store → Steam → Import from Firefox**. Open the Steam library data
page while signed into Firefox, save Steam's JSON, and choose it in Dmon.
Dmon imports owned app IDs and looks up titles from Steam as you browse the
Library. **Use API Key** also supports importing with your SteamID64 and a
[Steam Web API key](https://steamcommunity.com/dev/apikey). The key is used
for that sync only. Steam can withhold Game Details based on account privacy.
Steam games appear in the Library after sync and **Install** opens the
installation dialog in your signed-in Steam client.

For Epic, install [Legendary](https://github.com/legendary-gl/legendary#installation),
then select **Sign In**. Finish the Epic sign-in in your browser and terminal,
then select **Sync Library**. **Install** uses Legendary's configured game
directory and shows progress in Downloads. Windows titles may need a
compatible Wine installation to play.

The Library's **Source** filter shows titles from each connected store.
**Forget library** removes the synced list from Dmon. Steam and Legendary
continue to manage their own sign-in and installed games.

- **Store** also opens Steam search, Epic Games, GOG, or itch.io.
- **Game Pass** opens Xbox Cloud Gaming in your browser. The Xbox account
  determines access to cloud titles.
- **Achievements** tracks Dmon milestones and links to Steam game activity.
- **Friends & Party** opens the Steam client’s friends list or Steam Web Chat.
- **Downloads** shows local Steam transfer progress and Epic installs
  started in Dmon. Open Steam Downloads to manage Steam transfers.

## Performance and controllers

The live gauges show CPU, GPU and RAM readings the system provides. NVIDIA
telemetry is queried while the driver reports the device active. The
**Power Profile** selector changes the desktop profile. **Performance hold**
in Settings requests it for the lifetime of a custom game command.

The **Fans** row shows exposed RPM sensors. Supported HP WMI laptops accept
the firmware’s **Auto** and **Max** presets. Changing the mode can require
administrator authentication. Other hardware retains firmware fan
management. Connected controllers appear with battery level when the
driver exposes it.

Set GameMode and the FPS limit in the performance panel. In Settings, turn
on GPU offload or the MangoHud overlay as desired. These choices apply to
custom commands and the copied **Steam Launch Options**. Paste the latter
into the game’s **Properties → Launch Options** in native Steam. Desktop
and Steam shortcuts otherwise use their stored launch settings.

```bash
dmon gaming run --performance --discrete -- /path/to/game "--name=My Game"
dmon gaming run --boost --hud --fps 120 -- /path/to/game
```

Add `--dry-run` before `--` to preview the wrapped argument list. Supported
Mesa GPUs use [DRI_PRIME](https://docs.mesa3d.org/envvars.html). Hybrid
NVIDIA graphics uses [PRIME Render Offload](https://download.nvidia.com/XFree86/Linux-x86_64/530.41.03/README/primerenderoffload.html).

## Optional gaming tools on Arch

```bash
sudo pacman -S --needed gamemode mangohud
```

Reopen the hub after installing the tools. GameMode requests per-game
tuning. MangoHud supplies the FPS limit and the optional overlay.
[GameMode documentation](https://feralinteractive.github.io/gamemode/)
[MangoHud documentation](https://github.com/flightlessmango/MangoHud#normal-usage)
