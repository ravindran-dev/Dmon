//! The guided installation.
//!
//! Every setting is a menu entry, so the user can go back and change anything
//! until they choose Install. Install shows the complete review (packages,
//! before/after partition map, bootloader and EFI changes) and needs explicit
//! confirmation; wiping a disk needs its name typed out. Plain line input keeps
//! it working on any terminal, including a serial console.
use crate::executor::{Executor, Runner, select_packages};
use crate::hardware::{self, Hardware};
use crate::menu;
use crate::model::{ALIGN, Disk, GIB, InstallPlan, ManualAssignment, Secrets, human, parse_size, quoted};
use crate::packages::{Choice, GPU_DRIVERS, KERNELS, OPTIONAL, PROFILES};
use crate::storage::{StoragePlan, plan_storage};
use crate::targetconf;
use crate::term::{Result, Stop, ask, bold, dim, lime, number, off, password, red, yes};
use crate::{VERSION, log};
use std::io::Write;
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

const LANGUAGES: [&str; 12] = ["en_US.UTF-8", "en_GB.UTF-8", "en_IN.UTF-8", "de_DE.UTF-8", "fr_FR.UTF-8", "es_ES.UTF-8", "pt_BR.UTF-8",
                               "it_IT.UTF-8", "ta_IN.UTF-8", "hi_IN.UTF-8", "ja_JP.UTF-8", "zh_CN.UTF-8"];
/// console keymap and desktop layout
const KEYMAPS: [(&str, &str); 9] = [("us", "us"), ("uk", "gb"), ("de", "de"), ("fr", "fr"), ("es", "es"), ("it", "it"), ("br-abnt2", "br"),
                                    ("jp106", "jp"), ("dvorak", "us(dvorak)")];
const STORAGE_HELP: &str = "free      install into existing unallocated space; every partition is kept\n\
                            portable  install onto an external SSD/USB disk with its own bootloader\n\
                            clean     erase one whole disk and install Dmon on it\n\
                            manual    choose partitions, mount points and formatting yourself";

fn help(text: &str) {
    println!("{}{text}{}", dim(), off());
}

fn problem(text: &str) {
    println!("{}{text}{}", red(), off());
}

/// Keep a message on screen until it is read; the menu clears the screen.
fn pause() -> Result {
    if menu::interactive() { ask("press Enter to continue", "").map(drop) } else { Ok(()) }
}

fn choose(question: &str, options: &[(&str, &str)], current: &str) -> Result<String> {
    println!("\n{}{question}{}", bold(), off());
    let start = options.iter().position(|o| o.0 == current).unwrap_or(0);
    if menu::interactive() {
        let labels: Vec<&str> = options.iter().map(|o| if o.0.is_empty() { "(off)" } else { o.0 }).collect();
        let values: Vec<menu::Shown> = options.iter().map(|o| (o.1, dim())).collect();
        return Ok(options[menu::select(&labels, &values, start)?].0.into());
    }
    for (i, (name, what)) in options.iter().enumerate() {
        let mark = if *name == current { format!("{}*{}", lime(), off()) } else { " ".into() };
        println!(" {mark} {:>2}) {name:<14} {}{what}{}", i + 1, dim(), off());
    }
    loop {
        match number(&ask("number", &(start + 1).to_string())?, options.len()) {
            Some(n) => return Ok(options[n].0.into()),
            None => problem(&format!("enter 1-{}", options.len())),
        }
    }
}

