//! The sway `bindsym` lines as readable rows:
//!
//!     Super + Shift + Q      Close window                     Windows
//!
//! Commands it does not know are shown as they are, so nothing is hidden.
use crate::util;
use regex::Regex;
use std::path::PathBuf;

const KEYS: [(&str, &str); 26] = [
    ("mod4", "Super"), ("mod1", "Alt"), ("ctrl", "Ctrl"), ("control", "Ctrl"), ("shift", "Shift"), ("super_l", "Super"),
    ("return", "Enter"), ("space", "Space"), ("escape", "Esc"), ("grave", "`"), ("print", "PrtSc"), ("left", "←"),
    ("right", "→"), ("up", "↑"), ("down", "↓"), ("tab", "Tab"), ("backspace", "Backspace"),
    ("xf86audioraisevolume", "Volume Up"), ("xf86audiolowervolume", "Volume Down"), ("xf86audiomute", "Mute"),
    ("xf86audiomicmute", "Mic Mute"), ("xf86monbrightnessup", "Brightness Up"),
    ("xf86monbrightnessdown", "Brightness Down"), ("xf86audioplay", "Play/Pause"), ("xf86audionext", "Next Track"),
    ("xf86audioprev", "Previous Track"),
];
const POPUPS: [(&str, &str); 20] = [
    ("hub", "Open Dmon Hub"), ("launcher", "Open the app launcher"), ("notifications", "Open notifications"),
    ("power", "Power menu"), ("gpu", "GPU status"), ("hotspot", "Wi-Fi hotspot"), ("wallpaper", "Choose a wallpaper"),
    ("netspeed", "Network speed test"), ("wifi", "Wi-Fi"), ("bluetooth", "Bluetooth"), ("volume", "Volume"),
    ("calendar", "Calendar"), ("media", "Now playing"), ("clipboard", "Clipboard history"),
    ("shield", "Dmon Shield: firewall, updates, open ports"), ("focus", "Focus mode"), ("tools", "Dmon Tools"), ("themes", "Choose a theme"),
    ("switcher", "Switch between windows"), ("recorder", "Pause or end the recording"),
];
const SCRIPTS: [(&str, &str); 9] = [
    ("power-menu.sh", "Power menu"), ("lock.sh", "Lock the screen"), ("show_keybindings.sh", "Show these shortcuts"),
    ("clipboard-popup.sh", "Clipboard history"), ("dmon-jarvis", "Open Dmon Jarvis"),
    ("text-grab.sh", "Copy or translate text from the screen"),
    (" record toggle", "Start or stop recording the screen"), (" magnifier", "Magnify the screen"),
    (" format-wheel", "Convert files"),
];
const SCREENSHOTS: [(&str, &str); 4] = [
    ("full", "Screenshot: whole screen"), ("area", "Screenshot: select an area"),
    ("clip", "Screenshot: area to clipboard only"), ("area-copy", "Screenshot: area to clipboard"),
];
const SIMPLE: [(&str, &str, &str); 13] = [
    ("kill", "Close window", "Windows"), ("reload", "Reload the desktop", "Dmon"),
    ("fullscreen toggle", "Fullscreen", "Windows"), ("floating toggle", "Float / tile window", "Windows"),
    ("splith", "Split horizontally", "Layout"), ("splitv", "Split vertically", "Layout"),
    ("layout toggle split", "Switch split direction", "Layout"), ("layout tabbed", "Tabbed layout", "Layout"),
    ("layout stacking", "Stacked layout", "Layout"), ("exit", "Log out", "Dmon"),
    ("focus mode_toggle", "Switch focus between floating and tiled", "Windows"),
    ("scratchpad show", "Show scratchpad", "Windows"), ("move scratchpad", "Send to scratchpad", "Windows"),
];

