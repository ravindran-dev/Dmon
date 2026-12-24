//! The dmon command, end to end.
mod common;
use common::{Home, files, read, repo, themes};
use serde_json::Value;
use std::collections::BTreeSet;
use std::fs;
use std::os::unix::fs::PermissionsExt;

#[test]
fn every_theme_renders_completely() {
    let home = Home::new();
    let fill = regex::Regex::new("fill=\"(#[0-9A-F]+)\"").unwrap();
    let colours = |svg: &str| fill.captures_iter(svg).map(|m| m[1].to_string()).collect::<BTreeSet<_>>();
    let lion = colours(include_str!("../../../assets/brand/svg/dmon-mark-small.svg"));
    assert_eq!(lion.len(), 3);
    for id in themes() {
        home.dmon(&["theme", "set", &id, "--no-reload"]);
        for file in files(&home.path("config")) {
            assert!(!read(&file).contains("{{"), "{id}: {}", file.display());
        }
        let tokens: Value = serde_json::from_str(&read(home.path("config/dmon/theme/tokens.json"))).unwrap();
        assert_eq!(tokens["id"], id.as_str());
        assert_eq!(tokens["ansi"].as_array().unwrap().len(), 16);
        let icon_theme = tokens["icon_theme"].as_str().unwrap();
        let index = glib::KeyFile::new();
        index.load_from_file(home.path(&format!("data/icons/{icon_theme}/index.theme")), glib::KeyFileFlags::NONE).unwrap();
        assert_eq!(index.string("scalable/apps", "Type").unwrap(), "Scalable");
        // the Dmon lion keeps its own colours on every theme, open hub or not
        for name in ["panel-mark", "panel-mark-active"] {
            let mark = read(home.path(&format!("config/dmon/theme/{name}.svg")));
            assert_eq!(colours(&mark), lion, "{id}: {name}");
        }
    }
}

#[test]
fn sway_frames_the_focused_window_and_ripples_in_the_accent() {
    let home = Home::new();
    for (id, accent) in [("void", "#B8F53D"), ("mono", "#CFCFD2")] {
        home.dmon(&["theme", "set", id, "--no-reload"]);
        let conf = read(home.path("config/sway/dmon-theme.conf"));
        assert!(conf.lines().any(|l| l.starts_with("client.focused ") && l.contains(accent)));
        assert!(conf.lines().any(|l| l == format!("set $dmon_ripple_accent {accent}")));
    }
}

#[test]
fn mako_plays_a_sound_except_in_do_not_disturb() {
    let home = Home::new();
    home.dmon(&["theme", "set", "frost", "--no-reload"]);
    let conf = read(home.path("config/mako/config"));
    assert!(conf.contains("dmon-run.sh\" audio-mixer play notifications") && conf.contains("assets/sounds/dmon-notify.wav"));
    assert!(conf.contains("[app-name=\"Dmon Clock\"]\non-notify=none"));
    for mode in ["do-not-disturb", "dmon-notifications-muted"] {
        assert!(conf.contains(&format!("[mode={mode}]\ninvisible=1\non-notify=none")));
    }
}

