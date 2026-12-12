//! Dmon Gate, the login theme, with a palette and the official logo.
use crate::tools::{self, Result, file_name};
use clap::Args;
use regex::Regex;
use serde_json::{Map, Value};
use std::path::PathBuf;

const TOKENS: [&str; 12] = ["bg0", "bg1", "surface", "elevated", "border", "fg", "fg2", "accent", "accent_hover", "on_accent", "error", "shadow"];
const ARCH_RISE: [(&str, &str); 11] = [
    ("bg0", "#080D17"), ("bg1", "#101927"), ("surface", "#182437"), ("elevated", "#22344A"), ("border", "#32475C"), ("fg", "#EDF5FC"),
    ("fg2", "#A7BAD0"), ("accent", "#63C6EC"), ("accent_hover", "#88DAF8"), ("on_accent", "#081522"), ("error", "#F598A0"),
];

#[derive(Args)]
pub struct Options {
    destination: PathBuf,
    /// arch-rise or the name of a Dmon theme
    #[arg(long, default_value = "arch-rise")]
    theme: String,
    #[arg(long)]
    reduced_motion: bool,
    /// copy a local wallpaper into the greeter
    #[arg(long)]
    wallpaper: Option<PathBuf>,
    /// override the accent with a #RRGGBB color
    #[arg(long)]
    accent: Option<String>,
}

fn is_colour(text: &str) -> bool {
    text.strip_prefix('#').is_some_and(|d| d.len() == 6 && d.bytes().all(|b| b.is_ascii_hexdigit()))
}

pub fn prepare(options: &Options) -> Result {
    let repo = tools::repo()?;
    let themes = tools::entries(&repo.join("branding/themes"))?;
    let name = if options.theme == "arch-rise" { "void" } else { &options.theme };
    let file = themes.iter().find(|f| file_name(f) == format!("{name}.json")).ok_or_else(|| {
        let names: Vec<_> = themes.iter().filter_map(|f| file_name(f).strip_suffix(".json").map(String::from)).collect();
        format!("unknown theme {name}: choose from arch-rise, {}", names.join(", "))
    })?;
    let palette: Value = serde_json::from_str(&tools::read(file)?).map_err(|e| e.to_string())?;
    let mut colours: Map<String, Value> = palette["colors"].as_object().cloned().unwrap_or_default();
    match options.theme.as_str() {
        "arch-rise" => colours.extend(ARCH_RISE.map(|(k, v)| (k.into(), v.into()))),
        "void" => drop(colours.insert("border".into(), "#303740".into())),
        _ => {}
    }
    if let Some(accent) = &options.accent {
        colours.insert("accent".into(), accent.as_str().into());
    }
    let mut properties = String::new();
    for token in TOKENS {
        let colour = colours.get(token).and_then(Value::as_str).filter(|c| is_colour(c)).ok_or("invalid palette color")?;
        properties += &format!("    readonly property color {token}: \"{colour}\"\n");
    }
    let wallpaper = options.wallpaper.as_ref().map(|file| {
        let kind = file.extension().unwrap_or_default().to_string_lossy().to_lowercase();
        let usable = file.is_file() && ["jpg", "jpeg", "png", "webp"].contains(&kind.as_str());
        if usable { Ok((file, format!("custom-wallpaper.{kind}"))) } else { Err("wallpaper must be a local JPEG, PNG or WebP image") }
    });
    let wallpaper = wallpaper.transpose()?;

    let out = &options.destination;
    tools::make_dir(out)?;
    for source in tools::entries(&repo.join("session/sddm/dmon-gate"))?.iter().filter(|f| f.is_file()) {
        tools::copy(source, &out.join(file_name(source)))?;
    }
    for name in ["Inter-Regular.ttf", "Inter-SemiBold.ttf", "Inter-OFL.txt"] {
        tools::copy(&repo.join("branding/fonts/inter").join(name), &out.join(name))?;
    }
    let light = if palette["mode"] == "light" { "-light" } else { "" };
    for layout in ["vertical", "horizontal"] {
        tools::copy(&repo.join(format!("assets/brand/svg/dmon-lockup-{layout}{light}.svg")), &out.join(format!("logo-{layout}.svg")))?;
    }
    tools::write(&out.join("GatePalette.qml"), format!("import QtQuick\n\nQtObject {{\n{properties}}}\n"))?;
    let settings = out.join("theme.conf");
    let mut configuration = tools::read(&settings)?;
    if options.reduced_motion {
        configuration = configuration.replace("ReducedMotion=false", "ReducedMotion=true");
    }
    if let Some((file, name)) = wallpaper {
        tools::copy(file, &out.join(&name))?;
        let line = format!("Wallpaper={name}");
        configuration = Regex::new(r"(?m)^Wallpaper=.*$").unwrap().replace_all(&configuration, regex::NoExpand(&line)).into_owned();
    }
    tools::write(&settings, configuration)
}
