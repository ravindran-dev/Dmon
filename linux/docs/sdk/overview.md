# Dmon SDK

    dmon sdk init                      # check the toolchain
    dmon sdk new widget my-widget      # widget | theme | service | app
    cd my-widget
    dmon sdk test                      # compiles, checks, runs against a private Dmon Core
    dmon sdk validate                  # manifest, schema, contrast
    dmon sdk preview
    dmon sdk build                     # dist/<id>-<version>.dmonext + .sha256
    dmon sdk package                   # PKGBUILD for distribution
    dmon sdk install dist/*.dmonext    # per-user, asks for consent
    dmon sdk list | uninstall <id> | panel-snippet <id>

Examples: `linux/sdk/examples/` (system-pulse widget, neon-night theme,
theme-announcer service, hello-dmon app).

Widgets, services and apps are Cargo projects using the `dmon-sdk` crate
(`/usr/share/dmon/sdk/rust`). `test`, `preview` and `build` compile them and put
the program at the manifest's `entry`; `install` never compiles. A script with a
`#!` line and the executable bit works as an entry too.

## Manifest

`dmon-extension.json`, schema `/usr/share/dmon/schemas/extension-manifest-v1.json`:
`manifest_version`, `id` (reverse-DNS), `name`, `version` (semver), `type`,
`api` (e.g. `1.0`), `license`, `permissions`, and per type `entry`, `theme`,
`panel`, `desktop`.

## Permissions

| Scope | Allows |
| --- | --- |
| `theme.read` / `theme.write` | Read / switch themes |
| `config.read` | Read Dmon config |
| `sway.read` / `sway.command` | Query / control the compositor |
| `system.read` | Battery, power, network status |
| `notify` | Send notifications |
| `task` | Progress tasks in Dmon Pulse |
| `events` | Subscribe to events |

## IPC

Unix socket `$XDG_RUNTIME_DIR/dmon/core.sock`, newline-delimited JSON
(`/usr/share/dmon/schemas/ipc-v1.json`):

    {"id":1,"method":"theme.get"}
    {"id":1,"result":{"id":"cyberpunk",...}}

From the shell: `dmon ipc call system.status`, `dmon ipc watch theme`. From
Rust: `dmon_sdk::ipc::Client`.

## Trust model

Extensions run as your user. Permissions limit what they can ask Dmon Core
for; they are not a sandbox against arbitrary code. Install only extensions
you trust; `.dmonext` archives carry a SHA-256 for integrity, not identity.
