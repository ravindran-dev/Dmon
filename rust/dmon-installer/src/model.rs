//! Disks as discovered, the declarative plan, and secrets.
//!
//! The plan is plain data: it can be saved, reviewed and replayed, and it never
//! contains a password. Passwords live only in `Secrets`, which cannot be
//! serialised or printed.
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};

pub const MIB: i64 = 1024 * 1024;
pub const GIB: i64 = 1024 * MIB;
/// partition alignment
pub const ALIGN: i64 = MIB;

// GPT partition type GUIDs (Discoverable Partitions Specification)
pub const GPT_ESP: &str = "C12A7328-F81F-11D2-BA4B-00A0C93EC93B";
pub const GPT_BIOS_BOOT: &str = "21686148-6449-6E6F-744E-656564454649";
pub const GPT_ROOT_X86_64: &str = "4F68BCE3-E8CD-4DB1-96E7-FBCAF984B709";
pub const GPT_HOME: &str = "933AC7E1-2EB4-4F13-B844-0E14E2AEF915";
pub const GPT_LINUX: &str = "0FC63DAF-8483-4772-8E79-3D69D8477DE4";
const GPT_MS_BASIC: &str = "EBD0A0A2-B9E5-4433-87C0-68B6B72699C7";
const GPT_MS_RESERVED: &str = "E3C9E316-0B5C-4DB8-817D-F92DF00215AE";
const GPT_WIN_RECOVERY: &str = "DE94BBA4-06D1-4D40-A16A-BFD50179D6AC";

pub fn human(bytes: i64) -> String {
    for (unit, size) in [("TiB", 1024 * GIB), ("GiB", GIB), ("MiB", MIB), ("KiB", 1024)] {
        if bytes.abs() >= size {
            return format!("{:.1} {unit}", bytes as f64 / size as f64);
        }
    }
    format!("{bytes} B")
}

/// '512M', '20G', '1.5T', '30GiB' -> bytes.
pub fn parse_size(text: &str) -> Option<i64> {
    let text = text.trim().to_uppercase();
    let text = text.strip_suffix("IB").unwrap_or(&text);
    let text = text.strip_suffix('B').unwrap_or(text);
    let unit = match text.chars().last()? {
        'K' => 1024,
        'M' => MIB,
        'G' => GIB,
        'T' => 1024 * GIB,
        _ => return text.parse().ok(),
    };
    let size = text[..text.len() - 1].trim().parse::<f64>().ok()? * unit as f64;
    (size.is_finite() && size.abs() < i64::MAX as f64).then_some(size as i64)
}

/// Text in quotes, for messages.
pub fn quoted(text: &str) -> String {
    let quote = if text.contains('\'') && !text.contains('"') { '"' } else { '\'' };
    let mut out = String::from(quote);
    for c in text.chars() {
        match c {
            '\\' => out += "\\\\",
            c if c == quote => out.extend(['\\', c]),
            c if c.is_control() => out.extend(c.escape_default()),
            c => out.push(c),
        }
    }
    out.push(quote);
    out
}

#[derive(Clone, Debug, Default, Serialize)]
pub struct Partition {
    /// /dev/nvme0n1p3, or "<image>#3" for disk images
    pub path: String,
    pub number: i64,
    /// sectors
    pub start: i64,
    /// sectors
    pub size: i64,
    /// GPT GUID or MBR id, upper case
    #[serde(rename = "type")]
    pub kind: String,
    pub fstype: String,
    pub label: String,
    pub uuid: String,
    pub partlabel: String,
    pub mountpoints: Vec<String>,
    pub bootable: bool,
}

impl Partition {
    /// exclusive
    pub fn end(&self) -> i64 {
        self.start + self.size
    }

    pub fn is_esp(&self) -> bool {
        self.kind.eq_ignore_ascii_case(GPT_ESP) || self.kind.eq_ignore_ascii_case("EF")
    }

    pub fn describe(&self) -> String {
        let is = |kind: &str| self.kind.eq_ignore_ascii_case(kind);
        let fs = self.fstype.as_str();
        let what = match fs {
            _ if self.is_esp() => "EFI system",
            _ if is(GPT_MS_BASIC) => "Windows data",
            "ntfs" | "BitLocker" => "Windows data",
            _ if is(GPT_MS_RESERVED) => "Microsoft reserved",
            _ if is(GPT_WIN_RECOVERY) => "Windows recovery",
            "ext4" | "btrfs" | "xfs" | "f2fs" => "Linux",
            "LVM2_member" => "LVM",
            "linux_raid_member" => "RAID",
            "crypto_LUKS" => "encrypted",
            _ => "",
        };
        let mut tags = Vec::new();
        if !what.is_empty() {
            tags.push(what.to_string());
        }
        if !self.label.is_empty() {
            tags.push(quoted(&self.label));
        }
        let kind = if fs.is_empty() { "unformatted" } else { fs };
        if tags.is_empty() { kind.into() } else { format!("{kind} · {}", tags.join(", ")) }
    }
}

