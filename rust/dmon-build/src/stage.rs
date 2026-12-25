//! Stage the Dmon repository into one file tree per package.
//!
//! Each package of linux/packages/dmon/PKGBUILD copies its tree, so what a
//! package owns is decided here, in one testable place.
//!
//!   * package-owned defaults live in /usr/share/dmon, programs in /usr/bin and
//!     /usr/lib/dmon; nothing is written into anyone's home directory;
//!   * the desktop's per-user configuration is shipped read-only under
//!     /usr/share/dmon/desktop/config and seeded by `dmon-seed` on first login;
//!   * pieces that only make sense on the author's machine (AI usage widgets,
//!     OpenWhispr dictation, the NVIDIA hybrid include) are stripped from those
//!     defaults;
//!   * helpers that run as root come from the scripts that put them in /usr/local
//!     and move to /usr/lib/dmon here;
//!   * the author's home directory becomes @HOME@, which dmon-seed replaces
//!     with the real home of whoever logs in.
use crate::repository::sha256;
use crate::tools::{self, About, Result, file_name};
use crate::{genesis, wallpapers};
use clap::Args;
use regex::{Regex, RegexBuilder};
use serde::Serialize;
use serde_json::{Map, Value, json};
use std::fs::{self, Permissions};
use std::os::unix::fs::{PermissionsExt, symlink};
use std::path::{Path, PathBuf};

const AUTHOR_HOME: &str = "/home/ravi";
const HOME_TOKEN: &str = "@HOME@";
const DESKTOP_SCHEMA: u32 = 1;
const CONFIG: &str = "/usr/share/dmon/desktop/config";
/// Lines of the sway configuration that need software or files only the author has.
const SWAY_DROP: &str = r"open-?whispr|ai-usage|openwhispr|/nvidia\.conf";
const WAYBAR_DROP_MODULES: [&str; 1] = ["group/ai-usage"];
const WAYBAR_SCRIPTS_SKIP: &str = "openwhispr|ai-usage";
const ROOT_PROGRAMS: [&str; 3] = ["dmon-restore", "dmon-gpu-control", "graphite-powerd"];
const POPUPS: [&str; 22] = ["wifi", "bluetooth", "volume", "calendar", "hotspot", "wallpaper", "notifications", "media", "power", "netspeed", "hub",
                            "launcher", "gpu", "clipboard", "profile", "battery", "shield", "focus", "tools", "themes", "switcher", "recorder"];
const ALL: [&str; 14] = ["core", "shell", "system", "wallpapers", "grub_theme", "plymouth", "sddm_theme", "branding", "installer", "recovery", "sdk",
                         "docs", "keyring", "mirrorlist"];

#[derive(Args)]
pub struct Options {
    repo: PathBuf,
    out: PathBuf,
    /// directory with dmon.gpg, dmon-trusted, dmon-revoked
    #[arg(long)]
    keyring: Option<PathBuf>,
    /// Server line for dmon-mirrorlist (https:// or file:///)
    #[arg(long)]
    repo_url: Option<String>,
    /// prebuilt Rust Gaming Hub engine
    #[arg(long)]
    gaming_engine: Option<PathBuf>,
    /// prebuilt Rust dmon command
    #[arg(long)]
    cli: Option<PathBuf>,
    /// prebuilt Rust dmon-daemon
    #[arg(long)]
    daemon: Option<PathBuf>,
    /// prebuilt Rust popup host
    #[arg(long)]
    popups: Option<PathBuf>,
    /// folder with the prebuilt programs of rust/dmon-root
    #[arg(long)]
    root_helpers: Option<PathBuf>,
    /// prebuilt installer (dmon-install)
    #[arg(long)]
    installer: Option<PathBuf>,
    /// prebuilt recovery tool (dmon-recovery)
    #[arg(long)]
    recovery: Option<PathBuf>,
    /// stage only this part (may be repeated)
    #[arg(long, value_parser = ALL)]
    only: Vec<String>,
}

fn pattern(text: &str) -> Regex {
    RegexBuilder::new(text).case_insensitive(true).build().expect("a valid pattern")
}

struct Stager {
    repo: PathBuf,
    out: PathBuf,
}

