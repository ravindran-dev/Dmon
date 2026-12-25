//! Storage planning for the four installation modes. Pure: no I/O.
//!
//!   free      new partitions only inside one chosen unallocated region; every
//!             existing partition is preserved, an existing ESP is reused
//!             (mounted, never formatted)
//!   portable  the selected external disk gets its own GPT, ESP (removable EFI
//!             path) and a BIOS boot partition; the host's disks are not touched
//!   clean     the selected disk is wiped and repartitioned
//!   manual    the user's own assignments, validated
//!
//! Nothing is decided by default: the disk and, for free mode, the region must
//! be named explicitly in the plan. A plan with errors must not be carried out.
use crate::model::{
    ALIGN, Disk, FreeRegion, GIB, GPT_BIOS_BOOT, GPT_ESP, GPT_HOME, GPT_LINUX, GPT_ROOT_X86_64, InstallPlan, MIB, human, quoted,
};

const NEW_ESP: i64 = GIB;
const SEPARATE_BOOT: i64 = GIB;
const BIOS_GRUB: i64 = MIB;
const SMALLEST_REUSED_ESP: i64 = 100 * MIB;
const SUBVOLUMES: [(&str, &str); 5] =
    [("@", "/"), ("@home", "/home"), ("@snapshots", "/.snapshots"), ("@log", "/var/log"), ("@cache", "/var/cache")];

