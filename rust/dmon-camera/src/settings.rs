//! Preferences, kept in the same INI file the Qt camera wrote so choices carry over.
use std::cell::RefCell;
use std::collections::BTreeMap;
use std::path::PathBuf;

pub fn config_home() -> PathBuf {
    xdg("XDG_CONFIG_HOME", ".config")
}

pub fn xdg(variable: &str, fallback: &str) -> PathBuf {
    std::env::var_os(variable)
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .unwrap_or_else(|| home().join(fallback))
}

pub fn home() -> PathBuf {
    std::env::var_os("HOME").map(PathBuf::from).unwrap_or_else(|| "/".into())
}

pub struct Settings {
    path: PathBuf,
    values: RefCell<BTreeMap<String, String>>,
}

impl Settings {
    pub fn open() -> Self {
        Self::at(config_home().join("Dmon/dmon-camera.conf"))
    }

    pub fn at(path: PathBuf) -> Self {
        let mut values = BTreeMap::new();
        let mut section = String::new();
        for line in std::fs::read_to_string(&path).unwrap_or_default().lines() {
            let line = line.trim();
            if let Some(name) = line.strip_prefix('[').and_then(|l| l.strip_suffix(']')) {
                section = if name == "General" { String::new() } else { format!("{name}/") };
            } else if let Some((key, value)) = line.split_once('=') {
                values.insert(format!("{section}{}", key.trim()), value.trim().to_string());
            }
        }
        Settings { path, values: RefCell::new(values) }
    }

    fn raw(&self, key: &str) -> Option<String> {
        self.values.borrow().get(key).cloned()
    }

    pub fn text(&self, key: &str, fallback: &str) -> String {
        self.raw(key).map(|v| split_list(&v).join(", ")).unwrap_or_else(|| fallback.to_string())
    }

    pub fn int(&self, key: &str, fallback: i64) -> i64 {
        self.raw(key).and_then(|v| v.parse().ok()).unwrap_or(fallback)
    }

    pub fn number(&self, key: &str, fallback: f64) -> f64 {
        self.raw(key).and_then(|v| v.parse().ok()).unwrap_or(fallback)
    }

    pub fn flag(&self, key: &str, fallback: bool) -> bool {
        self.raw(key).map(|v| v == "true" || v == "1").unwrap_or(fallback)
    }

    pub fn list(&self, key: &str) -> Vec<String> {
        match self.raw(key) {
            Some(v) if v != "@Invalid()" => split_list(&v).into_iter().filter(|s| !s.is_empty()).collect(),
            _ => Vec::new(),
        }
    }

    pub fn set(&self, key: &str, value: impl std::fmt::Display) {
        self.values.borrow_mut().insert(key.to_string(), quote(&value.to_string()));
        self.save();
    }

    pub fn set_list(&self, key: &str, values: &[String]) {
        let joined = values.iter().map(|v| quote(v)).collect::<Vec<_>>().join(", ");
        self.values.borrow_mut().insert(key.to_string(), joined);
        self.save();
    }

    pub fn remove(&self, key: &str) {
        self.values.borrow_mut().remove(key);
        self.save();
    }

    fn save(&self) {
        let mut sections: BTreeMap<String, Vec<String>> = BTreeMap::new();
        for (key, value) in self.values.borrow().iter() {
            let (section, name) = key.split_once('/').unwrap_or(("General", key));
            sections.entry(section.to_string()).or_default().push(format!("{name}={value}"));
        }
        let text: String = sections.iter().map(|(s, lines)| format!("[{s}]\n{}\n\n", lines.join("\n"))).collect();
        let Some(folder) = self.path.parent() else { return };
        let temporary = self.path.with_extension("conf.new");
        if std::fs::create_dir_all(folder).is_ok() && std::fs::write(&temporary, text).is_ok() {
            let _ = std::fs::rename(temporary, &self.path);
        }
    }
}

fn quote(value: &str) -> String {
    let escaped = value.replace('\\', "\\\\").replace('"', "\\\"").replace('\n', "\\n");
    if escaped.is_empty() || escaped.contains([',', ';', '=']) || escaped.starts_with('@') || value != value.trim() {
        format!("\"{escaped}\"")
    } else {
        escaped
    }
}

/// Undo QSettings' escaping; an unquoted comma separates list items.
fn split_list(raw: &str) -> Vec<String> {
    let (mut items, mut item, mut quoted) = (Vec::new(), String::new(), false);
    let mut chars = raw.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '"' => quoted = !quoted,
            ',' if !quoted => {
                items.push(std::mem::take(&mut item));
                while chars.peek() == Some(&' ') {
                    chars.next();
                }
            }
            '\\' => match chars.next() {
                Some('n') => item.push('\n'),
                Some('t') => item.push('\t'),
                Some('x') => {
                    let mut code = 0;
                    while let Some(digit) = chars.peek().and_then(|d| d.to_digit(16)) {
                        code = code * 16 + digit;
                        chars.next();
                    }
                    item.extend(char::from_u32(code));
                }
                Some(other) => item.push(other),
                None => {}
            },
            other => item.push(other),
        }
    }
    items.push(item);
    items
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_what_qt_wrote_and_round_trips() {
        let path = std::env::temp_dir().join(format!("dmon-camera-settings-{}", std::process::id()));
        std::fs::write(&path, "[General]\nmirror=true\nfavourites=/a/one.png, \"/a/two, three.png\"\n\n[key]\n0=Space\n").unwrap();
        let settings = Settings::at(path.clone());
        assert!(settings.flag("mirror", false));
        assert_eq!(settings.text("key/0", ""), "Space");
        assert_eq!(settings.list("favourites"), ["/a/one.png", "/a/two, three.png"]);
        settings.set("imageQuality", 80);
        settings.set("key/7", "Ctrl+,");
        let again = Settings::at(path.clone());
        assert_eq!(again.int("imageQuality", 0), 80);
        assert_eq!(again.text("key/7", ""), "Ctrl+,");
        assert_eq!(again.list("favourites").len(), 2);
        let _ = std::fs::remove_file(path);
    }
}