impl Stager {
    fn target(&self, package: &str, path: &str) -> Result<PathBuf> {
        let target = self.out.join(package).join(path.trim_start_matches('/'));
        target.parent().map_or(Ok(()), tools::make_dir)?;
        Ok(target)
    }

    /// Copy one file. Without a mode it is 755 when the source is executable, else 644.
    fn put(&self, package: &str, source: impl AsRef<Path>, path: &str, mode: Option<u32>) -> Result {
        let source = self.repo.join(source);
        if !source.is_file() {
            return Err(format!("{package}: missing source {}", source.display()));
        }
        let target = self.target(package, path)?;
        tools::copy(&source, &target)?;
        let runs = source.metadata().about(source.display())?.permissions().mode() & 0o111 != 0;
        let mode = mode.unwrap_or(if runs { 0o755 } else { 0o644 });
        fs::set_permissions(&target, Permissions::from_mode(mode)).about(target.display())
    }

    fn put_all(&self, package: &str, files: &[(&str, &str)], mode: Option<u32>) -> Result {
        files.iter().try_for_each(|(source, path)| self.put(package, source, path, mode))
    }

    fn write(&self, package: &str, path: &str, data: &[u8]) -> Result {
        let target = self.target(package, path)?;
        tools::write(&target, data)?;
        fs::set_permissions(&target, Permissions::from_mode(0o644)).about(target.display())
    }

    /// Another name of a packaged program, which looks at the name it is called by.
    fn link(&self, package: &str, program: &str, path: &str) -> Result {
        let target = self.target(package, path)?;
        symlink(program, &target).about(target.display())
    }

    fn tree(&self, package: &str, source: &str, path: &str) -> Result {
        self.tree_without(package, source, path, "\0")
    }

    /// Copy a folder, leaving out files whose name ends with `skip`.
    fn tree_without(&self, package: &str, source: &str, path: &str, skip: &str) -> Result {
        let base = self.repo.join(source);
        if !base.is_dir() {
            return Err(format!("{package}: missing source dir {}", base.display()));
        }
        for file in tools::files(&base)? {
            let below = file.strip_prefix(&base).about(file.display())?;
            if below.iter().any(|p| p == "__pycache__" || p == "target") || file_name(&file).ends_with(".pyc") || file_name(&file).ends_with(skip) {
                continue;
            }
            if file.is_symlink() {
                return Err(format!("{package}: refusing to package symlink {}", file.display()));
            }
            self.put(package, &file, &format!("{path}/{}", below.display()), None)?;
        }
        Ok(())
    }

    fn licence(&self, package: &str) -> Result {
        self.put(package, "LICENSE", &format!("/usr/share/licenses/{package}/LICENSE"), Some(0o644))
    }

    // ---- packages

    fn core(&self) -> Result {
        let p = "dmon-core";
        for dir in ["branding/themes", "branding/templates", "branding/profiles", "assets/brand", "assets/gaming", "assets/sounds", "cli/completions"] {
            self.tree(p, dir, &format!("/usr/share/dmon/{dir}"))?;
        }
        // `dmon boot` keeps working for Dmon Desktop on an existing Arch system
        self.put(p, "boot/install-boot-splash.sh", "/usr/share/dmon/boot/install-boot-splash.sh", Some(0o755))?;
        self.put(p, "boot/install-boot-roar.sh", "/usr/share/dmon/boot/install-boot-roar.sh", Some(0o755))?;
        for name in ["dmon-boot-roar.py", "dmon-boot-roar.service"] {
            self.put(p, &format!("boot/{name}"), &format!("/usr/share/dmon/boot/{name}"), Some(0o644))?;
        }
        self.tree(p, "boot/plymouth/dmon", "/usr/share/dmon/boot/plymouth/dmon")?;
        self.tree(p, "linux/schemas", "/usr/share/dmon/schemas")?;
        self.link(p, "/usr/bin/dmon", "/usr/lib/dmon/dmon-core")?;
        self.put_all(p, &[
            ("linux/core/dmon-core.service", "/usr/lib/systemd/user/dmon-core.service"),
            ("cli/completions/dmon.bash", "/usr/share/bash-completion/completions/dmon"),
            ("cli/completions/_dmon", "/usr/share/zsh/site-functions/_dmon"),
            ("cli/completions/dmon.fish", "/usr/share/fish/vendor_completions.d/dmon.fish"),
            ("assets/brand/svg/dmon-app-icon.svg", "/usr/share/icons/hicolor/scalable/apps/dmon.svg"),
            ("assets/brand/svg/dmon-symbolic.svg", "/usr/share/icons/hicolor/symbolic/apps/dmon-symbolic.svg"),
        ], Some(0o644))?;
        for s in [16, 24, 32, 48, 64, 128, 256, 512] {
            self.put(p, format!("assets/brand/png/app-icon/dmon-{s}.png"), &format!("/usr/share/icons/hicolor/{s}x{s}/apps/dmon.png"), Some(0o644))?;
        }
        self.licence(p)
    }

