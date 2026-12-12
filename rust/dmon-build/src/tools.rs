//! Files and the programs that render pictures.
use std::ffi::OsStr;
use std::fmt::Display;
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

pub type Result<T = ()> = std::result::Result<T, String>;

/// Say which file or program an error is about.
pub trait About<T> {
    fn about(self, what: impl Display) -> Result<T>;
}

impl<T, E: Display> About<T> for std::result::Result<T, E> {
    fn about(self, what: impl Display) -> Result<T> {
        self.map_err(|e| format!("{what}: {e}"))
    }
}

/// The Dmon checkout: above this program, or above the current folder.
pub fn repo() -> Result<PathBuf> {
    let is_repo = |d: &&Path| d.join("branding/themes").is_dir() && d.join("install-dmon.sh").is_file();
    let starts = [std::env::var_os("DMON_REPO").map(PathBuf::from), std::env::current_exe().ok(), std::env::current_dir().ok(),
                  Some(env!("CARGO_MANIFEST_DIR").into())];
    let found = starts.into_iter().flatten().find_map(|s| s.ancestors().find(is_repo).map(Path::to_path_buf));
    found.ok_or_else(|| "the Dmon checkout was not found: run this inside it or set DMON_REPO".into())
}

pub fn read(path: &Path) -> Result<String> {
    fs::read_to_string(path).about(path.display())
}

pub fn write(path: &Path, data: impl AsRef<[u8]>) -> Result {
    fs::write(path, data).about(path.display())
}

pub fn copy(from: &Path, to: &Path) -> Result {
    // contents only: the mode is the target's own
    let data = fs::read(from).about(from.display())?;
    write(to, data)
}

pub fn remove(path: &Path) -> Result {
    fs::remove_file(path).about(path.display())
}

pub fn make_dir(path: &Path) -> Result {
    fs::create_dir_all(path).about(path.display())
}

/// The entries of a folder, sorted by path.
pub fn entries(dir: &Path) -> Result<Vec<PathBuf>> {
    let mut all = Vec::new();
    for entry in fs::read_dir(dir).about(dir.display())? {
        all.push(entry.about(dir.display())?.path());
    }
    all.sort();
    Ok(all)
}

/// Every file below a folder, sorted by path.
pub fn files(dir: &Path) -> Result<Vec<PathBuf>> {
    let mut all = Vec::new();
    for path in entries(dir)? {
        if path.is_dir() && !path.is_symlink() { all.extend(files(&path)?) } else { all.push(path) }
    }
    all.sort();
    Ok(all)
}

pub fn file_name(path: &Path) -> String {
    path.file_name().unwrap_or_default().to_string_lossy().into_owned()
}

pub fn need(programs: &[&str]) -> Result {
    let path = std::env::var_os("PATH").unwrap_or_default();
    let missing = programs.iter().find(|p| !std::env::split_paths(&path).any(|d| d.join(p).is_file()));
    missing.map_or(Ok(()), |p| Err(format!("{p} is required")))
}

/// Run a program that must succeed; returns what it printed.
pub fn run<S: AsRef<OsStr>>(program: &str, args: &[S], input: &[u8]) -> Result<Vec<u8>> {
    finish(Command::new(program).args(args), input)
}

pub fn finish(command: &mut Command, input: &[u8]) -> Result<Vec<u8>> {
    let name = command.get_program().to_string_lossy().into_owned();
    let mut child = command.stdin(Stdio::piped()).stdout(Stdio::piped()).spawn().about(&name)?;
    let mut stdin = child.stdin.take();
    let output = std::thread::scope(|s| {
        s.spawn(move || stdin.take().map(|mut i| i.write_all(input)));
        child.wait_with_output()
    })
    .about(&name)?;
    if output.status.success() { Ok(output.stdout) } else { Err(format!("{name} failed ({})", output.status)) }
}

pub fn text(path: &Path) -> String {
    path.to_string_lossy().into_owned()
}
