//! Contents of the target system's configuration files. The executor writes
//! what these return below the target root, never into the live system.
use crate::model::{InstallPlan, quoted};
use regex::Regex;
use std::sync::LazyLock;

const RESERVED_USERS: [&str; 17] = [
    "root", "bin", "daemon", "mail", "ftp", "http", "nobody", "dbus", "sddm", "systemd-network", "systemd-resolve", "polkitd", "rtkit",
    "git", "avahi", "colord", "dmon-live",
];

fn matches(pattern: &str, text: &str) -> bool {
    Regex::new(pattern).is_ok_and(|p| p.is_match(text))
}

pub fn validate_identity(plan: &InstallPlan) -> Vec<String> {
    let mut errors = Vec::new();
    let mut need = |ok: bool, why: String| {
        if !ok {
            errors.push(why);
        }
    };
    let host = &plan.hostname;
    need(matches("^[a-z0-9-]{1,63}$", host) && !host.starts_with('-') && !host.ends_with('-'),
         "hostname: 1-63 lowercase letters, digits or '-', not starting/ending with '-'".into());
    let user = plan.user.username.as_str();
    let valid = matches("^[a-z_][a-z0-9_-]{0,31}$", user);
    need(valid, "username: lowercase letters, digits, '_' or '-', starting with a letter or '_'".into());
    need(!RESERVED_USERS.contains(&user), format!("username {} is reserved by the system", quoted(user)));
    need(!plan.user.full_name.contains([':', '\n', ',']), "full name must not contain ':' ',' or newlines".into());
    need(matches("^[A-Za-z0-9_+-]+(/[A-Za-z0-9_+-]+)*$", &plan.timezone), "timezone must look like Region/City".into());
    need(matches("^[A-Za-z0-9_.@-]+$", &plan.language), "invalid language/locale".into());
    for (name, value) in [("keyboard", &plan.keyboard), ("xkb_layout", &plan.xkb_layout)] {
        need(matches("^[A-Za-z0-9_,()-]+$", value), format!("invalid {name}"));
    }
    errors
}

pub fn mkinitcpio_dropin(encrypt: bool, portable: bool) -> String {
    let hooks = ["base", "systemd", "plymouth", "autodetect", "microcode", "modconf", "kms", "keyboard", "sd-vconsole", "block",
                 "sd-encrypt", "filesystems", "fsck"];
    // a portable system must boot on other machines: keep every storage/USB driver
    let wanted = |hook: &&str| !(portable && *hook == "autodetect") && (encrypt || *hook != "sd-encrypt");
    let hooks: Vec<_> = hooks.into_iter().filter(wanted).collect();
    let note = if portable { "# portable install: no autodetect, so the image boots on other hardware\n" } else { "" };
    format!("# Written by the Dmon installer.\n{note}HOOKS=({})\n", hooks.join(" "))
}

/// An opened LUKS volume: its UUID and the name it is mapped to.
pub struct Luks {
    pub uuid: String,
    pub name: String,
}

/// Extra GRUB_CMDLINE_LINUX: LUKS mappings, btrfs root subvolume, NVIDIA KMS.
pub fn kernel_cmdline(luks: &[Luks], btrfs: bool, nvidia: bool, console: &str) -> Result<String, String> {
    let mut args: Vec<String> = luks.iter().map(|l| format!("rd.luks.name={}={}", l.uuid, l.name)).collect();
    if luks.iter().any(|l| l.name == "cryptroot") {
        args.push("root=/dev/mapper/cryptroot".into());
    }
    if btrfs {
        args.push("rootflags=subvol=@".into());
    }
    if nvidia {
        args.push("nvidia_drm.modeset=1".into());
    }
    if !console.is_empty() {
        if !matches("^tty[A-Za-z0-9]+(,[0-9]+)?$", console) {
            return Err(format!("invalid console {}", quoted(console)));
        }
        args.extend([format!("console={console}"), "console=tty0".into()]);
    }
    Ok(args.join(" "))
}

fn joined(lines: &[String]) -> String {
    lines.join("\n") + "\n"
}

