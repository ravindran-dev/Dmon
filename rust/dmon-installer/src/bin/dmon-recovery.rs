//! dmon-recovery - repair an installed Dmon Linux from the live ISO, or from a
//! broken desktop session with --desktop.
//!
//! Every action that writes asks first and says what it will change. Nothing is
//! repaired automatically.
use clap::Parser;
use dmon_installer::term::{Result, Stop, ask, bold, catch_interrupts, dim, fail, interrupted, lime, number, off, red};
use serde_json::Value;
use std::fs;
use std::io::{Write, stdout};
use std::os::unix::fs::{MetadataExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode, Stdio};

fn mnt() -> PathBuf {
    std::env::var_os("DMON_RECOVERY_MNT").unwrap_or("/mnt/dmon-recovery".into()).into()
}

fn mnt_text() -> String {
    mnt().to_string_lossy().into_owned()
}

fn found(program: &str) -> bool {
    let path = std::env::var_os("PATH").unwrap_or_default();
    std::env::split_paths(&path).any(|dir| dir.join(program).is_file())
}

/// Show a command and run it on this terminal; tells whether it worked.
fn sh(command: &[&str]) -> Result<bool> {
    finish(Command::new(command[0]).args(&command[1..]), command)
}

fn finish(process: &mut Command, command: &[&str]) -> Result<bool> {
    println!("{}$ {}{}", dim(), command.join(" "), off());
    let _ = stdout().flush();
    let status = process.status();
    if interrupted() {
        return Err(Stop::Interrupted);
    }
    status.map(|s| s.success()).map_err(|e| Stop::Failed(format!("{}: {e}", command[0])))
}

fn chroot(command: &[&str]) -> Result<bool> {
    sh(&[&["arch-chroot", &mnt_text()], command].concat())
}

/// What a command prints, whether it works or not.
fn output(command: &[&str]) -> String {
    let done = Command::new(command[0]).args(&command[1..]).stdin(Stdio::null()).stderr(Stdio::null()).output();
    done.map(|o| String::from_utf8_lossy(&o.stdout).into_owned()).unwrap_or_default()
}

fn confirm(what: &str) -> Result<bool> {
    println!("{}This will {what}.{}", red(), off());
    Ok(ask("type yes to continue", "")?.to_lowercase() == "yes")
}

// ---- partitions

struct Partition {
    path: String,
    fstype: String,
    label: String,
    size: String,
    kind: String,
    mounts: Vec<String>,
}

fn partitions() -> Vec<Partition> {
    fn walk(nodes: &Value, out: &mut Vec<Partition>) {
        for node in nodes.as_array().into_iter().flatten() {
            let text = |key: &str| node[key].as_str().unwrap_or_default().to_string();
            if ["part", "crypt", "lvm"].contains(&text("type").as_str()) {
                let mounts = node["mountpoints"].as_array().into_iter().flatten().filter_map(Value::as_str).map(String::from);
                out.push(Partition {
                    path: text("path"), fstype: text("fstype"), label: text("label"), size: text("size"), kind: text("parttypename"),
                    mounts: mounts.filter(|m| !m.is_empty()).collect(),
                });
            }
            walk(&node["children"], out);
        }
    }
    let data: Value = serde_json::from_str(&output(&["lsblk", "-J", "-o", "PATH,TYPE,FSTYPE,LABEL,SIZE,MOUNTPOINTS,PARTTYPENAME"])).unwrap_or_default();
    let mut all = Vec::new();
    walk(&data["blockdevices"], &mut all);
    all
}

fn pick_partition(question: &str, fstypes: &[&str]) -> Result<Option<Partition>> {
    let mut shown: Vec<Partition> = partitions().into_iter().filter(|p| fstypes.contains(&p.fstype.as_str())).collect();
    if shown.is_empty() {
        println!("{}no matching partitions{}", red(), off());
        return Ok(None);
    }
    for (i, p) in shown.iter().enumerate() {
        let mounts = if p.mounts.is_empty() { String::new() } else { format!("mounted at {}", p.mounts.join(",")) };
        println!("  {}) {:<22} {:>7}  {}  {}  {}  {mounts}", i + 1, p.path, p.size, p.fstype, p.label, p.kind);
    }
    Ok(number(&ask(question, "")?, shown.len()).map(|n| shown.swap_remove(n)))
}

fn filesystem(device: &str) -> String {
    output(&["blkid", "-s", "TYPE", "-o", "value", device]).trim().into()
}

fn mounted() -> bool {
    let device = |p: &Path| fs::symlink_metadata(p).map(|m| (m.dev(), m.ino())).ok();
    let (Some(own), Some(above)) = (device(&mnt()), device(&mnt().join(".."))) else { return false };
    own.0 != above.0 || own.1 == above.1
}