/// A whole number of GiB.
fn ask_gib(question: &str, current: i64) -> Result<i64> {
    loop {
        match ask(question, &current.to_string())?.parse::<u32>() {
            Ok(size) => return Ok(size.into()),
            Err(_) => problem("enter a number"),
        }
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Entry {
    Language,
    Keyboard,
    Internet,
    Mirrors,
    Timezone,
    Disk,
    StorageMode,
    Filesystem,
    Encryption,
    Swap,
    Hostname,
    User,
    Passwords,
    Administrator,
    Kernel,
    Graphics,
    Profile,
    Software,
    Bootloader,
    Review,
    Save,
    Quit,
}

pub struct Wizard {
    hw: Hardware,
    plan: InstallPlan,
    images: Vec<String>,
    dry_run: bool,
    secrets: Secrets,
    online: Option<bool>,
    log_dir: PathBuf,
}

impl Wizard {
    pub fn new(hw: Hardware, images: Vec<String>, dry_run: bool, log_dir: PathBuf) -> Wizard {
        let plan = InstallPlan { firmware: hw.firmware.clone(), ..Default::default() };
        Wizard { hw, plan, images, dry_run, secrets: Secrets::default(), online: None, log_dir }
    }

    fn disks(&self) -> Vec<Disk> {
        let real = self.hw.disks.iter().filter(|d| !d.live_medium).cloned();
        real.chain(self.images.iter().filter_map(|p| hardware::read_image(p).ok())).collect()
    }

    fn disk(&self) -> Option<Disk> {
        self.disks().into_iter().find(|d| d.path == self.plan.disk)
    }

    pub fn welcome(&self) {
        println!("\n{}{}  Dmon Linux installer {VERSION}{}   {}Own your space.{}", lime(), bold(), off(), dim(), off());
        println!("  {}Based on Arch Linux. Nothing is written to any disk until you confirm the review.{}\n", dim(), off());
    }

    /// What was detected, and what may not work on this machine.
    pub fn requirements(&self) {
        let hw = &self.hw;
        let when = |on: bool, text: &str| if on { text.to_string() } else { String::new() };
        println!("{}System{}", bold(), off());
        println!("  firmware   {}{}{}", hw.firmware.to_uppercase(), when(hw.efi_bits != 0, &format!(" ({}-bit)", hw.efi_bits)),
                 when(hw.secure_boot == Some(true), "  Secure Boot ON"));
        println!("  cpu        {}", if hw.cpu_model.is_empty() { &hw.cpu_vendor } else { &hw.cpu_model });
        println!("  memory     {}", human(hw.memory));
        let gpus: Vec<String> = hw.gpus.iter().map(|g| format!("{} {}", g.vendor, g.id)).collect();
        println!("  graphics   {}", if gpus.is_empty() { "none found".into() } else { gpus.join(", ") });
        let machine = if hw.virtual_machine.is_empty() { "bare metal".into() } else { format!("virtual machine: {}", hw.virtual_machine) };
        println!("  {machine}{}{}{}", when(hw.battery, "  battery"), when(hw.wireless, "  wifi"), when(hw.bluetooth, "  bluetooth"));
        for (applies, note) in [
            (hw.memory != 0 && hw.memory < 2 * GIB, "less than 2 GiB of RAM: the desktop will be slow"),
            (hw.secure_boot == Some(true), "Secure Boot is enabled; Dmon is not signed for Secure Boot. Disable it in firmware settings, or \
                                            the installed system will not start"),
            (!hw.uefi(), "legacy BIOS: the free storage mode is not available"),
            (hw.gpu_vendors().iter().any(|v| v == "nvidia"), "NVIDIA GPU: Mesa (nouveau) is the default; NVIDIA's driver is best-effort on SwayFX"),
        ] {
            if applies {
                println!("  {}!{} {note}", red(), off());
            }
        }
    }

    fn entries(&mut self) -> Vec<(Entry, &'static str, String)> {
        let online = *self.online.get_or_insert_with(hardware::internet_ok);
        let disk = self.disk().map_or("not chosen".into(), |d| d.title());
        let p = &self.plan;
        let or = |text: &str, other: &str| if text.is_empty() { other.to_string() } else { text.to_string() };
        let filesystem = if p.filesystem == "btrfs" { format!("btrfs (compress {})", p.btrfs_compress) } else { p.filesystem.clone() };
        vec![
            (Entry::Language, "Language", p.language.clone()),
            (Entry::Keyboard, "Keyboard", format!("{} (desktop: {})", p.keyboard, p.xkb_layout)),
            (Entry::Internet, "Internet", if online { "connected" } else { "offline" }.into()),
            (Entry::Mirrors, "Mirrors region", or(&p.mirror_region, "automatic")),
            (Entry::Timezone, "Timezone", p.timezone.clone()),
            (Entry::Disk, "Disk", disk),
            (Entry::StorageMode, "Storage mode", p.storage_mode.clone()),
            (Entry::Filesystem, "Filesystem", filesystem),
            (Entry::Encryption, "Encryption", if p.encrypt { "LUKS2" } else { "off" }.into()),
            (Entry::Swap, "Swap", if p.swap == "file" { format!("file {} GiB", p.swap_file_gib) } else { p.swap.clone() }),
            (Entry::Hostname, "Hostname", p.hostname.clone()),
            (Entry::User, "User", or(&p.user.username, "not set")),
            (Entry::Passwords, "Passwords", if self.secrets.user.is_empty() { "not set" } else { "set" }.into()),
            (Entry::Administrator, "Administrator", if p.user.admin { "yes (sudo)" } else { "no" }.into()),
            (Entry::Kernel, "Kernel", p.kernel.clone()),
            (Entry::Graphics, "Graphics driver", p.gpu_driver.clone()),
            (Entry::Profile, "Profile", p.profile.clone()),
            (Entry::Software, "Optional software", or(&p.extra_packages.join(", "), "none")),
            (Entry::Bootloader, "Bootloader", if p.os_prober { "GRUB + other OS detection" } else { "GRUB" }.into()),
            (Entry::Review, "Review and install", String::new()),
            (Entry::Save, "Save plan to a file", String::new()),
            (Entry::Quit, "Quit", String::new()),
        ]
    }

    /// Returns true when the user chose to install and that worked.
    pub fn menu(&mut self) -> Result<bool> {
        let mut last = 0;
        loop {
            let entries = self.entries();
            let Some(chosen) = pick(&entries, last)? else { continue };
            last = chosen;
            menu::clear();
            match entries[chosen].0 {
                Entry::Review => {
                    if self.review()? {
                        return Ok(true);
                    }
                    pause()?;
                }
                Entry::Save => self.save()?,
                Entry::Quit => return Ok(false),
                entry => self.edit(entry)?,
            }
            if menu::interactive() {
                menu::clear();
                self.welcome();
            }
        }
    }

    fn save(&self) -> Result {
        let path = ask("save to", "/root/dmon-plan.json")?;
        let file = std::fs::OpenOptions::new().write(true).create(true).truncate(true).mode(0o600).open(&path);
        match file.and_then(|mut f| f.write_all((self.plan.to_json() + "\n").as_bytes())) {
            Ok(()) => println!("saved (passwords are never saved): {path}"),
            Err(e) => problem(&format!("{path}: {e}")),
        }
        pause()
    }

    fn edit(&mut self, entry: Entry) -> Result {
        let p = &mut self.plan;
        match entry {
            Entry::Language => p.language = choose("Language", &LANGUAGES.map(|l| (l, "")), &p.language)?,
            Entry::Keyboard => {
                p.keyboard = choose("Console keyboard layout", &KEYMAPS.map(|k| (k.0, "")), &p.keyboard)?;
                p.xkb_layout = KEYMAPS.iter().find(|k| k.0 == p.keyboard).map_or(&*p.keyboard, |k| k.1).into();
                // SAFETY: always succeeds and touches no memory
                if !self.dry_run && unsafe { libc::geteuid() } == 0 {
                    let _ = Command::new("loadkeys").arg(&p.keyboard).stdout(Stdio::null()).stderr(Stdio::null()).status();
                }
            }
            Entry::Internet => {
                println!("Connect with:  nmtui  (or the network icon on the live desktop).  Wired networks connect automatically. The Full \
                          ISO can install without internet.");
                pause()?;
                self.online = None;
            }
            Entry::Mirrors => p.mirror_region = ask("country for mirror ranking (empty = automatic)", &p.mirror_region)?,
            Entry::Timezone => {
                let zone = ask("timezone (Region/City)", &p.timezone)?;
                if !zone.starts_with('/') && Path::new("/usr/share/zoneinfo").join(&zone).is_file() {
                    p.timezone = zone;
                } else {
                    problem("unknown timezone");
                    pause()?;
                }
            }
            Entry::Disk => self.pick_disk()?,
            Entry::StorageMode => {
                help(STORAGE_HELP);
                let modes = [("free", "keep everything, use unallocated space"), ("portable", "external SSD / USB disk"),
                             ("clean", "erase one disk"), ("manual", "advanced")];
                p.storage_mode = choose("Storage mode", &modes, &p.storage_mode)?;
                match p.storage_mode.as_str() {
                    "free" => self.pick_region()?,
                    "manual" => self.manual()?,
                    _ => {}
                }
            }
            Entry::Filesystem => {
                help("ext4: simple and proven.  btrfs: compression and snapshots (@, @home, @snapshots, @log, @cache).");
                p.filesystem = choose("Filesystem", &[("ext4", ""), ("btrfs", "")], &p.filesystem)?;
                if p.filesystem == "btrfs" {
                    let levels = [("zstd:3", "balanced"), ("zstd:1", "fastest"), ("", "off")];
                    p.btrfs_compress = choose("Compression", &levels, &p.btrfs_compress)?;
                }
                p.separate_home_gib = ask_gib("separate /home partition size in GiB (0 = inside /)", p.separate_home_gib)?;
            }
            Entry::Encryption => {
                help("LUKS2 full-disk encryption of / (and /home). You type the passphrase at every boot. If you lose it, the data cannot be \
                      recovered.");
                p.encrypt = yes("encrypt the installation", p.encrypt)?;
                if p.encrypt {
                    self.secrets.luks = password("encryption passphrase", 8)?;
                }
            }
            Entry::Swap => {
                help("zram: compressed swap in RAM (recommended).  file: a swap file on disk.  none.");
                p.swap = choose("Swap", &[("zram", ""), ("file", ""), ("none", "")], &p.swap)?;
                if p.swap == "file" {
                    p.swap_file_gib = ask_gib("swap file size in GiB", if p.swap_file_gib > 0 { p.swap_file_gib } else { 4 })?;
                }
            }
            Entry::Hostname => p.hostname = ask("hostname", &p.hostname)?.to_lowercase(),
            Entry::User | Entry::Passwords => {
                if entry == Entry::User {
                    p.user.username = ask("username", &p.user.username)?.to_lowercase();
                    p.user.full_name = ask("full name (optional)", &p.user.full_name)?;
                }
                let name = if p.user.username.is_empty() { "the user" } else { &p.user.username };
                self.secrets.user = password(&format!("password for {name}"), 1)?;
                p.root_password = yes("set a separate root password (otherwise root is locked)", p.root_password)?;
                self.secrets.root = if p.root_password { password("root password", 1)? } else { String::new() };
            }
            Entry::Administrator => p.user.admin = yes("allow this user to administer the system with sudo", p.user.admin)?,
            Entry::Kernel => p.kernel = choose("Kernel", &KERNELS, &p.kernel)?,
            Entry::Graphics => {
                help("Mesa covers Intel, AMD and virtual GPUs. NVIDIA's own driver is offered best-effort only.");
                let found = self.hw.gpu_vendors().join(", ");
                let detected = format!("detected: {} -> Mesa", if found.is_empty() { "none" } else { &found });
                let options: Vec<(&str, &str)> = std::iter::once(("auto", detected.as_str())).chain(GPU_DRIVERS).collect();
                p.gpu_driver = choose("Graphics driver", &options, &p.gpu_driver)?;
            }
            Entry::Profile => p.profile = choose("Desktop profile", &PROFILES, &p.profile)?,
            Entry::Software => pick_software(&mut p.extra_packages, &OPTIONAL)?,
            Entry::Bootloader => {
                println!("GRUB with the Dmon Genesis theme is used. Detecting other systems adds them to the boot menu.");
                p.os_prober = yes("add other operating systems (Windows, other Linux) to the boot menu", p.os_prober)?;
            }
            Entry::Review | Entry::Save | Entry::Quit => {}
        }
        Ok(())
    }

    fn pick_disk(&mut self) -> Result {
        let mut disks = self.disks();
        if disks.is_empty() {
            problem("no installable disks found (the live USB itself is never offered)");
            return pause();
        }
        println!("\n{}Disks{} {}(the live USB is not listed){}", bold(), off(), dim(), off());
        for (i, d) in disks.iter().enumerate() {
            let table = if d.pttype.is_empty() { "no partition table" } else { &d.pttype };
            println!("  {}) {}  {}{table}{}{}", i + 1, d.title(), dim(), if d.external() { "  external" } else { "" }, off());
            for p in &d.partitions {
                let size = if p.size == 0 { "?".into() } else { human(p.size * d.sector_size) };
                println!("       {:<18} {size:>10}  {}{}", p.path, p.describe(), if p.mountpoints.is_empty() { "" } else { "  MOUNTED" });
            }
            for f in &d.free {
                println!("       {:<18} {:>10}", "unallocated", human(f.size * d.sector_size));
            }
            for h in &d.holders {
                println!("       {}! {h}{}", red(), off());
            }
        }
        if let Some(n) = number(&ask("disk number", "")?, disks.len()) {
            let disk = disks.swap_remove(n);
            self.plan.disk_identity = disk.identity();
            if disk.external() && self.plan.storage_mode == "clean" {
                help("tip: for a disk you carry between computers choose the 'portable' mode");
            }
            self.plan.disk = disk.path;
        }
        Ok(())
    }

    /// The chosen disk, or a message that there is none yet.
    fn needs_disk(&self) -> Result<Option<Disk>> {
        let disk = self.disk();
        if disk.is_none() {
            problem("choose a disk first");
            pause()?;
        }
        Ok(disk)
    }

    fn pick_region(&mut self) -> Result {
        let Some(disk) = self.needs_disk()? else { return Ok(()) };
        if disk.free.is_empty() {
            problem(&format!("{} has no unallocated space. Nothing will be changed. Shrink a partition with its own operating system's tools \
                              first.", disk.path));
            return pause();
        }
        let regions = disk.free.iter().map(|f| (f.start.to_string(), format!("{} at sector {}", human(f.size * disk.sector_size), f.start)));
        let regions: Vec<(String, String)> = regions.collect();
        let options: Vec<(&str, &str)> = regions.iter().map(|r| (r.0.as_str(), r.1.as_str())).collect();
        let chosen = choose("Unallocated region", &options, &self.plan.free_region_start.to_string())?;
        self.plan.free_region_start = chosen.parse().unwrap_or(0);
        Ok(())
    }

    fn manual(&mut self) -> Result {
        let Some(disk) = self.needs_disk()? else { return Ok(()) };
        println!("Manual partitioning of {}. Add assignments; empty mount point when done.", disk.path);
        self.plan.manual.clear();
        loop {
            let at = ask("mount point (/, /home, /boot, /boot/efi, swap)", "")?;
            if at.is_empty() {
                break;
            }
            let partition = ask("existing partition path, or 'new'", "new")?;
            let fstype = ask("filesystem (ext4, btrfs, vfat, swap)", if at.contains("efi") { "vfat" } else { "ext4" })?;
            let mut a = ManualAssignment { mountpoint: at, fstype, format: true, ..Default::default() };
            if partition == "new" {
                let Some(region) = disk.free.first() else {
                    problem("no unallocated space");
                    continue;
                };
                let Some(size) = parse_size(&ask("size (e.g. 1G, 40G)", "")?) else {
                    problem("enter a size such as 512M or 40G");
                    continue;
                };
                a.new_start = region.start + self.plan.manual.iter().filter(|m| m.partition.is_empty()).map(|m| m.new_size).sum::<i64>();
                a.new_size = size / ALIGN * ALIGN / disk.sector_size; // whole MiB, so the next one starts aligned
            } else {
                a.format = yes(&format!("FORMAT {partition} (erases it)"), a.mountpoint == "/")?;
                a.partition = partition;
            }
            a.encrypt = a.format && ["/", "/home"].contains(&a.mountpoint.as_str()) && yes("encrypt", false)?;
            self.plan.manual.push(a);
        }
        if self.plan.manual.iter().any(|a| a.encrypt) && self.secrets.luks.is_empty() {
            self.secrets.luks = password("encryption passphrase", 8)?;
        }
        Ok(())
    }

    /// The storage plan, the packages, and everything that still prevents installing.
    fn build(&mut self) -> (Option<StoragePlan>, Vec<String>, Vec<String>) {
        let mut errors = targetconf::validate_identity(&self.plan);
        let Some(disk) = self.disk() else {
            errors.insert(0, "choose a disk".into());
            return (None, Vec::new(), errors);
        };
        let sp = plan_storage(&mut self.plan, &disk, self.hw.uefi());
        errors.extend(sp.errors.iter().cloned());
        let p = &self.plan;
        for (missing, what) in [
            (self.secrets.user.is_empty(), "set the user's password"),
            ((p.encrypt || p.manual.iter().any(|a| a.encrypt)) && self.secrets.luks.is_empty(), "set the encryption passphrase"),
            (!p.user.admin && !p.root_password, "with no root password, the user must be an administrator"),
        ] {
            if missing {
                errors.push(what.into());
            }
        }
        let packages = select_packages(p, &self.hw).unwrap_or_else(|why| {
            errors.push(why);
            Vec::new()
        });
        (Some(sp), packages, errors)
    }

    fn review(&mut self) -> Result<bool> {
        let (sp, packages, errors) = self.build();
        println!("\n{}Review{}", bold(), off());
        if let Some(sp) = &sp {
            let before = sp.layout(false);
            println!("{}Before{}\n{}", bold(), off(), if before.is_empty() { "  (empty disk)".into() } else { before.join("\n") });
            println!("{}After{}\n{}\n\n{}", bold(), off(), sp.layout(true).join("\n"), sp.summary().join("\n"));
            for w in &sp.warnings {
                println!("  {}!{} {w}", red(), off());
            }
            println!("  Partition table backup: {}/ptable-*.sfdisk {}(restores the table, NOT your files){}", self.log_dir.display(), dim(), off());
        }
        let p = &self.plan;
        println!("\n  {} · {} · {} · {} · {} · {}", p.hostname, p.user.username, p.language, p.keyboard, p.timezone, p.kernel);
        println!("  Packages ({}): {}{}{}", packages.len(), dim(), packages.join(" "), off());
        let Some(sp) = sp.filter(|_| errors.is_empty()) else {
            println!("\n{}Cannot install yet:{}", red(), off());
            errors.iter().for_each(|e| println!("  {}-{} {e}", red(), off()));
            return Ok(false);
        };
        if sp.new_table {
            println!("\n{}{}EVERYTHING on {} will be erased.{}", red(), bold(), sp.disk.title(), off());
            if ask(&format!("type the disk name {} to confirm", quoted(&sp.disk.path)), "")? != sp.disk.path {
                println!("not confirmed; nothing was changed");
                return Ok(false);
            }
        } else if !yes("Install Dmon Linux now", false)? {
            return Ok(false);
        }
        self.install(sp)
    }

    fn install(&mut self, sp: StoragePlan) -> Result<bool> {
        log::hide(&self.secrets);
        let removable = sp.removable;
        let runner = Runner::new(self.dry_run);
        let mut executor = Executor::new(self.plan.clone(), sp, self.secrets.clone(), self.hw.clone(), runner, self.log_dir.clone())?;
        let done = executor.run(Box::new(|i, n, title| {
            let filled = i * 24 / n;
            println!("{}{}{}{} {i}/{n} {title}", lime(), "█".repeat(filled), "░".repeat(24 - filled), off());
        }));
        match done {
            Ok(()) => {}
            Err(Stop::Failed(why)) => {
                println!("\n{}Installation failed:{} {why}", red(), off());
                println!("Log: {}/install.log.  Recovery guide: /usr/share/doc/dmon/recovery.md", self.log_dir.display());
                return Ok(false);
            }
            Err(stopped) => return Err(stopped),
        }
        if self.dry_run {
            println!("\n{}Dry run complete{}: {} commands planned, none executed.", lime(), off(), executor.runner.history.len());
            return Ok(true);
        }
        println!("\n{}{}Dmon Linux is installed.{} Remove the installation USB and reboot.", lime(), bold(), off());
        if removable {
            println!("Portable disk: select it in your computer's boot menu (often F12, F8 or Esc).");
        }
        if yes("reboot now", false)? {
            let _ = Command::new("systemctl").arg("reboot").status();
        }
        Ok(true)
    }
}

/// Show the main menu; returns the chosen row, or nothing for unusable input.
fn pick(entries: &[(Entry, &'static str, String)], last: usize) -> Result<Option<usize>> {
    println!("\n{}Dmon installation{}  {}(choose a setting to change it){}", bold(), off(), dim(), off());
    let colour = |value: &str| if value.contains("not") { red() } else { lime() };
    if menu::interactive() {
        let labels: Vec<&str> = entries.iter().map(|e| e.1).collect();
        let values: Vec<menu::Shown> = entries.iter().map(|e| (e.2.as_str(), colour(&e.2))).collect();
        return menu::select(&labels, &values, last).map(Some);
    }
    for (i, (_, label, value)) in entries.iter().enumerate() {
        println!("  {:>2}) {label:<18} {}{value}{}", i + 1, colour(value), off());
    }
    Ok(number(&ask("choice", "")?, entries.len()))
}

fn pick_software(chosen: &mut Vec<String>, offered: &[Choice]) -> Result {
    println!("Toggle by number, empty line when done.");
    loop {
        for (i, (name, what)) in offered.iter().enumerate() {
            let mark = if chosen.iter().any(|c| c == name) { 'x' } else { ' ' };
            println!("  [{mark}] {:>2}) {name:<18} {}{what}{}", i + 1, dim(), off());
        }
        let answer = ask("toggle", "")?;
        if answer.is_empty() {
            return Ok(());
        }
        if let Some(n) = number(&answer, offered.len()) {
            let name = offered[n].0;
            match chosen.iter().position(|c| c == name) {
                Some(at) => drop(chosen.remove(at)),
                None => chosen.push(name.into()),
            }
        }
    }
}