    fn shell(&self) -> Result {
        let p = "dmon-shell";
        let module = self.target(p, "/usr/lib/dmon/waybar-file-drop.so")?;
        tools::run("bash", &[self.repo.join("waybar/build-file-drop.sh"), module], &[])?;
        let module = self.target(p, "/usr/lib/dmon/libdmon-files.so")?;
        tools::run("bash", &[self.repo.join("files/build.sh"), module], &[])?;
        self.put(p, "files/dmon-files", "/usr/bin/dmon-files", Some(0o755))?;
        self.put(p, "apps/dmon-jarvis/dmon-jarvis", "/usr/bin/dmon-jarvis", Some(0o755))?;
        self.tree(p, "apps/dmon-jarvis/orb", "/usr/share/dmon/jarvis/orb")?;
        self.put(p, "apps/dmon-jarvis/orb/dmon-jarvis.png", "/usr/share/icons/hicolor/256x256/apps/dmon-jarvis.png", Some(0o644))?;
        for file in ["main.py", "files_model.py", "style.css"] {
            self.put(p, format!("files/{file}"), &format!("/usr/share/dmon/files/{file}"), Some(0o644))?;
        }
        self.tree(p, "files/icons", "/usr/share/icons/DmonFiles")?;
        self.put(p, "files/icons/scalable/apps/dmon-files.svg", "/usr/share/icons/hicolor/scalable/apps/dmon-files.svg", Some(0o644))?;
        // swayfx.conf always: Dmon Linux ships SwayFX
        for file in tools::entries(&self.repo.join("sway"))?.iter().filter(|f| f.is_file()) {
            self.put(p, file, &format!("{CONFIG}/sway/{}", file_name(file)), None)?;
        }
        self.tree(p, "sway/scripts", &format!("{CONFIG}/sway/scripts"))?;
        let bar = format!("{CONFIG}/sway/waybar");
        self.tree(p, "waybar/icons", &format!("{bar}/icons"))?;
        for name in ["config", "style.css", "popup.css", "network-popup.css", "media-visualizer-cava.conf"] {
            self.put(p, format!("waybar/{name}"), &format!("{bar}/{name}"), None)?;
        }
        let skip = pattern(WAYBAR_SCRIPTS_SKIP);
        for script in tools::entries(&self.repo.join("waybar/scripts"))?.iter().filter(|f| f.is_file() && !skip.is_match(&file_name(f))) {
            self.put(p, script, &format!("{bar}/scripts/{}", file_name(script)), Some(0o755))?;
        }
        for name in POPUPS {
            self.put(p, format!("waybar/{name}-popup/styles.css"), &format!("{bar}/{name}-popup/styles.css"), Some(0o644))?;
        }
        self.put(p, "lock/lockinfo.sh", &format!("{CONFIG}/sway/graphite/lockinfo.sh"), Some(0o755))?;
        for (source, path) in [
            ("lock/hyprlock.conf", "sway/graphite/hyprlock.conf"),
            ("wofi/config", "wofi/config"),
            ("wofi/style.css", "wofi/style.css"),
            ("portal/wlr-sway.conf", "xdg-desktop-portal-wlr/sway"),
            ("kitty/dmon.conf", "kitty/dmon.conf"),
            ("foot/foot.ini", "foot/foot.ini"),
            ("xdg-terminals.list", "xdg-terminals.list"),
            ("pipewire-clean-mic.conf", "pipewire/pipewire.conf.d/60-graphite-clean-mic.conf"),
        ] {
            self.put(p, source, &format!("{CONFIG}/{path}"), None)?;
        }
        for name in ["shell.qml", "Controller.qml", "Greeter.qml", "Petals.qml", "Orbitron.ttf", "Orbitron-OFL.txt"] {
            self.put(p, format!("lock/quickshell/{name}"), &format!("{CONFIG}/quickshell/dmon-lock/{name}"), None)?;
        }
        self.put_all(p, &[
            ("applications/dbus/org.gnome.NautilusPreviewer.service", "/usr/share/dbus-1/services/org.gnome.NautilusPreviewer.service"),
            ("applications/thunar.desktop", "/usr/share/dmon/desktop/data/applications/thunar.desktop"),
            ("applications/org.dmon.Gaming.desktop", "/usr/share/applications/org.dmon.Gaming.desktop"),
            ("applications/org.dmon.FormatWheel.desktop", "/usr/share/applications/org.dmon.FormatWheel.desktop"),
            ("applications/org.dmon.Jarvis.desktop", "/usr/share/applications/org.dmon.Jarvis.desktop"),
            ("assets/gaming/dmon-gaming.png", "/usr/share/icons/hicolor/256x256/apps/dmon-gaming.png"),
            ("assets/icons/kitty.svg", "/usr/share/icons/hicolor/scalable/apps/dmon-kitty.svg"),
            ("assets/icons/settings.svg", "/usr/share/icons/hicolor/scalable/apps/dmon-settings.svg"),
            ("linux/session/org.dmon.TextEditor.desktop", "/usr/share/applications/org.dmon.TextEditor.desktop"),
            // the distribution's defaults: a user's own mimeapps.list wins
            ("linux/session/mimeapps.list", "/usr/share/applications/mimeapps.list"),
        ], None)?;
        sanitize(&self.out.join(p).join(CONFIG.trim_start_matches('/')))?;
        self.put_all(p, &[
            // the Orbitron face is used by the lock screen (OFL, licence alongside)
            ("lock/quickshell/Orbitron.ttf", "/usr/share/fonts/dmon/Orbitron.ttf"),
            ("lock/quickshell/Orbitron-OFL.txt", "/usr/share/licenses/dmon-shell/Orbitron-OFL.txt"),
            ("linux/session/fallback.conf", "/usr/share/dmon/desktop/fallback.conf"),
            ("linux/session/sway.d/10-dmon-core.conf", "/usr/share/dmon/sway.d/10-dmon-core.conf"),
            ("linux/session/dmon.desktop", "/usr/share/wayland-sessions/dmon.desktop"),
        ], Some(0o644))?;
        self.put(p, "linux/session/dmon-session", "/usr/bin/dmon-session", Some(0o755))?;
        self.link(p, "/usr/bin/dmon", "/usr/lib/dmon/dmon-seed")?;
        self.licence(p)?;
        manifest(&self.out.join(p).join("usr/share/dmon/desktop"))
    }

