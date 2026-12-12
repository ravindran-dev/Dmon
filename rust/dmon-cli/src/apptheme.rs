//! Theme adapters for apps with their own configuration formats.
use crate::out::{pgrep, run, write_changed};
use crate::theme::{Theme, ansi};
use crate::util;
use regex::Regex;
use serde_json::Value;
use std::collections::BTreeSet;
use std::io::{self, Write};
use std::os::fd::AsRawFd;
use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
use std::path::{Path, PathBuf};

pub fn render(config: &Path, t: &Theme) -> io::Result<()> {
    let mut lines = format!("id = \"{}\"\n", t.id);
    for (name, color) in &t.colors {
        lines += &format!("{name} = \"{color}\"\n");
    }
    write_changed(&config.join("dmon/theme/arkfm.toml"), &lines)?;

    let rofi = config.join("rofi");
    let Ok(settings) = std::fs::read_to_string(rofi.join("config.rasi")) else { return Ok(()) };
    let mut palette: Vec<(String, &str)> = [
        ("background", "bg1"), ("foreground", "fg"), ("background-color", "bg1"), ("border-color", "border"),
        ("normal-background", "bg1"), ("normal-foreground", "fg"), ("color0", "surface"),
        ("color11", "accent_hover"), ("color12", "accent"), ("color13", "warning"),
    ]
    .map(|(key, color)| (key.to_string(), t.color(color)))
    .into();
    let ansi = ansi(t);
    for (i, color) in ansi.iter().enumerate() {
        let key = format!("color{i}");
        if !palette.iter().any(|(k, _)| *k == key) {
            palette.push((key, color));
        }
    }
    let body: String = palette.iter().map(|(key, color)| format!("    {key}: {color};\n")).collect();
    let palette_path = rofi.join("dmon-colors.rasi");
    write_changed(&palette_path, &format!("* {{\n{body}}}\n"))?;

    // Follow the selected layout. Wallust can continue writing its own palette.
    let selected = Regex::new(r#"(?m)^@theme\s+"([^"]+)""#).expect("static regex");
    let Some(chosen) = selected.captures(&settings) else { return Ok(()) };
    let layout = rofi.join(chosen[1].strip_prefix("~/.config/rofi/").unwrap_or(&chosen[1]));
    if layout.parent() != Some(&rofi.join("themes")) || !layout.is_file() || layout.is_symlink() {
        return Ok(());
    }
    let style = std::fs::read_to_string(&layout)?;
    let old = "@theme \"~/.config/rofi/wallust/colors-rofi.rasi\"";
    if style.contains(old) {
        write_changed(&layout, &style.replacen(old, &format!("@theme \"{}\"", palette_path.display()), 1))?;
    }
    Ok(())
}

pub fn follow_system_in_browsers(config: &Path) {
    let uid = util::uid().to_string();
    for (folder, process) in [
        ("google-chrome", "chrome"),
        ("BraveSoftware/Brave-Browser", "brave"),
        ("chromium", "chromium"),
        ("microsoft-edge", "msedge"),
    ] {
        let root = config.join(folder);
        // a running browser would write its own copy back over ours
        if !root.is_dir() || pgrep(&["-u", &uid, "-x", process]) || root.join("SingletonLock").is_symlink() {
            continue;
        }
        for entry in std::fs::read_dir(&root).into_iter().flatten().flatten() {
            follow_system(&entry.path().join("Preferences"));
        }
    }
}

/// Switch a Chromium profile from a fixed light/dark theme to the system's.
fn follow_system(path: &Path) {
    if path.is_symlink() {
        return;
    }
    let Ok(text) = std::fs::read_to_string(path) else { return };
    let Ok(mut prefs) = serde_json::from_str::<Value>(&text) else { return };
    let Some(scheme) = prefs.pointer_mut("/browser/theme/color_scheme2") else { return };
    if *scheme == 1 || *scheme == 2 {
        *scheme = 0.into(); // Chromium BrowserColorScheme::kSystem
        let _ = write_changed(path, &prefs.to_string());
    }
}

/// Foot accepts palette updates as terminal output. Only send them to PTYs
/// owned by a Foot process from this user, including its server mode.
pub fn update_foot(t: &Theme) {
    let mut output: String =
        ansi(t).iter().enumerate().map(|(i, color)| format!("\x1b]4;{i};{color}\x1b\\")).collect();
    for (code, name) in [(10, "fg"), (11, "bg0"), (12, "accent"), (17, "accent"), (19, "on_accent")] {
        output += &format!("\x1b]{code};{}\x1b\\", t.color(name));
    }
    let uid = util::uid();
    let index = Regex::new(r"(?m)^tty-index:\s*(\d+)$").expect("static regex");
    let mut terminals = BTreeSet::new();
    for pid in run(&["pgrep", "-u", &uid.to_string(), "-x", "foot"]).out.split_whitespace() {
        for info in std::fs::read_dir(format!("/proc/{pid}/fdinfo")).into_iter().flatten().flatten() {
            let text = std::fs::read_to_string(info.path()).unwrap_or_default();
            if let Some(found) = index.captures(&text) {
                terminals.insert(PathBuf::from(format!("/dev/pts/{}", &found[1])));
            }
        }
    }
    for path in terminals {
        let flags = libc::O_NOCTTY | libc::O_NONBLOCK | libc::O_NOFOLLOW;
        let Ok(mut tty) = std::fs::File::options().write(true).custom_flags(flags).open(path) else { continue };
        // SAFETY: isatty on a descriptor we own.
        if tty.metadata().is_ok_and(|m| m.uid() == uid) && unsafe { libc::isatty(tty.as_raw_fd()) } == 1 {
            let _ = tty.write_all(output.as_bytes());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    #[test]
    fn chromium_profiles_follow_the_system_and_stay_private() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("Preferences");
        std::fs::write(&path, r#"{"z":1,"browser":{"theme":{"color_scheme2":2}},"name":"é"}"#).unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600)).unwrap();
        follow_system(&path);
        assert_eq!(std::fs::read_to_string(&path).unwrap(),
                   r#"{"z":1,"browser":{"theme":{"color_scheme2":0}},"name":"é"}"#);
        assert_eq!(path.metadata().unwrap().permissions().mode() & 0o777, 0o600);
    }

    #[test]
    fn rofi_uses_the_palette_in_the_selected_layout() {
        let dir = tempfile::tempdir().unwrap();
        let rofi = dir.path().join("rofi");
        std::fs::create_dir_all(rofi.join("themes")).unwrap();
        std::fs::write(rofi.join("config.rasi"), "@theme \"~/.config/rofi/themes/a.rasi\"\n").unwrap();
        std::fs::write(rofi.join("themes/a.rasi"), "@theme \"~/.config/rofi/wallust/colors-rofi.rasi\"\nx\n").unwrap();
        render(dir.path(), &crate::theme::repo_theme("void")).unwrap();
        let layout = std::fs::read_to_string(rofi.join("themes/a.rasi")).unwrap();
        assert!(layout.contains("rofi/dmon-colors.rasi") && layout.ends_with("\nx\n"));
        let palette = std::fs::read_to_string(rofi.join("dmon-colors.rasi")).unwrap();
        assert_eq!(palette.matches("color12:").count(), 1);
    }
}
