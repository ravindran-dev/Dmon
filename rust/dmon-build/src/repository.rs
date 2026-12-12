//! manifest.json of a package repository: name, version, sha256 and size.
use crate::tools::{self, About, Result, file_name, text};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::path::Path;

pub fn sha256(data: &[u8]) -> String {
    Sha256::digest(data).iter().map(|b| format!("{b:02x}")).collect()
}

pub fn manifest(directory: &Path, channel: &str, key: &str) -> Result {
    let mut packages = Vec::new();
    for file in tools::entries(directory)?.iter().filter(|f| file_name(f).ends_with(".pkg.tar.zst")) {
        let info = tools::run("bsdtar", &["-xOf", &text(file), ".PKGINFO"], b"")?;
        let info = String::from_utf8_lossy(&info).into_owned();
        let field = |name: &str| info.lines().filter_map(|l| l.split_once(" = ")).find(|(k, _)| *k == name).map(|(_, v)| v.to_string());
        let data = std::fs::read(file).about(file.display())?;
        let signature = directory.join(file_name(file) + ".sig").is_file();
        packages.push(json!({"name": field("pkgname"), "version": field("pkgver"), "file": file_name(file),
                             "size": data.len(), "sha256": sha256(&data), "signature": signature}));
    }
    let now = tools::run("date", &["-u", "+%Y-%m-%dT%H:%M:%SZ"], b"")?;
    let all: Value = json!({"repository": "dmon", "channel": channel, "signing_key": key,
                            "generated": String::from_utf8_lossy(&now).trim(), "packages": packages});
    tools::write(&directory.join("manifest.json"), format!("{all:#}\n"))
}
