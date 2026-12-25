//! Destructive operations run ONLY against sparse disk image files in a temporary
//! folder; no block device is ever opened for writing.
use super::*;
use crate::model::{GIB, GPT_ESP, GPT_ROOT_X86_64, ManualAssignment, UserAccount};
use crate::storage::plan_storage;
use serde_json::Value;
use std::io::{Read, Seek, SeekFrom};

const WINDOWS: &str = "label: gpt
size=100MiB, type=C12A7328-F81F-11D2-BA4B-00A0C93EC93B, name=\"EFI system partition\"
size=16MiB, type=E3C9E316-0B5C-4DB8-817D-F92DF00215AE, name=\"Microsoft reserved\"
size=40GiB, type=EBD0A0A2-B9E5-4433-87C0-68B6B72699C7, name=\"Basic data\"
size=600MiB, type=DE94BBA4-06D1-4D40-A16A-BFD50179D6AC, name=\"Recovery\"
";

struct Image {
    path: String,
    dir: tempfile::TempDir,
}

fn sfdisk(args: &[&str], input: &str) -> String {
    Runner::default().run(&[&["sfdisk"], args].concat(), Some(input)).unwrap()
}

impl Image {
    fn new(gib: u64, table: &str) -> Image {
        let dir = tempfile::tempdir().unwrap();
        let path = text(&dir.path().join("disk.img"));
        fs::File::create(&path).unwrap().set_len(gib << 30).unwrap();
        if !table.is_empty() {
            sfdisk(&["-q", &path], table);
        }
        Image { path, dir }
    }

    fn disk(&self) -> Disk {
        hardware::read_image(&self.path).unwrap()
    }

    fn table(&self) -> Value {
        let table: Value = serde_json::from_str(&sfdisk(&["-J", &self.path], "")).unwrap();
        table["partitiontable"].clone()
    }

    fn executor(&self, plan: &InstallPlan, sp: StoragePlan, dry_run: bool) -> Executor {
        let hw = Hardware { firmware: "uefi".into(), efi_bits: 64, cpu_vendor: "amd".into(), ..Default::default() };
        let secrets = Secrets { user: "pw".into(), ..Default::default() };
        let mut executor = Executor::new(plan.clone(), sp, secrets, hw, Runner::new(dry_run), self.dir.path().join("log")).unwrap();
        executor.target = self.dir.path().join("target");
        executor
    }

    /// Run the real partitioning on the image.
    fn partition(&self, plan: &InstallPlan, sp: StoragePlan) -> Result {
        let mut executor = self.executor(plan, sp, false);
        executor.verify_disk()?;
        executor.backup_table()?;
        executor.partition()
    }
}

fn plan(disk: &Disk, mode: &str) -> InstallPlan {
    InstallPlan {
        disk: disk.path.clone(), disk_identity: disk.identity(), hostname: "dmontest".into(), storage_mode: mode.into(),
        user: UserAccount { username: "alex".into(), full_name: "Alex".into(), admin: true },
        free_region_start: disk.free.last().map_or(0, |f| f.start), ..Default::default()
    }
}

fn planned(plan: &mut InstallPlan, disk: &Disk) -> StoragePlan {
    plan_storage(plan, disk, true)
}

fn roles(sp: &StoragePlan) -> Vec<&str> {
    sp.creates().map(|s| s.role).collect()
}

fn existing(at: &str, fstype: &str, format: bool, partition: &str) -> ManualAssignment {
    ManualAssignment { mountpoint: at.into(), fstype: fstype.into(), format, partition: partition.into(), ..Default::default() }
}

fn new(at: &str, start: i64, gib: i64) -> ManualAssignment {
    ManualAssignment { mountpoint: at.into(), fstype: "ext4".into(), format: true, new_start: start, new_size: gib * GIB / 512, ..Default::default() }
}

// ---- planning

