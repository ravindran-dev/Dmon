//! A full system update without a terminal: what is waiting, and how far it is.
//!
//! pacman runs in its own session and writes to a file, never to a pipe of the
//! window: closing the window or a crash cannot interrupt a transaction.
use crate::shield::{self, Updates};
use crate::util::{self, run};
use regex::Regex;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

const NEWS: &str = "https://archlinux.org/feeds/news/";
const SEED: &str = "/usr/lib/dmon/dmon-seed";
/// Changes to these only count after a restart.
const RESTART: [&str; 9] = ["linux", "linux-lts", "linux-zen", "systemd", "glibc", "nvidia", "nvidia-open", "mesa", "dbus-broker"];

#[derive(Clone, Debug, PartialEq)]
pub struct Package {
    pub name: String,
    pub old: String,
    pub new: String,
    pub bytes: u64,
    /// "critical", "high", … when Arch lists a problem this update fixes.
    pub fixes: Option<String>,
    pub exposed: bool,
}

#[derive(Clone, Debug, Default)]
pub struct Waiting {
    pub packages: Vec<Package>,
    pub bytes: u64,
    /// Arch news since the last full update: title, link.
    pub news: Vec<(String, String)>,
}

fn sizes(text: &str) -> BTreeMap<&str, u64> {
    text.lines()
        .filter_map(|l| {
            let (name, bytes) = l.split_once(' ')?;
            Some((name, bytes.trim().parse().ok()?))
        })
        .collect()
}

fn sort(pending: &str, updates: &Updates, sizes: &BTreeMap<&str, u64>) -> Vec<Package> {
    let mut all: Vec<Package> = shield::pending(pending)
        .into_iter()
        .map(|(name, old, new)| Package {
            name: name.into(),
            old: old.into(),
            new: new.into(),
            bytes: sizes.get(name).copied().unwrap_or(0),
            fixes: updates.fixes.iter().find(|f| f.0 == name).map(|f| f.1.to_lowercase()),
            exposed: updates.exposed.iter().any(|e| e == name),
        })
        .collect();
    all.sort_by_key(|p| (p.fixes.is_none(), !p.exposed, p.name.clone()));
    all
}

/// Everything the first page shows. Blocks for a few seconds.
pub fn waiting() -> Result<Waiting, String> {
    let pending = shield::pending_text(true)?;
    let updates = shield::compare(&pending);
    let base = util::env_path("TMPDIR").unwrap_or_else(|| "/tmp".into()).join(format!("checkup-db-{}", util::uid()));
    let news = std::thread::spawn(news);
    // the copy of the package lists that checkupdates just made
    let (_, text) = run(
        &["pacman", "-Sup", "--dbpath", &base.to_string_lossy(), "--print-format", "%n %s"],
        Duration::from_secs(20),
    );
    let sizes = sizes(&text);
    Ok(Waiting {
        packages: sort(&pending, &updates, &sizes),
        bytes: sizes.values().sum(),
        news: news.join().unwrap_or_default(),
    })
}

// ---- news ----------------------------------------------------------------------------

/// `Tue, 08 Dec 2026 15:42:33 +0000` -> `2026-12-08`
fn day(date: &str) -> Option<String> {
    let words: Vec<&str> = date.split_whitespace().collect();
    let [_, day, month, year, ..] = words[..] else { return None };
    let months = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];
    let month = months.iter().position(|m| *m == month)? + 1;
    Some(format!("{year}-{month:02}-{:02}", day.parse::<u32>().ok()?))
}

