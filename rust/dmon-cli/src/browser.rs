//! The helper Firefox starts for the Dmon New Tab extension, and packing that extension.
//!
//! Firefox runs the helper as `dmon-browser-host <manifest> <extension>`, a
//! link to this program; the manifest's name says which service is wanted.
//! Messages are JSON with a 32-bit length in front.
use crate::conf::theme_out;
use crate::progress::Progress;
use serde_json::{Map, Value, json};
use std::collections::{BTreeMap, HashMap};
use std::ffi::OsString;
use std::fs::File;
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};

pub const HOST: &str = "dmon-browser-host";
const LARGEST: u32 = 16 * 1024;

/// The next message. None at the end, or when it makes no sense.
fn receive(stream: &mut impl Read) -> Option<Value> {
    let mut size = [0; 4];
    stream.read_exact(&mut size).ok()?;
    let size = u32::from_ne_bytes(size);
    if size == 0 || size > LARGEST {
        return None;
    }
    let mut data = vec![0; size as usize];
    stream.read_exact(&mut data).ok()?;
    serde_json::from_slice(&data).ok()
}

fn send(stream: &mut impl Write, value: &Value) -> io::Result<()> {
    let data = value.to_string();
    stream.write_all(&(data.len() as u32).to_ne_bytes())?;
    stream.write_all(data.as_bytes())?;
    stream.flush()
}

fn is_hex(value: &Value) -> bool {
    let digits = value.as_str().and_then(|v| v.strip_prefix('#')).unwrap_or("");
    digits.len() == 6 && digits.bytes().all(|b| b.is_ascii_hexdigit())
}

/// The active theme and the login name for the greeting. Reads that one file and nothing else.
fn tokens(file: &Path, user: &str) -> Value {
    let text = std::fs::read_to_string(file).unwrap_or_default();
    let Ok(theme) = serde_json::from_str::<Value>(&text) else { return json!({"error": "no theme"}) };
    let colors = theme["colors"].as_object().into_iter().flatten().filter(|(_, v)| is_hex(v));
    let colors: Map<String, Value> = colors.map(|(k, v)| (k.clone(), v.clone())).collect();
    let mut letters = user.chars();
    let user: String = letters.next().into_iter().flat_map(char::to_uppercase).chain(letters).collect();
    json!({"name": theme["name"].as_str().unwrap_or("Dmon"), "mode": theme["mode"].as_str().unwrap_or("dark"),
           "colors": colors, "user": user})
}

fn theme_service() {
    let (mut input, mut output) = (io::stdin().lock(), io::stdout().lock());
    while let Some(message) = receive(&mut input) {
        let answer = match message["cmd"].as_str() {
            Some("tokens") => tokens(&theme_out().join("tokens.json"), &glib::user_name().to_string_lossy()),
            _ => json!({"error": "unknown command"}),
        };
        if send(&mut output, &answer).is_err() {
            return;
        }
    }
}

/// One popup per download, four at most.
#[derive(Default)]
struct Downloads(HashMap<u64, Progress>);

impl Downloads {
    fn event(&mut self, event: &Value) {
        let Some(id) = event["id"].as_u64() else { return };
        if let Some(result @ ("complete" | "failed" | "cancelled")) = event["result"].as_str() {
            if let Some(job) = self.0.remove(&id) {
                job.finish(result, None);
            }
            return;
        }
        let Some(name) = event["name"].as_str().filter(|n| !n.is_empty() && n.len() <= 1024) else { return };
        if !self.0.contains_key(&id) && self.0.len() == 4 {
            return;
        }
        let job = self.0.entry(id).or_insert_with(|| {
            let title: String = name.rsplit('/').next().unwrap_or(name).chars().take(160).collect();
            Progress::new(&title, "Downloading", "folder-download-symbolic").at_once()
        });
        let fraction = event["fraction"].as_f64().filter(|f| (0.0..=1.0).contains(f));
        job.update(fraction, Some(if event["paused"] == true { "Paused" } else { "Downloading" }));
    }
}

/// Run as Firefox's helper.
pub fn host(args: &[OsString]) -> i32 {
    let manifest = args.first().map(Path::new).and_then(Path::file_stem).unwrap_or_default();
    match manifest.to_str() {
        Some("dmon_theme") => theme_service(),
        Some("dmon_download_progress") => {
            let mut downloads = Downloads::default();
            let mut input = io::stdin().lock();
            while let Some(event) = receive(&mut input) {
                downloads.event(&event);
            }
        }
        _ => {
            eprintln!("{HOST}: started by Firefox for the Dmon New Tab extension");
            return 2;
        }
    }
    0
}

