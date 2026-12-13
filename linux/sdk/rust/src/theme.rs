//! Design tokens from `$XDG_CONFIG_HOME/dmon/theme/tokens.json`, which
//! `dmon theme set` writes. Dmon Void fills in for anything missing, so an
//! extension never fails because no theme was generated yet.

use std::path::PathBuf;

const VOID: [(&str, &str); 20] = [
    ("bg0", "#090B0E"), ("bg1", "#101419"), ("surface", "#181D24"), ("elevated", "#222831"),
    ("border", "#2A323C"), ("faint", "#46505C"), ("fg", "#F4F6F8"), ("fg2", "#A4ADB8"),
    ("fg3", "#747E8A"), ("accent", "#B8F53D"), ("accent_hover", "#CCFF65"), ("on_accent", "#0B1003"),
    ("success", "#48D597"), ("warning", "#F5C451"), ("error", "#F87171"), ("info", "#79AAFF"),
    ("magenta", "#C49BFF"), ("cyan", "#5FD7E6"), ("overlay", "#FFFFFF"), ("shadow", "#000000"),
];

pub fn dir() -> PathBuf {
    let base = std::env::var_os("XDG_CONFIG_HOME").filter(|v| !v.is_empty()).map(PathBuf::from).unwrap_or_else(|| {
        PathBuf::from(std::env::var_os("HOME").unwrap_or_default()).join(".config")
    });
    base.join("dmon/theme")
}

/// The colour called `name` as `#RRGGBB`; magenta for a name no theme has.
pub fn hex(name: &str) -> String {
    let chosen = std::fs::read_to_string(dir().join("tokens.json"))
        .ok()
        .and_then(|text| serde_json::from_str::<serde_json::Value>(&text).ok())
        .and_then(|data| data["colors"][name].as_str().map(String::from));
    chosen.unwrap_or_else(|| fallback(name).to_string())
}

fn fallback(name: &str) -> &'static str {
    VOID.iter().find(|(key, _)| *key == name).map_or("#FF00FF", |(_, value)| value)
}

/// The same colour as fractions, for drawing.
pub fn rgb(name: &str) -> (f64, f64, f64) {
    parse(&hex(name)).unwrap_or((1.0, 0.0, 1.0))
}

fn parse(colour: &str) -> Option<(f64, f64, f64)> {
    let digits = colour.strip_prefix('#').filter(|d| d.len() == 6 && d.is_ascii())?;
    let part = |at| u8::from_str_radix(&digits[at..at + 2], 16).ok().map(|v| f64::from(v) / 255.0);
    Some((part(0)?, part(2)?, part(4)?))
}

/// CSS `@import` of the generated GTK colour definitions.
pub fn gtk_import() -> String {
    format!("@import url(\"file://{}\");", dir().join("colors.css").display())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn colours_parse_and_fall_back() {
        assert_eq!(fallback("accent"), "#B8F53D");
        assert_eq!(fallback("nothing"), "#FF00FF");
        assert_eq!(parse("#FF0000"), Some((1.0, 0.0, 0.0)));
        assert_eq!(parse("red"), None);
    }
}