fn smallest_root(profile: &str) -> i64 {
    GIB * match profile {
        "minimal" => 16,
        "developer" => 40,
        "creator" => 48,
        "gaming" => 64,
        _ => 24,
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Action {
    Create,
    Format,
    Keep,
}

/// What happens to one partition.
#[derive(Clone, Debug)]
pub struct Step {
    pub action: Action,
    /// esp, bios_grub, boot, root, home, swap, other
    pub role: &'static str,
    pub number: i64,
    /// sectors
    pub start: i64,
    pub size: i64,
    /// GPT GUID
    pub kind: String,
    /// GPT partition name
    pub name: String,
    /// vfat, ext4, btrfs, swap, "" = none
    pub fstype: String,
    pub mountpoint: String,
    pub encrypt: bool,
    /// existing partition (keep, format)
    pub path: String,
}

#[derive(Clone, Debug)]
pub struct StoragePlan {
    pub disk: Disk,
    /// wipe the disk and create a new GPT
    pub new_table: bool,
    pub steps: Vec<Step>,
    /// "/boot" or "/boot/efi" (UEFI)
    pub esp_mount: String,
    /// GRUB boot code on the disk itself
    pub bios_install: bool,
    pub uefi_install: bool,
    /// removable EFI path, no firmware boot entry
    pub removable: bool,
    pub subvolumes: Vec<(&'static str, &'static str)>,
    pub errors: Vec<String>,
    pub warnings: Vec<String>,
}

impl StoragePlan {
    fn new(disk: &Disk) -> StoragePlan {
        StoragePlan {
            disk: disk.clone(), new_table: false, steps: Vec::new(), esp_mount: String::new(), bios_install: false, uefi_install: false,
            removable: false, subvolumes: Vec::new(), errors: Vec::new(), warnings: Vec::new(),
        }
    }

    fn error(&mut self, why: impl Into<String>) {
        self.errors.push(why.into());
    }

    fn warn(&mut self, what: impl Into<String>) {
        self.warnings.push(what.into());
    }

    pub fn ok(&self) -> bool {
        self.errors.is_empty()
    }

    pub fn by_role(&self, role: &str) -> Option<&Step> {
        self.steps.iter().find(|s| s.role == role)
    }

    pub fn creates(&self) -> impl Iterator<Item = &Step> {
        self.steps.iter().filter(|s| s.action == Action::Create)
    }

    /// Input for sfdisk: a full table, or the partitions to append. The numbers
    /// are explicit because sfdisk would otherwise fill gaps in the numbering.
    pub fn sfdisk_script(&self) -> String {
        let mut script = String::from(if self.new_table { "label: gpt\nunit: sectors\n\n" } else { "" });
        for s in self.creates() {
            script += &format!("{} : start={}, size={}, type={}, name=\"{}\"\n", s.number, s.start, s.size, s.kind, s.name);
        }
        script
    }

    fn bytes(&self, sectors: i64) -> String {
        human(sectors * self.disk.sector_size)
    }

    pub fn summary(&self) -> Vec<String> {
        let mut out = vec![format!("Disk: {}", self.disk.title())];
        if self.new_table {
            out.push("  ALL DATA ON THIS DISK WILL BE ERASED (new GPT partition table)".into());
        }
        let mut steps: Vec<&Step> = self.steps.iter().collect();
        steps.sort_by_key(|s| s.start);
        for s in steps {
            let what = match s.action {
                Action::Create => "create",
                Action::Format => "FORMAT",
                Action::Keep => "keep",
            };
            let place = if s.path.is_empty() { format!("partition {}", s.number) } else { s.path.clone() };
            let kind = if s.fstype.is_empty() { s.role } else { &s.fstype };
            let luks = if s.encrypt { " +LUKS2" } else { "" };
            let mount = if s.mountpoint.is_empty() { String::new() } else { format!(" -> {}", s.mountpoint) };
            out.push(format!("  [{what:^6}] {place:<22} {:>10}  {kind}{luks}{mount}", self.bytes(s.size)));
        }
        if self.uefi_install {
            let place = if self.removable { "removable path EFI/BOOT/BOOTX64.EFI, no firmware boot entry" } else { "EFI/Dmon on the ESP + a firmware boot entry" };
            out.push(format!("  Bootloader: GRUB (UEFI) -> {place}"));
        }
        if self.bios_install {
            out.push(format!("  Bootloader: GRUB (BIOS) -> boot code on {}", self.disk.path));
        }
        out
    }

    /// The partition map before or after the installation, in disk order.
    pub fn layout(&self, after: bool) -> Vec<String> {
        let mut rows: Vec<(i64, String)> = Vec::new();
        let unallocated = |start: i64, size: i64| (start, format!("   --  {:>10}  unallocated", self.bytes(size)));
        // where the new partitions inside a free region end
        let used = |free: &FreeRegion| self.creates().filter(|s| free.holds(s.start)).map(|s| s.start + s.size).max();
        if !after || !self.new_table {
            for p in &self.disk.partitions {
                let step = self.steps.iter().find(|s| after && s.path == p.path);
                let note = match step {
                    None => String::new(),
                    Some(s) if s.action == Action::Format => format!("  <- FORMAT as {} {}", s.fstype, s.mountpoint),
                    Some(s) if !s.mountpoint.is_empty() => format!("  <- mount at {} (not formatted)", s.mountpoint),
                    Some(_) => "  (preserved)".into(),
                };
                rows.push((p.start, format!("  {:>3}  {:>10}  {}{note}", p.number, self.bytes(p.size), p.describe())));
            }
            rows.extend(self.disk.free.iter().filter(|f| !after || used(f).is_none()).map(|f| unallocated(f.start, f.size)));
        }
        if after {
            for s in self.creates() {
                let kind = if s.fstype.is_empty() { s.role } else { &s.fstype };
                let luks = if s.encrypt { " (LUKS2)" } else { "" };
                rows.push((s.start, format!("  {:>3}  {:>10}  NEW {kind}{luks}  {}", s.number, self.bytes(s.size), s.mountpoint)));
            }
            if !self.new_table {
                let rest = self.disk.free.iter().filter_map(|f| used(f).map(|end| (end, f.end() - end)));
                rows.extend(rest.filter(|r| r.1 >= ALIGN / self.disk.sector_size).map(|(start, size)| unallocated(start, size)));
            }
        }
        rows.sort();
        rows.into_iter().map(|r| r.1).collect()
    }

    /// Lay out new partitions inside a region, from its start.
    fn carve(&mut self, region: FreeRegion, wanted: &[New], mut number: i64) {
        let align = ALIGN / self.disk.sector_size;
        let aligned = |bytes: i64| (bytes / self.disk.sector_size + align - 1) / align * align;
        let fixed: i64 = wanted.iter().filter_map(|w| w.bytes).sum();
        let mut cursor = region.start;
        for (i, w) in wanted.iter().enumerate() {
            let size = match w.bytes {
                Some(bytes) => aligned(bytes),
                // the rest, with room for a home partition that follows
                None => (region.end() - cursor) / align * align - aligned(wanted[i + 1..].iter().filter_map(|w| w.bytes).sum()),
            };
            if size <= 0 || cursor + size > region.end() {
                return self.error(format!("not enough space in the selected region for {} (needs {} plus the root filesystem)", w.role, human(fixed)));
            }
            self.steps.push(Step {
                action: Action::Create, role: w.role, number, start: cursor, size, kind: w.kind.into(), name: w.name.into(),
                fstype: w.fstype.clone(), mountpoint: w.mountpoint.into(), encrypt: w.encrypt, path: String::new(),
            });
            cursor += size;
            number += 1;
        }
    }

    /// Every partition without another step is preserved.
    fn keep_the_rest(&mut self) {
        for p in self.disk.partitions.clone() {
            if !self.steps.iter().any(|s| s.path == p.path) {
                self.steps.push(Step {
                    action: Action::Keep, role: "other", number: p.number, start: p.start, size: p.size, kind: p.kind, name: p.partlabel,
                    fstype: p.fstype, mountpoint: String::new(), encrypt: false, path: p.path,
                });
            }
        }
    }

    fn check_disk(&mut self) {
        let path = self.disk.path.clone();
        if self.disk.live_medium {
            self.error(format!("{path} holds the running Dmon live system; choose another disk"));
        }
        if self.disk.readonly {
            self.error(format!("{path} is read-only"));
        }
        let mounted = self.disk.mounted().join(", ");
        if !mounted.is_empty() {
            self.error(format!("{path} has mounted filesystems ({mounted}); unmount them first"));
        }
        if self.disk.partitions.iter().any(|p| p.size == 0) {
            self.error(format!("partition geometry of {path} could not be read (run the installer as root)"));
        }
        if !self.disk.holders.is_empty() {
            let what = if self.new_table { "this disk contains complex storage that will be destroyed" } else { "complex storage on this disk is left untouched" };
            self.warn(format!("{what}: {}", self.disk.holders.join("; ")));
        }
    }

    /// Final cross-checks shared by every mode.
    fn finished(mut self, plan: &InstallPlan) -> StoragePlan {
        let sector = self.disk.sector_size;
        let mut spans: Vec<&Step> = self.steps.iter().filter(|s| s.size != 0).collect();
        spans.sort_by_key(|s| (s.start, s.size));
        let name = |s: &Step| if s.path.is_empty() { s.role.to_string() } else { s.path.clone() };
        let mut errors = Vec::new();
        for pair in spans.windows(2).filter(|p| p[1].start < p[0].start + p[0].size) {
            errors.push(format!("partitions overlap: {} and {}", name(pair[0]), name(pair[1])));
        }
        let last = if self.disk.last_lba != 0 { self.disk.last_lba } else { self.disk.size / sector - 34 };
        for s in self.creates() {
            if s.start < 34 || s.start + s.size - 1 > last {
                errors.push(format!("{}: partition lies outside the usable area of the disk", s.role));
            }
            if s.start % (ALIGN / sector) != 0 {
                errors.push(format!("{}: partition is not 1 MiB aligned", s.role));
            }
        }
        self.errors.extend(errors);
        if plan.swap == "file" && plan.swap_file_gib <= 0 {
            self.error("choose a swap file size");
        }
        if plan.encrypt && self.uefi_install && self.esp_mount == "/boot/efi" && self.by_role("boot").is_none() {
            self.error("an encrypted root with a reused ESP needs a separate /boot partition");
        }
        if plan.swap == "file" && plan.filesystem == "btrfs" {
            self.subvolumes.push(("@swap", "/swap"));
        }
        self
    }
}

/// A partition to create. Without a size it takes the rest of the region.
struct New {
    role: &'static str,
    bytes: Option<i64>,
    kind: &'static str,
    name: &'static str,
    fstype: String,
    mountpoint: &'static str,
    encrypt: bool,
}

impl New {
    fn plain(role: &'static str, bytes: i64, kind: &'static str, name: &'static str, fstype: &str, mountpoint: &'static str) -> New {
        New { role, bytes: Some(bytes), kind, name, fstype: fstype.into(), mountpoint, encrypt: false }
    }

    fn esp(name: &'static str) -> New {
        New::plain("esp", NEW_ESP, GPT_ESP, name, "vfat", "/boot")
    }

    fn bios_grub() -> New {
        New::plain("bios_grub", BIOS_GRUB, GPT_BIOS_BOOT, "BIOS boot", "", "")
    }

    fn boot() -> New {
        New::plain("boot", SEPARATE_BOOT, GPT_LINUX, "Dmon boot", "ext4", "/boot")
    }
}

/// The root and, when it is separate, the home partition.
fn system(plan: &InstallPlan) -> Vec<New> {
    let fstype = || plan.filesystem.clone();
    let mut wanted = vec![New { role: "root", bytes: None, kind: GPT_ROOT_X86_64, name: "Dmon root", fstype: fstype(), mountpoint: "/", encrypt: plan.encrypt }];
    if plan.separate_home_gib != 0 {
        let bytes = Some(plan.separate_home_gib * GIB);
        wanted.push(New { role: "home", bytes, kind: GPT_HOME, name: "Dmon home", fstype: fstype(), mountpoint: "/home", encrypt: plan.encrypt });
    }
    wanted
}

fn bytes_needed(plan: &InstallPlan) -> i64 {
    let swap = if plan.swap == "file" { plan.swap_file_gib } else { 0 };
    smallest_root(&plan.profile) + (plan.separate_home_gib + swap) * GIB
}

fn subvolumes(filesystem: &str, separate_home: bool) -> Vec<(&'static str, &'static str)> {
    let wanted = |s: &(&str, &str)| filesystem == "btrfs" && !(separate_home && s.0 == "@home");
    SUBVOLUMES.into_iter().filter(wanted).collect()
}

/// Manual mode sets the plan's filesystem to the one chosen for the root.
pub fn plan_storage(plan: &mut InstallPlan, disk: &Disk, uefi: bool) -> StoragePlan {
    let mut sp = StoragePlan::new(disk);
    if plan.disk != disk.path {
        sp.error("the plan names a different disk than the one being planned");
        return sp;
    }
    if !["ext4", "btrfs"].contains(&plan.filesystem.as_str()) {
        sp.error(format!("unsupported filesystem {} (ext4 or btrfs)", quoted(&plan.filesystem)));
    }
    if plan.separate_home_gib < 0 || plan.swap_file_gib < 0 {
        sp.error("partition and swap file sizes cannot be negative");
        return sp;
    }
    sp.subvolumes = subvolumes(&plan.filesystem, plan.separate_home_gib != 0);
    match plan.storage_mode.as_str() {
        "clean" | "portable" => whole_disk(sp, plan, uefi),
        "free" => free_space(sp, plan, uefi),
        "manual" => manual(sp, plan, uefi),
        mode => {
            sp.error(format!("unknown storage mode {}", quoted(mode)));
            sp
        }
    }
}

fn whole_disk(mut sp: StoragePlan, plan: &InstallPlan, uefi: bool) -> StoragePlan {
    sp.new_table = true;
    sp.check_disk();
    let sector = sp.disk.sector_size;
    let align = ALIGN / sector;
    let start = 2048 * 512 / sector;
    let region = FreeRegion { start, size: (sp.disk.size / sector - 34 - start) / align * align };
    let path = sp.disk.path.clone();
    if region.size * sector < bytes_needed(plan) + NEW_ESP + BIOS_GRUB {
        sp.error(format!("{path} is too small: {}; the {} profile needs at least {}", human(sp.disk.size), plan.profile, human(bytes_needed(plan) + NEW_ESP)));
        return sp;
    }
    let mut wanted = Vec::new();
    let portable = plan.storage_mode == "portable";
    if portable {
        if !sp.disk.external() {
            sp.warn(format!("{path} is not reported as USB/removable; portable mode still only writes to this disk"));
        }
        sp.removable = true;
    }
    sp.uefi_install = portable || uefi;
    sp.bios_install = portable || !uefi;
    if sp.bios_install {
        wanted.push(New::bios_grub());
    }
    if sp.uefi_install {
        wanted.push(New::esp("EFI system"));
        sp.esp_mount = "/boot".into();
    } else if plan.encrypt {
        wanted.push(New::boot());
    }
    wanted.extend(system(plan));
    sp.carve(region, &wanted, 1);
    sp.finished(plan)
}

fn free_space(mut sp: StoragePlan, plan: &InstallPlan, uefi: bool) -> StoragePlan {
    sp.check_disk();
    if !uefi {
        sp.error("installing into free space is supported on UEFI systems only in this release");
    }
    if sp.disk.pttype != "gpt" {
        let has = if sp.disk.pttype.is_empty() { "missing" } else { &sp.disk.pttype };
        sp.error(format!("{} has a {has} partition table; free-space installation needs GPT (partitions are never converted or moved)", sp.disk.path));
    }
    let region = sp.disk.free.iter().find(|f| f.start == plan.free_region_start).copied();
    if region.is_none() {
        sp.error("choose one of the disk's unallocated regions (none was selected, or it changed)");
    }
    let (Some(region), true) = (region, sp.ok()) else { return sp };
    sp.uefi_install = true;
    let sector = sp.disk.sector_size;
    let mut wanted = Vec::new();
    let esps: Vec<_> = sp.disk.partitions.iter().filter(|p| p.is_esp()).cloned().collect();
    let usable = esps.iter().find(|p| p.size * sector >= SMALLEST_REUSED_ESP && ["vfat", ""].contains(&p.fstype.as_str()));
    if let Some(esp) = usable {
        sp.steps.push(Step {
            action: Action::Keep, role: "esp", number: esp.number, start: esp.start, size: esp.size, kind: esp.kind.clone(),
            name: esp.partlabel.clone(), fstype: "vfat".into(), mountpoint: "/boot/efi".into(), encrypt: false, path: esp.path.clone(),
        });
        sp.esp_mount = "/boot/efi".into();
        sp.warn(format!("the existing EFI partition {} is reused (not formatted); GRUB adds EFI/Dmon next to the other systems' boot files", esp.path));
        if plan.encrypt {
            wanted.push(New::boot());
        }
    } else {
        if !esps.is_empty() {
            sp.warn("the existing EFI partition is too small or not FAT; Dmon creates its own");
        }
        wanted.push(New::esp("Dmon EFI"));
        sp.esp_mount = "/boot".into();
    }
    wanted.extend(system(plan));
    // bytes_needed already has the home partition in it
    let need = bytes_needed(plan) + wanted.iter().filter(|w| w.role != "home").filter_map(|w| w.bytes).sum::<i64>();
    if region.size * sector < need {
        sp.error(format!(
            "the selected region is {}; this installation needs at least {} of contiguous free space. Nothing has been changed. Free up \
             space with the other system's own tools (e.g. Windows Disk Management) first.",
            human(region.size * sector), human(need)
        ));
        return sp;
    }
    let next = next_number(&sp.disk);
    if next > 128 {
        sp.error("the GPT has no free partition entries");
        return sp;
    }
    sp.carve(region, &wanted, next);
    sp.keep_the_rest();
    sp.finished(plan)
}

fn next_number(disk: &Disk) -> i64 {
    disk.partitions.iter().map(|p| p.number).max().unwrap_or(0) + 1
}

fn manual(mut sp: StoragePlan, plan: &mut InstallPlan, uefi: bool) -> StoragePlan {
    sp.check_disk();
    let disk = sp.disk.clone();
    let align = ALIGN / disk.sector_size;
    let mut seen: Vec<&str> = Vec::new();
    let mut new_spans: Vec<(i64, i64)> = Vec::new();
    let mut number = next_number(&disk);
    for a in &plan.manual {
        let at = a.mountpoint.as_str();
        let swap = at == "swap";
        if !swap && (!at.starts_with('/') || at.contains("//") || at.split('/').any(|part| part == "..") || at.contains(char::is_control)) {
            sp.error(format!("invalid mount point {}", quoted(at)));
            continue;
        }
        if seen.contains(&at) {
            sp.error(format!("{at} is assigned twice"));
        }
        seen.push(at);
        if !["ext4", "btrfs", "vfat", "swap"].contains(&a.fstype.as_str()) {
            sp.error(format!("{at}: unsupported filesystem {}", quoted(&a.fstype)));
        }
        if at == "/boot/efi" && a.fstype != "vfat" {
            sp.error("/boot/efi must be FAT (vfat)");
        }
        if at == "/" && !a.format {
            sp.error("the root filesystem (/) must be formatted");
        }
        if a.encrypt && !["/", "/home"].contains(&at) {
            sp.error(format!("{at}: only / and /home can be encrypted in this release"));
        }
        let role = match at {
            "/" => "root",
            "/home" => "home",
            "/boot" if a.fstype == "vfat" => "esp",
            "/boot" => "boot",
            "/boot/efi" => "esp",
            "swap" => "swap",
            _ => "other",
        };
        let mut step = Step {
            action: Action::Create, role, number, start: a.new_start, size: a.new_size, kind: String::new(), name: format!("Dmon {at}"),
            fstype: a.fstype.clone(), mountpoint: at.into(), encrypt: a.encrypt, path: String::new(),
        };
        if !a.partition.is_empty() {
            let Some(p) = disk.partitions.iter().find(|p| p.path == a.partition) else {
                sp.error(format!("{} is not a partition of {}", a.partition, disk.path));
                continue;
            };
            if sp.steps.iter().any(|s| s.path == p.path) {
                sp.error(format!("{} is assigned twice", p.path));
            }
            if a.format && ["LVM2_member", "linux_raid_member", "zfs_member", "BitLocker"].contains(&p.fstype.as_str()) {
                sp.error(format!("{} is a {}; formatting it is not supported", p.path, p.describe()));
            }
            if !a.format && !p.fstype.is_empty() && a.fstype != p.fstype {
                sp.error(format!("{} holds {}; keeping it as {} is not possible", p.path, p.fstype, a.fstype));
            }
            if role == "esp" {
                if !p.is_esp() {
                    sp.error(format!("{} is not marked as an EFI system partition", p.path));
                }
                if a.format {
                    sp.warn(format!("FORMATTING the EFI partition {} deletes every system's boot files on it (Windows included)", p.path));
                }
            }
            step.action = if a.format { Action::Format } else { Action::Keep };
            (step.number, step.start, step.size) = (p.number, p.start, p.size);
            (step.kind, step.name, step.path) = (p.kind.clone(), p.partlabel.clone(), p.path.clone());
            sp.steps.push(step);
            continue;
        }
        if disk.pttype != "gpt" {
            sp.error(format!("{at}: new partitions need a disk with a GPT partition table; use the clean mode or existing partitions"));
            continue;
        }
        if a.new_size <= 0 {
            sp.error(format!("{at}: new partitions need a size"));
            continue;
        }
        let end = a.new_start.checked_add(a.new_size);
        let Some(end) = end.filter(|end| disk.free.iter().any(|f| f.start <= a.new_start && *end <= f.end())) else {
            sp.error(format!("{at}: the new partition must lie entirely inside unallocated space"));
            continue;
        };
        if a.new_start % align != 0 {
            sp.error(format!("{at}: new partition start is not 1 MiB aligned"));
        }
        for _ in new_spans.iter().filter(|(s, e)| a.new_start < *e && *s < end) {
            sp.error(format!("{at}: new partitions overlap"));
        }
        new_spans.push((a.new_start, end));
        step.kind = match role {
            "root" => GPT_ROOT_X86_64,
            "home" => GPT_HOME,
            "esp" => GPT_ESP,
            _ => GPT_LINUX,
        }
        .into();
        sp.steps.push(step);
        number += 1;
    }
    let root = sp.by_role("root").cloned();
    if !seen.contains(&"/") {
        sp.error("assign a partition to / (root)");
    }
    if root.as_ref().is_some_and(|r| r.size * disk.sector_size < smallest_root("minimal")) {
        sp.error(format!("the root partition is smaller than {}", human(smallest_root("minimal"))));
    }
    if uefi {
        match sp.by_role("esp").map(|esp| esp.mountpoint.clone()) {
            None => sp.error("UEFI systems need an EFI system partition mounted at /boot or /boot/efi"),
            Some(mountpoint) => {
                sp.uefi_install = true;
                sp.esp_mount = mountpoint;
            }
        }
    } else {
        sp.bios_install = true;
        if disk.pttype == "gpt" && !disk.partitions.iter().any(|p| p.kind.eq_ignore_ascii_case(GPT_BIOS_BOOT)) {
            sp.error("BIOS boot from GPT needs a 1 MiB BIOS boot partition (type 21686148-...)");
        }
    }
    if let Some(root) = &root {
        if root.encrypt && !sp.steps.iter().any(|s| s.mountpoint == "/boot") {
            sp.error("an encrypted / needs an unencrypted /boot (a separate ext4 partition or the ESP)");
        }
        if !["ext4", "btrfs"].contains(&root.fstype.as_str()) {
            sp.error("/ must be ext4 or btrfs");
        }
        sp.subvolumes = subvolumes(&root.fstype, seen.contains(&"/home"));
    }
    if !sp.steps.iter().any(|s| s.action != Action::Keep) {
        sp.error("nothing to install onto: format or create at least the root partition");
    }
    if let Some(root) = root {
        plan.filesystem = root.fstype;
    }
    sp.keep_the_rest();
    sp.finished(plan)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::ManualAssignment;

    /// A GPT disk whose only free region has this size.
    fn disk(free_gib: i64) -> Disk {
        let sectors = free_gib * GIB / 512;
        let free = vec![FreeRegion { start: 2048, size: sectors }];
        Disk { path: "/dev/x".into(), size: sectors * 512 + 2 * GIB, pttype: "gpt".into(), free, ..Default::default() }
    }

    #[test]
    fn a_separate_home_is_counted_once() {
        // 1 GiB ESP + 24 GiB root + 100 GiB home
        let mut plan = InstallPlan {
            disk: "/dev/x".into(), storage_mode: "free".into(), free_region_start: 2048, separate_home_gib: 100, ..Default::default()
        };
        let sp = plan_storage(&mut plan, &disk(125), true);
        assert!(sp.ok(), "{:?}", sp.errors);
        assert_eq!(sp.by_role("root").map(|s| s.size * 512), Some(24 * GIB));
        assert!(!plan_storage(&mut plan, &disk(124), true).ok());
    }

    #[test]
    fn new_partitions_need_a_gpt() {
        let root = ManualAssignment {
            mountpoint: "/".into(), fstype: "ext4".into(), format: true, new_start: 2048, new_size: 40 * GIB / 512, ..Default::default()
        };
        let mut plan = InstallPlan { disk: "/dev/x".into(), storage_mode: "manual".into(), manual: vec![root], ..Default::default() };
        let old = Disk { pttype: "dos".into(), ..disk(60) };
        assert!(plan_storage(&mut plan, &old, false).errors.iter().any(|e| e.contains("GPT partition table")));
        assert!(!plan_storage(&mut plan, &disk(60), false).errors.iter().any(|e| e.contains("GPT partition table")));
    }

    #[test]
    fn a_mounted_disk_without_partitions_is_refused() {
        let mut plan = InstallPlan { disk: "/dev/x".into(), ..Default::default() };
        assert!(plan_storage(&mut plan, &disk(60), true).ok());
        let mounted = Disk { mountpoints: vec!["/mnt/backup".into()], ..disk(60) };
        assert!(plan_storage(&mut plan, &mounted, true).errors.iter().any(|e| e.contains("/mnt/backup")));
    }
}