    /// What install-root.sh sets up on an existing Arch system.
    fn system(&self) -> Result {
        let p = "dmon-system";
        // one script under two names: polkit grants rights per executable path
        for (source, path) in [
            ("shield/dmon-shield", "/usr/lib/dmon/dmon-shield"),
            ("shield/dmon-focus-sites", "/usr/lib/dmon/dmon-focus-sites"),
            ("hotspot/graphite-hotspot-helper", "/usr/lib/dmon/graphite-hotspot-helper"),
            ("hotspot/graphite-hotspot-helper", "/usr/lib/dmon/graphite-hotspot-ap"),
        ] {
            self.packaged(p, source, path, 0o755)?;
        }
        for (source, path) in [
            ("shield/dmon-firewall.service", "/usr/lib/systemd/system/dmon-firewall.service"),
            ("system/graphite-powerd.service", "/usr/lib/systemd/system/graphite-powerd.service"),
            ("shield/org.dmon.shield.policy", "/usr/share/polkit-1/actions/org.dmon.shield.policy"),
            ("restore/org.dmon.restore.policy", "/usr/share/polkit-1/actions/org.dmon.restore.policy"),
            ("nvidia/org.dmon.gpu-control.policy", "/usr/share/polkit-1/actions/org.dmon.gpu-control.policy"),
            ("hotspot/org.graphite.hotspot.policy", "/usr/share/polkit-1/actions/org.graphite.hotspot.policy"),
            ("hotspot/90-graphite-hotspot.conf", "/usr/lib/NetworkManager/conf.d/90-graphite-hotspot.conf"),
            ("restore/05-dmon-restore.hook", "/usr/share/libalpm/hooks/05-dmon-restore.hook"),
        ] {
            self.packaged(p, source, path, 0o644)?;
        }
        self.licence(p)
    }