#[test]
fn a_whole_disk() {
    let disk = Image::new(64, "").disk();
    let sp = planned(&mut plan(&disk, "clean"), &disk);
    assert!(sp.ok() && sp.new_table, "{:?}", sp.errors);
    assert_eq!((roles(&sp), sp.esp_mount.as_str()), (vec!["esp", "root"], "/boot"));
    assert_eq!((sp.by_role("esp").unwrap().size * 512, sp.by_role("root").unwrap().kind.as_str()), (GIB, GPT_ROOT_X86_64));
    let mut encrypted = InstallPlan { encrypt: true, ..plan(&disk, "clean") };
    let bios = plan_storage(&mut encrypted, &disk, false);
    assert_eq!((roles(&bios), bios.bios_install, bios.uefi_install), (vec!["bios_grub", "boot", "root"], true, false));
    let small = Image::new(8, "").disk();
    assert!(!planned(&mut plan(&small, "clean"), &small).ok());
    let mut other = InstallPlan { disk: "/dev/other".into(), ..plan(&disk, "clean") };
    assert!(!planned(&mut other, &disk).ok());
}

#[test]
fn free_space_preserves_windows_and_reuses_its_esp() {
    let disk = Image::new(80, WINDOWS).disk();
    let sp = planned(&mut plan(&disk, "free"), &disk);
    assert!(sp.ok() && !sp.new_table, "{:?}", sp.errors);
    assert_eq!(sp.steps.iter().filter(|s| s.action == Action::Keep).count(), 4);
    assert!(!sp.steps.iter().any(|s| s.action == Action::Format));
    let region = disk.free.last().unwrap();
    assert!(sp.creates().all(|s| s.start >= region.start && s.start + s.size <= region.end()));
    assert!(sp.esp_mount == "/boot/efi" && !sp.sfdisk_script().contains("label:"));
    let sp = planned(&mut InstallPlan { encrypt: true, ..plan(&disk, "free") }, &disk);
    assert_eq!(roles(&sp), ["boot", "root"]);
    assert!(sp.by_role("root").unwrap().encrypt && !sp.by_role("boot").unwrap().encrypt);
}

#[test]
fn free_space_is_refused_when_it_cannot_work() {
    let why = |disk: &Disk, uefi: bool, plan: InstallPlan| plan_storage(&mut plan.clone(), disk, uefi).errors.join(" ");
    let small = Image::new(30, "label: gpt\nsize=512MiB, type=U\nsize=20GiB, type=L\n").disk();
    let sp = planned(&mut plan(&small, "free"), &small);
    assert!(sp.errors[0].contains("Nothing has been changed") && roles(&sp).is_empty());
    let windows = Image::new(80, WINDOWS).disk();
    assert!(why(&windows, true, InstallPlan { free_region_start: 12345, ..plan(&windows, "free") }).contains("unallocated regions"));
    assert!(why(&windows, false, plan(&windows, "free")).contains("UEFI"));
    let mbr = Image::new(64, "label: dos\nsize=10GiB, type=83\n").disk();
    assert!(why(&mbr, true, plan(&mbr, "free")).contains("GPT"));
}

#[test]
fn a_portable_disk_boots_everywhere() {
    let mut disk = Image::new(64, "").disk();
    disk.transport = "usb".into();
    let sp = planned(&mut plan(&disk, "portable"), &disk);
    assert!(sp.ok() && sp.removable && sp.uefi_install && sp.bios_install && sp.warnings.is_empty());
    assert_eq!(roles(&sp), ["bios_grub", "esp", "root"]);
}

#[test]
fn the_live_medium_and_mounted_disks_are_refused() {
    let mut disk = Image::new(80, WINDOWS).disk();
    disk.live_medium = true;
    assert!(planned(&mut plan(&disk, "clean"), &disk).errors[0].contains("live"));
    disk.live_medium = false;
    disk.partitions[2].mountpoints = vec!["/mnt/windows".into()];
    for mode in ["clean", "portable", "free", "manual"] {
        assert!(planned(&mut plan(&disk, mode), &disk).errors[0].contains("mounted"), "{mode}");
    }
}

#[test]
fn btrfs_subvolumes() {
    let disk = Image::new(64, "").disk();
    let names = |sp: &StoragePlan| sp.subvolumes.iter().map(|s| s.0).collect::<Vec<_>>();
    let mut p = InstallPlan { filesystem: "btrfs".into(), ..plan(&disk, "clean") };
    assert_eq!(names(&planned(&mut p, &disk)), ["@", "@home", "@snapshots", "@log", "@cache"]);
    (p.swap, p.swap_file_gib, p.separate_home_gib) = ("file".into(), 4, 10);
    let sp = planned(&mut p, &disk);
    assert_eq!(names(&sp), ["@", "@snapshots", "@log", "@cache", "@swap"]);
    assert_eq!(roles(&sp), ["esp", "root", "home"]);
}

