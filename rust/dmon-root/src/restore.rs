//! Restore points: which packages were installed before an update, the package
//! files to go back to them, and a copy of /etc.
//!
//! The root disk is not assumed to support snapshots. The package files are hard
//! links into pacman's cache, so they cost nothing until the cache is cleaned.
use std::collections::BTreeMap;
use std::fs;
use std::io::{self, Write};
use std::os::fd::AsRawFd;
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

/// Points kept; older ones are removed when a new one is made.
const KEEP: usize = 4;
/// No /etc copy or new point below this much free space.
const ROOM: u64 = 512 << 20;

#[derive(Clone, Debug, PartialEq)]
pub struct Installed {
    pub version: String,
    pub explicit: bool,
}

pub type Packages = BTreeMap<String, Installed>;

/// What going back to a point means.
#[derive(Debug, Default, PartialEq)]
pub struct Plan {
    /// (name, version now, version then)
    pub change: Vec<(String, String, String)>,
    /// Gone since: they come back.
    pub back: Vec<String>,
    /// New since: they are removed.
    pub remove: Vec<String>,
    pub files: Vec<PathBuf>,
    /// Needed, but the package file is no longer on this computer.
    pub missing: Vec<String>,
}

pub struct Store {
    root: PathBuf,
}

fn fail(what: impl Into<String>) -> io::Error {
    io::Error::other(what.into())
}

/// Point names are the second they were made: nothing else reaches a path.
fn valid(id: &str) -> io::Result<&str> {
    if !id.is_empty() && id.len() <= 12 && id.bytes().all(|b| b.is_ascii_digit()) { Ok(id) } else { Err(fail("not a restore point")) }
}

/// `%NAME%` blocks of a package description in pacman's database.
fn field<'a>(desc: &'a str, name: &str) -> Option<&'a str> {
    let mut lines = desc.lines();
    lines.by_ref().find(|l| *l == name)?;
    lines.next()
}

fn parse(text: &str) -> Packages {
    text.lines()
        .filter_map(|line| {
            let mut words = line.split(' ');
            let (name, version, why) = (words.next()?, words.next()?, words.next()?);
            Some((name.to_string(), Installed { version: version.into(), explicit: why == "explicit" }))
        })
        .collect()
}

/// Run pacman with nothing of the caller's environment, output to ours.
fn pacman(args: &[&str], files: &[PathBuf]) -> io::Result<()> {
    let status = Command::new("/usr/bin/pacman")
        .args(args)
        // the database mode knows no progress bar
        .args(if args[0] == "-D" { &[][..] } else { &["--noprogressbar"][..] })
        .args(["--noconfirm", "--color", "never", "--"])
        .args(files)
        .env_clear()
        .env("PATH", "/usr/bin")
        .env("LANG", "C.UTF-8")
        .stdin(Stdio::null())
        .status()?;
    if status.success() { Ok(()) } else { Err(fail(format!("pacman {} failed", args[0]))) }
}

impl Store {
    pub fn real() -> Self {
        Store { root: "/".into() }
    }

    fn dir(&self) -> PathBuf {
        self.root.join("var/lib/dmon/restore")
    }

    fn cache(&self) -> PathBuf {
        self.root.join("var/cache/pacman/pkg")
    }

    /// One change at a time. `None` while another is running.
    pub fn lock(&self) -> io::Result<Option<fs::File>> {
        let run = self.root.join("run");
        let file = fs::OpenOptions::new()
            .append(true)
            .create(true)
            .mode(0o600)
            .custom_flags(libc::O_NOFOLLOW | libc::O_CLOEXEC)
            .open(run.join("dmon-restore.lock"))?;
        // SAFETY: the descriptor belongs to `file`, which outlives the call.
        Ok((unsafe { libc::flock(file.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) } == 0).then_some(file))
    }

