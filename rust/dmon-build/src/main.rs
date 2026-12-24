//! Builds what Dmon ships but nobody edits by hand: the logo set, wallpapers,
//! boot splash, GRUB and login themes, and the file trees of the packages.
mod brand;
mod genesis;
// the installer's own package lists, so the offline ISO can never disagree with it
#[path = "../../dmon-installer/src/packages.rs"]
#[allow(dead_code)]
mod installer_packages;
mod greeter;
mod logo;
mod trace;
mod pictures;
mod plymouth;
mod random;
mod repository;
mod sound;
mod stage;
mod tools;
mod wallpapers;

use clap::{Parser, Subcommand};
use std::path::PathBuf;

/// Build Dmon's artwork, boot and login themes, and package trees
#[derive(Parser)]
#[command(name = "dmon-build", version)]
struct Cli {
    #[command(subcommand)]
    command: Cmd,
}

#[derive(Subcommand)]
enum Cmd {
    /// trace the logo artwork again: only when assets/brand/source changes
    TraceLogo,
    /// every logo asset, into assets/brand
    Brand,
    /// the wallpaper collection
    Wallpapers {
        out: PathBuf,
        /// such as 2560x1440,1920x1080 (default: the connected outputs)
        #[arg(long)]
        sizes: Option<String>,
        /// every standard size
        #[arg(long)]
        all: bool,
    },
    /// the notification sound
    Sound { out: Option<PathBuf> },
    /// the Dmon Awakening boot splash, into boot/plymouth/dmon
    Plymouth,
    /// replay the boot splash into PNG frames; does not exercise Plymouth itself
    PlymouthPreview {
        out: PathBuf,
        #[arg(long, default_value_t = 1920)]
        width: i32,
        #[arg(long, default_value_t = 1080)]
        height: i32,
        #[arg(long, default_value_t = 190)]
        frames: u32,
        #[arg(long)]
        gif: bool,
    },
    /// a self-contained Dmon Genesis theme for GRUB
    Genesis {
        output: PathBuf,
        #[arg(long, value_enum, default_value_t = genesis::Profile::Standard)]
        profile: genesis::Profile,
        /// genesis, void, or a local image path
        #[arg(long, default_value = "genesis")]
        wallpaper: String,
        /// spotlight: large icons, no menu panel, dark glow unless --wallpaper is given
        #[arg(long, value_enum, default_value_t = genesis::Style::Panel)]
        style: genesis::Style,
    },
    /// check that a built Genesis theme has its boot-time images and fonts
    GenesisCheck { theme: PathBuf },
    /// put the theme into an existing grub.cfg without touching its boot entries
    GenesisConfig { previous: PathBuf, generated: PathBuf, result: PathBuf, theme: PathBuf, timeout: String, gfxmode: String },
    /// stage Dmon Gate with a palette and the Dmon logo
    Greeter(greeter::Options),
    /// bake the login screen's edge gradients into the lock wallpaper
    LockWallpaper { source: PathBuf, destination: PathBuf },
    /// stage the repository into one file tree per package
    Stage(stage::Options),
    /// print the packages the Full ISO carries for installing without internet
    OfflinePackages,
    /// write manifest.json for a package repository
    RepoManifest { directory: PathBuf, channel: String, key: String },
}

fn main() {
    let done = match Cli::parse().command {
        Cmd::TraceLogo => trace::build(),
        Cmd::Brand => brand::build(),
        Cmd::Wallpapers { out, sizes, all } => wallpapers::build(&out, sizes.as_deref(), all),
        Cmd::Sound { out } => sound::build(out),
        Cmd::Plymouth => plymouth::build(),
        Cmd::PlymouthPreview { out, width, height, frames, gif } => plymouth::preview(&out, (width, height), frames, gif),
        Cmd::Genesis { output, profile, wallpaper, style } => genesis::create(&output, profile, &wallpaper, style),
        Cmd::GenesisCheck { theme } => genesis::check(&theme).map(|()| println!("Validated Dmon Genesis assets in {}", theme.display())),
        Cmd::GenesisConfig { previous, generated, result, theme, timeout, gfxmode } => {
            genesis::configure(&previous, &generated, &result, &theme, &timeout, &gfxmode)
        }
        Cmd::Greeter(options) => greeter::prepare(&options),
        Cmd::LockWallpaper { source, destination } => pictures::lock_wallpaper(&source, &destination),
        Cmd::Stage(options) => stage::run(&options),
        Cmd::OfflinePackages => {
            println!("{}", installer_packages::offline().join("\n"));
            Ok(())
        }
        Cmd::RepoManifest { directory, channel, key } => repository::manifest(&directory, &channel, &key),
    };
    if let Err(why) = done {
        eprintln!("dmon-build: {why}");
        std::process::exit(1);
    }
}