    /// Copy a text file that names helpers in /usr/local, where packages put nothing.
    fn packaged(&self, package: &str, source: &str, path: &str, mode: u32) -> Result {
        let text = tools::read(&self.repo.join(source))?
            .replace("/usr/local/libexec/", "/usr/lib/dmon/")
            .replace("/usr/local/bin/graphite-", "/usr/lib/dmon/graphite-");
        self.write(package, path, text.as_bytes())?;
        fs::set_permissions(self.target(package, path)?, Permissions::from_mode(mode)).about(path)
    }

    fn wallpapers(&self) -> Result {
        let p = "dmon-wallpapers";
        wallpapers::build(&self.out.join(p).join("usr/share/backgrounds/dmon"), Some("1920x1080,2560x1440,3840x2160"), false)?;
        self.licence(p)
    }

    fn grub_theme(&self) -> Result {
        let p = "dmon-grub-theme";
        genesis::check(&self.repo.join("boot/grub/genesis/theme"))?;
        self.tree(p, "boot/grub/genesis/theme", "/usr/share/grub/themes/dmon-genesis")?;
        self.put(p, "boot/grub/genesis/theme/Inter-OFL.txt", "/usr/share/licenses/dmon-grub-theme/Inter-OFL.txt", Some(0o644))?;
        self.put(p, "linux/branding/dmon-grub-theme-sync", "/usr/lib/dmon/dmon-grub-theme-sync", Some(0o755))?;
        self.put(p, "linux/branding/dmon-grub-theme.hook", "/usr/share/libalpm/hooks/90-dmon-grub-theme.hook", Some(0o644))
    }

    fn plymouth(&self) -> Result {
        self.tree("dmon-plymouth", "boot/plymouth/dmon", "/usr/share/plymouth/themes/dmon")?;
        self.licence("dmon-plymouth")
    }

    fn sddm_theme(&self) -> Result {
        let p = "dmon-sddm-theme";
        self.tree_without(p, "session/sddm/dmon-gate", "/usr/share/sddm/themes/dmon-gate", ".example")?;
        // Dmon Lofi takes a wallpaper the user chooses; it ships with an original
        // gradient (the author's lofi picture is not ours to ship).
        for name in ["Main.qml", "Petals.qml", "metadata.desktop", "theme.conf", "Orbitron.ttf", "Orbitron-OFL.txt"] {
            self.put(p, format!("session/sddm/dmon-lofi/{name}"), &format!("/usr/share/sddm/themes/dmon-lofi/{name}"), Some(0o644))?;
        }
        self.write(p, "/usr/share/sddm/themes/dmon-lofi/wallpaper.png", &gradient(1920, 1080)?)?;
        self.licence(p)
    }

    fn branding(&self) -> Result {
        let p = "dmon-branding";
        self.put(p, "linux/branding/dmon-os-release", "/usr/lib/dmon/dmon-os-release", Some(0o755))?;
        self.put_all(p, &[
            ("linux/branding/os-release", "/usr/share/dmon/branding/os-release"),
            ("linux/branding/dmon-os-release.hook", "/usr/share/libalpm/hooks/90-dmon-os-release.hook"),
            ("linux/branding/dmon-os-release-remove.hook", "/usr/share/libalpm/hooks/10-dmon-os-release-remove.hook"),
            ("assets/brand/svg/dmon-app-icon.svg", "/usr/share/pixmaps/dmon-logo.svg"),
            ("linux/branding/defaults.toml", "/etc/dmon/defaults.toml"),
        ], Some(0o644))?;
        self.licence(p)
    }