#[test]
fn manual_assignments() {
    let disk = Image::new(80, WINDOWS).disk();
    let esp = existing("/boot/efi", "vfat", false, &disk.partitions[0].path);
    let start = disk.free.last().unwrap().start;
    let errors = |manual: Vec<ManualAssignment>| planned(&mut InstallPlan { manual, ..plan(&disk, "manual") }, &disk).errors.join(" ");
    assert_eq!(errors(vec![esp.clone(), new("/", start, 30)]), "");
    let data = existing("/data", "ext4", true, &disk.partitions[2].path);
    let bad = errors(vec![new("/", start, 30), new("/home", start + 2048, 2), data]);
    assert!(bad.contains("overlap") && bad.contains("EFI system partition"));
    assert!(errors(vec![esp.clone()]).contains("assign a partition to /"));
    assert!(errors(vec![esp.clone(), ManualAssignment { encrypt: true, ..new("/", start, 30) }]).contains("unencrypted /boot"));
    for at in ["/../etc", "etc", "//x", "/a\nb"] {
        assert!(errors(vec![new(at, start, 1)]).contains("invalid mount point"), "{at}");
    }
    // numbers that would overflow must not slip through
    let huge = ManualAssignment { new_size: i64::MAX, ..new("/", start, 1) };
    assert!(errors(vec![esp.clone(), huge]).contains("inside unallocated space"));
    let twice = [existing("/a", "ext4", true, &disk.partitions[2].path), existing("/b", "ext4", true, &disk.partitions[2].path)];
    assert!(errors([vec![esp, new("/", start, 30)], twice.to_vec()].concat()).contains("assigned twice"));
}

#[test]
fn the_vm_test_plans_fit_their_disks() {
    let folder = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../linux/tests/vm-plans");
    let files = fs::read_dir(folder).unwrap().map(|e| e.unwrap().path());
    let plans: Vec<PathBuf> = files.filter(|p| !text(p).ends_with(".secrets.json")).collect();
    assert!(plans.len() >= 5);
    for file in plans {
        let mut raw: Value = serde_json::from_str(&read(&file)).unwrap();
        let fields = raw.as_object_mut().unwrap();
        let expect = fields.remove("expect").unwrap_or("ok".into());
        let fixture = fields.remove("fixture").unwrap();
        assert_eq!(fields.remove("dmon_test"), Some(true.into()));
        let mut plan = InstallPlan::from_json(&raw.to_string()).unwrap();
        let mut disk = match fixture.as_str().unwrap() {
            "windows.qcow2" => Image::new(80, &WINDOWS.replace("100MiB", "260MiB")),
            "small.qcow2" => Image::new(12, ""),
            _ => Image::new(40, ""),
        }
        .disk();
        disk.path = plan.disk.clone(); // /dev/vda inside the VM
        assert_eq!(plan.disk_identity["size"], disk.size, "{}", file.display());
        let sp = planned(&mut plan, &disk);
        assert_eq!(sp.ok(), expect == "ok", "{}: {:?}", file.display(), sp.errors);
        assert!(conf::validate_identity(&plan).is_empty());
    }
}

// ---- real partitioning of image files

#[test]
fn free_space_install_keeps_partitions_and_data() {
    let image = Image::new(80, WINDOWS);
    let (disk, before) = (image.disk(), image.table());
    // stands in for the data of Windows
    let marker: Vec<u8> = (0..1 << 20).map(|i: u32| (i.wrapping_mul(2_654_435_761) >> 13) as u8).collect();
    let mut file = OpenOptions::new().read(true).write(true).open(&image.path).unwrap();
    let at = SeekFrom::Start(disk.partitions[2].start as u64 * 512);
    file.seek(at).unwrap();
    file.write_all(&marker).unwrap();
    let mut p = plan(&disk, "free");
    let sp = planned(&mut p, &disk);
    image.partition(&p, sp).unwrap();
    let after = image.table();
    assert_eq!(after["id"], before["id"]);
    let partitions = |t: &Value| t["partitions"].as_array().unwrap().clone();
    assert_eq!(partitions(&after)[..4], partitions(&before)[..]);
    assert_eq!(partitions(&after).len(), 5); // the ESP is reused: only the root is new
    let mut now = vec![0; marker.len()];
    file.seek(at).unwrap();
    file.read_exact(&mut now).unwrap();
    assert!(now == marker);
    let backups: Vec<_> = fs::read_dir(image.dir.path().join("log")).unwrap().map(|e| e.unwrap().path()).collect();
    assert!(backups.len() == 1 && read(&backups[0]).contains("Basic data"));
    assert_eq!(backups[0].metadata().unwrap().permissions().mode() & 0o777, 0o600);
}