fn news_since(feed: &str, since: &str) -> Vec<(String, String)> {
    let part = |item: &str, tag: &str| {
        let rest = item.split_once(&format!("<{tag}>"))?.1;
        let text = rest.split_once(&format!("</{tag}>"))?.0;
        Some(text.replace("&lt;", "<").replace("&gt;", ">").replace("&quot;", "\"").replace("&#39;", "'").replace("&amp;", "&"))
    };
    feed.split("<item>")
        .skip(1)
        .filter_map(|item| {
            let link = part(item, "link").filter(|l| l.starts_with("https://archlinux.org/"))?;
            (day(&part(item, "pubDate")?)?.as_str() >= since).then_some((part(item, "title")?, link))
        })
        .take(4)
        .collect()
}

fn news() -> Vec<(String, String)> {
    let log = std::fs::read("/var/log/pacman.log").unwrap_or_default();
    let log = String::from_utf8_lossy(&log);
    let last = log.lines().rev().find(|l| l.contains("starting full system upgrade"));
    let Some(since) = last.and_then(|l| l.get(1..11)) else { return Vec::new() };
    let args = ["curl", "-fsS", "--proto", "=https", "--max-time", "8", "--max-filesize", "3000000", NEWS];
    news_since(&run(&args, Duration::from_secs(10)).1, since)
}

// ---- power ---------------------------------------------------------------------------

/// A half-finished update can leave a computer that does not start.
pub fn battery_warning() -> Option<String> {
    let supplies = std::fs::read_dir("/sys/class/power_supply").into_iter().flatten().flatten().map(|e| e.path());
    let battery = supplies.into_iter().find(|p| p.file_name().is_some_and(|n| n.to_string_lossy().starts_with("BAT")))?;
    let level: u32 = util::read_trim(battery.join("capacity")).parse().ok()?;
    (util::read_trim(battery.join("status")) == "Discharging" && level < 50)
        .then(|| format!("Battery is at {level}%. Plug in the charger first: running out during an update can break the system."))
}

// ---- running -------------------------------------------------------------------------

fn dir() -> PathBuf {
    util::runtime_dir().join("dmon-update")
}

const SCRIPT: &str = r#"
cd "$1" || exit 1
exec 9>lock; flock -n 9 || exit 1
rm -f code; : >log
if [ -n "$DMON_UPDATE_TEST" ]; then sh -c "$DMON_UPDATE_TEST" >>log 2>&1
else
  LC_ALL=C systemd-inhibit --what=sleep:shutdown:idle:handle-lid-switch --who=Dmon --why="System update" \
    pkexec /usr/bin/pacman -Syu --noconfirm --noprogressbar --color never >>log 2>&1 9>&-
fi
echo $? >code.new; mv code.new code
"#;

pub fn running() -> bool {
    let dir = dir();
    dir.is_dir() && util::single_instance(&dir.join("lock")).is_none()
}

