//! dmon - command-line control for Dmon Desktop (built on the SwayFX compositor).
//!
//! Never needs root: commands that change system files (boot splash) print or
//! run the exact `sudo` command and say so first.
//!
//! Exit codes: 0 ok, 1 error, 2 usage, 3 `doctor` found problems.
// the popups show the same account, so both programs read it with the same code
#[allow(dead_code)]
#[path = "../../dmon-popups/src/account.rs"]
mod account;
mod accountcmd;
mod apptheme;
mod browser;
mod conf;
mod core;
mod cursor;
mod desktop;
mod gaming;
mod gamingicon;
mod google;
mod ipc;
mod out;
mod power;
mod progress;
mod sdk;
mod seed;
mod signin;
#[allow(dead_code)]
#[path = "../../dmon-daemon/src/sway.rs"]
mod sway;
mod theme;
#[allow(dead_code)]
#[path = "../../dmon-daemon/src/util.rs"]
mod util;
mod web;

use clap::{CommandFactory, Parser, Subcommand};

#[derive(Parser)]
#[command(
    name = "dmon",
    version,
    about = "Dmon Desktop - own your space. Built on the SwayFX Wayland compositor.",
    after_help = "Docs: docs/cli.md   Config: ~/.config/dmon/config.toml",
    disable_help_subcommand = true
)]
struct Cli {
    #[command(subcommand)]
    command: Option<Cmd>,
}