#[test]
fn a_clean_install_writes_a_new_table() {
    let image = Image::new(64, WINDOWS);
    let disk = image.disk();
    let mut p = plan(&disk, "clean");
    let sp = planned(&mut p, &disk);
    image.partition(&p, sp).unwrap();
    let table = image.table();
    let kinds: Vec<_> = table["partitions"].as_array().unwrap().iter().map(|p| p["type"].as_str().unwrap()).collect();
    assert_eq!(kinds, [GPT_ESP, GPT_ROOT_X86_64]);
}

#[test]
fn gaps_in_the_partition_numbers_are_left_alone() {
    let image = Image::new(80, "label: gpt\n1: size=300MiB, type=U\n2: size=10GiB, type=L\n4: size=10GiB, type=L\n");
    let disk = image.disk();
    let mut p = InstallPlan { encrypt: true, ..plan(&disk, "free") };
    let sp = planned(&mut p, &disk);
    image.partition(&p, sp.clone()).unwrap();
    let after = image.disk();
    for step in sp.creates() {
        let made = after.partitions.iter().find(|p| p.number == step.number).unwrap();
        assert_eq!((made.start, made.size, &made.kind), (step.start, step.size, &step.kind));
    }
    assert_eq!(after.partitions.iter().map(|p| p.number).collect::<Vec<_>>(), [1, 2, 4, 5, 6]);
}

#[test]
fn a_disk_that_changed_since_the_review_is_not_touched() {
    let image = Image::new(80, WINDOWS);
    let disk = image.disk();
    let mut p = plan(&disk, "free");
    let sp = planned(&mut p, &disk);
    sfdisk(&["-q", "--append", &image.path], "size=1GiB, type=L\n");
    let table = image.table();
    assert!(image.partition(&p, sp).unwrap_err().to_string().contains("changed since it was reviewed"));
    assert_eq!(image.table(), table);

    let image = Image::new(64, "");
    let disk = image.disk();
    let mut p = plan(&disk, "clean");
    let sp = planned(&mut p, &disk);
    p.disk_identity.insert("serial".into(), "someone-else".into());
    assert!(image.partition(&p, sp).unwrap_err().to_string().contains("not the disk that was reviewed"));
}

// ---- the executor

#[test]
fn only_partitions_chosen_for_it_are_formatted() {
    let image = Image::new(80, "label: gpt\nsize=300MiB, type=U\nsize=30GiB, type=L\nsize=5GiB, type=L\nsize=5GiB, type=L\n");
    let disk = image.disk();
    let path = |i: usize| disk.partitions[i].path.as_str();
    let manual = vec![existing("/boot/efi", "vfat", false, path(0)), existing("/", "ext4", true, path(1)),
                      existing("/scratch", "ext4", true, path(2)), existing("/data", "ext4", false, path(3))];
    let mut p = InstallPlan { manual, ..plan(&disk, "manual") };
    let sp = planned(&mut p, &disk);
    let mut executor = image.executor(&p, sp, true);
    executor.partition().unwrap();
    executor.make_filesystems().unwrap();
    executor.mount().unwrap();
    let commands: Vec<String> = executor.runner.history.iter().map(|c| c.join(" ")).collect();
    let formatted: Vec<&str> = commands.iter().filter(|c| c.starts_with("mkfs")).map(|c| c.rsplit(' ').next().unwrap()).collect();
    assert_eq!(formatted, [path(1), path(2)]);
    let target = text(&executor.target);
    for (i, at) in [(2, "/scratch"), (3, "/data")] {
        assert!(commands.contains(&format!("mount {} {target}{at}", path(i))), "{commands:#?}");
    }
}

