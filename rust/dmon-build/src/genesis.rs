//! Dmon Genesis: a self-contained GRUB theme from local artwork.
use crate::tools::{self, About, Result, finish, text};
use clap::ValueEnum;
use regex::Regex;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

const SLICES: [&str; 9] = ["nw", "n", "ne", "w", "c", "e", "sw", "s", "se"];
const DISTRIBUTIONS: [(&str, &str, &[&str]); 8] = [
    ("archlinux", "#46C8E9", &["arch", "archlinux"]),
    ("ubuntu", "#FF865E", &["ubuntu"]),
    ("debian", "#FF759F", &["debian"]),
    ("fedora", "#8DD1FF", &["fedora"]),
    ("linuxmint", "#A7E883", &["linuxmint", "mint"]),
    ("opensuse", "#92E175", &["opensuse", "suse"]),
    ("endeavouros", "#DF9DFF", &["endeavouros", "endeavour"]),
    ("linux", "#F4F6F8", &["linux", "gnu-linux", "gnu", "os", "unknown"]),
];
const SYMBOLS: [(&[&str], &str); 4] = [
    (&["windows", "osx-windows"], r##"<path fill="#54DBF1" d="M11 14l12-2v11H11zm14-2 12-2v13H25zm-14 13h12v11l-12-2zm14 0h12v13l-12-2z"/>"##),
    (&["advanced", "submenu"], r#"<path d="M12 17h24M12 24h24M12 31h24M18 14v6m13 1v6m-9 1v6"/>"#),
    (&["recovery", "rescue"], r#"<path d="M14 21a11 11 0 1 1 3 12M14 14v8h8"/>"#),
    (&["uefi", "uefi-firmware", "firmware"], r#"<path d="M24 12v12m-6-9a11 11 0 1 0 12 0"/>"#),
];

#[derive(Clone, Copy, PartialEq, ValueEnum)]
pub enum Profile {
    Compact,
    Standard,
    Hidpi,
}

#[derive(Clone, Copy, PartialEq, ValueEnum)]
pub enum Style {
    Panel,
    Spotlight,
}

fn magick(args: &[&str]) -> Result {
    tools::run("magick", args, b"").map(drop)
}

fn svg(body: &str, width: i32, height: i32) -> String {
    format!(r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 {width} {height}">{body}</svg>"#)
}

fn raster(svg: &str, out: &Path, (width, height): (i32, i32), fonts: Option<&Path>) -> Result {
    let mut command = Command::new("rsvg-convert");
    command.args(["-w", &width.to_string(), "-h", &height.to_string(), "-o"]).arg(out);
    if let Some(fonts) = fonts {
        command.env("FONTCONFIG_FILE", fonts);
    }
    finish(&mut command, svg.as_bytes()).map(drop)
}

/// A box in the nine pieces GRUB stretches around its content.
fn sliced(out: &Path, name: &str, (width, height): (i32, i32), (cap_x, cap_y): (i32, i32), body: &str) -> Result {
    let master = out.join(format!(".{name}.png"));
    raster(&svg(body, width, height), &master, (width, height), None)?;
    let columns = [(0, cap_x), (cap_x, width - 2 * cap_x), (width - cap_x, cap_x)];
    let rows = [(0, cap_y), (cap_y, height - 2 * cap_y), (height - cap_y, cap_y)];
    let pieces = rows.iter().flat_map(|row| columns.iter().map(move |column| (column, row)));
    for (((x, w), (y, h)), part) in pieces.zip(SLICES) {
        let target = format!("PNG32:{}", out.join(format!("{name}_{part}.png")).display());
        magick(&[&text(&master), "-crop", &format!("{w}x{h}+{x}+{y}"), "+repage", &target])?;
    }
    tools::remove(&master)
}

fn rounded((width, height): (i32, i32), radius: i32, fill: &str, border: &str, opacity: f64, stroke: i32) -> String {
    let inset = f64::from(stroke) / 2.0;
    format!(
        r#"<rect x="{inset}" y="{inset}" width="{}" height="{}" rx="{radius}" fill="{fill}" fill-opacity="{opacity}" stroke="{border}" stroke-width="{stroke}"/>"#,
        width - stroke, height - stroke
    )
}

fn draw_icons(out: &Path, sources: &Path) -> Result {
    let dir = out.join("icons");
    tools::make_dir(&dir)?;
    let badge = rounded((48, 48), 14, "#222831", "#46505C", 0.83, 1);
    let draw = |names: &[&str], body: &str| {
        let first = dir.join(format!("{}.png", names[0]));
        raster(&svg(&(badge.clone() + body), 48, 48), &first, (96, 96), None)?;
        names[1..].iter().try_for_each(|name| tools::copy(&first, &dir.join(format!("{name}.png"))))
    };
    for (logo, colour, names) in DISTRIBUTIONS {
        let file = sources.join(format!("icons/{logo}.svg"));
        let source = tools::read(&file)?;
        let document = roxmltree::Document::parse(&source).about(file.display())?;
        let paths = document.descendants().filter(|n| n.has_tag_name(("http://www.w3.org/2000/svg", "path")));
        let paths: String = paths.filter_map(|p| p.attribute("d")).map(|d| format!(r#"<path d="{d}"/>"#)).collect();
        draw(names, &format!(r#"<g transform="translate(11 11) scale(1.083)" fill="{colour}">{paths}</g>"#))?;
    }
    for (names, body) in SYMBOLS {
        if names[0] == "windows" {
            draw(names, body)?;
        } else {
            draw(names, &format!(r##"<g stroke="#F4F6F8" stroke-width="2.4" stroke-linecap="round" stroke-linejoin="round" fill="none">{body}</g>"##))?;
        }
    }
    Ok(())
}

fn background(out: &Path, repo: &Path, sources: &Path, wallpaper: &str, spotlight: bool) -> Result {
    let mut source = match wallpaper {
        "void" => sources.join("void.svg"),
        "genesis" => repo.join("session/sddm/dmon-gate/wallpaper.jpg"),
        path => fs::canonicalize(path).about(path)?,
    };
    if !source.is_file() {
        return Err(format!("Wallpaper is missing: {}", source.display()));
    }
    let glow = spotlight && wallpaper == "genesis";
    let rendered = out.join(".spotlight.png");
    if glow {
        // rsvg renders the radial gradients faithfully; ImageMagick may not.
        tools::run("rsvg-convert", &["-o", &text(&rendered), &text(&sources.join("spotlight.svg"))], b"")?;
        source = rendered.clone();
    }
    let shade = if glow { "0%" } else if spotlight { "34%" } else { "14%" };
    magick(&[
        &format!("{}[0]", source.display()), "-auto-orient", "-resize", "2560x1440>", "-colorspace", "sRGB", "-fill", "#090B0E",
        "-colorize", shade, "-strip", "-interlace", "none", "-quality", if spotlight { "92" } else { "87" },
        &text(&out.join("background.jpg")),
    ])?;
    if glow { tools::remove(&rendered) } else { Ok(()) }
}

fn build(out: &Path, profile: Profile, wallpaper: &str, style: Style) -> Result {
    let repo = tools::repo()?;
    let sources = repo.join("boot/grub/genesis/sources");
    let fonts = repo.join("branding/fonts/inter");
    let spotlight = style == Style::Spotlight;
    let (name, scale) = match profile {
        Profile::Compact => ("compact", 0.78),
        Profile::Standard => ("standard", 1.0),
        Profile::Hidpi => ("hidpi", 1.75),
    };
    let compact = profile == Profile::Compact;
    let (menu_width, top, height) = match (spotlight, compact) {
        (true, _) => (if compact { 62 } else { 36 }, 36, 38),
        (false, _) => (if compact { 62 } else { 48 }, 32, 41),
    };
    // The spotlight style trades the panel for large icons.
    let (row, icon) = if spotlight { (72, 68) } else { (42, 38) };
    let px = |n: i32| (f64::from(n) * scale).round_ties_even() as i32;
    tools::make_dir(out)?;
    background(out, &repo, &sources, wallpaper, spotlight)?;

    let font_config = out.join(".fonts.conf");
    tools::write(&font_config, format!("<fontconfig><dir>{}</dir></fontconfig>", fonts.display()))?;
    let brand = out.join("brand.png");
    tools::run("rsvg-convert", &["-w", &px(308).to_string(), "-o", &text(&brand), &text(&repo.join("assets/brand/svg/dmon-lockup-horizontal.svg"))], b"")?;
    let logo = crate::pictures::load(&brand)?;
    let (logo_w, logo_h) = (logo.width(), logo.height());
    let tagline = concat!(
        r##"<path stroke="#B8F53D" stroke-width="2" d="M14 15H40M260 15H286"/><text x="150" y="21" text-anchor="middle" fill="#F4F6F8" "##,
        r#"font-family="Inter" font-size="18" letter-spacing="3">Own your space.</text>"#
    );
    raster(&svg(tagline, 300, 32), &out.join("tagline.png"), (px(300), px(32)), Some(&font_config))?;

    let size = (px(108), px(82));
    sliced(out, "panel", size, (px(27), px(26)), &rounded(size, px(25), "#181D24", "#65717B", 0.81, px(2)))?;
    if spotlight {
        // Middle slices match the row height, so the marker is not stretched.
        let size @ (_, h) = (px(122), px(row) + 2 * px(12));
        let marker = format!(r##"<path fill="#B8F53D" d="M{} {} v{} l{} -{}z"/>"##, px(9), h / 2 - px(9), px(18), px(12), px(9));
        sliced(out, "selected", size, (px(31), px(12)), &(rounded(size, px(18), "#F4F6F8", "#F4F6F8", 0.09, 1) + &marker))?;
        sliced(out, "row", size, (px(31), px(12)), "")?;
    } else {
        let size @ (w, h) = (px(122), px(66));
        let arrow = format!(r##"<path fill="#E8FFBF" d="M{} {} v{} l{} -{}z"/>"##, w - px(24), h / 2 - px(6), px(12), px(8), px(6));
        sliced(out, "selected", size, (px(31), px(12)), &(rounded(size, px(12), "#263B25", "#B8F53D", 0.95, px(3)) + &arrow))?;
        let size @ (w, h) = (px(30), px(28));
        let line = format!(r##"<path stroke="#404A4D" stroke-opacity=".40" d="M2 {}H{}"/>"##, h - 2, w - 2);
        sliced(out, "row", size, (px(6), px(2)), &line)?;
    }
    for (name, colour) in [("track", "#222831"), ("fill", "#B8F53D")] {
        sliced(out, name, (10, 9), (3, 3), &rounded((10, 9), 4, colour, colour, 1.0, 1))?;
    }
    sliced(out, "clear", (7, 7), (2, 2), r#"<rect width="7" height="7" fill="none"/>"#)?;
    for (name, colour) in [("scroll", "#222831"), ("thumb", "#94BD49")] {
        sliced(out, name, (8, 10), (2, 3), &rounded((8, 10), 4, colour, colour, 1.0, 1))?;
    }

    let mut footer = String::from(r#"<g font-family="Inter" font-size="15">"#);
    for (x, key, label, width) in [(2, "↑ ↓", "Navigate", 48), (142, "Enter", "Boot selected", 64), (335, "E", "Edit entry", 38), (470, "C", "Command line", 38)] {
        footer += &format!(
            r##"<rect x="{x}" y="3" width="{width}" height="32" rx="11" fill="#181D24" fill-opacity=".88" stroke="#52605F"/><text x="{}" y="24" text-anchor="middle" fill="#CCFF65">{key}</text><text x="{}" y="24" fill="#DFE6E6">{label}</text>"##,
            x + width / 2, x + width + 11
        );
    }
    raster(&svg(&(footer + "</g>"), 632, 38), &out.join("footer.png"), (px(632), px(38)), Some(&font_config))?;
    tools::remove(&font_config)?;
    draw_icons(out, &sources)?;

    for (role, size) in [("menu", px(24)), ("small", px(17))] {
        tools::run("grub-mkfont", &["-a", "-n", "Inter Medium", "-s", &size.to_string(), "-o", &text(&out.join(format!("inter-{role}.pf2"))),
                                    &text(&fonts.join("Inter-Medium.ttf"))], b"")?;
    }
    tools::copy(&fonts.join("Inter-OFL.txt"), &out.join("Inter-OFL.txt"))?;
    let theme = include_str!("../assets/genesis-theme.txt");
    let values = [
        ("profile", name.to_string()), ("font_small", px(17).to_string()), ("font_menu", px(24).to_string()),
        ("logo_half", (logo_w / 2).to_string()), ("logo_w", logo_w.to_string()), ("logo_h", logo_h.to_string()),
        ("tag_half", px(150).to_string()), ("tag_top", (logo_h + px(7)).to_string()), ("tag_w", px(300).to_string()), ("tag_h", px(32).to_string()),
        ("left", ((100 - menu_width) / 2).to_string()), ("top", top.to_string()), ("width", menu_width.to_string()), ("height", height.to_string()),
        ("icon", px(icon).to_string()), ("row", px(row).to_string()), ("padding", px(9).to_string()),
        ("icon_space", px(if spotlight { 28 } else { 18 }).to_string()), ("spacing", (2 * px(12) + px(2)).to_string()),
        ("menu_box", if spotlight { "clear_*.png" } else { "panel_*.png" }.to_string()), ("scrollbar", px(8).to_string()),
        ("bar", px(9).to_string()), ("text_bar", px(22).to_string()),
        ("foot_half", px(316).to_string()), ("foot_w", px(632).to_string()), ("foot_h", px(38).to_string()),
    ];
    let theme = values.iter().fold(theme.to_string(), |t, (name, value)| t.replace(&format!("@{name}@"), value));
    tools::write(&out.join("theme.txt"), theme)?;
    check(out)
}

pub fn create(output: &Path, profile: Profile, wallpaper: &str, style: Style) -> Result {
    tools::need(&["magick", "rsvg-convert", "grub-mkfont"])?;
    let output = std::path::absolute(output).about(output.display())?;
    let parent = output.parent().map(PathBuf::from).unwrap_or_default();
    tools::make_dir(&parent)?;
    if output.exists() {
        return Err(format!("output already exists: {}", output.display()));
    }
    let work = tempfile::Builder::new().prefix(".genesis-").tempdir_in(&parent).about(parent.display())?;
    let theme = work.path().join("theme");
    build(&theme, profile, wallpaper, style)?;
    fs::rename(&theme, &output).about(output.display())
}

/// A built theme must have its boot-time images and fonts.
pub fn check(root: &Path) -> Result {
    let theme = tools::read(&root.join("theme.txt"))?;
    for marker in ["+ boot_menu", "id = \"__timeout__\""] {
        if !theme.contains(marker) {
            return Err(format!("Missing theme component: {marker}"));
        }
    }
    for name in Regex::new(r#""([^"]+\.(?:jpg|png))""#).unwrap().captures_iter(&theme).map(|m| m[1].to_string()) {
        let files: Vec<String> = if name.contains('*') { SLICES.iter().map(|p| name.replace('*', p)).collect() } else { vec![name] };
        if let Some(missing) = files.iter().map(|f| root.join(f)).find(|f| !f.metadata().is_ok_and(|m| m.is_file() && m.len() > 0)) {
            return Err(format!("Missing theme asset: {}", missing.display()));
        }
    }
    for name in ["inter-menu.pf2", "inter-small.pf2"] {
        if !fs::read(root.join(name)).about(name)?.starts_with(b"FILE\0\0\0\x04PFF2") {
            return Err(format!("Invalid GRUB font: {name}"));
        }
    }
    Ok(())
}

// ---- an existing grub.cfg

const HEADER_END: &str = "### END /etc/grub.d/00_header ###";
const OPENING: &str = "# Dmon Genesis appearance start\n";
const CLOSING: &str = "# Dmon Genesis appearance end\n";

/// `previous` with the theme in its header. Everything after the header, the
/// boot entries, stays exactly as it is.
fn themed(previous: &str, generated: &str, directory: &str, timeout: &str, gfxmode: &str) -> Result<String> {
    let (mut head, body) = previous.split_once(HEADER_END)
        .filter(|(head, _)| Regex::new(r"(?m)^\s*terminal_output gfxterm\s*$").unwrap().is_match(head))
        .map(|(head, body)| (head.to_string(), body))
        .ok_or("The existing menu has no gfxterm setup. Its configuration has been preserved.")?;
    for (name, value, pattern, why) in [
        ("timeout", timeout, r"(?m)^(\s*set timeout=)[1-9][0-9]*(\s*)$", "No positive countdown in the active config, or GRUB overrode the requested timeout."),
        ("gfxmode", gfxmode, r"(?m)^(\s*set gfxmode=)\S+(\s*)$", "Could not verify the requested graphical mode."),
    ] {
        if value.is_empty() {
            continue;
        }
        let pattern = Regex::new(pattern).unwrap();
        if !pattern.is_match(&head) || !generated.contains(&format!("set {name}={value}")) {
            return Err(why.into());
        }
        head = pattern.replace_all(&head, |m: &regex::Captures| format!("{}{value}{}", &m[1], &m[2])).into_owned();
    }
    while let Some(start) = head.find(OPENING) {
        let Some(end) = head[start..].find(CLOSING) else { break };
        head.replace_range(start..start + end + CLOSING.len(), "");
    }
    // The theme is next to grub.cfg on the same boot filesystem. prefix already
    // includes the device and the correct path inside that filesystem.
    let theme = format!("$prefix/themes/{directory}");
    Ok(format!(
        "{head}{OPENING}if [ -f \"{theme}/theme.txt\" ]; then\n  insmod gfxmenu\n  insmod png\n  insmod jpeg\n  \
         loadfont \"{theme}/inter-menu.pf2\"\n  loadfont \"{theme}/inter-small.pf2\"\n  set theme=\"{theme}/theme.txt\"\n  \
         export theme\nfi\n{CLOSING}{HEADER_END}{body}"
    ))
}

pub fn configure(previous: &Path, generated: &Path, result: &Path, theme: &Path, timeout: &str, gfxmode: &str) -> Result {
    let generated = tools::read(generated)?;
    let inside = theme.strip_prefix("/boot").about(theme.display())?;
    if !generated.contains(&text(inside)) {
        return Err("GRUB did not select Genesis. Check the active terminal and theme drop-ins.".into());
    }
    let directory = theme.parent().map(tools::file_name).unwrap_or_default();
    let new = themed(&tools::read(previous)?, &generated, &directory, timeout, gfxmode)?;
    tools::write(result, &new)?;
    if tools::read(result)? != new {
        return Err("Boot entry verification failed.".into());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    const OLD: &str = "set default=0\n  set gfxmode=auto\nterminal_output gfxterm\nif x; then\n  set timeout=5\nfi\n\
                       ### END /etc/grub.d/00_header ###\nmenuentry 'Arch' { set timeout=9 }\n";

    #[test]
    fn only_the_header_changes() {
        let generated = "set timeout=8\nset gfxmode=1920x1080,auto\n";
        let once = themed(OLD, generated, "dmon-genesis", "8", "1920x1080,auto").unwrap();
        assert!(once.ends_with("### END /etc/grub.d/00_header ###\nmenuentry 'Arch' { set timeout=9 }\n"));
        assert!(once.contains("  set timeout=8\nfi\n# Dmon Genesis appearance start") && once.contains("  set gfxmode=1920x1080,auto\n"));
        // installing again replaces the block
        let twice = themed(&once, generated, "dmon-new", "", "").unwrap();
        assert_eq!(twice.matches(OPENING).count(), 1);
        assert!(twice.contains("$prefix/themes/dmon-new/theme.txt") && !twice.contains("dmon-genesis"));
    }

    #[test]
    fn unexpected_menus_are_left_alone() {
        assert!(themed("menuentry x {}\n", "", "d", "", "").is_err());
        assert!(themed(&OLD.replace("gfxterm", "console"), "", "d", "", "").is_err());
        assert!(themed(OLD, "set timeout=5", "d", "8", "").is_err());
        assert!(themed(&OLD.replace("timeout=5", "timeout=0"), "set timeout=8", "d", "8", "").is_err());
    }

    #[test]
    fn the_shipped_themes_are_complete() {
        let dir = tools::repo().unwrap().join("boot/grub/genesis");
        check(&dir.join("theme")).unwrap();
        check(&dir.join("theme-spotlight")).unwrap();
        let broken = tempfile::tempdir().unwrap();
        tools::copy(&dir.join("theme/theme.txt"), &broken.path().join("theme.txt")).unwrap();
        assert!(check(broken.path()).unwrap_err().starts_with("Missing theme asset"));
    }
}