// ---- actions

fn terminal() -> Result {
    let shell = std::env::var("SHELL").unwrap_or_else(|_| "/bin/bash".into());
    sh(&[&shell]).map(drop)
}

fn mount_system() -> Result {
    let target = mnt_text();
    if mounted() {
        println!("already mounted at {target}");
        return Ok(());
    }
    let Some(partition) = pick_partition("installed system's root partition", &["ext4", "btrfs", "crypto_LUKS"])? else { return Ok(()) };
    let mut device = partition.path;
    let mut fstype = filesystem(&device);
    if fstype == "crypto_LUKS" {
        sh(&["cryptsetup", "open", &device, "cryptroot"])?; // cryptsetup asks on the terminal
        device = "/dev/mapper/cryptroot".into();
        fstype = filesystem(&device);
    }
    fs::create_dir_all(&target).map_err(|e| Stop::Failed(format!("{target}: {e}")))?;
    let btrfs = fstype == "btrfs";
    // btrfs may be without the Dmon subvolume layout
    if !(btrfs && sh(&["mount", "-o", "subvol=@", &device, &target])?) {
        sh(&["mount", &device, &target])?;
    }
    let fstab = mnt().join("etc/fstab");
    if !fstab.is_file() {
        println!("{}{device} does not look like an installed system (no /etc/fstab){}", red(), off());
        return Ok(());
    }
    // mount the rest from the system's own fstab (boot, ESP, home, subvolumes)
    sh(&["mount", "--all", "--fstab", &fstab.to_string_lossy(), "--target-prefix", &target, "-o", "X-mount.mkdir"])?;
    let release = fs::read_to_string(mnt().join("etc/os-release")).unwrap_or_default();
    let name = release.lines().find_map(|l| l.strip_prefix("PRETTY_NAME=")).map_or("?", |n| n.trim_matches('"'));
    println!("{}mounted {name} at {target}{}", lime(), off());
    Ok(())
}

fn need_mounted() -> bool {
    if !mounted() {
        println!("mount the installed system first (option 2)");
    }
    mounted()
}

fn chroot_shell() -> Result {
    if need_mounted() {
        println!("Entering the installed system. Type 'exit' to come back.");
        chroot(&[])?;
    }
    Ok(())
}

fn disks() -> Result {
    sh(&["lsblk", "-o", "NAME,SIZE,FSTYPE,LABEL,MOUNTPOINTS,MODEL"]).map(drop)
}

fn check_filesystem() -> Result {
    let Some(partition) = pick_partition("partition to check (must be unmounted)", &["ext4", "btrfs", "vfat"])? else { return Ok(()) };
    let device = partition.path;
    // it may have been mounted while the question was open
    if partitions().iter().any(|p| p.path == device && !p.mounts.is_empty()) {
        println!("{}{device} is mounted; unmount it first (option 11){}", red(), off());
        return Ok(());
    }
    if filesystem(&device) == "btrfs" {
        sh(&["btrfs", "check", "--readonly", &device])?;
        println!("Read-only check done. Repairs (btrfs check --repair) can lose data: back up first and read /usr/share/doc/dmon/recovery.md");
        return Ok(());
    }
    sh(&["fsck", "-n", &device])?;
    if confirm(&format!("repair the filesystem on {device} (fsck -y)"))? {
        sh(&["fsck", "-y", &device])?;
    }
    Ok(())
}

fn network() -> Result {
    sh(&["ip", "-br", "address"])?;
    let ping = ["ping", "-c", "2", "-W", "3", "archlinux.org"];
    let online = finish(Command::new(ping[0]).args(&ping[1..]).stdout(Stdio::null()).stderr(Stdio::null()), &ping)?;
    let (colour, state) = if online { (lime(), "reachable") } else { (red(), "unreachable") };
    println!("internet: {colour}{state}{}", off());
    if !online && found("nmtui") && ask("open nmtui to connect (y/n)", "y")? == "y" {
        sh(&["nmtui"])?;
    }
    Ok(())
}

