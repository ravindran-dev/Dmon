# dmon CLI

`dmon` never needs root. Exit codes: `0` ok, `1` error, `2` usage, `3`
`doctor` found problems. `--json` is available where marked.

| Command | Does |
|---|---|
| `dmon init` | write `~/.config/dmon/config.toml` if missing, render the active theme |
| `dmon status [--json]` | version, theme, motion, compositor + version, session, host OS, running components, boot splash state |
| `dmon doctor [--json]` | checks commands, fonts, rendered theme, sway include, GTK links, `sway --validate`, the desktop programs, Plymouth; prints the fix for each |
| `dmon reload [--json]` | re-render the theme, validate + reload sway, reload waybar (SIGUSR2), mako, kitty (SIGUSR1) |
| `dmon theme [list\|current\|preview [id]\|set <id>] [--dry-run] [--no-reload] [--json]` | themes |
| `dmon motion [full\|reduced\|off]` | motion intensity (windows, workspaces, popups); power-saver always turns it off |
| `dmon config [show\|path\|get <k>\|set <k> <v>\|reset] [--yes] [--json]` | validated config edits; reset keeps a `.bak` |
| `dmon wallpaper [list\|set <name\|file>\|pick] [--json]` | Dmon collection in `~/Pictures/wallpapers/Dmon`; `set` also regenerates the lock image |
| `dmon boot [status\|install\|uninstall\|preview] [--static] [--dry-run] [--run] [--json]` | prints the exact `sudo` command; `--run` executes it |
| `dmon backup [--dry-run]` | archive Dmon-managed config (mode 600) to `~/.local/state/dmon/backups/` |
| `dmon restore [archive] [--dry-run] [--yes]` | list backups or restore one; refuses archives with paths dmon didn't create; backs up current state first |
| `dmon logs [session\|lock\|gaming\|gaming-crash] [-n N] [--list]` | tail logs |
| `dmon lock` | lock now (Dmon Lock) |
| `dmon autolock [status\|on\|off\|toggle] [--json]` | get, set or toggle automatic screen lock (idle, sleep, lid) |
| `dmon gpu [status\|sleep\|wake]` | report or change NVIDIA runtime power and verify the resulting state |
| `dmon performance -- command args…` | hold Performance for a workload such as model training |
| `dmon gaming` | open Dmon Gaming Hub |
| `dmon gaming run [--performance] [--discrete] [--boost] [--hud] [--fps N] [--dry-run] -- command args…` | launch a game with the selected power profile hold, GPU offload, GameMode, MangoHud overlay, or FPS limit |
| `dmon fetch` | fastfetch with the Dmon logo (on a fresh install plain `fastfetch` shows it too; an existing fastfetch config is untouched) |
| `dmon progress "Title" -- command args…` | show the Dmon loader while a command runs and pass through its exit status |
| `dmon completion bash\|zsh\|fish` | print completions (also installed by `install-dmon.sh`) |

Not implemented on purpose (no meaningful behaviour yet): `start`, `restart`
(the session is started by your display manager; use `dmon reload`),
`update`, `panel`, `workspace`, `settings`, `uninstall` (use
`./install-dmon.sh --uninstall`).
