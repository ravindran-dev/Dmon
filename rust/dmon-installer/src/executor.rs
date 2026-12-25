//! Performs a validated plan against its explicit target.
//!
//!   * nothing runs unless the plan validates and the user confirmed it;
//!   * the target disk's identity and partition table are read again and compared
//!     to what was reviewed right before the first destructive command;
//!   * commands are argument lists, never shell strings;
//!   * passwords reach cryptsetup / chpasswd on stdin only, and are taken out of
//!     every log line;
//!   * all configuration is written below the target root (or run through
//!     arch-chroot), never into the live system;
//!   * the live system's machine-id, keyring, SSH keys, users and network secrets
//!     are not copied (pacstrap -G; no NetworkManager connections).
use crate::hardware::{self, Hardware};
use crate::model::{Disk, InstallPlan, Secrets};
use crate::packages::{self, Wanted};
use crate::storage::{Action, StoragePlan};
use crate::targetconf::{self as conf, Luks};
use crate::term::{Result, Stop, fail, interrupted};
use crate::{log, validate};
use std::fs::{self, OpenOptions, Permissions};
use std::io::Write;
use std::os::unix::fs::{MetadataExt, OpenOptionsExt, PermissionsExt};
use std::os::unix::process::ExitStatusExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

const OFFLINE_REPO: &str = "/opt/dmon/repo/offline"; // on the Full ISO
const ONLINE_CONF: &str = "/etc/dmon/installer/pacman-online.conf";
const OFFLINE_CONF: &str = "/etc/dmon/installer/pacman-offline.conf";

fn text(path: &Path) -> String {
    path.to_string_lossy().into_owned()
}

/// Runs commands, or only remembers them. Every command is logged; stdin never is.
#[derive(Default)]
pub struct Runner {
    pub dry_run: bool,
    pub history: Vec<Vec<String>>,
    /// Ctrl+C no longer stops anything: the target is being unmounted
    cleaning: bool,
}

pub struct Done {
    pub ok: bool,
    pub stdout: String,
}

impl Runner {
    pub fn new(dry_run: bool) -> Runner {
        Runner { dry_run, ..Default::default() }
    }

    /// Run a command whose failure is allowed.
    pub fn try_run(&mut self, command: &[&str], input: Option<&str>) -> Result<Done> {
        let (done, _) = self.launch(command, input)?;
        Ok(done)
    }

    /// Run a command that must succeed; returns what it printed.
    pub fn run(&mut self, command: &[&str], input: Option<&str>) -> Result<String> {
        match self.launch(command, input)? {
            (done, _) if done.ok => Ok(done.stdout),
            (_, why) => fail(why),
        }
    }

    fn launch(&mut self, command: &[&str], input: Option<&str>) -> Result<(Done, String)> {
        if !self.cleaning && interrupted() {
            return Err(Stop::Interrupted);
        }
        self.history.push(command.iter().map(|c| c.to_string()).collect());
        log::info(format!("$ {}{}", command.join(" "), if input.is_some() { "   [stdin: hidden]" } else { "" }));
        if self.dry_run {
            return Ok((Done { ok: true, stdout: String::new() }, String::new()));
        }
        let name = command[0];
        let mut process = Command::new(name);
        process.args(&command[1..]).stdin(if input.is_some() { Stdio::piped() } else { Stdio::inherit() });
        let mut child = match process.stdout(Stdio::piped()).stderr(Stdio::piped()).spawn() {
            Ok(child) => child,
            Err(e) => return Ok((Done { ok: false, stdout: String::new() }, format!("{name} could not be started: {e}"))),
        };
        let stdin = child.stdin.take();
        let output = std::thread::scope(|scope| {
            scope.spawn(move || stdin.zip(input).map(|(mut stdin, input)| stdin.write_all(input.as_bytes())));
            child.wait_with_output()
        });
        let output = output.map_err(|e| Stop::Failed(format!("{name}: {e}")))?;
        if !self.cleaning && interrupted() {
            return Err(Stop::Interrupted);
        }
        let stdout = String::from_utf8_lossy(&output.stdout).into_owned();
        let stderr = String::from_utf8_lossy(&output.stderr);
        let lines: Vec<&str> = stdout.lines().collect();
        lines[lines.len().saturating_sub(40)..].iter().for_each(|line| log::debug(format!("  | {line}")));
        let why = if output.status.success() {
            String::new()
        } else {
            let code = output.status.code().unwrap_or_else(|| -output.status.signal().unwrap_or(1));
            let tail: Vec<&str> = if stderr.is_empty() { stdout.as_str() } else { &stderr }.trim().lines().collect();
            format!("{name} failed ({code}): {}", tail[tail.len().saturating_sub(8)..].join(" / "))
        };
        Ok((Done { ok: output.status.success(), stdout }, why))
    }