#[derive(Subcommand)]
enum Cmd {
    /// create config and render the active theme
    Init,
    /// show version, theme, compositor and running components
    Status {
        /// machine-readable output
        #[arg(long)]
        json: bool,
    },
    /// diagnose the installation (exit 3 on problems)
    Doctor {
        /// machine-readable output
        #[arg(long)]
        json: bool,
    },
    /// re-render the theme and reload sway, panel, notifications
    Reload {
        /// machine-readable output
        #[arg(long)]
        json: bool,
    },
    /// list, preview or switch themes
    Theme {
        #[arg(value_parser = ["list", "current", "set", "apply", "preview"], default_value = "current", hide_default_value = true)]
        action: String,
        name: Option<String>,
        /// show what would change
        #[arg(short = 'n', long)]
        dry_run: bool,
        /// render files only
        #[arg(long)]
        no_reload: bool,
        /// machine-readable output
        #[arg(long)]
        json: bool,
    },
    /// get or set motion intensity (full, reduced, off)
    Motion {
        #[arg(value_parser = ["full", "reduced", "off"])]
        level: Option<String>,
    },
    /// show, get, set or reset configuration
    Config {
        #[arg(value_parser = ["show", "path", "get", "set", "reset"], default_value = "show", hide_default_value = true)]
        action: String,
        key: Option<String>,
        value: Option<String>,
        #[arg(short, long)]
        yes: bool,
        /// machine-readable output
        #[arg(long)]
        json: bool,
    },
    /// list, set or pick wallpapers
    Wallpaper {
        #[arg(value_parser = ["list", "set", "pick"], default_value = "list", hide_default_value = true)]
        action: String,
        path: Option<String>,
        /// machine-readable output
        #[arg(long)]
        json: bool,
    },
    /// open the format wheel for files or drag and drop
    FormatWheel {
        files: Vec<std::path::PathBuf>,
    },
    /// Dmon Awakening boot splash: status, install, uninstall, preview
    Boot {
        #[arg(value_parser = ["status", "install", "uninstall", "preview"], default_value = "status", hide_default_value = true)]
        action: String,
        /// Plymouth mode to preview
        #[arg(long, value_parser = ["boot", "shutdown", "reboot"])]
        mode: Option<String>,
        /// reduced-motion splash (no intro animation)
        #[arg(long = "static")]
        still: bool,
        /// show the splash as early as possible (slim boot image; UKI + Intel display)
        #[arg(long)]
        fast: bool,
        #[arg(short = 'n', long)]
        dry_run: bool,
        /// execute the sudo command instead of printing it
        #[arg(long)]
        run: bool,
        /// machine-readable output
        #[arg(long)]
        json: bool,
    },
    /// archive Dmon-managed config to ~/.local/state/dmon/backups
    Backup {
        #[arg(short = 'n', long)]
        dry_run: bool,
    },
    /// list backups, or restore one
    Restore {
        archive: Option<String>,
        #[arg(short = 'n', long)]
        dry_run: bool,
        #[arg(short, long)]
        yes: bool,
    },
    /// show the session log (sway and its children) or the lock log
    Logs {
        component: Option<String>,
        #[arg(short = 'n', long, default_value_t = 60)]
        lines: usize,
        #[arg(long)]
        list: bool,
    },
    /// lock the session now (Dmon Lock)
    Lock,
    /// get, set or toggle automatic screen lock
    Autolock {
        #[arg(value_parser = ["status", "on", "off", "toggle"], default_value = "status", hide_default_value = true)]
        action: String,
        /// machine-readable output
        #[arg(long)]
        json: bool,
    },
    /// check, wake, or enable sleep for the NVIDIA GPU
    Gpu {
        #[arg(value_parser = ["status", "sleep", "wake"], default_value = "status")]
        action: String,
    },
    /// run a workload with Performance held until it exits
    Performance {
        /// workload command and arguments after --
        #[arg(last = true, required = true, num_args = 1..)]
        command: Vec<std::ffi::OsString>,
    },
    /// Google account: calendar, meetings, tasks, mail, contacts, YouTube, Drive, Photos
    Account {
        #[arg(value_parser = accountcmd::ACTIONS, default_value = "status", hide_default_value = true)]
        action: String,
        /// connect: client JSON; tasks: add TEXT | done N; event: add TEXT; contacts/drive: search words;
        /// calendars: show|hide NAME; settings: KEY VALUE
        args: Vec<String>,
        #[arg(long)]
        quiet: bool,
        /// machine-readable output
        #[arg(long)]
        json: bool,
    },
    /// system summary with the Dmon logo (fastfetch)
    Fetch,
    /// run a command with a Dmon progress popup
    Progress {
        /// popup title
        title: String,
        /// command and arguments
        #[arg(trailing_var_arg = true, allow_hyphen_values = true)]
        command: Vec<String>,
    },
    /// list or apply desktop profiles (theme, motion, lock presets)
    Profile {
        #[arg(value_parser = ["list", "apply"], default_value = "list", hide_default_value = true)]
        action: String,
        name: Option<String>,
        #[arg(short = 'n', long)]
        dry_run: bool,
        #[arg(long)]
        no_reload: bool,
        /// machine-readable output
        #[arg(long)]
        json: bool,
    },
    /// full system update with pacman, then migrate Dmon defaults
    Update {
        /// run sudo pacman -Syu now
        #[arg(long)]
        run: bool,
    },
    /// check and repair the Dmon desktop for this user
    Repair {
        /// back up config and restore defaults
        #[arg(long)]
        reset_desktop: bool,
        #[arg(short, long)]
        yes: bool,
    },
    /// how to remove Dmon Desktop (never deletes your config)
    Uninstall,
    /// open Dmon Hub
    Hub,
    /// open Dmon Gaming Hub or launch a game
    Gaming {
        #[command(subcommand)]
        action: Option<GamingCmd>,
    },
    /// Dmon SDK: scaffold, validate, build and package extensions
    Sdk {
        #[arg(trailing_var_arg = true, allow_hyphen_values = true)]
        args: Vec<String>,
    },
    /// call Dmon Core IPC methods or watch events
    Ipc {
        #[arg(value_parser = ["call", "watch"])]
        action: String,
        #[arg(default_value = "core.version")]
        method: String,
        /// call: one JSON object; watch: topics
        params: Vec<String>,
    },
    /// pack the Firefox extension (used by browser/install.sh)
    #[command(hide = true)]
    PackExtension { folder: std::path::PathBuf, out: std::path::PathBuf },
    /// print shell completion script
    Completion {
        #[arg(value_parser = ["bash", "zsh", "fish"])]
        shell: String,
    },
}

#[derive(Subcommand)]
enum GamingCmd {
    /// open the hub on one installed game
    Show {
        /// its desktop entry, such as supertuxkart.desktop
        app: String,
    },
    /// launch a game with per-game options
    Run {
        /// hold the performance power profile
        #[arg(long)]
        performance: bool,
        /// request Feral GameMode
        #[arg(long)]
        boost: bool,
        /// enable MangoHud
        #[arg(long)]
        hud: bool,
        /// request PRIME GPU offload
        #[arg(long)]
        discrete: bool,
        /// limit FPS through MangoHud
        #[arg(long)]
        fps: Option<u32>,
        /// print the wrapped command
        #[arg(long)]
        dry_run: bool,
        /// game command and arguments
        #[arg(trailing_var_arg = true, allow_hyphen_values = true)]
        command: Vec<String>,
    },
}