    fn installer(&self) -> Result {
        let p = "dmon-installer";
        self.put(p, "linux/installer/dmon-installer.desktop", "/usr/share/applications/dmon-installer.desktop", Some(0o644))?;
        self.licence(p)
    }

    fn recovery(&self) -> Result {
        let p = "dmon-recovery";
        self.licence(p)
    }

    fn sdk(&self) -> Result {
        let p = "dmon-sdk";
        self.tree(p, "linux/sdk/templates", "/usr/share/dmon/sdk/templates")?;
        self.tree(p, "linux/sdk/examples", "/usr/share/dmon/sdk/examples")?;
        self.tree(p, "linux/sdk/rust/src", "/usr/share/dmon/sdk/rust/src")?;
        self.put(p, "linux/sdk/rust/Cargo.toml", "/usr/share/dmon/sdk/rust/Cargo.toml", Some(0o644))?;
        self.link(p, "/usr/bin/dmon", "/usr/bin/dmon-sdk")?;
        for doc in tools::entries(&self.repo.join("linux/docs/sdk"))?.iter().filter(|f| file_name(f).ends_with(".md")) {
            self.put(p, doc, &format!("/usr/share/doc/dmon-sdk/{}", file_name(doc)), Some(0o644))?;
        }
        self.licence(p)
    }

    /// Shipped with dmon-base, so an installed system documents itself.
    fn docs(&self) -> Result {
        let base = self.repo.join("linux/docs");
        for doc in tools::files(&base)?.iter().filter(|f| file_name(f).ends_with(".md")) {
            let below = doc.strip_prefix(&base).about(doc.display())?;
            self.put("dmon-base", doc, &format!("/usr/share/doc/dmon/{}", below.display()), Some(0o644))?;
        }
        Ok(())
    }

    fn keyring(&self, keyring: Option<&Path>) -> Result {
        let keyring = keyring.ok_or("dmon-keyring: pass --keyring DIR (see linux/build/keys.sh)")?;
        let keyring = std::path::absolute(keyring).about(keyring.display())?;
        ["dmon.gpg", "dmon-trusted", "dmon-revoked"]
            .iter()
            .try_for_each(|name| self.put("dmon-keyring", keyring.join(name), &format!("/usr/share/pacman/keyrings/{name}"), Some(0o644)))
    }

    fn mirrorlist(&self, url: Option<&str>) -> Result {
        let servers = match url.filter(|u| !u.is_empty()) {
            Some(url) if (url.starts_with("https://") || url.starts_with("file:///")) && !url.contains(char::is_whitespace) => format!("Server = {url}\n"),
            Some(_) => return Err("repo url must be https:// or file:///".into()),
            None => "# No public Dmon repository has been published yet. Add a line such as\n\
                     #   Server = https://example.invalid/dmon/$repo/$arch\n\
                     # once one exists (see /usr/share/doc/dmon/repository.md).\n"
                .into(),
        };
        let text = format!(
            "# Dmon Linux package repository.\n# Managed by the dmon-mirrorlist package; local edits are kept\n\
             # as /etc/pacman.d/dmon-mirrorlist.pacnew on upgrade.\n\n{servers}"
        );
        self.write("dmon-mirrorlist", "/etc/pacman.d/dmon-mirrorlist", text.as_bytes())
    }
}