    pub fn write(&mut self, path: &Path, content: &str, mode: u32) -> Result {
        log::info(format!("write {} ({} bytes)", path.display(), content.chars().count()));
        self.history.push(vec!["write".into(), text(path)]);
        if self.dry_run {
            return Ok(());
        }
        let save = || {
            let (Some(dir), Some(name)) = (path.parent(), path.file_name()) else { return Err(std::io::ErrorKind::InvalidInput.into()) };
            fs::create_dir_all(dir)?;
            let new = dir.join(format!(".{}.dmon-tmp", name.to_string_lossy()));
            let _ = fs::remove_file(&new);
            let mut file = OpenOptions::new().write(true).create_new(true).mode(0o600).open(&new)?;
            file.write_all(content.as_bytes())?;
            file.set_permissions(Permissions::from_mode(mode))?;
            fs::rename(&new, path)
        };
        save().map_err(|e| Stop::Failed(format!("{}: {e}", path.display())))
    }
}

/// A file of the target; empty when it cannot be read.
fn read(path: &Path) -> String {
    fs::read(path).map(|d| String::from_utf8_lossy(&d).into_owned()).unwrap_or_default()
}

/// True only when booted from the Dmon ISO (archiso mounts and our marker).
pub fn in_live_environment() -> bool {
    Path::new("/run/archiso/bootmnt").is_dir() && Path::new("/etc/dmon/live").is_file()
}

fn is_root() -> bool {
    // SAFETY: always succeeds and touches no memory
    unsafe { libc::geteuid() == 0 }
}

fn is_mounted(path: &Path) -> bool {
    let device = |p: &Path| fs::symlink_metadata(p).map(|m| (m.dev(), m.ino())).ok();
    let (Some(own), Some(above)) = (device(path), device(&path.join(".."))) else { return false };
    own.0 != above.0 || own.1 == above.1
}

fn partition_path(disk: &str, number: i64) -> String {
    format!("{disk}{}{number}", if disk.ends_with(|c: char| c.is_ascii_digit()) { "p" } else { "" })
}

/// The packages of a plan on this machine.
pub fn select_packages(plan: &InstallPlan, hw: &Hardware) -> std::result::Result<Vec<String>, String> {
    packages::select(&Wanted {
        kernel: &plan.kernel,
        profile: &plan.profile,
        gpu_driver: &plan.gpu_driver,
        extra: &plan.extra_packages,
        os_prober: plan.os_prober,
        btrfs: plan.filesystem == "btrfs" || plan.manual.iter().any(|m| m.fstype == "btrfs"),
        encrypt: plan.encrypt || plan.manual.iter().any(|m| m.encrypt),
        zram: plan.swap == "zram",
        cpu_vendor: &hw.cpu_vendor,
        gpu_vendors: &hw.gpu_vendors(),
        uefi: hw.uefi(),
        bluetooth: hw.bluetooth,
    })
}