    pub fn installed(&self) -> io::Result<Packages> {
        let mut found = Packages::new();
        for entry in fs::read_dir(self.root.join("var/lib/pacman/local"))? {
            let Ok(desc) = fs::read_to_string(entry?.path().join("desc")) else { continue };
            if let (Some(name), Some(version)) = (field(&desc, "%NAME%"), field(&desc, "%VERSION%")) {
                let explicit = field(&desc, "%REASON%") != Some("1");
                found.insert(name.into(), Installed { version: version.into(), explicit });
            }
        }
        if found.is_empty() { Err(fail("no installed packages found")) } else { Ok(found) }
    }

    /// Finished points, newest first.
    pub fn points(&self) -> Vec<String> {
        let entries = fs::read_dir(self.dir()).into_iter().flatten().flatten();
        let mut ids: Vec<String> = entries
            .filter_map(|e| e.file_name().into_string().ok())
            .filter(|id| valid(id).is_ok() && self.dir().join(id).join("packages").is_file())
            .collect();
        ids.sort_by_key(|id| std::cmp::Reverse(id.parse::<u64>().unwrap_or(0)));
        ids
    }

    pub fn packages(&self, id: &str) -> io::Result<Packages> {
        Ok(parse(&fs::read_to_string(self.dir().join(valid(id)?).join("packages"))?))
    }

    fn package_file(dir: &Path, name: &str, version: &str) -> Option<PathBuf> {
        ["x86_64", "any"].iter().flat_map(|arch| ["zst", "xz", "gz"].map(|z| dir.join(format!("{name}-{version}-{arch}.pkg.tar.{z}")))).find(|p| p.is_file())
    }

    fn free(&self) -> u64 {
        let Ok(path) = std::ffi::CString::new(self.root.join("var").into_os_string().into_encoded_bytes()) else { return 0 };
        // SAFETY: a zeroed statvfs is valid, and the path is NUL-terminated.
        let mut stat: libc::statvfs = unsafe { std::mem::zeroed() };
        if unsafe { libc::statvfs(path.as_ptr(), &mut stat) } == 0 { stat.f_bavail as u64 * stat.f_frsize as u64 } else { 0 }
    }

    /// Save the present state. `None` if the newest point already is this state.
    /// `spare` is never removed to make room.
    pub fn create(&self, now: u64, reason: &str, spare: Option<&str>) -> io::Result<Option<String>> {
        let packages = self.installed()?;
        let points = self.points();
        if points.first().is_some_and(|id| self.packages(id).is_ok_and(|p| p == packages)) {
            return Ok(None);
        }
        if self.free() < ROOM {
            return Err(fail("less than 512 MB free: no restore point was made"));
        }
        fs::DirBuilder::new().recursive(true).mode(0o755).create(self.dir())?;
        // whatever an interrupted run left behind
        for entry in fs::read_dir(self.dir())?.flatten() {
            if entry.file_name().to_string_lossy().starts_with(".new-") {
                fs::remove_dir_all(entry.path())?;
            }
        }
        let newest = points.first().and_then(|id| id.parse::<u64>().ok()).unwrap_or(0);
        let id = now.max(newest + 1).to_string();
        let new = self.dir().join(format!(".new-{id}"));
        fs::DirBuilder::new().mode(0o755).create(&new)?;
        let filled = self.fill(&new, &packages, reason);
        if let Err(error) = filled.and_then(|()| fs::rename(&new, self.dir().join(&id))) {
            let _ = fs::remove_dir_all(&new);
            return Err(error);
        }
        for old in self.points().iter().skip(KEEP).filter(|p| Some(p.as_str()) != spare) {
            fs::remove_dir_all(self.dir().join(old))?;
        }
        Ok(Some(id))
    }

