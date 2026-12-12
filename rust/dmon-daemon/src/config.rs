//! Single values of dmon/config.toml, for the shell scripts.
use crate::util;

/// `lock.autolock` in the given file contents.
fn value(text: &str, key: &str) -> Option<String> {
    let table: toml::Table = text.parse().ok()?;
    let (section, name) = key.split_once('.')?;
    match table.get(section)?.get(name)? {
        toml::Value::String(text) => Some(text.clone()),
        other => Some(other.to_string()),
    }
}

pub fn main(args: &[String]) -> i32 {
    let [key, default] = args else {
        eprintln!("usage: dmon-daemon config SECTION.KEY DEFAULT");
        return 2;
    };
    let text = std::fs::read_to_string(util::config_home().join("dmon/config.toml")).unwrap_or_default();
    println!("{}", value(&text, key).unwrap_or_else(|| default.clone()));
    0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_one_value() {
        let text = "[lock]\nautolock = false\n[sound]\nname = \"a b\"\n";
        assert_eq!(value(text, "lock.autolock").as_deref(), Some("false"));
        assert_eq!(value(text, "sound.name").as_deref(), Some("a b"));
        assert_eq!(value(text, "sound.nope"), None);
        assert_eq!(value("not toml [", "lock.autolock"), None);
    }
}