pub type Progress = Box<dyn FnMut(usize, usize, &str)>;
type Task = (&'static str, fn(&mut Executor) -> Result);

pub struct Executor {
    pub runner: Runner,
    plan: InstallPlan,
    sp: StoragePlan,
    secrets: Secrets,
    hw: Hardware,
    target: PathBuf,
    log_dir: PathBuf,
    /// for each step of the storage plan: its partition, then where its filesystem is
    partitions: Vec<String>,
    devices: Vec<String>,
    luks: Vec<Luks>,
    packages: Vec<String>,
    pacman_conf: String,
    mounted: bool,
    swaps: Vec<String>,
}

impl Executor {
    pub fn new(plan: InstallPlan, sp: StoragePlan, secrets: Secrets, hw: Hardware, runner: Runner, log_dir: PathBuf) -> Result<Executor> {
        if !sp.ok() {
            return fail(format!("refusing to run an invalid storage plan: {}", sp.errors.join("; ")));
        }
        let target = std::env::var_os("DMON_TARGET").unwrap_or("/mnt/dmon".into()).into();
        Ok(Executor {
            runner, plan, sp, secrets, hw, target, log_dir, partitions: Vec::new(), devices: Vec::new(), luks: Vec::new(),
            packages: Vec::new(), pacman_conf: String::new(), mounted: false, swaps: Vec::new(),
        })
    }

    const TASKS: [Task; 16] = [
        ("Checking the target disk", Executor::preflight),
        ("Checking package availability", Executor::check_packages),
        ("Backing up the partition table", Executor::backup_table),
        ("Partitioning", Executor::partition),
        ("Setting up encryption", Executor::encrypt),
        ("Creating filesystems", Executor::make_filesystems),
        ("Mounting the target", Executor::mount),
        ("Installing packages", Executor::install_packages),
        ("Writing fstab", Executor::fstab),
        ("Configuring the system", Executor::configure),
        ("Creating the user account", Executor::users),
        ("Configuring package updates", Executor::package_updates),
        ("Building the boot image", Executor::boot_image),
        ("Installing the bootloader", Executor::bootloader),
        ("Preparing and checking the installed system", Executor::check_target),
        ("Finishing", Executor::finish),
    ];

    /// Do everything. Whatever happens, what was mounted is unmounted again.
    pub fn run(&mut self, progress: Progress) -> Result {
        self.perform(&Executor::TASKS, progress)
    }

    fn perform(&mut self, tasks: &[Task], mut progress: Progress) -> Result {
        let mut result = Ok(());
        for (i, (title, task)) in tasks.iter().enumerate() {
            progress(i + 1, tasks.len(), title);
            log::info(format!("== [{}/{}] {title}", i + 1, tasks.len()));
            result = task(self);
            if result.is_err() {
                break;
            }
        }
        self.unmount();
        result
    }

    fn file(&self, path: &str) -> PathBuf {
        self.target.join(path.trim_start_matches('/'))
    }

    fn chroot(&mut self, command: &[&str], input: Option<&str>) -> Result<String> {
        let target = text(&self.target);
        self.runner.run(&[&["arch-chroot", target.as_str()], command].concat(), input)
    }

    /// Run a command in the target whose failure is allowed.
    fn try_chroot(&mut self, command: &[&str]) -> Result {
        let target = text(&self.target);
        self.runner.try_run(&[&["arch-chroot", target.as_str()], command].concat(), None).map(drop)
    }

    fn write(&mut self, path: &str, content: &str) -> Result {
        self.runner.write(&self.file(path), content, 0o644)
    }

    // ---- the disk

    fn preflight(&mut self) -> Result {
        let real = !self.runner.dry_run;
        if real && !self.sp.disk.is_image && !in_live_environment() {
            // an installed system (such as the developer's laptop) can only ever
            // install into disk image files
            return fail("real disks can only be installed to from the Dmon live environment; on an installed system use a disk image \
                         (--image) or --dry-run");
        }
        if real && !is_root() {
            return fail("the installer must run as root");
        }
        let path = std::env::var_os("PATH").unwrap_or_default();
        let found = |tool: &&str| std::env::split_paths(&path).any(|dir| dir.join(tool).is_file());
        let tools = ["sfdisk", "pacstrap", "arch-chroot", "genfstab", "mkfs.ext4", "mkfs.fat", "lsblk"];
        if let Some(tool) = tools.iter().find(|t| real && !found(t)) {
            return fail(format!("missing tool: {tool}"));
        }
        self.verify_disk()?;
        if real && is_mounted(&self.target) {
            return fail(format!("{} is already mounted; unmount it first", self.target.display()));
        }
        self.check_identity()?;
        if self.plan.root_password && self.secrets.root.is_empty() {
            return fail("a root password was selected but not supplied");
        }
        if self.sp.steps.iter().any(|s| s.encrypt && s.action != Action::Keep) && self.secrets.luks.is_empty() {
            return fail("an encryption passphrase is required");
        }
        if self.secrets.values().any(|s| s.contains(['\r', '\n', '\0'])) {
            return fail("passwords and passphrases must be text without line breaks or NUL bytes");
        }
        self.packages = select_packages(&self.plan, &self.hw)?;
        Ok(())
    }

    fn check_identity(&self) -> Result {
        let errors = conf::validate_identity(&self.plan);
        if !errors.is_empty() {
            return fail(errors.join("; "));
        }
        if self.secrets.user.is_empty() {
            return fail("a user password is required");
        }
        if !self.plan.root_password && !self.plan.user.admin {
            return fail("with the root account locked, the user must be an administrator");
        }
        Ok(())
    }

    fn current_disk(&self) -> Option<Disk> {
        let path = &self.sp.disk.path;
        if self.sp.disk.is_image { hardware::read_image(path).ok() } else { hardware::list_disks().into_iter().find(|d| d.path == *path) }
    }

    /// Read the disk again and compare it with what the user reviewed.
    fn verify_disk(&mut self) -> Result {
        if self.runner.dry_run {
            return Ok(());
        }
        let planned = &self.sp.disk;
        let path = &planned.path;
        let Some(current) = self.current_disk() else { return fail(format!("{path} has disappeared")) };
        if current.identity() != self.plan.disk_identity {
            return fail(format!("{path} is not the disk that was reviewed (identity changed)"));
        }
        if current.live_medium {
            return fail(format!("{path} holds the live system"));
        }
        if !current.mounted().is_empty() {
            return fail(format!("{path} has mounted filesystems: {}", current.mounted().join(", ")));
        }
        let table = |d: &Disk| (d.ptuuid.clone(), d.partitions.iter().map(|p| (p.number, p.start, p.size)).collect::<Vec<_>>());
        if table(&current) != table(planned) {
            return fail(format!("the partition table of {path} changed since it was reviewed"));
        }
        Ok(())
    }

    fn backup_table(&mut self) -> Result {
        if self.sp.disk.pttype.is_empty() {
            log::info("no partition table to back up");
            return Ok(());
        }
        let disk = self.sp.disk.path.clone();
        let name = Path::new(&disk).file_name().unwrap_or_default().to_string_lossy().into_owned();
        let out = self.log_dir.join(format!("ptable-{name}-{}.sfdisk", chrono::Local::now().format("%Y%m%d-%H%M%S")));
        let dump = self.runner.run(&["sfdisk", "--dump", &disk], None)?;
        self.runner.write(&out, &dump, 0o600)?;
        let out = out.display();
        log::info(format!("partition table backup: {out} (restore: sfdisk {disk} < {out}). This is NOT a backup of files."));
        Ok(())
    }

    fn partition(&mut self) -> Result {
        self.verify_disk()?;
        let (disk, is_image) = (self.sp.disk.path.clone(), self.sp.disk.is_image);
        if self.sp.creates().next().is_none() {
            log::info("no new partitions");
        } else {
            let mut command = vec!["sfdisk", "--lock", "--wipe-partitions", "always"];
            command.extend(if self.sp.new_table { &["--wipe", "always"][..] } else { &["--append"] });
            if is_image {
                command.push("--no-reread");
            }
            command.push(&disk);
            self.runner.run(&command, Some(&self.sp.sfdisk_script()))?;
            if !is_image {
                self.runner.try_run(&["partx", "-u", &disk], None)?;
                self.runner.try_run(&["udevadm", "settle", "--timeout=30"], None)?;
            }
            self.verify_new_partitions()?;
        }
        let paths = self.sp.steps.iter().map(|s| if s.action == Action::Create { partition_path(&disk, s.number) } else { s.path.clone() });
        self.partitions = paths.collect();
        self.devices = self.partitions.clone();
        if self.runner.dry_run || is_image {
            return Ok(());
        }
        for (step, path) in self.sp.steps.iter().zip(&self.partitions).filter(|(s, _)| used(s)) {
            for wait in 0.. {
                if Path::new(path).exists() {
                    break;
                }
                if interrupted() {
                    return Err(Stop::Interrupted);
                }
                if wait == 20 {
                    return fail(format!("{path} ({}) did not appear after partitioning", step.role));
                }
                std::thread::sleep(std::time::Duration::from_millis(250));
            }
        }
        Ok(())
    }

    /// Nothing may be formatted unless the table is exactly the reviewed one.
    fn verify_new_partitions(&self) -> Result {
        if self.runner.dry_run {
            return Ok(());
        }
        let Some(current) = self.current_disk() else { return fail(format!("{} has disappeared", self.sp.disk.path)) };
        let mut found: Vec<_> = current.partitions.iter().map(|p| (p.number, p.start, p.size)).collect();
        let mut planned: Vec<_> = self.sp.steps.iter().map(|s| (s.number, s.start, s.size)).collect();
        found.sort();
        planned.sort();
        if found == planned { Ok(()) } else { fail(format!("{} was not partitioned as planned; nothing was formatted", self.sp.disk.path)) }
    }

    fn encrypt(&mut self) -> Result {
        for i in 0..self.sp.steps.len() {
            let step = &self.sp.steps[i];
            if !step.encrypt || step.action == Action::Keep {
                continue;
            }
            let name = format!("crypt{}", step.role);
            let device = self.partitions[i].clone();
            let secret = self.secrets.luks.clone();
            self.runner.run(&["cryptsetup", "luksFormat", "--type", "luks2", "--batch-mode", "--key-file=-", &device], Some(&secret))?;
            let uuid = self.uuid(&device)?;
            self.runner.run(&["cryptsetup", "open", "--key-file=-", &device, &name], Some(&secret))?;
            self.devices[i] = format!("/dev/mapper/{name}");
            self.luks.push(Luks { uuid, name });
        }
        if self.luks.is_empty() {
            log::info("no encryption");
        }
        Ok(())
    }

    fn uuid(&mut self, device: &str) -> Result<String> {
        if self.runner.dry_run {
            let name = Path::new(device).file_name().unwrap_or_default().to_string_lossy();
            return Ok(format!("<uuid-of-{name}>"));
        }
        let uuid = self.runner.run(&["blkid", "-s", "UUID", "-o", "value", device], None)?.trim().to_string();
        if uuid.is_empty() { fail(format!("could not read UUID of {device}")) } else { Ok(uuid) }
    }

    fn make_filesystems(&mut self) -> Result {
        for (step, device) in self.sp.steps.iter().zip(&self.devices).filter(|(s, _)| s.action != Action::Keep) {
            let label = format!("dmon-{}", step.role);
            let command: &[&str] = match step.fstype.as_str() {
                "vfat" => &["mkfs.fat", "-F", "32", "-n", "DMON-EFI", device],
                "ext4" => &["mkfs.ext4", "-F", "-L", &label, device],
                "btrfs" => &["mkfs.btrfs", "-f", "-L", &label, device],
                "swap" => &["mkswap", "-L", "dmon-swap", device],
                _ => continue,
            };
            self.runner.run(command, None)?;
        }
        Ok(())
    }

    fn mount(&mut self) -> Result {
        let target = text(&self.target);
        let Some(root) = self.sp.steps.iter().position(|s| s.role == "root") else { return fail("the plan has no root partition") };
        let device = self.devices[root].clone();
        self.runner.run(&["mkdir", "-p", &target], None)?;
        if self.sp.steps[root].fstype == "btrfs" && !self.sp.subvolumes.is_empty() {
            let subvolumes = self.sp.subvolumes.clone();
            self.runner.run(&["mount", &device, &target], None)?;
            self.mounted = true;
            for (name, _) in &subvolumes {
                self.runner.run(&["btrfs", "subvolume", "create", &format!("{target}/{name}")], None)?;
            }
            self.runner.run(&["umount", &target], None)?;
            self.mounted = false;
            let compress = &self.plan.btrfs_compress;
            let options = if compress.is_empty() { "noatime".to_string() } else { format!("noatime,compress={compress}") };
            self.runner.run(&["mount", "-o", &format!("subvol=@,{options}"), &device, &target], None)?;
            self.mounted = true;
            for (name, at) in subvolumes.iter().filter(|s| s.0 != "@") {
                let place = format!("{target}{at}");
                let options = if *name == "@swap" { "noatime" } else { &options };
                self.runner.run(&["mkdir", "-p", &place], None)?;
                self.runner.run(&["mount", "-o", &format!("subvol={name},{options}"), &device, &place], None)?;
            }
        } else {
            self.runner.run(&["mount", &device, &target], None)?;
            self.mounted = true;
        }
        // parents before children: /boot before /boot/efi
        let steps = self.sp.steps.iter().zip(&self.devices);
        let mut others: Vec<_> = steps.clone().filter(|(s, _)| s.role != "root" && s.mountpoint.starts_with('/')).collect();
        others.sort_by_key(|(s, _)| s.mountpoint.matches('/').count());
        for (step, device) in others {
            let place = format!("{target}{}", step.mountpoint);
            self.runner.run(&["mkdir", "-p", &place], None)?;
            let options: &[&str] = if step.fstype == "vfat" { &["-o", "umask=0077"] } else { &[] };
            self.runner.run(&[&["mount"], options, &[device, &place]].concat(), None)?;
        }
        for (_, device) in steps.filter(|(s, _)| s.mountpoint == "swap") {
            if self.runner.try_run(&["swapon", device], None)?.ok {
                self.swaps.push(device.clone());
            }
        }
        Ok(())
    }

    // ---- the system

    fn check_packages(&mut self) -> Result {
        let offline = match self.plan.install_source.as_str() {
            "auto" => Path::new(OFFLINE_REPO).is_dir(),
            source => source == "offline",
        };
        let config = if offline { OFFLINE_CONF } else { ONLINE_CONF };
        if !self.runner.dry_run {
            if !Path::new(config).is_file() {
                return fail(format!("installer pacman config {config} is missing (is this the Dmon live ISO?)"));
            }
            if !offline && !hardware::internet_ok() {
                return fail("no internet connection, and this ISO has no offline package repository");
            }
        }
        log::info(format!("package source: {} ({config})", if offline { "offline" } else { "online" }));
        self.pacman_conf = config.into();
        if self.runner.dry_run {
            return Ok(());
        }
        // An empty database, so that a package installed on the live image cannot
        // hide a missing target dependency.
        let db = tempfile::Builder::new().prefix("dmon-package-check-").tempdir();
        let db = db.map_err(|e| Stop::Failed(format!("cannot create a temporary folder: {e}")))?;
        let db_path = text(db.path());
        let pacman = ["pacman", "--config", config, "--dbpath", &db_path];
        self.runner.run(&[&pacman[..], &["-Sy", "--noconfirm"]].concat(), None)?;
        let wanted: Vec<&str> = self.packages.iter().map(String::as_str).collect();
        self.runner.run(&[&pacman[..], &["-Sp", "--print-format", "%n"], &wanted].concat(), None).map(drop)
    }

    fn install_packages(&mut self) -> Result {
        let wanted: Vec<&str> = self.packages.iter().map(String::as_str).collect();
        // -G: do not copy the live keyring (it holds the live system's local key)
        self.runner.run(&[&["pacstrap", "-C", &self.pacman_conf, "-G", &text(&self.target)], &wanted[..]].concat(), None).map(drop)
    }

    fn fstab(&mut self) -> Result {
        let mut entries = self.runner.run(&["genfstab", "-U", &text(&self.target)], None)?;
        if self.plan.swap == "file" {
            let path = if self.plan.filesystem == "btrfs" { "/swap/swapfile" } else { "/swapfile" };
            entries += &format!("\n{path}\tnone\tswap\tdefaults\t0 0\n");
        }
        let before = read(&self.file("etc/fstab"));
        self.write("etc/fstab", &format!("{before}\n# Written by the Dmon installer (UUID-based)\n{entries}"))
    }

    fn configure(&mut self) -> Result {
        self.check_identity()?;
        let p = self.plan.clone();
        self.runner.run(&["ln", "-sf", &format!("/usr/share/zoneinfo/{}", p.timezone), &text(&self.file("etc/localtime"))], None)?;
        self.try_chroot(&["hwclock", "--systohc"])?;
        let mut locales = vec![p.language.as_str(), "en_US.UTF-8"];
        locales.sort();
        locales.dedup();
        self.write("etc/locale.gen", &conf::locale_gen(&read(&self.file("etc/locale.gen")), &locales))?;
        self.chroot(&["locale-gen"], None)?;
        self.write("etc/locale.conf", &format!("LANG={}\n", p.language))?;
        self.write("etc/vconsole.conf", &format!("KEYMAP={}\n", p.keyboard))?;
        self.write("etc/X11/xorg.conf.d/00-keyboard.conf", &conf::xorg_keyboard(&p.xkb_layout))?;
        self.write("etc/dmon/sway.d/20-keyboard.conf", &conf::sway_keyboard(&p.xkb_layout))?;
        self.write("etc/hostname", &format!("{}\n", p.hostname))?;
        self.write("etc/hosts", &conf::hosts(&p.hostname))?;
        self.write("etc/sddm.conf.d/10-dmon.conf", conf::SDDM_CONF)?;
        self.write("etc/plymouth/plymouthd.conf", conf::PLYMOUTH_CONF)?;
        if p.swap == "zram" {
            self.write("etc/systemd/zram-generator.conf", conf::ZRAM_CONF)?;
        } else if p.swap == "file" && p.filesystem == "btrfs" {
            self.chroot(&["btrfs", "filesystem", "mkswapfile", "--size", &format!("{}g", p.swap_file_gib), "/swap/swapfile"], None)?;
        } else if p.swap == "file" {
            self.chroot(&["mkswap", "--file", "/swapfile", "--size", &format!("{}G", p.swap_file_gib)], None)?;
        }
        let mut services = vec!["NetworkManager.service", "sddm.service", "systemd-timesyncd.service", "power-profiles-daemon.service"];
        // bluetooth.service waits for an adapter by itself, so one plugged in later works too
        for optional in ["bluetooth.service", "graphite-powerd.service"] {
            if self.file(&format!("usr/lib/systemd/system/{optional}")).is_file() {
                services.push(optional);
            }
        }
        if !self.sp.disk.rotational {
            services.push("fstrim.timer");
        }
        self.chroot(&[&["systemctl", "enable"], &services[..]].concat(), None)?;
        self.try_chroot(&["systemctl", "--global", "enable", "pipewire.socket", "pipewire-pulse.socket", "wireplumber.service"])
    }

    fn users(&mut self) -> Result {
        self.check_identity()?;
        let user = self.plan.user.clone();
        let mut add = vec!["useradd", "-m", "-s", "/bin/bash"];
        if user.admin {
            add.extend(["-G", "wheel"]);
        }
        if !user.full_name.is_empty() {
            add.extend(["-c", &user.full_name]);
        }
        add.push(&user.username);
        self.chroot(&add, None)?;
        let (own, root) = (self.secrets.user.clone(), self.secrets.root.clone());
        self.chroot(&["chpasswd"], Some(&format!("{}:{own}\n", user.username)))?;
        if self.plan.root_password && !root.is_empty() {
            self.chroot(&["chpasswd"], Some(&format!("root:{root}\n")))?;
        } else {
            self.chroot(&["passwd", "-l", "root"], None)?;
        }
        if user.admin {
            self.runner.write(&self.file("etc/sudoers.d/10-dmon-wheel"), conf::SUDOERS_WHEEL, 0o440)?;
            self.chroot(&["visudo", "-cf", "/etc/sudoers.d/10-dmon-wheel"], None)?;
        }
        Ok(())
    }

    fn package_updates(&mut self) -> Result {
        let mut config = read(&self.file("etc/pacman.conf"));
        if packages::needs_multilib(&self.packages) {
            config = conf::pacman_enable_multilib(&config);
        }
        if self.runner.dry_run || conf::mirrorlist_has_server(&read(&self.file("etc/pacman.d/dmon-mirrorlist"))) {
            config = conf::pacman_dmon_section(&config);
        } else {
            log::warning("no Dmon repository server is configured; the [dmon] repository is not enabled. Arch packages update normally; see \
                          /usr/share/doc/dmon/repository.md");
        }
        self.write("etc/pacman.conf", &config)?;
        if self.pacman_conf == OFFLINE_CONF {
            self.package_lists(&Path::new(OFFLINE_REPO).join("arch-lists"))?;
        }
        self.chroot(&["pacman-key", "--init"], None)?;
        self.chroot(&["pacman-key", "--populate", "archlinux", "dmon"], None).map(drop)
    }

    /// An offline install knows only the ISO's own packages. Without Arch's lists
    /// neither pacman nor the Archon store could show anything until an update.
    fn package_lists(&mut self, from: &Path) -> Result {
        let sync = self.file("var/lib/pacman/sync");
        for name in ["core.db", "extra.db"] {
            let list = from.join(name);
            if self.runner.dry_run || list.is_file() {
                self.runner.run(&["install", "-Dpm644", &text(&list), &text(&sync.join(name))], None)?;
            } else {
                log::warning(format!("{} is missing; the new system needs an update before it can install packages", list.display()));
            }
        }
        // the ISO's repository does not exist on the new system
        let own = ["dmon-offline.db", "dmon-offline.db.sig"].map(|name| text(&sync.join(name)));
        self.runner.run(&["rm", "-f", &own[0], &own[1]], None).map(drop)
    }

    fn boot_image(&mut self) -> Result {
        self.write("etc/mkinitcpio.conf.d/10-dmon.conf", &conf::mkinitcpio_dropin(!self.luks.is_empty(), self.sp.removable))?;
        self.chroot(&["mkinitcpio", "-P"], None).map(drop)
    }

    fn bootloader(&mut self) -> Result {
        let nvidia = self.packages.iter().any(|p| p.starts_with("nvidia-open"));
        let cmdline = conf::kernel_cmdline(&self.luks, self.plan.filesystem == "btrfs", nvidia, &self.plan.kernel_console)?;
        // GRUB reads its theme from /boot, which stays readable even with an encrypted root
        let themes = text(&self.file("boot/grub/themes"));
        self.runner.run(&["mkdir", "-p", &themes], None)?;
        let source = text(&self.file("usr/share/grub/themes/dmon-genesis"));
        self.runner.run(&["cp", "-r", "--", &source, &themes], None)?;
        let settings = conf::grub_settings(&cmdline, self.plan.os_prober, "/boot/grub/themes/dmon-genesis/theme.txt");
        self.write("etc/default/grub", &conf::edit_default_grub(&read(&self.file("etc/default/grub")), &settings))?;
        if self.sp.uefi_install {
            let platform = if self.hw.efi_bits == 32 { "--target=i386-efi" } else { "--target=x86_64-efi" };
            let esp = format!("--efi-directory={}", self.sp.esp_mount);
            let place: &[&str] = if self.sp.removable { &["--removable", "--no-nvram"] } else { &["--bootloader-id=Dmon"] };
            self.chroot(&[&["grub-install", platform, &esp], place].concat(), None)?;
        }
        if self.sp.bios_install {
            let disk = self.sp.disk.path.clone();
            self.chroot(&["grub-install", "--target=i386-pc", &disk], None)?;
        }
        self.chroot(&["grub-mkconfig", "-o", "/boot/grub/grub.cfg"], None).map(drop)
    }

    fn check_target(&mut self) -> Result {
        if self.runner.dry_run {
            return Ok(());
        }
        // Package hooks can fill in this file during pacstrap. An empty file lets
        // systemd assign a new identity while preserving installed presets.
        self.runner.write(&self.file("etc/machine-id"), "", 0o444)?;
        let problems = validate::check(&self.target, &self.plan, &self.sp, &self.luks);
        problems.iter().for_each(|p| log::error(format!("target check: {p}")));
        if problems.is_empty() { Ok(()) } else { fail(format!("the installed system failed validation: {}", problems.join("; "))) }
    }

    /// Leave the plan and the logs on the installed system.
    fn finish(&mut self) -> Result {
        let logs = self.file("var/log/dmon-installer");
        self.runner.run(&["mkdir", "-p", &text(&logs)], None)?;
        self.runner.write(&logs.join("plan.json"), &self.plan.to_json(), 0o600)?;
        let mut files: Vec<PathBuf> = fs::read_dir(&self.log_dir).into_iter().flatten().flatten().map(|e| e.path()).collect();
        files.sort();
        for file in files.iter().filter(|f| f.is_file()) {
            let copy = logs.join(file.file_name().unwrap_or_default());
            self.runner.run(&["install", "-m600", &text(file), &text(&copy)], None)?;
        }
        Ok(())
    }

    /// Release only what this installer opened, as far as that works.
    fn unmount(&mut self) {
        self.runner.cleaning = true;
        while let Some(device) = self.swaps.pop() {
            let _ = self.runner.try_run(&["swapoff", &device], None);
        }
        if std::mem::take(&mut self.mounted) {
            let _ = self.runner.try_run(&["umount", "-R", &text(&self.target)], None);
        }
        while let Some(luks) = self.luks.pop() {
            let _ = self.runner.try_run(&["cryptsetup", "close", &luks.name], None);
        }
        self.runner.cleaning = false;
    }
}

/// Whether a step needs its partition during the installation.
fn used(step: &crate::storage::Step) -> bool {
    step.action != Action::Keep || !step.mountpoint.is_empty()
}

#[cfg(test)]
mod tests;