pub fn start() -> Result<(), String> {
    if running() {
        return Ok(()); // follow that one, and leave its log alone
    }
    let dir = dir();
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let _ = std::fs::remove_file(dir.join("code"));
    let _ = std::fs::write(dir.join("log"), "");
    util::spawn_detached(Command::new("setsid").args(["sh", "-c", SCRIPT, "dmon-update"]).arg(&dir));
    Ok(())
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum End {
    Done,
    /// The password was not given.
    Refused,
    Failed,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Progress {
    pub stage: String,
    pub detail: String,
    pub fraction: f64,
    /// pacman is changing the system.
    pub changing: bool,
    pub upgraded: usize,
    pub restart: bool,
    pub pacnew: Vec<String>,
    pub error: String,
}

/// Where pacman is, from what it has printed so far.
pub fn progress(log: &str) -> Progress {
    let mut p = Progress { stage: "Waiting for your password".into(), ..Progress::default() };
    let total = Regex::new(r"(?m)^Packages \((\d+)\)").expect("static regex");
    let total = total.captures(log).and_then(|c| c[1].parse::<f64>().ok()).unwrap_or(1.0).max(1.0);
    let (mut downloads, mut errors) = (0.0, Vec::new());
    for line in log.lines().map(str::trim_end) {
        let word = |verb: &str| line.strip_prefix(verb).and_then(|l| l.strip_suffix("...")).map(str::to_string);
        if line.starts_with(":: Synchronizing") {
            (p.stage, p.fraction) = ("Reading the package lists".into(), 0.02);
        } else if line.starts_with(":: Starting full system upgrade") {
            (p.stage, p.fraction) = ("Working out what to update".into(), 0.04);
        } else if line.starts_with(":: Retrieving packages") {
            (p.stage, p.fraction) = ("Downloading".into(), 0.05);
        } else if let (Some(name), "Downloading") = (line.trim().strip_suffix(" downloading..."), p.stage.as_str()) {
            downloads += 1.0;
            p.detail = format!("{name}  ({downloads} of {total})");
            p.fraction = 0.05 + 0.50 * (downloads / total).min(1.0);
        } else if line.starts_with("checking ") || line.starts_with("loading package files") {
            (p.stage, p.detail, p.fraction) = ("Checking the packages".into(), String::new(), 0.57);
        } else if line.starts_with(":: Processing package changes") {
            (p.stage, p.fraction, p.changing) = ("Installing".into(), 0.60, true);
        } else if let Some(name) = word("upgrading ").or_else(|| word("installing ")).or_else(|| word("reinstalling ")) {
            p.upgraded += 1;
            p.restart |= RESTART.contains(&name.as_str()) || name.starts_with("nvidia") && name.contains("dkms");
            p.detail = format!("{name}  ({} of {total})", p.upgraded);
            p.fraction = 0.60 + 0.30 * (p.upgraded as f64 / total).min(1.0);
        } else if line.starts_with(":: Running post-transaction hooks") {
            (p.stage, p.detail, p.fraction) = ("Finishing".into(), String::new(), 0.90);
        } else if let (Some((step, name)), "Finishing") = (line.strip_prefix('(').and_then(|l| l.split_once(") ")), p.stage.as_str()) {
            if let Some((at, of)) = step.split_once('/').and_then(|(a, b)| Some((a.trim().parse::<f64>().ok()?, b.trim().parse::<f64>().ok()?))) {
                p.detail = name.trim_end_matches('.').into();
                p.fraction = 0.90 + 0.10 * (at / of.max(1.0)).min(1.0);
            }
        } else if let Some(new) = line.split_whitespace().last().filter(|w| line.contains("installed as") && w.ends_with(".pacnew")) {
            p.pacnew.push(new.into());
        } else if let Some(why) = line.strip_prefix("error: ") {
            errors.push(why.to_string());
        }
    }
    errors.dedup();
    let first = errors.len().saturating_sub(3);
    p.error = errors[first..].join("\n");
    p
}

/// Ask the hidden window of a running update to come back.
pub fn ask_to_show() {
    let _ = std::fs::write(dir().join("show"), "");
}

pub fn asked_to_show() -> bool {
    std::fs::remove_file(dir().join("show")).is_ok()
}

pub fn log() -> String {
    let text = std::fs::read(dir().join("log")).unwrap_or_default();
    // a log that was emptied while pacman wrote to it has a hole of zeros
    String::from_utf8_lossy(&text).replace('\0', "")
}

/// Set once the update has ended.
pub fn ended() -> Option<End> {
    let code: i32 = std::fs::read_to_string(dir().join("code")).ok()?.trim().parse().ok()?;
    Some(match code {
        0 => End::Done,
        126 | 127 => End::Refused,
        _ => End::Failed,
    })
}

/// What `dmon update --run` does after pacman: bring the desktop's defaults along.
pub fn finish() {
    if std::env::var_os("DMON_UPDATE_TEST").is_some() {
        return;
    }
    let limit = Duration::from_secs(60);
    if Path::new(SEED).exists() {
        run(&[SEED], limit);
    }
    let own = util::home().join(".local/bin/dmon");
    let dmon = if own.is_file() { own.to_string_lossy() } else { "dmon".into() };
    run(&[&dmon, "init"], limit);
}

pub fn size(bytes: u64) -> String {
    match bytes as f64 {
        b if b >= 1e9 => format!("{:.1} GB", b / 1e9),
        b if b >= 1e6 => format!("{:.0} MB", b / 1e6),
        b if b > 0.0 => format!("{:.0} KB", (b / 1e3).max(1.0)),
        _ => String::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const LOG: &str = ":: Synchronizing package databases...\n core downloading...\n:: Starting full system upgrade...\n\
        resolving dependencies...\n\nPackages (4) a-1 b-1 linux-7 vim-2\n\nTotal Download Size:  9.00 MiB\n\n\
        :: Proceed with installation? [Y/n] \n:: Retrieving packages...\n linux-7-x86_64 downloading...\n vim-2-x86_64 downloading...\n";

    #[test]
    fn follows_pacman_from_password_to_hooks() {
        assert_eq!(progress("").stage, "Waiting for your password");
        let p = progress(LOG);
        assert_eq!((p.stage.as_str(), p.detail.as_str()), ("Downloading", "vim-2-x86_64  (2 of 4)"));
        assert!((p.fraction - 0.30).abs() < 1e-9 && !p.changing);
        let more = format!("{LOG}checking keyring...\n:: Processing package changes...\nupgrading vim...\nupgrading linux...\n\
            warning: /etc/pacman.conf installed as /etc/pacman.conf.pacnew\n");
        let p = progress(&more);
        assert!(p.changing && p.restart && p.upgraded == 2);
        assert_eq!(p.pacnew, ["/etc/pacman.conf.pacnew"]);
        let done = progress(&format!("{more}:: Running post-transaction hooks...\n(1/2) Arming...\n(2/2) Updating icons...\n"));
        assert_eq!((done.stage.as_str(), done.detail.as_str()), ("Finishing", "Updating icons"));
        assert!((done.fraction - 1.0).abs() < 1e-9);
    }

    #[test]
    fn keeps_the_reason_of_a_failure() {
        let p = progress("error: could not satisfy dependencies\nerror: could not satisfy dependencies\n");
        assert_eq!(p.error, "could not satisfy dependencies");
    }

    #[test]
    fn lists_urgent_packages_first_with_sizes() {
        let updates = Updates { fixes: vec![("vim".into(), "High".into())], exposed: vec!["linux".into()], ..Updates::default() };
        let all = sort("a 1 -> 2\nlinux 6 -> 7\nvim 1 -> 2\n", &updates, &sizes("a 2000\nvim 5000000\nbad\n"));
        let seen: Vec<_> = all.iter().map(|p| (p.name.as_str(), size(p.bytes))).collect();
        assert_eq!(seen, [("vim", "5 MB".into()), ("linux", String::new()), ("a", "2 KB".into())]);
        assert_eq!(all[0].fixes.as_deref(), Some("high"));
        assert_eq!(size(2_274_190_000), "2.3 GB");
    }

    #[test]
    fn only_shows_news_since_the_last_update() {
        let item = |title: &str, date: &str, link: &str| format!("<item><title>{title}</title><link>{link}</link><pubDate>{date}</pubDate></item>");
        let feed = format!("<title>Arch</title>{}{}{}",
            item("Foo &gt;= 2 needs you", "Tue, 08 Dec 2026 15:42:33 +0000", "https://archlinux.org/news/foo/"),
            item("Elsewhere", "Tue, 08 Dec 2026 15:42:33 +0000", "https://example.org/"),
            item("Old", "Wed, 21 Oct 2026 13:58:42 +0000", "https://archlinux.org/news/old/"));
        assert_eq!(news_since(&feed, "2026-12-01"), [("Foo >= 2 needs you".to_string(), "https://archlinux.org/news/foo/".to_string())]);
        assert!(news_since(&feed, "2026-12-11").is_empty());
    }
}