/// Set KEY="value" lines in /etc/default/grub, keeping everything else.
pub fn edit_default_grub(text: &str, settings: &[(&str, &str)]) -> String {
    let mut lines: Vec<String> = text.lines().map(String::from).collect();
    for (key, value) in settings {
        let line = format!("{key}=\"{value}\"");
        let sets = |l: &String| {
            let l = l.trim_start();
            l.strip_prefix('#').unwrap_or(l).trim_start().strip_prefix(key).is_some_and(|rest| rest.starts_with('='))
        };
        match lines.iter().position(sets) {
            Some(i) => lines[i] = line,
            None => lines.push(line),
        }
    }
    joined(&lines)
}

pub fn grub_settings<'a>(cmdline: &'a str, os_prober: bool, theme: &'a str) -> [(&'static str, &'a str); 9] {
    [
        ("GRUB_DISTRIBUTOR", "Dmon"), ("GRUB_TIMEOUT", "5"), ("GRUB_TIMEOUT_STYLE", "menu"),
        ("GRUB_CMDLINE_LINUX_DEFAULT", "loglevel=3 quiet splash"), ("GRUB_CMDLINE_LINUX", cmdline), ("GRUB_GFXMODE", "auto"),
        ("GRUB_GFXPAYLOAD_LINUX", "keep"), ("GRUB_DISABLE_OS_PROBER", if os_prober { "false" } else { "true" }), ("GRUB_THEME", theme),
    ]
}

pub fn locale_gen(text: &str, locales: &[&str]) -> String {
    let mut out: Vec<String> = text.lines().map(|line| {
        let entry = line.trim_start_matches('#').trim();
        let wanted = locales.iter().any(|l| entry.strip_prefix(l).is_some_and(|rest| rest.starts_with(' ')));
        if wanted { entry } else { line }.to_string()
    }).collect();
    for locale in locales {
        if !out.iter().any(|l| !l.starts_with('#') && l.split_whitespace().next() == Some(locale)) {
            out.push(format!("{locale} {}", if locale.ends_with("UTF-8") { "UTF-8" } else { "ISO-8859-1" }));
        }
    }
    joined(&out)
}

pub fn hosts(hostname: &str) -> String {
    format!("127.0.0.1\tlocalhost\n::1\t\tlocalhost\n127.0.1.1\t{hostname}.localdomain\t{hostname}\n")
}

pub const SUDOERS_WHEEL: &str = "# Written by the Dmon installer: members of wheel may use sudo.\n%wheel ALL=(ALL:ALL) ALL\n";

pub fn sway_keyboard(layout: &str) -> String {
    format!("# Written by the Dmon installer.\ninput type:keyboard {{\n    xkb_layout \"{layout}\"\n}}\n")
}

pub fn xorg_keyboard(layout: &str) -> String {
    format!(
        "# Written by the Dmon installer (keyboard on the login screen).\nSection \"InputClass\"\n    Identifier \"system-keyboard\"\n    \
         MatchIsKeyboard \"on\"\n    Option \"XkbLayout\" \"{layout}\"\nEndSection\n"
    )
}

pub const SDDM_CONF: &str = "# Written by the Dmon installer.\n[Theme]\nCurrent=dmon-lofi\n\n[General]\n\
                             # The greeter runs on X11 (xorg-server); the Dmon session itself is Wayland.\nDisplayServer=x11\n";
pub const PLYMOUTH_CONF: &str = "[Daemon]\nTheme=dmon\nShowDelay=0\n";
pub const ZRAM_CONF: &str = "[zram0]\nzram-size = min(ram / 2, 8192)\ncompression-algorithm = zstd\n";

/// Add the [dmon] repository ahead of [core], once.
pub fn pacman_dmon_section(text: &str) -> String {
    static CORE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?m)^\[core\]").unwrap());
    if text.lines().any(|l| l.starts_with("[dmon]")) {
        return text.into();
    }
    let block = "# Dmon Linux packages (signed; key in dmon-keyring)\n[dmon]\nInclude = /etc/pacman.d/dmon-mirrorlist\n\n";
    match CORE.find(text) {
        Some(core) => format!("{}{block}{}", &text[..core.start()], &text[core.start()..]),
        None => format!("{text}\n{block}"),
    }
}