fn main() {
    let args: Vec<_> = std::env::args_os().skip(1).collect();
    // one program, installed under several names
    let called = std::env::args_os().next().unwrap_or_default();
    match std::path::Path::new(&called).file_name().and_then(|n| n.to_str()) {
        Some(browser::HOST) => std::process::exit(browser::host(&args)),
        Some("dmon-core") => std::process::exit(core::main()),
        Some("dmon-seed") => std::process::exit(seed::main()),
        Some(sdk::PROGRAM) => std::process::exit(sdk::main(&args)),
        _ => {}
    }
    if args.first().is_some_and(|a| a == "sdk") {
        std::process::exit(sdk::main(&args[1..])); // every option goes to the SDK unchanged
    }
    let Some(command) = Cli::parse().command else {
        let _ = Cli::command().print_help();
        return;
    };
    let needs_data = !matches!(command, Cmd::Ipc { .. } | Cmd::Update { .. } | Cmd::Uninstall);
    if needs_data && !conf::data().join("branding/themes").is_dir() {
        let data = conf::data().display();
        out::fail(format!("Dmon data not found at {data} - install dmon-core (or run ./install-dmon.sh)"), 1);
    }
    std::process::exit(dispatch(command));
}

fn dispatch(command: Cmd) -> i32 {
    match command {
        Cmd::Init => desktop::init(),
        Cmd::Status { json } => desktop::status(json),
        Cmd::Doctor { json } => desktop::doctor(json),
        Cmd::Reload { json } => theme::reload(json),
        Cmd::Theme { action, name, dry_run, no_reload, json } => match action.as_str() {
            "list" => theme::list(json),
            "preview" => theme::preview(name.as_deref()),
            "current" => theme::show_current(json),
            _ => match name {
                Some(name) => theme::set(&name, dry_run, no_reload),
                None => out::fail("usage: dmon theme set <id>", 2),
            },
        },
        Cmd::Motion { level } => theme::motion(level.as_deref()),
        Cmd::Config { action, key, value, yes, json } => {
            desktop::config(&action, key.as_deref(), value.as_deref(), yes, json)
        }
        Cmd::Wallpaper { action, path, json } => desktop::wallpaper(&action, path.as_deref(), json),
        Cmd::FormatWheel { files } => desktop::format_wheel(&files),
        Cmd::Boot { action, mode, still, fast, dry_run, run, json } => {
            desktop::boot(desktop::Boot { action: &action, mode: mode.as_deref(), still, fast, dry: dry_run, run, json })
        }
        Cmd::Backup { dry_run } => desktop::backup(dry_run),
        Cmd::Restore { archive, dry_run, yes } => desktop::restore(archive.as_deref(), dry_run, yes),
        Cmd::Logs { component, lines, list } => desktop::logs(component.as_deref(), lines, list),
        Cmd::Lock => desktop::lock(),
        Cmd::Autolock { action, json } => desktop::autolock(&action, json),
        Cmd::Gpu { action } => desktop::gpu(&action),
        Cmd::Performance { command } => power::performance(&command),
        Cmd::Account { action, args, quiet, json } => {
            accountcmd::command(accountcmd::Args { action: &action, words: &args, json, quiet })
        }
        Cmd::Fetch => desktop::fetch(),
        Cmd::Progress { title, command } => progress::command(&title, &command),
        Cmd::Profile { action, name, dry_run, no_reload, json } => {
            desktop::profile(&action, name.as_deref(), dry_run, no_reload, json)
        }
        Cmd::Update { run } => desktop::update(run),
        Cmd::Repair { reset_desktop, yes } => desktop::repair(reset_desktop, yes),
        Cmd::Uninstall => desktop::uninstall(),
        Cmd::Hub => desktop::hub(),
        Cmd::Gaming { action: None } => gaming::hub(None),
        Cmd::Gaming { action: Some(GamingCmd::Show { app }) } => gaming::hub(Some(&app)),
        Cmd::Gaming { action: Some(GamingCmd::Run { performance, boost, hud, discrete, fps, dry_run, command }) } => {
            gaming::launch(&gaming::Options { performance, boost, hud, discrete, fps }, &command, dry_run)
        }
        Cmd::Sdk { args } => sdk::main(&args.into_iter().map(Into::into).collect::<Vec<_>>()),
        Cmd::Ipc { action, method, params } => ipc::command(&action, &method, &params),
        Cmd::PackExtension { folder, out } => browser::pack_command(&folder, &out),
        Cmd::Completion { shell } => desktop::completion(&shell),
    }
}
