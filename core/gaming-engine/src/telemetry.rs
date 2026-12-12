use serde::Serialize;
use std::fs;
use std::path::{Path, PathBuf};

#[derive(Debug, PartialEq, Serialize)]
pub struct Snapshot {
    pub cpu: Option<(i64, i64)>,
    pub temperature: Option<f64>,
    pub memory: Option<(u64, u64)>,
}

fn read(path: &Path) -> String {
    fs::read_to_string(path)
        .unwrap_or_default()
        .trim()
        .to_owned()
}

pub fn snapshot(proc: &Path, sensors: &[PathBuf]) -> Snapshot {
    Snapshot {
        cpu: cpu(&read(&proc.join("stat"))),
        temperature: sensors
            .iter()
            .flat_map(|folder| entries(folder))
            .filter(|path| named(path, "temp", "_input"))
            .filter_map(|path| read(&path).parse::<i64>().ok())
            .max()
            .map(|value| value as f64 / 1000.0),
        memory: memory(&read(&proc.join("meminfo"))),
    }
}

fn cpu(stat: &str) -> Option<(i64, i64)> {
    let times: Vec<i64> = stat
        .lines()
        .next()?
        .split_whitespace()
        .skip(1)
        .take(8)
        .map(str::parse)
        .collect::<Result<_, _>>()
        .ok()?;
    if times.len() < 5 {
        return None;
    }
    let total = times
        .iter()
        .try_fold(0i64, |sum, value| sum.checked_add(*value))?;
    Some((total, times[3].checked_add(times[4])?))
}

fn memory(meminfo: &str) -> Option<(u64, u64)> {
    let (mut total, mut available) = (None, None);
    for line in meminfo.lines() {
        let mut fields = line.split_whitespace();
        let (Some(key), Some(amount), Some("kB")) = (fields.next(), fields.next(), fields.next())
        else {
            continue;
        };
        match key {
            "MemTotal:" => total = amount.parse().ok(),
            "MemAvailable:" => available = amount.parse().ok(),
            _ => {}
        }
    }
    let total: u64 = total.filter(|total| *total != 0)?;
    Some((total.saturating_sub(available?), total))
}

fn entries(path: &Path) -> Vec<PathBuf> {
    let mut entries: Vec<_> = fs::read_dir(path)
        .into_iter()
        .flatten()
        .filter_map(Result::ok)
        .map(|entry| entry.path())
        .collect();
    entries.sort();
    entries
}

fn named(path: &Path, prefix: &str, suffix: &str) -> bool {
    path.file_name()
        .and_then(|name| name.to_str())
        .is_some_and(|name| name.starts_with(prefix) && name.ends_with(suffix))
}

pub fn fans(hwmon: &Path) -> Vec<i64> {
    entries(hwmon)
        .into_iter()
        .filter(|path| named(path, "hwmon", ""))
        .filter(|folder| {
            matches!(
                read(&folder.join("name")).as_str(),
                "hp" | "asus" | "dell_smm" | "thinkpad" | "ideapad"
            )
        })
        .flat_map(|folder| entries(&folder))
        .filter(|path| named(path, "fan", "_input"))
        .filter_map(|path| read(&path).parse().ok())
        .collect()
}