// ---- the extension -----------------------------------------------------------

fn pack(folder: &Path, out: &Path) -> io::Result<()> {
    let mut files: Vec<PathBuf> = std::fs::read_dir(folder)?.flatten().map(|e| e.path()).filter(|p| p.is_file()).collect();
    files.sort();
    if let Some(dir) = out.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let mut zip = zip::ZipWriter::new(File::create(out)?);
    for path in files {
        // no dates, so the same files always give the same archive
        let name = path.file_name().unwrap_or_default().to_string_lossy();
        zip.start_file(name, zip::write::SimpleFileOptions::default())?;
        zip.write_all(&std::fs::read(&path)?)?;
    }
    zip.finish()?;
    Ok(())
}

/// The files in a packed extension.
fn contents(path: &Path) -> Option<BTreeMap<String, Vec<u8>>> {
    let mut archive = zip::ZipArchive::new(File::open(path).ok()?).ok()?;
    let mut files = BTreeMap::new();
    for i in 0..archive.len() {
        let mut file = archive.by_index(i).ok()?;
        let mut data = Vec::new();
        file.read_to_end(&mut data).ok()?;
        files.insert(file.name().ok()?.to_string(), data);
    }
    Some(files)
}

/// Whether both packages hold the same extension, however they were compressed.
pub fn same_extension(a: &Path, b: &Path) -> bool {
    contents(a).is_some_and(|a| contents(b) == Some(a))
}

pub fn pack_command(folder: &Path, out: &Path) -> i32 {
    match pack(folder, out) {
        Ok(()) => {
            crate::out::line(out.display());
            0
        }
        Err(e) => crate::out::fail(format!("{}: {e}", out.display()), 1),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn messages_are_framed_and_bounded() {
        let mut wire = Vec::new();
        send(&mut wire, &json!({"cmd": "tokens"})).unwrap();
        let mut stream = wire.as_slice();
        assert_eq!(receive(&mut stream), Some(json!({"cmd": "tokens"})));
        assert_eq!(receive(&mut stream), None);
        assert_eq!(receive(&mut [&(LARGEST + 1).to_ne_bytes()[..], &[b' '; 9]].concat().as_slice()), None);
        assert_eq!(receive(&mut [&4u32.to_ne_bytes()[..], b"{}"].concat().as_slice()), None);
    }

    #[test]
    fn only_real_colours_reach_the_page() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("tokens.json");
        assert_eq!(tokens(&file, "x")["error"], "no theme");
        std::fs::write(&file, r##"{"name":"Void","mode":"dark","colors":{"bg0":"#090B0E","x":"url(evil)","y":3}}"##).unwrap();
        assert_eq!(tokens(&file, "sam"),
                   json!({"name": "Void", "mode": "dark", "colors": {"bg0": "#090B0E"}, "user": "Sam"}));
    }

    #[test]
    fn downloads_are_limited_and_end() {
        let mut downloads = Downloads::default();
        for id in 0..6 {
            downloads.event(&json!({"id": id, "name": "/tmp/a.iso", "fraction": 0.5}));
        }
        downloads.event(&json!({"id": -1, "name": "a"}));
        downloads.event(&json!({"id": 2, "result": "complete"}));
        downloads.event(&json!({"id": 9, "result": "odd"}));
        assert_eq!(downloads.0.len(), 3);
    }

    #[test]
    fn the_extension_is_packed_whole() {
        let dir = tempfile::tempdir().unwrap();
        let newtab = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../browser/newtab");
        let (a, b) = (dir.path().join("a.xpi"), dir.path().join("b.xpi"));
        pack(&newtab, &a).unwrap();
        pack(&newtab, &b).unwrap();
        assert!(same_extension(&a, &b) && !same_extension(&a, &dir.path().join("none")));
        assert_eq!(std::fs::read(&a).unwrap(), std::fs::read(&b).unwrap());
        let files = contents(&a).unwrap();
        assert!(files.contains_key("bg.js") && files.contains_key("download-progress.js"));
        let manifest: Value = serde_json::from_slice(&files["manifest.json"]).unwrap();
        assert_eq!(manifest["background"]["scripts"], json!(["bg.js", "download-progress.js"]));
        for permission in ["theme", "downloads"] {
            assert!(manifest["permissions"].as_array().unwrap().contains(&json!(permission)));
        }
    }
}