fn repair_boot() -> Result {
    if !need_mounted() {
        return Ok(());
    }
    let is_dir = |path: String| mnt().join(path).is_dir();
    let esps: Vec<&str> = ["boot/efi", "boot"].into_iter().filter(|d| is_dir(format!("{d}/EFI"))).collect();
    let removable = esps.iter().any(|d| is_dir(format!("{d}/EFI/BOOT")) && !is_dir(format!("{d}/EFI/Dmon")));
    let place = esps.first().map_or("not found".into(), |d| format!("/{d}"));
    println!("ESP: {place}   portable layout: {}", if removable { "yes" } else { "no" });
    if !confirm("rebuild the boot image (mkinitcpio -P), reinstall GRUB and regenerate grub.cfg on the installed system")? {
        return Ok(());
    }
    chroot(&["mkinitcpio", "-P"])?;
    if let Some(esp) = esps.first() {
        let directory = format!("--efi-directory=/{esp}");
        let kind: &[&str] = if removable { &["--removable", "--no-nvram"] } else { &["--bootloader-id=Dmon"] };
        chroot(&[&["grub-install", "--target=x86_64-efi", &directory], kind].concat())?;
    } else {
        let disk = ask("BIOS system: disk to install GRUB boot code on (e.g. /dev/sda)", "")?;
        if disk.starts_with("/dev/") && confirm(&format!("write GRUB boot code to {disk}"))? {
            chroot(&["grub-install", "--target=i386-pc", &disk])?;
        }
    }
    chroot(&["grub-mkconfig", "-o", "/boot/grub/grub.cfg"]).map(drop)
}

fn packages() -> Result {
    if !need_mounted() {
        return Ok(());
    }
    chroot(&["pacman", "-Dk"])?;
    println!("1) full system upgrade (pacman -Syu)   2) reinstall Dmon packages   3) remove a stale pacman lock");
    match ask("choice", "")?.as_str() {
        "1" if confirm("upgrade every package on the installed system")? => drop(chroot(&["pacman", "-Syu"])?),
        "2" => {
            let installed = output(&["arch-chroot", &mnt_text(), "pacman", "-Qq"]);
            let dmon: Vec<&str> = installed.split_whitespace().filter(|p| p.starts_with("dmon-") || *p == "swayfx").collect();
            if !dmon.is_empty() && confirm(&format!("reinstall {} packages ({})", dmon.len(), dmon.join(" ")))? {
                chroot(&[&["pacman", "-S", "--noconfirm"], &dmon[..]].concat())?;
            }
        }
        "3" => {
            let lock = mnt().join("var/lib/pacman/db.lck");
            if lock.exists() && confirm(&format!("delete {} (only if no pacman is running on that system)", lock.display()))? {
                fs::remove_file(&lock).map_err(|e| Stop::Failed(format!("{}: {e}", lock.display())))?;
            }
        }
        _ => {}
    }
    Ok(())
}

const RESET: [&str; 3] = ["/usr/lib/dmon/dmon-seed", "--reset", "--yes"];

fn reset_desktop() -> Result {
    if !need_mounted() {
        return Ok(());
    }
    let homes = fs::read_dir(mnt().join("home")).into_iter().flatten().flatten().filter(|d| d.path().is_dir());
    let mut users: Vec<String> = homes.map(|d| d.file_name().to_string_lossy().into_owned()).collect();
    users.sort();
    let user = ask(&format!("user ({})", users.join(", ")), "")?;
    if !users.contains(&user) {
        println!("unknown user");
    } else if confirm(&format!("move {user}'s Dmon desktop configuration to a backup and restore the defaults"))? {
        chroot(&[&["runuser", "-u", &user, "--"], &RESET[..]].concat())?;
    }
    Ok(())
}

fn export_logs() -> Result {
    let folder = ask("save the diagnostics archive to directory", "/tmp")?;
    if !Path::new(&folder).is_dir() {
        println!("not a directory");
        return Ok(());
    }
    let name = format!("dmon-diagnostics-{}", chrono::Local::now().format("%Y%m%d-%H%M%S"));
    let out = Path::new(&folder).join(format!("{name}.tar.gz"));
    let collect = || {
        let work = tempfile::tempdir()?;
        let dir = work.path().join(&name);
        fs::create_dir(&dir)?;
        let journal = mnt().join("var/log/journal");
        let journal_text = journal.to_string_lossy();
        let mut commands = vec![
            ("lsblk.txt", vec!["lsblk", "-f"]), ("dmesg.txt", vec!["dmesg"]), ("ip.txt", vec!["ip", "address"]),
            ("lspci.txt", vec!["lspci", "-k"]), ("journal-live.txt", vec!["journalctl", "-b", "-n", "3000"]),
        ];
        if mounted() && journal.is_dir() {
            commands.push(("journal-installed-lastboot.txt", vec!["journalctl", "-D", &journal_text, "-b", "-1", "-n", "5000"]));
        }
        for (file, command) in commands.iter().filter(|(_, c)| found(c[0])) {
            fs::write(dir.join(file), output(command))?;
        }
        for logs in [PathBuf::from("/var/log/dmon-installer"), mnt().join("var/log/dmon-installer")] {
            if logs.is_dir() {
                let copy = logs.to_string_lossy().trim_matches('/').replace('/', "_");
                Command::new("cp").args(["-r", "--"]).arg(&logs).arg(dir.join(copy)).status()?;
            }
        }
        // readable by nobody else from the start
        let file = fs::File::create(&out)?;
        file.set_permissions(fs::Permissions::from_mode(0o600))?;
        Command::new("tar").args(["-cz", "-C"]).arg(work.path()).arg(&name).stdout(file).status()
    };
    match collect() {
        Ok(status) if status.success() => {}
        Ok(status) => return fail(format!("tar failed ({status})")),
        Err(e) => return fail(format!("{}: {e}", out.display())),
    }
    println!("{}saved {}{}", lime(), out.display(), off());
    println!("It contains system logs (hostnames, device names, maybe usernames); review it before sharing.");
    Ok(())
}