    fn fill(&self, new: &Path, packages: &Packages, reason: &str) -> io::Result<()> {
        let kept = new.join("files");
        fs::create_dir(&kept)?;
        for (name, package) in packages {
            if let Some(file) = Self::package_file(&self.cache(), name, &package.version) {
                // another file system: the cache itself is then all there is
                let _ = fs::hard_link(&file, kept.join(file.file_name().unwrap_or_default()));
            }
        }
        // it holds password hashes and network keys: for root only
        let etc = fs::OpenOptions::new().write(true).create_new(true).mode(0o600).open(new.join("etc.tar.zst"))?;
        let status = Command::new("/usr/bin/bsdtar")
            .args(["--zstd", "-cf", "-", "-C"])
            .arg(&self.root)
            .arg("etc")
            .stdin(Stdio::null())
            .stdout(etc)
            .stderr(Stdio::null())
            .status()?;
        if !status.success() {
            return Err(fail("the copy of /etc failed"));
        }
        fs::write(new.join("reason"), reason.lines().next().unwrap_or_default())?;
        let mut list = fs::File::create(new.join("packages"))?;
        for (name, p) in packages {
            writeln!(list, "{name} {} {}", p.version, if p.explicit { "explicit" } else { "dependency" })?;
        }
        list.sync_all()?;
        for file in ["reason", "packages"] {
            fs::set_permissions(new.join(file), fs::Permissions::from_mode(0o644))?;
        }
        fs::set_permissions(new, fs::Permissions::from_mode(0o755))?;
        fs::set_permissions(&kept, fs::Permissions::from_mode(0o755))
    }

    pub fn plan(&self, id: &str) -> io::Result<Plan> {
        let (then, now) = (self.packages(id)?, self.installed()?);
        let kept = self.dir().join(valid(id)?).join("files");
        let mut plan = Plan::default();
        for (name, old) in &then {
            match now.get(name) {
                Some(p) if p.version == old.version => continue,
                Some(p) => plan.change.push((name.clone(), p.version.clone(), old.version.clone())),
                None => plan.back.push(name.clone()),
            }
            match Self::package_file(&kept, name, &old.version).or_else(|| Self::package_file(&self.cache(), name, &old.version)) {
                Some(file) => plan.files.push(file),
                None => plan.missing.push(format!("{name} {}", old.version)),
            }
        }
        plan.remove = now.keys().filter(|name| !then.contains_key(*name)).cloned().collect();
        Ok(plan)
    }

    /// Go back to a point. All or nothing: a missing package file stops it first.
    pub fn undo(&self, id: &str, now: u64) -> io::Result<Plan> {
        let plan = self.plan(id)?;
        if !plan.missing.is_empty() {
            return Err(fail(format!("package files are missing: {}", plan.missing.join(", "))));
        }
        if self.root.join("var/lib/pacman/db.lck").exists() {
            return Err(fail("another program is installing packages right now"));
        }
        let then = self.packages(id)?;
        self.create(now, "Before going back", Some(id))?;
        if !plan.files.is_empty() {
            pacman(&["-U"], &plan.files)?;
        }
        let names = |list: &[String]| list.iter().map(PathBuf::from).collect::<Vec<_>>();
        let helpers: Vec<String> = plan.back.iter().filter(|n| then.get(*n).is_some_and(|p| !p.explicit)).cloned().collect();
        if !helpers.is_empty() {
            pacman(&["-D", "--asdeps"], &names(&helpers))?;
        }
        if !plan.remove.is_empty() {
            pacman(&["-R"], &names(&plan.remove))?;
        }
        Ok(plan)
    }