/// Aligned unallocated space, in sectors.
#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
pub struct FreeRegion {
    pub start: i64,
    pub size: i64,
}

impl FreeRegion {
    pub fn end(&self) -> i64 {
        self.start + self.size
    }

    pub fn holds(&self, sector: i64) -> bool {
        (self.start..self.end()).contains(&sector)
    }
}

#[derive(Clone, Debug, Serialize)]
pub struct Disk {
    pub path: String,
    /// bytes
    pub size: i64,
    pub sector_size: i64,
    pub model: String,
    pub serial: String,
    pub wwn: String,
    /// nvme, sata, usb, virtio, ...
    pub transport: String,
    pub removable: bool,
    pub rotational: bool,
    pub readonly: bool,
    /// gpt, dos, "" (none)
    pub pttype: String,
    pub ptuuid: String,
    pub first_lba: i64,
    /// inclusive, 0 = unknown
    pub last_lba: i64,
    pub partitions: Vec<Partition>,
    /// of a filesystem on the whole disk, without partitions
    pub mountpoints: Vec<String>,
    pub free: Vec<FreeRegion>,
    /// a disk image file (tests, VM fixtures)
    pub is_image: bool,
    pub live_medium: bool,
    /// lvm/raid/crypt notes
    pub holders: Vec<String>,
}

impl Default for Disk {
    fn default() -> Disk {
        Disk {
            path: String::new(), size: 0, sector_size: 512, model: String::new(), serial: String::new(), wwn: String::new(),
            transport: String::new(), removable: false, rotational: false, readonly: false, pttype: String::new(),
            ptuuid: String::new(), first_lba: 2048, last_lba: 0, partitions: Vec::new(), mountpoints: Vec::new(), free: Vec::new(), is_image: false,
            live_medium: false, holders: Vec::new(),
        }
    }
}

impl Disk {
    pub fn external(&self) -> bool {
        self.transport == "usb" || self.removable
    }

    /// What must still match right before a destructive operation.
    pub fn identity(&self) -> Map<String, Value> {
        let identity = json!({"path": self.path, "size": self.size, "serial": self.serial, "wwn": self.wwn, "model": self.model});
        identity.as_object().cloned().unwrap_or_default()
    }

    pub fn mounted(&self) -> Vec<&str> {
        self.mountpoints.iter().chain(self.partitions.iter().flat_map(|p| &p.mountpoints)).filter(|m| !m.is_empty()).map(String::as_str).collect()
    }

    pub fn title(&self) -> String {
        let mut bits = vec![self.path.clone(), human(self.size)];
        if !self.model.is_empty() {
            bits.push(self.model.clone());
        }
        if !self.transport.is_empty() {
            bits.push(self.transport.to_uppercase());
        }
        if !self.serial.is_empty() {
            bits.push(format!("S/N {}", self.serial));
        }
        bits.join("  ")
    }
}

/// Manual mode: one existing partition, or one new partition in a free region.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ManualAssignment {
    /// "/", "/home", "/boot", "/boot/efi", "swap", ...
    pub mountpoint: String,
    /// ext4, btrfs, vfat, swap
    pub fstype: String,
    pub format: bool,
    /// existing partition path, or "" for new
    #[serde(default)]
    pub partition: String,
    /// sectors (new partitions only)
    #[serde(default)]
    pub new_start: i64,
    #[serde(default)]
    pub new_size: i64,
    #[serde(default)]
    pub encrypt: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct UserAccount {
    pub username: String,
    pub full_name: String,
    pub admin: bool,
}

impl Default for UserAccount {
    fn default() -> UserAccount {
        UserAccount { username: String::new(), full_name: String::new(), admin: true }
    }
}

/// Everything the installer will do, minus secrets. Saved as JSON.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct InstallPlan {
    pub plan_version: i64,
    pub language: String,
    /// console keymap
    pub keyboard: String,
    /// Wayland/X keyboard layout
    pub xkb_layout: String,
    pub timezone: String,
    pub mirror_region: String,
    pub hostname: String,
    pub user: UserAccount,
    /// false = root account locked, the administrator uses sudo
    pub root_password: bool,
    pub kernel: String,
    /// auto, mesa, nvidia-open
    pub gpu_driver: String,
    /// minimal, standard, developer, creator, gaming
    pub profile: String,
    pub extra_packages: Vec<String>,
    pub storage_mode: String,
    pub disk: String,
    pub disk_identity: Map<String, Value>,
    /// free mode: start sector of the chosen region
    pub free_region_start: i64,
    pub filesystem: String,
    pub btrfs_compress: String,
    /// 0 = home inside root
    pub separate_home_gib: i64,
    pub encrypt: bool,
    /// none, zram, file
    pub swap: String,
    pub swap_file_gib: i64,
    pub manual: Vec<ManualAssignment>,
    pub bootloader: String,
    pub os_prober: bool,
    /// auto, offline, online
    pub install_source: String,
    /// uefi, bios (filled in from the hardware)
    pub firmware: String,
    /// such as "ttyS0,115200": extra serial console (VM tests, servers)
    pub kernel_console: String,
}