/// Remove a module from the lists of a Waybar configuration. `"name": {...}` is
/// its definition and has to stay, or the rest is no longer valid JSON.
fn drop_module(text: &str, module: &str) -> String {
    let name = regex::escape(module);
    let before = Regex::new(&format!(r#",\s*"{name}"(\s*:)?"#)).expect("a valid pattern");
    let text = before.replace_all(text, |m: &regex::Captures| if m.get(1).is_some() { m[0].to_string() } else { String::new() });
    Regex::new(&format!(r#""{name}"\s*,\s*"#)).expect("a valid pattern").replace_all(&text, "").into_owned()
}

/// Take what only works for the author out of the desktop's configuration.
fn sanitize(config: &Path) -> Result {
    let drop = pattern(SWAY_DROP);
    let kept = |file: &Path| {
        Ok::<_, String>(tools::read(file)?.lines().filter(|l| !drop.is_match(l)).map(|l| format!("{l}\n")).collect::<String>())
    };
    let sway = config.join("sway/config");
    let system = "\n### DMON LINUX SYSTEM LAYER\n# Package defaults, then administrator drop-ins (/etc/dmon/sway.d). Both are\n\
                  # optional: sway skips an include whose glob matches nothing.\n\
                  include /usr/share/dmon/sway.d/*\ninclude /etc/dmon/sway.d/*\n";
    tools::write(&sway, kept(&sway)? + system)?;
    let effects = config.join("sway/swayfx.conf");
    tools::write(&effects, kept(&effects)?)?;
    let bar = config.join("sway/waybar/config");
    let modules = WAYBAR_DROP_MODULES.iter().fold(tools::read(&bar)?, |text, module| drop_module(&text, module));
    tools::write(&bar, modules)?;
    for file in tools::files(config)? {
        // only text files can name a home directory
        if let Some(text) = fs::read(&file).ok().and_then(|d| String::from_utf8(d).ok()).filter(|t| t.contains(AUTHOR_HOME)) {
            tools::write(&file, text.replace(AUTHOR_HOME, HOME_TOKEN))?;
        }
    }
    Ok(())
}

fn manifest(desktop: &Path) -> Result {
    let config = desktop.join("config");
    let mut files = Map::new();
    for file in tools::files(&config)? {
        let name = file.strip_prefix(&config).about(file.display())?.to_string_lossy().into_owned();
        files.insert(name, sha256(&fs::read(&file).about(file.display())?).into());
    }
    files.sort_keys();
    let all = json!({"files": files, "home_token": HOME_TOKEN, "schema": DESKTOP_SCHEMA});
    let mut text = Vec::new();
    let format = serde_json::ser::PrettyFormatter::with_indent(b" ");
    all.serialize(&mut serde_json::Serializer::with_formatter(&mut text, format)).about("MANIFEST.json")?;
    text.push(b'\n');
    tools::write(&desktop.join("MANIFEST.json"), text)
}

/// A small original Dmon Void gradient.
fn gradient(width: u32, height: u32) -> Result<Vec<u8>> {
    let mut pixels = Vec::with_capacity((width * height * 3) as usize);
    for y in 0..height {
        let t = f64::from(y) / f64::from((height - 1).max(1));
        let shade = |a: f64, b: f64| (a + (b - a) * t).round_ties_even() as u8;
        let pixel = [shade(21.0, 9.0), shade(27.0, 11.0), shade(34.0, 14.0)];
        pixels.extend(pixel.repeat(width as usize));
    }
    let mut out = Vec::new();
    let mut encoder = png::Encoder::new(&mut out, width, height);
    encoder.set_color(png::ColorType::Rgb);
    encoder.set_compression(png::Compression::Best);
    encoder.write_header().and_then(|mut w| w.write_image_data(&pixels)).about("the greeter's gradient")?;
    Ok(out)
}

/// No group or world write permission anywhere in a package.
fn restrict(dir: &Path) -> Result {
    for path in tools::entries(dir)?.iter().filter(|p| !p.is_symlink()) {
        let mode = path.metadata().about(path.display())?.permissions().mode() & 0o7777;
        fs::set_permissions(path, Permissions::from_mode(mode & !0o022)).about(path.display())?;
        if path.is_dir() {
            restrict(path)?;
        }
    }
    Ok(())
}

pub fn run(options: &Options) -> Result {
    let repo = fs::canonicalize(&options.repo).about(options.repo.display())?;
    let out = std::path::absolute(&options.out).about(options.out.display())?;
    if out.exists() {
        fs::remove_dir_all(&out).about(out.display())?;
    }
    let st = Stager { repo, out };
    let wanted = |name: &str| options.only.is_empty() || options.only.iter().any(|o| o == name);
    for name in ALL.into_iter().filter(|n| wanted(n)) {
        match name {
            "core" => st.core(),
            "shell" => st.shell(),
            "system" => st.system(),
            "wallpapers" => st.wallpapers(),
            "grub_theme" => st.grub_theme(),
            "plymouth" => st.plymouth(),
            "sddm_theme" => st.sddm_theme(),
            "branding" => st.branding(),
            "installer" => st.installer(),
            "recovery" => st.recovery(),
            "sdk" => st.sdk(),
            "docs" => st.docs(),
            "keyring" => st.keyring(options.keyring.as_deref()),
            _ => st.mirrorlist(options.repo_url.as_deref()),
        }?;
    }
    for (program, part, package, path) in [
        (&options.gaming_engine, "core", "dmon-core", "/usr/lib/dmon/dmon-gaming-engine"),
        (&options.cli, "core", "dmon-core", "/usr/bin/dmon"),
        (&options.daemon, "shell", "dmon-shell", "/usr/lib/dmon/dmon-daemon"),
        (&options.popups, "shell", "dmon-shell", "/usr/lib/dmon/dmon-popups"),
        (&options.installer, "installer", "dmon-installer", "/usr/bin/dmon-install"),
        (&options.recovery, "recovery", "dmon-recovery", "/usr/bin/dmon-recovery"),
    ] {
        if let Some(program) = program.as_ref().filter(|_| wanted(part)) {
            st.put(package, std::path::absolute(program).about(program.display())?, path, Some(0o755))?;
        }
    }
    if let Some(dir) = options.root_helpers.as_ref().filter(|_| wanted("system")) {
        for program in ROOT_PROGRAMS {
            st.put("dmon-system", std::path::absolute(dir.join(program)).about(program)?, &format!("/usr/lib/dmon/{program}"), Some(0o755))?;
        }
    }
    restrict(&st.out)?;
    let mut counts = Map::new();
    for package in tools::entries(&st.out)? {
        counts.insert(file_name(&package), tools::files(&package)?.len().into());
    }
    println!("{}", Value::Object(counts));
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_bar_stays_valid_without_the_authors_modules() {
        let repo = tools::repo().unwrap();
        let dir = tempfile::tempdir().unwrap();
        fs::create_dir_all(dir.path().join("sway/waybar")).unwrap();
        for (from, to) in [("sway/config", "sway/config"), ("sway/swayfx.conf", "sway/swayfx.conf"), ("waybar/config", "sway/waybar/config")] {
            tools::copy(&repo.join(from), &dir.path().join(to)).unwrap();
        }
        sanitize(dir.path()).unwrap();
        let text = tools::read(&dir.path().join("sway/waybar/config")).unwrap();
        let bar: Value = serde_json::from_str(&Regex::new(r"(?m)^\s*//.*$").unwrap().replace_all(&text, "")).unwrap();
        let mut shown: Vec<&Value> = Vec::new();
        for (key, value) in bar.as_object().unwrap() {
            let list = if key.starts_with("modules-") { value } else { &value["modules"] };
            shown.extend(list.as_array().into_iter().flatten());
        }
        assert!(WAYBAR_DROP_MODULES.iter().all(|m| !shown.contains(&&json!(m))));
        assert!(shown.contains(&&json!("group/system")) && shown.contains(&&json!("custom/hotspot")));
        let sway = tools::read(&dir.path().join("sway/config")).unwrap();
        assert!(!sway.contains(AUTHOR_HOME) && sway.ends_with("include /etc/dmon/sway.d/*\n"));
    }

    #[test]
    fn root_helpers_are_packaged_outside_usr_local() {
        let out = tempfile::tempdir().unwrap();
        let st = Stager { repo: tools::repo().unwrap(), out: out.path().into() };
        st.system().unwrap();
        let root = out.path().join("dmon-system");
        for file in tools::files(&root).unwrap() {
            let text = tools::read(&file).unwrap();
            assert!(!text.contains("/usr/local/libexec") && !text.contains("/usr/local/bin/graphite"), "{}", file.display());
            // whatever a service, hook or polkit rule starts is in the package, or is one of the built programs
            for name in Regex::new(r"/usr/lib/dmon/([a-z0-9-]+)").unwrap().captures_iter(&text).map(|c| c[1].to_string()) {
                let known = root.join("usr/lib/dmon").join(&name).is_file() || ROOT_PROGRAMS.contains(&name.as_str());
                assert!(known || name == "graphite-hostapd-p2p", "{name} in {}", file.display());
            }
        }
    }
}