pub fn pacman_enable_multilib(text: &str) -> String {
    static SECTION: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?m)^#\[multilib\]\n#Include = (.*)$").unwrap());
    SECTION.replace_all(text, "[multilib]\nInclude = $1").into_owned()
}

pub fn mirrorlist_has_server(text: &str) -> bool {
    text.lines().any(|l| l.trim().starts_with("Server"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::UserAccount;

    fn plan(hostname: &str, user: &str, full_name: &str, timezone: &str) -> InstallPlan {
        let user = UserAccount { username: user.into(), full_name: full_name.into(), admin: true };
        InstallPlan { hostname: hostname.into(), user, timezone: timezone.into(), ..Default::default() }
    }

    #[test]
    fn identity() {
        assert!(validate_identity(&plan("dmon-pc", "alex", "", "Asia/Kolkata")).is_empty());
        assert_eq!(validate_identity(&plan("-Bad_", "root", "a:b", "../../etc/passwd")).len(), 4);
        assert_eq!(validate_identity(&plan("a\n", "b\n", "", "UTC\n")).len(), 3);
    }

    #[test]
    fn boot_image_hooks() {
        assert!(mkinitcpio_dropin(true, false).contains("sd-encrypt") && !mkinitcpio_dropin(false, false).contains("sd-encrypt"));
        let hooks = |text: String| text.lines().find(|l| l.starts_with("HOOKS")).unwrap().to_string();
        assert!(!hooks(mkinitcpio_dropin(false, true)).contains("autodetect") && hooks(mkinitcpio_dropin(false, false)).contains("autodetect"));
        assert!(mkinitcpio_dropin(false, false).contains("plymouth"));
    }

    #[test]
    fn command_line_and_grub() {
        let luks = [Luks { uuid: "1234".into(), name: "cryptroot".into() }];
        let line = kernel_cmdline(&luks, true, false, "").unwrap();
        assert_eq!(line, "rd.luks.name=1234=cryptroot root=/dev/mapper/cryptroot rootflags=subvol=@");
        assert_eq!(kernel_cmdline(&[], false, true, "ttyS0,115200").unwrap(), "nvidia_drm.modeset=1 console=ttyS0,115200 console=tty0");
        assert!(kernel_cmdline(&[], false, false, "ttyS0 init=/bin/sh").is_err());
        let settings = grub_settings(&line, false, "/boot/grub/themes/t/theme.txt");
        let text = edit_default_grub("GRUB_TIMEOUT=5\n#GRUB_THEME=\"/x\"\nOTHER=1\n", &settings);
        assert!(text.contains("GRUB_THEME=\"/boot/grub/themes/t/theme.txt\"") && text.contains("OTHER=1"));
        assert_eq!((text.matches("GRUB_TIMEOUT=").count(), text.matches("GRUB_THEME").count()), (1, 1));
    }

    #[test]
    fn pacman_sections() {
        let base = "[options]\nX=1\n\n[core]\nInclude = a\n\n#[multilib]\n#Include = /etc/pacman.d/mirrorlist\n";
        let out = pacman_dmon_section(base);
        assert!(out.find("[dmon]") < out.find("[core]"));
        assert_eq!(pacman_dmon_section(&out), out);
        assert!(pacman_enable_multilib(base).contains("\n[multilib]\nInclude = /etc/pacman.d/mirrorlist"));
        assert!(!mirrorlist_has_server("# Server = x\n") && mirrorlist_has_server("\n  Server = x"));
    }

    #[test]
    fn locales() {
        let out = locale_gen("#en_US.UTF-8 UTF-8\n#de_DE.UTF-8 UTF-8\n", &["en_US.UTF-8", "ta_IN.UTF-8", "en_US"]);
        assert_eq!(out, "en_US.UTF-8 UTF-8\n#de_DE.UTF-8 UTF-8\nta_IN.UTF-8 UTF-8\nen_US ISO-8859-1\n");
    }
}