#[test]
fn firefox_follows_the_active_theme() {
    let home = Home::new();
    home.write("config/mozilla/firefox/test.default/prefs.js", "");
    home.dmon(&["theme", "set", "mono", "--no-reload"]);
    let swayfx = read(home.path("config/sway/dmon-theme-fx.conf"));
    assert!(swayfx.lines().any(|line| line == r#"for_window [app_id="firefox"] opacity 1"#));
    let css = read(home.path("config/mozilla/firefox/test.default/chrome/userChrome.css"));
    for wanted in ["--dmon-bg0: #0A0A0B;", ":root[lwtheme]", "--dmon-bg0: var(--lwt-accent-color, #0A0A0B);",
                   "--dmon-bg1: var(--toolbar-background-color, #111112);", "#urlbar-input::placeholder",
                   "--dmon-field-focus-text: var(--toolbar-field-text-color-focus,"] {
        assert!(css.contains(wanted), "{wanted}");
    }
    for unwanted in ["@media (prefers-color-scheme:", "var(--toolbar-bgcolor,", "var(--toolbar-field-color,"] {
        assert!(!css.contains(unwanted), "{unwanted}");
    }
}

#[test]
fn version_help_and_usage_errors() {
    let home = Home::new();
    assert!(home.dmon(&["--version"]).starts_with("dmon "));
    assert!(home.dmon(&["--help"]).contains("own your space"));
    assert!(home.dmon(&[]).contains("own your space"));
    for wrong in [&["theme", "set", "nope"][..], &["theme", "set", "../void"], &["theme", "paint"], &["nope"]] {
        assert_eq!(home.try_dmon(wrong).code, 2, "{wrong:?}");
    }
}

#[test]
fn config_values_are_checked() {
    let home = Home::new();
    home.dmon(&["init"]);
    for wrong in [["appearance.motion", "wild"], ["bogus.key", "1"], ["lock.autolock", "maybe"], ["sound.screenshot", "maybe"]] {
        assert_eq!(home.try_dmon(&["config", "set", wrong[0], wrong[1]]).code, 2, "{wrong:?}");
    }
    home.dmon(&["config", "set", "appearance.motion", "reduced"]);
    assert_eq!(home.dmon(&["config", "get", "appearance.motion"]).trim(), "reduced");
    assert_eq!(home.dmon(&["config", "get", "sound.screenshot"]).trim(), "true");
    home.dmon(&["config", "set", "sound.screenshot", "false"]);
    assert!(home.dmon(&["config", "show"]).contains("screenshot = false"));
}

#[test]
fn the_users_own_settings_survive_a_change() {
    let home = Home::new();
    home.write("config/dmon/config.toml", "[mine]\nlist = [1, 2]\nname = \"it's é\"\n[panel]\nlogo = false\n");
    home.dmon(&["config", "set", "appearance.motion", "off"]);
    let saved: toml::Table = toml::from_str(&read(home.path("config/dmon/config.toml"))).unwrap();
    assert_eq!(saved["mine"]["name"].as_str(), Some("it's é"));
    assert_eq!(saved["mine"]["list"].as_array().unwrap().len(), 2);
    assert_eq!(saved["panel"]["logo"].as_bool(), Some(false));
}

#[test]
fn broken_toml_is_reported_and_can_be_reset() {
    let home = Home::new();
    let file = home.write("config/dmon/config.toml", "[appearance\ntheme=");
    let done = home.try_dmon(&["theme"]);
    assert_eq!(done.code, 1);
    assert!(done.err.contains("invalid TOML"));
    home.dmon(&["config", "reset", "--yes"]);
    home.dmon(&["theme"]);
    let backups = files(file.parent().unwrap()).iter().filter(|p| p.to_string_lossy().contains(".toml.bak-")).count();
    assert_eq!(backups, 1);
}

#[test]
fn json_output_parses() {
    let home = Home::new();
    home.dmon(&["init"]);
    for args in [["theme", "list"], ["config", "show"], ["boot", "status"], ["autolock", "status"], ["profile", "list"]] {
        let text = home.dmon(&[args[0], args[1], "--json"]);
        serde_json::from_str::<Value>(&text).unwrap();
    }
    for command in ["status", "doctor"] {
        serde_json::from_str::<Value>(&home.try_dmon(&[command, "--json"]).out).unwrap();
    }
}

fn backups(home: &Home) -> Vec<std::path::PathBuf> {
    let mut found = files(&home.path("state/dmon/backups"));
    found.sort();
    found
}

#[test]
fn backup_and_restore_bring_everything_back() {
    let home = Home::new();
    home.write("config/sway/waybar/style.css", "@import url(\"dmon-colors.css\");\n");
    home.write("config/sway/config", "original\n");
    home.dmon(&["init"]); // also links dmon-colors.css into the stylesheet's folder
    let link = home.path("config/sway/waybar/dmon-colors.css");
    assert!(link.is_symlink());
    home.dmon(&["backup"]);
    let archive = backups(&home).pop().unwrap();
    assert_eq!(archive.metadata().unwrap().permissions().mode() & 0o777, 0o600);
    home.write("config/sway/config", "changed\n");
    fs::remove_file(&link).unwrap();

    let refused = home.try_dmon(&["restore", archive.to_str().unwrap()]); // no terminal, no --yes
    assert_eq!(refused.code, 1);
    assert_eq!(read(home.path("config/sway/config")), "changed\n");

    let done = home.try_dmon(&["restore", archive.to_str().unwrap(), "--yes"]);
    assert_eq!((done.code, done.err.as_str()), (0, ""));
    assert_eq!(read(home.path("config/sway/config")), "original\n");
    assert!(link.is_symlink() && link.exists());
    // restore keeps a backup of the state it replaced
    assert!(backups(&home).len() >= 2);
}

#[test]
fn restore_refuses_archives_dmon_did_not_make() {
    let home = Home::new();
    home.write("ssh/authorized_keys", "x");
    let mut tar = home.command("tar");
    tar.args(["czf", "evil.tar.gz", "ssh"]);
    assert_eq!(Home::finish(tar).code, 0);
    let done = home.try_dmon(&["restore", "evil.tar.gz", "--yes"]);
    assert_eq!(done.code, 1);
    assert!(done.err.contains("did not back up"));
    assert!(!home.path("config/ssh").exists());
    home.write("not.tar.gz", "hello");
    assert_eq!(home.try_dmon(&["restore", "not.tar.gz", "--yes"]).code, 1);
}

#[test]
fn reload_never_signals_a_bar_that_sway_is_restarting() {
    let mut home = Home::new();
    home.dmon(&["init"]);
    let _ = fs::remove_file(home.path("calls"));
    home.dmon(&["reload"]);
    assert!(home.calls().contains("pkill -USR2 -x waybar")); // no sway: the bar reloads itself
    home.set("SWAYSOCK", "/none");
    let _ = fs::remove_file(home.path("calls"));
    let result: Value = serde_json::from_str(&home.dmon(&["reload", "--json"])).unwrap();
    assert_eq!((&result["sway"], &result["waybar"]), (&"reloaded".into(), &"restarted".into()));
    assert!(!home.calls().contains("-USR2 -x waybar"));
}

#[test]
fn a_light_theme_reaches_the_other_apps() {
    let mut home = Home::new();
    home.set("SWAYSOCK", "/none");
    let ini = home.write("config/gtk-3.0/settings.ini", "[Settings]\ngtk-theme-name=Adwaita-dark\ngtk-application-prefer-dark-theme=true\n");
    let cli = home.write(".gemini/antigravity-cli/settings.json", "{\"colorScheme\": \"GitHub Dark\"}\n");
    home.write("config/sway/dmon-run.sh", "");
    home.dmon(&["theme", "set", "frost"]);
    assert!(home.calls().contains("color-scheme prefer-light"));
    assert!(home.calls().lines().any(|line| line == r#"swaymsg [app_id="firefox"] opacity 1"#));
    assert_eq!(read(ini), "[Settings]\ngtk-theme-name=Dmon-frost\ngtk-application-prefer-dark-theme=false\n");
    assert!(home.calls().contains("icon-theme Dmon-frost"));
    assert_eq!(read(cli), "{\n  \"colorScheme\": \"GitHub Light\"\n}\n");
    let appearance = read(repo().join("sway/appearance.sh"));
    assert!(appearance.contains("color-scheme \"prefer-$mode\"") && appearance.contains(".icon_theme"));
}

#[test]
fn boot_previews_pass_the_mode_and_change_nothing() {
    let home = Home::new();
    let installer = repo().join("boot/install-boot-splash.sh");
    for mode in ["shutdown", "reboot"] {
        assert!(home.dmon(&["boot", "preview", "--mode", mode]).contains(&format!("--preview={mode}")));
        let mut script = home.command("bash");
        script.arg(&installer).arg(format!("--preview={mode}")).arg("--dry-run");
        let done = Home::finish(script);
        assert_eq!(done.code, 0, "{}", done.err);
        assert!(done.out.contains(&format!("preview Plymouth in {mode} mode")));
    }
    let mut script = home.command("bash");
    script.arg(installer).arg("--dry-run");
    let done = Home::finish(script);
    assert_eq!(done.code, 0, "{}", done.err);
    assert!(done.out.contains("would run"));
}

#[test]
fn a_game_gets_its_exact_arguments_and_returns_its_exit_code() {
    let home = Home::new();
    let odd = "two words; $(not a shell command)";
    let done = home.try_dmon(&["gaming", "run", "--", "sh", "-c", "printf '%s' \"$1\"; exit 7", "x", odd]);
    assert_eq!((done.code, done.out.as_str()), (7, odd));
}

#[test]
fn progress_passes_the_exit_code_on_and_tells_the_toast() {
    let mut home = Home::new();
    home.set("WAYLAND_DISPLAY", "dmon-test");
    let toast = home.write("config/sway/dmon-run.sh", "#!/bin/sh\necho \"$@\" >\"$HOME/toast\"\ncat >>\"$HOME/toast\"\n: >\"$HOME/closed\"\n");
    fs::set_permissions(toast, fs::Permissions::from_mode(0o755)).unwrap();
    assert_eq!(home.try_dmon(&["progress", "Copying", "sh", "-c", "exit 4"]).code, 4);
    for _ in 0..200 {
        if home.path("closed").exists() {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    let told = read(home.path("toast"));
    assert!(told.starts_with("launch-toast ") && told.lines().next().unwrap().ends_with("-- Copying"), "{told}");
    assert!(told.contains("\"result\":\"failed\""), "{told}");
    assert_eq!(home.try_dmon(&["progress", "x", "no-such-command"]).code, 127);
}
