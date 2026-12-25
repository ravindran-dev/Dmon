//! Hardware discovery. Read-only: nothing here writes to any device.
//!
//! Disks come from `lsblk` (metadata, mounts, holders) merged with `sfdisk -J`
//! (exact partition geometry in sectors). sfdisk needs read access to the device,
//! so geometry is only complete when run as root (the live environment). Disk
//! image files (VM fixtures, tests) are read the same way, without root.
use crate::model::{ALIGN, Disk, FreeRegion, Partition};
use regex::Regex;
use serde::Serialize;
use serde_json::Value;
use std::fs;
use std::io::Read;
use std::net::{TcpStream, ToSocketAddrs};
use std::os::unix::fs::MetadataExt;
use std::path::Path;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

const COLUMNS: &str = "NAME,PATH,SIZE,TYPE,TRAN,RM,HOTPLUG,ROTA,RO,MODEL,SERIAL,WWN,PTTYPE,PTUUID,FSTYPE,\
                       LABEL,UUID,PARTLABEL,PARTTYPE,PARTN,MOUNTPOINTS,LOG-SEC,PKNAME";

fn complex_storage(fstype: &str) -> Option<&'static str> {
    Some(match fstype {
        "LVM2_member" => "LVM physical volume",
        "linux_raid_member" => "software RAID member",
        "crypto_LUKS" => "LUKS-encrypted volume",
        "BitLocker" => "BitLocker-encrypted volume",
        "zfs_member" => "ZFS pool member",
        "bcache" => "bcache device",
        _ => return None,
    })
}

/// What a program printed, unless it failed or took longer than 20 seconds.
fn output(program: &str, args: &[&str]) -> Option<String> {
    let mut child = Command::new(program).args(args).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::null()).spawn().ok()?;
    let mut stdout = child.stdout.take()?;
    let reader = std::thread::spawn(move || {
        let mut text = Vec::new();
        stdout.read_to_end(&mut text).map(|_| text)
    });
    let started = Instant::now();
    let status = loop {
        match child.try_wait().ok()? {
            Some(status) => break status,
            None if started.elapsed() > Duration::from_secs(20) => {
                let _ = child.kill();
                let _ = child.wait();
                return None;
            }
            None => std::thread::sleep(Duration::from_millis(5)),
        }
    };
    let text = reader.join().ok()?.ok()?;
    status.success().then(|| String::from_utf8_lossy(&text).into_owned())
}

fn json(program: &str, args: &[&str]) -> Option<Value> {
    serde_json::from_str(&output(program, args)?).ok()
}

// JSON fields that may be missing, null, or numbers written as text
fn text(node: &Value, key: &str) -> String {
    node[key].as_str().unwrap_or_default().to_string()
}

fn int(node: &Value, key: &str) -> Option<i64> {
    node[key].as_i64().or_else(|| node[key].as_str()?.trim().parse().ok())
}

fn flag(node: &Value, key: &str) -> bool {
    node[key].as_bool().unwrap_or_else(|| int(node, key).is_some_and(|n| n != 0))
}

fn list<'a>(node: &'a Value, key: &str) -> &'a [Value] {
    node[key].as_array().map_or(&[], Vec::as_slice)
}

/// Aligned gaps of at least 1 MiB between partitions, within the usable sectors.
pub fn free_regions(first: i64, last: i64, partitions: &[Partition], sector: i64) -> Vec<FreeRegion> {
    let align = (ALIGN / sector).max(1);
    let mut spans: Vec<(i64, i64)> = partitions.iter().map(|p| (p.start, p.end())).collect();
    spans.sort();
    spans.push((last + 1, last + 1));
    let mut cursor = first;
    let mut free = Vec::new();
    for (start, end) in spans {
        let from = (cursor + align - 1) / align * align;
        let to = start / align * align;
        if to - from >= align {
            free.push(FreeRegion { start: from, size: to - from });
        }
        cursor = cursor.max(end);
    }
    free
}