impl Default for InstallPlan {
    fn default() -> InstallPlan {
        InstallPlan {
            plan_version: 1, language: "en_US.UTF-8".into(), keyboard: "us".into(), xkb_layout: "us".into(), timezone: "UTC".into(),
            mirror_region: String::new(), hostname: "dmon".into(), user: UserAccount::default(), root_password: false,
            kernel: "linux".into(), gpu_driver: "auto".into(), profile: "standard".into(), extra_packages: Vec::new(),
            storage_mode: "clean".into(), disk: String::new(), disk_identity: Map::new(), free_region_start: 0,
            filesystem: "ext4".into(), btrfs_compress: "zstd:3".into(), separate_home_gib: 0, encrypt: false, swap: "zram".into(),
            swap_file_gib: 0, manual: Vec::new(), bootloader: "grub".into(), os_prober: false, install_source: "auto".into(),
            firmware: "uefi".into(), kernel_console: String::new(),
        }
    }
}

impl InstallPlan {
    pub fn to_json(&self) -> String {
        // through Value, which sorts the keys
        serde_json::to_value(self).map(|v| format!("{v:#}")).unwrap_or_default()
    }

    pub fn from_json(text: &str) -> Result<InstallPlan, String> {
        let raw: Value = serde_json::from_str(text).map_err(|e| format!("the plan is not valid JSON: {e}"))?;
        if raw["plan_version"] != 1 {
            return Err(format!("unsupported plan_version {}", raw["plan_version"]));
        }
        if let Some(banned) = ["password", "passphrase", "root_password_value", "luks_passphrase"].iter().find(|b| raw.get(**b).is_some()) {
            return Err(format!("plans must not contain secrets ({banned})"));
        }
        serde_json::from_value(raw).map_err(|e| format!("invalid plan: {e}"))
    }
}

/// Passwords, held in memory only.
#[derive(Clone, Default)]
pub struct Secrets {
    pub user: String,
    pub root: String,
    pub luks: String,
}

impl Secrets {
    pub fn values(&self) -> impl Iterator<Item = &str> {
        [&self.user, &self.root, &self.luks].into_iter().map(String::as_str).filter(|s| !s.is_empty())
    }

    /// {"user": ..., "root": ..., "luks": ...}, each one optional
    pub fn from_json(text: &str) -> Result<Secrets, String> {
        // serde's message could quote a password
        let raw: Value = serde_json::from_str(text).map_err(|_| "the secrets are not valid JSON")?;
        let get = |name: &str| match &raw[name] {
            Value::Null => Ok(String::new()),
            Value::String(s) => Ok(s.clone()),
            _ => Err("passwords and passphrases must be text"),
        };
        Ok(Secrets { user: get("user")?, root: get("root")?, luks: get("luks")? })
    }
}

impl std::fmt::Debug for Secrets {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        f.write_str("Secrets(<redacted>)")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_plan_survives_saving_and_holds_no_secrets() {
        let mut plan = InstallPlan::default();
        plan.user.username = "alex".into();
        plan.manual = vec![ManualAssignment { mountpoint: "/".into(), fstype: "ext4".into(), format: true, partition: "/dev/x1".into(), ..Default::default() }];
        assert_eq!(InstallPlan::from_json(&plan.to_json()).unwrap(), plan);
        let with = |key: &str, value: Value| {
            let mut raw: Value = serde_json::from_str(&plan.to_json()).unwrap();
            raw[key] = value;
            InstallPlan::from_json(&raw.to_string())
        };
        assert!(with("passphrase", json!("x")).unwrap_err().contains("secrets"));
        assert!(with("plan_version", json!(9)).unwrap_err().contains("unsupported"));
        assert!(with("surprise", json!(1)).unwrap_err().contains("surprise"));
        assert!(InstallPlan::from_json("{}").is_err());
    }

    #[test]
    fn secrets_are_never_printed() {
        let secrets = Secrets { user: "userpw".into(), root: String::new(), luks: "lukspw".into() };
        assert!(!format!("{secrets:?}").contains("pw"));
        assert_eq!(secrets.values().count(), 2);
        assert!(!Secrets::from_json(r#"{"user": "hunter2"#).unwrap_err().contains("hunter2"));
        assert!(Secrets::from_json(r#"{"user": 5}"#).is_err());
    }

    #[test]
    fn sizes() {
        assert_eq!([parse_size("512M"), parse_size("1.5T"), parse_size("30GiB"), parse_size(" 7 ")], [Some(512 * MIB), Some(1536 * GIB), Some(30 * GIB), Some(7)]);
        assert_eq!([parse_size(""), parse_size("G"), parse_size("lots"), parse_size("1e300T")], [None; 4]);
        assert_eq!([human(0), human(1536), human(40 * GIB)], ["0 B", "1.5 KiB", "40.0 GiB"]);
    }
}