fn lookup(table: &[(&str, &'static str)], key: &str) -> Option<&'static str> {
    table.iter().find(|(k, _)| *k == key).map(|(_, v)| *v)
}

fn capture(pattern: &str, text: &str) -> Option<String> {
    Regex::new(pattern).expect("static regex").captures(text).map(|c| c[1].to_string())
}

type Variables = Vec<(String, String)>;

fn key_label(combo: &str, variables: &Variables) -> String {
    let name = |part: &str| {
        lookup(&KEYS, &part.to_lowercase()).map(String::from).unwrap_or_else(|| {
            if part.chars().count() == 1 { part.to_uppercase() } else { part.to_string() }
        })
    };
    combo
        .split('+')
        .map(|part| variables.iter().find(|(k, _)| k == part).map_or(part, |(_, v)| v))
        .flat_map(|part| part.split('+').map(name).collect::<Vec<_>>())
        .collect::<Vec<_>>()
        .join(" + ")
}

/// (description, group)
fn describe(command: &str, variables: &Variables) -> (String, &'static str) {
    let mut command = command.to_string();
    for (name, value) in variables {
        command = command.replace(name, value);
    }
    let command = Regex::new(r"\s+#.*$").expect("static regex").replace(&command, "").trim().to_string();
    let first = command.split(" && ").next().unwrap_or_default();
    let is = |text: &str| (text.to_string(), "Media");
    if let Some(popup) = capture(r#"popup\.sh"?\s+(\w+)"#, first) {
        return (lookup(&POPUPS, &popup).map_or_else(|| format!("Open {popup}"), String::from), "Dmon");
    }
    if let Some(mode) = capture(r"screenshot\.sh\s+([\w-]+)", first) {
        return (lookup(&SCREENSHOTS, &mode).unwrap_or("Screenshot").into(), "Screenshots");
    }
    if let Some(rest) = capture(r"launch\.sh\s+(.*)$", first) {
        let words = glib::shell_parse_argv(&rest).unwrap_or_default();
        let name = words.first().map(|w| w.to_string_lossy().into_owned());
        return (format!("Open {}", name.unwrap_or_else(|| rest.split(' ').next().unwrap_or_default().into())), "Apps");
    }
    if let Some((_, text)) = SCRIPTS.iter().find(|(script, _)| first.contains(script)) {
        return (text.to_string(), "Dmon");
    }
    if first.contains("openwhispr") {
        return (if first.contains("toggle") { "Voice dictation" } else { "Voice assistant" }.into(), "Apps");
    }
    if first.contains("wallpaper") && first.contains("random") {
        return ("Random wallpaper".into(), "Dmon");
    }
    if first.contains("makoctl dismiss") {
        return ("Dismiss all notifications".into(), "Dmon");
    }
    if first.contains("set-sink-volume") {
        return is(if first.contains('+') { "Volume up" } else { "Volume down" });
    }
    if first.contains("set-sink-mute") {
        return is("Mute / unmute");
    }
    if first.contains("brightnessctl") {
        return is(if first.contains('+') { "Brightness up" } else { "Brightness down" });
    }
    if let Some((_, rest)) = first.split_once("playerctl") {
        return is(&format!("Media: {}", rest.trim()));
    }
    if let Some((_, text, group)) = SIMPLE.iter().find(|(c, _, _)| *c == command) {
        return (text.to_string(), group);
    }
    if let Some(side) = capture(r"^focus (left|right|up|down)$", &command) {
        return (format!("Focus window {side}"), "Windows");
    }
    if let Some(side) = capture(r"^move (left|right|up|down)$", &command) {
        return (format!("Move window {side}"), "Windows");
    }
    if let Some(name) = capture(r#"^workspace (?:number )?"?([^"]+)"?$"#, &command) {
        return (format!("Go to workspace {name}"), "Workspaces");
    }
    if let Some(name) = capture(r#"^move (?:container )?to workspace (?:number )?"?([^"]+)"?$"#, &command) {
        return (format!("Move window to workspace {name}"), "Workspaces");
    }
    if let Some(target) = capture(r"^exec\s+(.*)$", &command) {
        let target = capture(r"^sh -c '(.*)'$", &target).unwrap_or(target);
        let program = target.split_whitespace().next().unwrap_or_default().trim_matches(['"', '\'']);
        return (format!("Run {}", program.rsplit('/').next().unwrap_or(program)), "Apps");
    }
    (command, "Other")
}

fn rows(config: &str) -> Vec<(String, String, &'static str)> {
    let set = Regex::new(r"^set\s+(\$\w+)\s+(.+)$").expect("static regex");
    let mut variables = Variables::new();
    let mut rows = Vec::new();
    for line in config.lines().map(str::trim) {
        if let Some(c) = set.captures(line) {
            let value = c[2].trim().trim_matches('"').to_string();
            match variables.iter_mut().find(|(k, _)| *k == c[1]) {
                Some((_, old)) => *old = value,
                None => variables.push((c[1].to_string(), value)),
            }
            continue;
        }
        if !line.starts_with("bindsym") {
            continue;
        }
        let words: Vec<&str> = line.split_whitespace().skip(1).skip_while(|w| w.starts_with("--")).collect();
        if let [combo, command @ ..] = &words[..] {
            if !command.is_empty() {
                let (text, group) = describe(&command.join(" "), &variables);
                rows.push((key_label(combo, &variables), text, group));
            }
        }
    }
    rows
}

pub fn main(args: &[String]) -> i32 {
    let path = args.first().map_or_else(|| util::config_home().join("sway/config"), PathBuf::from);
    let config = match std::fs::read_to_string(&path) {
        Ok(config) => config,
        Err(error) => {
            eprintln!("cannot read {}: {error}", path.display());
            return 1;
        }
    };
    for (keys, text, group) in rows(&config) {
        println!("{keys:<24}  {text:<52}  {group}");
    }
    0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn describes_bindings() {
        let config = "set $mod Mod4\nset $ws1 \"1\"\nbindsym $mod+Shift+q kill\nbindsym --locked $mod+1 workspace number $ws1\n\
                      bindsym $mod+Shift+v exec /x/launch.sh 'VS Code' vscode code code  # editor\n\
                      bindsym $mod+w exec /x/popup.sh wallpaper\nbindsym Ctrl+k exec sh -c 'foo bar'\nbindsym $mod+z nonsense here\n# bindsym x y\n";
        let got = rows(config);
        let expected = [
            ("Super + Shift + Q", "Close window", "Windows"),
            ("Super + 1", "Go to workspace 1", "Workspaces"),
            ("Super + Shift + V", "Open VS Code", "Apps"),
            ("Super + W", "Choose a wallpaper", "Dmon"),
            ("Ctrl + K", "Run foo", "Apps"),
            ("Super + Z", "nonsense here", "Other"),
        ];
        assert_eq!(got.iter().map(|(k, t, g)| (k.as_str(), t.as_str(), *g)).collect::<Vec<_>>(), expected);
    }
}