/// Fill in geometry, partitions and free regions from `sfdisk -J`.
fn add_table(data: &Value, disk: &mut Disk) {
    let table = &data["partitiontable"];
    disk.pttype = text(table, "label");
    disk.ptuuid = text(table, "id");
    disk.sector_size = int(table, "sectorsize").filter(|s| *s > 0).unwrap_or(disk.sector_size);
    disk.first_lba = int(table, "firstlba").unwrap_or(2048);
    disk.last_lba = int(table, "lastlba").unwrap_or(disk.size / disk.sector_size - 1);
    let mut partitions: Vec<Partition> = Vec::new();
    for raw in list(table, "partitions") {
        let node = text(raw, "node");
        let digits = node.len() - node.trim_end_matches(|c: char| c.is_ascii_digit()).len();
        let number = node[node.len() - digits..].parse().unwrap_or(partitions.len() as i64 + 1);
        // what lsblk knows about it
        let known = disk.partitions.iter().find(|p| p.number == number).cloned();
        let known = known.unwrap_or_else(|| Partition { path: node, ..Default::default() });
        let name = text(raw, "name");
        partitions.push(Partition {
            number,
            start: int(raw, "start").unwrap_or(0),
            size: int(raw, "size").unwrap_or(0),
            kind: text(raw, "type").to_uppercase(),
            partlabel: if name.is_empty() { known.partlabel } else { name },
            bootable: flag(raw, "bootable"),
            ..known
        });
    }
    disk.free = free_regions(disk.first_lba, disk.last_lba, &partitions, disk.sector_size);
    disk.partitions = partitions;
}

/// A disk without a partition table: all of it is available for a new GPT.
fn all_free(disk: &mut Disk) {
    disk.first_lba = 2048;
    disk.last_lba = disk.size / disk.sector_size - 34; // GPT backup header at the end
    disk.free = free_regions(disk.first_lba, disk.last_lba, &[], disk.sector_size);
}

/// A disk image file as a disk (VM fixtures and tests; no root needed).
pub fn read_image(path: &str) -> Result<Disk, String> {
    let meta = fs::metadata(path).map_err(|e| format!("{path}: {e}"))?;
    let mut disk = Disk {
        path: path.into(), size: meta.len() as i64, model: "disk image".into(), is_image: true, serial: format!("inode-{}", meta.ino()),
        ..Default::default()
    };
    match json("sfdisk", &["-J", path]) {
        Some(table) => {
            add_table(&table, &mut disk);
            for partition in &mut disk.partitions {
                partition.path = format!("{path}#{}", partition.number);
            }
        }
        None => all_free(&mut disk),
    }
    Ok(disk)
}

/// Device paths and UUIDs that hold the running live system.
fn live_medium() -> Vec<String> {
    let cmdline = fs::read_to_string("/proc/cmdline").unwrap_or_default();
    let option = Regex::new(r"\b(?:archisosearchuuid|archisodevice|img_dev)=(\S+)").unwrap();
    let mut ids: Vec<String> = option.captures_iter(&cmdline).map(|m| m[1].trim_start_matches("UUID=").to_string()).collect();
    for mount in ["/run/archiso/bootmnt", "/run/archiso/img_dev"] {
        ids.extend(output("findmnt", &["-n", "-o", "SOURCE", mount]).map(|s| s.trim().to_string()).filter(|s| !s.is_empty()));
    }
    ids
}

/// Where the volumes on top of a partition are mounted, however deep.
fn mounts_above(node: &Value, out: &mut Vec<String>) {
    for holder in list(node, "children") {
        out.extend(mountpoints(holder));
        mounts_above(holder, out);
    }
}

fn mountpoints(node: &Value) -> impl Iterator<Item = String> + '_ {
    list(node, "mountpoints").iter().filter_map(Value::as_str).filter(|m| !m.is_empty()).map(String::from)
}

fn disks_from(data: &Value, live: &[String]) -> Vec<Disk> {
    let mut disks = Vec::new();
    for dev in list(data, "blockdevices") {
        let name = text(dev, "name");
        if dev["type"] != "disk" || ["zram", "loop", "sr", "ram"].iter().any(|p| name.starts_with(p)) {
            continue;
        }
        let is_live = |node: &Value| ["path", "uuid", "ptuuid"].iter().any(|k| node[*k].as_str().is_some_and(|v| live.iter().any(|l| l == v)));
        let mut disk = Disk {
            path: text(dev, "path"), size: int(dev, "size").unwrap_or(0), sector_size: int(dev, "log-sec").filter(|s| *s > 0).unwrap_or(512),
            model: text(dev, "model").trim().into(), serial: text(dev, "serial").trim().into(), wwn: text(dev, "wwn"),
            transport: text(dev, "tran"), removable: flag(dev, "rm") || flag(dev, "hotplug"), rotational: flag(dev, "rota"),
            readonly: flag(dev, "ro"), pttype: text(dev, "pttype"), ptuuid: text(dev, "ptuuid"), live_medium: is_live(dev),
            ..Default::default()
        };
        // a filesystem, LUKS or LVM directly on the disk
        disk.mountpoints.extend(mountpoints(dev));
        if let Some(what) = complex_storage(&text(dev, "fstype")) {
            disk.holders.push(format!("{}: {what}", disk.path));
        }
        for holder in list(dev, "children").iter().filter(|c| c["type"] != "part") {
            disk.holders.push(format!("{}: in use by {} {}", disk.path, text(holder, "type"), text(holder, "name")));
            disk.mountpoints.extend(mountpoints(holder));
            mounts_above(holder, &mut disk.mountpoints);
        }
        for child in list(dev, "children").iter().filter(|c| c["type"] == "part") {
            let mut partition = Partition {
                path: text(child, "path"), number: int(child, "partn").unwrap_or(0), kind: text(child, "parttype").to_uppercase(),
                fstype: text(child, "fstype"), label: text(child, "label"), uuid: text(child, "uuid"), partlabel: text(child, "partlabel"),
                mountpoints: mountpoints(child).collect(), ..Default::default()
            };
            disk.live_medium |= live.contains(&partition.path) || live.contains(&partition.uuid)
                || partition.mountpoints.iter().any(|m| m.starts_with("/run/archiso"));
            if let Some(what) = complex_storage(&partition.fstype) {
                disk.holders.push(format!("{}: {what}", partition.path));
            }
            for holder in list(child, "children") {
                disk.holders.push(format!("{}: in use by {} {}", partition.path, text(holder, "type"), text(holder, "name")));
            }
            mounts_above(child, &mut partition.mountpoints);
            disk.partitions.push(partition);
        }
        disks.push(disk);
    }
    disks
}