#[test]
fn real_disks_are_refused_outside_the_live_environment() {
    if in_live_environment() {
        return;
    }
    let image = Image::new(64, "");
    let disk = image.disk();
    let mut p = plan(&disk, "clean");
    let mut sp = planned(&mut p, &disk);
    sp.disk.is_image = false; // pretend it is a real disk
    assert!(image.executor(&p, sp, false).preflight().unwrap_err().to_string().contains("live environment"));
}

#[test]
fn a_failure_stops_before_the_disk_is_changed() {
    let image = Image::new(64, "");
    let disk = image.disk();
    let mut p = plan(&disk, "clean");
    let sp = planned(&mut p, &disk);
    let mut executor = image.executor(&p, sp, false);
    let tasks: [Task; 2] = [("Checking", |_| fail("offline package is missing")), ("Partitioning", Executor::partition)];
    assert_eq!(executor.perform(&tasks, Box::new(|_, _, _| {})), fail("offline package is missing"));
    assert!(executor.runner.history.is_empty() && image.disk().pttype.is_empty());
    let order: Vec<&str> = Executor::TASKS.iter().map(|t| t.0).take(4).collect();
    assert_eq!(order, ["Checking the target disk", "Checking package availability", "Backing up the partition table", "Partitioning"]);
}

#[test]
fn only_what_the_installer_opened_is_released() {
    let image = Image::new(64, "");
    let disk = image.disk();
    let mut p = plan(&disk, "clean");
    let sp = planned(&mut p, &disk);
    let mut executor = image.executor(&p, sp, true);
    executor.unmount();
    assert!(executor.runner.history.is_empty());
    executor.swaps = vec!["/dev/dmon-test-swap".into()];
    executor.mounted = true;
    executor.luks = vec![Luks { uuid: "1".into(), name: "cryptroot".into() }];
    executor.unmount();
    executor.unmount();
    let target = text(&executor.target);
    assert_eq!(executor.runner.history, [vec!["swapoff", "/dev/dmon-test-swap"], vec!["umount", "-R", &target], vec!["cryptsetup", "close", "cryptroot"]]);
}

#[test]
fn the_final_check_resets_the_machine_id_made_by_package_hooks() {
    let image = Image::new(64, "");
    let disk = image.disk();
    let mut p = plan(&disk, "clean");
    let sp = planned(&mut p, &disk);
    let mut executor = image.executor(&p, sp, false);
    let file = executor.file("etc/machine-id");
    fs::create_dir_all(file.parent().unwrap()).unwrap();
    fs::write(&file, "a".repeat(32) + "\n").unwrap();
    let why = executor.check_target().unwrap_err().to_string();
    assert!(read(&file).is_empty() && file.metadata().unwrap().permissions().mode() & 0o777 == 0o444);
    assert!(why.contains("fstab has no / entry") && !why.contains("machine-id"));
}

#[test]
fn an_offline_install_gets_the_arch_package_lists() {
    let image = Image::new(60, "");
    let disk = image.disk();
    let mut p = plan(&disk, "clean");
    let sp = planned(&mut p, &disk);
    let mut executor = image.executor(&p, sp, false);
    let (lists, sync) = (image.dir.path().join("arch-lists"), executor.file("var/lib/pacman/sync"));
    fs::create_dir_all(&lists).unwrap();
    fs::create_dir_all(&sync).unwrap();
    fs::write(sync.join("dmon-offline.db"), "iso").unwrap();
    // an ISO without them still installs
    executor.package_lists(&lists).unwrap();
    assert!(!sync.join("core.db").exists() && !sync.join("dmon-offline.db").exists());
    for name in ["core.db", "extra.db"] {
        fs::write(lists.join(name), name).unwrap();
    }
    executor.package_lists(&lists).unwrap();
    assert_eq!(read(&sync.join("extra.db")), "extra.db");
}

#[test]
fn commands_report_what_went_wrong() {
    let mut runner = Runner::default();
    assert_eq!(runner.run(&["cat"], Some("top secret")).unwrap(), "top secret");
    assert_eq!(runner.run(&["sh", "-c", "echo one; echo two >&2; exit 3"], None), fail("sh failed (3): two"));
    assert!(runner.run(&["dmon-no-such-program"], None).unwrap_err().to_string().contains("could not be started"));
    assert!(!runner.try_run(&["false"], None).unwrap().ok);
    assert!(!format!("{:?}", runner.history).contains("top secret"));
}