    pub fn remove(&self, id: &str) -> io::Result<()> {
        fs::remove_dir_all(self.dir().join(valid(id)?))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Fake {
        dir: tempfile::TempDir,
        store: Store,
    }

    impl Fake {
        fn new() -> Self {
            let dir = tempfile::tempdir().unwrap();
            let store = Store { root: dir.path().into() };
            for path in ["etc", "run", "var/cache/pacman/pkg", "var/lib/pacman/local"] {
                fs::create_dir_all(dir.path().join(path)).unwrap();
            }
            fs::write(dir.path().join("etc/fstab"), "x").unwrap();
            Fake { dir, store }
        }

        fn install(&self, name: &str, version: &str, dependency: bool) {
            self.uninstall(name);
            let entry = self.dir.path().join(format!("var/lib/pacman/local/{name}-{version}"));
            fs::create_dir_all(&entry).unwrap();
            let why = if dependency { "%REASON%\n1\n\n" } else { "" };
            fs::write(entry.join("desc"), format!("%NAME%\n{name}\n\n%VERSION%\n{version}\n\n{why}")).unwrap();
            fs::write(self.store.cache().join(format!("{name}-{version}-any.pkg.tar.zst")), version).unwrap();
        }

        fn uninstall(&self, name: &str) {
            for entry in fs::read_dir(self.dir.path().join("var/lib/pacman/local")).unwrap().flatten() {
                if fs::read_to_string(entry.path().join("desc")).unwrap().contains(&format!("%NAME%\n{name}\n")) {
                    fs::remove_dir_all(entry.path()).unwrap();
                }
            }
        }
    }

    #[test]
    fn plans_the_way_back_even_with_a_cleaned_cache() {
        let fake = Fake::new();
        fake.install("bash", "5.2-1", false);
        fake.install("lib", "1:1.0-1", true);
        fake.install("same", "3-1", false);
        let id = fake.store.create(1000, "Before an update\nmore", None).unwrap().unwrap();
        assert_eq!(fake.store.create(1001, "again", None).unwrap(), None, "nothing changed");
        fake.install("bash", "5.3-1", false);
        fake.uninstall("lib");
        fake.install("extra", "1-1", false);
        for file in fs::read_dir(fake.store.cache()).unwrap().flatten() {
            fs::remove_file(file.path()).unwrap();
        }
        let plan = fake.store.plan(&id).unwrap();
        assert_eq!(plan.change, [("bash".into(), "5.3-1".into(), "5.2-1".into())]);
        assert_eq!((plan.back, plan.remove), (vec!["lib".to_string()], vec!["extra".to_string()]));
        assert_eq!(plan.files.len(), 2);
        assert!(plan.missing.is_empty() && plan.files.iter().all(|f| f.is_file()));
        assert!(!fake.store.packages(&id).unwrap()["lib"].explicit);
    }

    #[test]
    fn a_missing_file_stops_the_way_back_before_anything_changes() {
        let fake = Fake::new();
        fake.install("aur", "1-1", false);
        fs::remove_file(fake.store.cache().join("aur-1-1-any.pkg.tar.zst")).unwrap();
        let id = fake.store.create(5, "x", None).unwrap().unwrap();
        fake.install("aur", "2-1", false);
        assert_eq!(fake.store.plan(&id).unwrap().missing, ["aur 1-1"]);
        assert!(fake.store.undo(&id, 9).unwrap_err().to_string().contains("aur 1-1"));
        assert_eq!(fake.store.points(), [id]);
    }

    #[test]
    fn keeps_the_newest_points_and_the_one_in_use() {
        let fake = Fake::new();
        for n in 1..=6u64 {
            fake.install("a", &format!("{n}-1"), false);
            fake.store.create(100 + n, "x", Some("101")).unwrap();
        }
        assert_eq!(fake.store.points(), ["106", "105", "104", "103", "101"]);
        // a clock that went back still gives the newest name
        fake.install("a", "7-1", false);
        assert_eq!(fake.store.create(3, "x", None).unwrap().as_deref(), Some("107"));
    }

    #[test]
    fn only_root_reads_the_copy_of_etc_and_names_stay_inside() {
        let fake = Fake::new();
        fake.install("a", "1-1", false);
        let id = fake.store.create(7, "x", None).unwrap().unwrap();
        let mode = |file: &str| fs::metadata(fake.store.dir().join(&id).join(file)).unwrap().permissions().mode() & 0o777;
        assert_eq!((mode("etc.tar.zst"), mode("packages")), (0o600, 0o644));
        for bad in ["", "..", "../7", "/etc", "7/..", ".new-7", "1234567890123"] {
            assert!(fake.store.remove(bad).is_err() && fake.store.plan(bad).is_err(), "{bad}");
        }
        fake.store.remove(&id).unwrap();
        assert!(fake.store.points().is_empty());
    }

    #[test]
    fn one_change_at_a_time() {
        let fake = Fake::new();
        let held = fake.store.lock().unwrap();
        assert!(held.is_some() && fake.store.lock().unwrap().is_none());
        drop(held);
        assert!(fake.store.lock().unwrap().is_some());
    }
}