pub fn list_disks() -> Vec<Disk> {
    let Some(data) = json("lsblk", &["-J", "-b", "-o", COLUMNS]) else { return Vec::new() };
    let mut disks = disks_from(&data, &live_medium());
    for disk in &mut disks {
        if !disk.pttype.is_empty() {
            if let Some(table) = json("sfdisk", &["-J", &disk.path]) {
                add_table(&table, disk);
            }
        } else if disk.partitions.is_empty() {
            all_free(disk);
        }
    }
    disks
}

#[derive(Clone, Debug, Default, Serialize)]
pub struct Gpu {
    pub vendor: String,
    pub id: String,
    pub slot: String,
}

#[derive(Clone, Debug, Default, Serialize)]
pub struct Hardware {
    /// uefi or bios
    pub firmware: String,
    /// 64 or 32 (UEFI only)
    pub efi_bits: i64,
    pub secure_boot: Option<bool>,
    /// intel, amd, other
    pub cpu_vendor: String,
    pub cpu_model: String,
    /// bytes
    pub memory: i64,
    pub gpus: Vec<Gpu>,
    pub battery: bool,
    pub bluetooth: bool,
    pub wireless: bool,
    /// as systemd-detect-virt says, "" on real hardware
    #[serde(rename = "virtual")]
    pub virtual_machine: String,
    #[serde(skip)]
    pub disks: Vec<Disk>,
}

impl Hardware {
    pub fn gpu_vendors(&self) -> Vec<String> {
        let mut vendors: Vec<String> = self.gpus.iter().map(|g| g.vendor.clone()).collect();
        vendors.sort();
        vendors.dedup();
        vendors
    }

    pub fn uefi(&self) -> bool {
        self.firmware == "uefi"
    }
}

fn names(dir: &str) -> Vec<String> {
    let entries = fs::read_dir(dir).into_iter().flatten().flatten();
    let mut names: Vec<String> = entries.map(|e| e.file_name().to_string_lossy().into_owned()).collect();
    names.sort();
    names
}