fn unmount() -> Result {
    sh(&["umount", "-R", &mnt_text()])?;
    if Path::new("/dev/mapper/cryptroot").exists() {
        sh(&["cryptsetup", "close", "cryptroot"])?;
    }
    Ok(())
}

type Action = fn() -> Result;

const MENU: [(&str, Action); 11] = [
    ("Terminal (shell in the live system)", terminal),
    ("Mount an installed Dmon system", mount_system),
    ("Enter the installed system (chroot)", chroot_shell),
    ("Disks and partitions", disks),
    ("Check / repair a filesystem", check_filesystem),
    ("Network troubleshooting", network),
    ("Repair the bootloader", repair_boot),
    ("Package recovery", packages),
    ("Reset a user's Dmon desktop", reset_desktop),
    ("Export diagnostic logs", export_logs),
    ("Unmount the installed system", unmount),
];

/// From the Dmon fallback session: user-level repairs only.
fn desktop_menu() -> Result {
    let state = std::env::var_os("XDG_STATE_HOME").filter(|s| !s.is_empty()).map(PathBuf::from);
    let state = state.unwrap_or_else(|| PathBuf::from(std::env::var_os("HOME").unwrap_or_default()).join(".local/state"));
    println!("{}Dmon desktop repair{}", bold(), off());
    let log = state.join("dmon/validate.log");
    if let Ok(text) = fs::read(&log) {
        let text = String::from_utf8_lossy(&text).into_owned();
        let skip = text.chars().count().saturating_sub(2000);
        println!("Sway config errors ({}):\n{}", log.display(), text.chars().skip(skip).collect::<String>());
    }
    println!("1) reset my Dmon desktop configuration to the defaults   2) run dmon doctor   3) quit");
    match ask("choice", "3")?.as_str() {
        "1" if confirm("move your Dmon desktop configuration to a backup and restore the defaults")? => {
            sh(&RESET)?;
            println!("Log out and back in to load the defaults.");
        }
        "2" => drop(sh(&["dmon", "doctor"])?),
        _ => {}
    }
    Ok(())
}

fn system_menu() -> Result {
    println!("\n{}{}  Dmon Recovery{}  {}nothing changes without your confirmation{}", lime(), bold(), off(), dim(), off());
    loop {
        let state = if mounted() { format!("mounted: {}", mnt_text()) } else { "no system mounted".into() };
        println!("\n{}{state}{}", bold(), off());
        for (i, (label, _)) in MENU.iter().enumerate() {
            println!("  {:>2}) {label}", i + 1);
        }
        println!("   0) Quit (reboot with: systemctl reboot)");
        let choice = ask("choice", "")?;
        if choice == "0" {
            return Ok(());
        }
        let Some(n) = number(&choice, MENU.len()) else { continue };
        match MENU[n].1() {
            Ok(()) => {}
            Err(Stop::Interrupted) => println!(),
            Err(Stop::Failed(why)) => println!("{}{why}{}", red(), off()),
            Err(Stop::EndOfInput) => return Err(Stop::EndOfInput),
        }
    }
}

/// Dmon Linux recovery tools
#[derive(Parser)]
#[command(name = "dmon-recovery", version)]
struct Options {
    /// user-level desktop repair (no root)
    #[arg(long)]
    desktop: bool,
}

fn main() -> ExitCode {
    let options = Options::parse();
    catch_interrupts();
    // SAFETY: always succeeds and touches no memory
    let root = unsafe { libc::geteuid() } == 0;
    let done = if options.desktop {
        desktop_menu()
    } else if root {
        system_menu()
    } else {
        println!("dmon-recovery needs root (sudo dmon-recovery), or use --desktop for desktop repairs");
        return 1.into();
    };
    match done {
        Ok(()) | Err(Stop::EndOfInput) => 0.into(),
        Err(Stop::Interrupted) => {
            println!();
            130.into()
        }
        Err(Stop::Failed(why)) => {
            eprintln!("dmon-recovery: {why}");
            1.into()
        }
    }
}