pub fn detect() -> Hardware {
    let mut hw = Hardware { firmware: "bios".into(), ..Default::default() };
    let efi = Path::new("/sys/firmware/efi");
    if efi.is_dir() {
        hw.firmware = "uefi".into();
        hw.efi_bits = fs::read_to_string(efi.join("fw_platform_size")).ok().and_then(|b| b.trim().parse().ok()).unwrap_or(64);
        let variable = names("/sys/firmware/efi/efivars").into_iter().find(|n| n.starts_with("SecureBoot-"));
        hw.secure_boot = variable.and_then(|v| fs::read(efi.join("efivars").join(v)).ok()).and_then(|v| v.last().map(|b| *b == 1));
    }
    let find = |text: &str, pattern: &str| Regex::new(pattern).ok()?.captures(text).map(|m| m[1].trim().to_string());
    if let Ok(cpu) = fs::read_to_string("/proc/cpuinfo") {
        hw.cpu_vendor = match find(&cpu, r"vendor_id\s*:\s*(\S+)").as_deref() {
            Some("GenuineIntel") => "intel",
            Some("AuthenticAMD") => "amd",
            _ => "other",
        }
        .into();
        hw.cpu_model = find(&cpu, r"model name\s*:\s*(.+)").unwrap_or_default();
    }
    let memory = fs::read_to_string("/proc/meminfo").unwrap_or_default();
    hw.memory = find(&memory, r"MemTotal:\s+(\d+) kB").and_then(|kib| kib.parse::<i64>().ok()).unwrap_or(0) * 1024;
    for slot in names("/sys/bus/pci/devices") {
        let read = |name: &str| fs::read_to_string(format!("/sys/bus/pci/devices/{slot}/{name}")).map(|t| t.trim().to_string());
        let (Ok(class), Ok(vendor), Ok(device)) = (read("class"), read("vendor"), read("device")) else { continue };
        if class.starts_with("0x03") {
            let name = match vendor.as_str() {
                "0x8086" => "intel",
                "0x1002" => "amd",
                "0x10de" => "nvidia",
                "0x1af4" => "virtio",
                "0x1234" => "qemu",
                "0x15ad" => "vmware",
                "0x80ee" => "virtualbox",
                "0x1b36" => "qxl",
                other => other,
            };
            hw.gpus.push(Gpu { vendor: name.into(), id: format!("{vendor}:{device}"), slot });
        }
    }
    hw.battery = names("/sys/class/power_supply").iter().any(|n| n.starts_with("BAT"));
    hw.bluetooth = !names("/sys/class/bluetooth").is_empty();
    hw.wireless = names("/sys/class/net").iter().any(|n| Path::new("/sys/class/net").join(n).join("wireless").exists());
    hw.virtual_machine = output("systemd-detect-virt", &[]).unwrap_or_default().trim().into();
    hw.disks = list_disks();
    hw
}

/// Whether the Arch servers answer. Asked in a thread: with a name server that is
/// down, looking up the address alone can take minutes.
pub fn internet_ok() -> bool {
    let (tell, answer) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let addresses = "archlinux.org:443".to_socket_addrs().into_iter().flatten();
        let _ = tell.send(addresses.into_iter().any(|a| TcpStream::connect_timeout(&a, Duration::from_secs(2)).is_ok()));
    });
    answer.recv_timeout(Duration::from_secs(5)).unwrap_or(false)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn free_space_is_aligned() {
        let part = |start, size| Partition { start, size, ..Default::default() };
        let free = free_regions(34, 10_000_000, &[part(206_849, 1000), part(2048, 204_800)], 512);
        assert!(free.iter().all(|r| r.start % 2048 == 0 && r.size >= 2048));
        assert_eq!(free, [FreeRegion { start: 208_896, size: 9_998_336 - 208_896 }]);
        assert_eq!(free_regions(2048, 100, &[], 512), []);
    }

    #[test]
    fn mounts_and_the_live_medium_are_found() {
        let lvm = json!({"name": "vg-root", "type": "lvm", "mountpoints": ["/mnt/x"]});
        let crypt = json!({"name": "luks", "type": "crypt", "mountpoints": [null], "children": [lvm.clone()]});
        let data = json!({"blockdevices": [
            {"name": "sda", "path": "/dev/sda", "type": "disk", "size": 5, "rm": true, "log-sec": 512, "pttype": "gpt", "children": [
                {"name": "sda1", "path": "/dev/sda1", "type": "part", "partn": 1, "fstype": "crypto_LUKS", "children": [crypt]}]},
            {"name": "sdb", "path": "/dev/sdb", "type": "disk", "children": [
                {"name": "sdb1", "path": "/dev/sdb1", "type": "part", "uuid": "2026-12-01", "mountpoints": [null]}]},
            {"name": "sdc", "path": "/dev/sdc", "type": "disk", "uuid": null},
            {"name": "sdd", "path": "/dev/sdd", "type": "disk", "fstype": "LVM2_member", "mountpoints": [null], "children": [lvm]},
            {"name": "sde", "path": "/dev/sde", "type": "disk", "fstype": "ext4", "mountpoints": ["/mnt/usb"]},
            {"name": "loop0", "path": "/dev/loop0", "type": "disk"}]});
        let disks = disks_from(&data, &["2026-12-01".to_string()]);
        assert_eq!(disks.iter().map(|d| d.live_medium).collect::<Vec<_>>(), [false, true, false, false, false]);
        assert_eq!(disks[0].mounted(), ["/mnt/x"]);
        assert!(disks[0].external() && disks[0].holders.len() == 2);
        assert!(disks[3].mounted() == ["/mnt/x"] && disks[3].holders.len() == 2);
        assert_eq!(disks[4].mounted(), ["/mnt/usb"]);
    }
}
