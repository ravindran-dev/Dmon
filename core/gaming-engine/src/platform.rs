use serde::Serialize;
use serde_json::Value;
use std::env;
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::LazyLock;

pub const APP_ID: &str = "org.dmon.Gaming";
pub const FPS: &[i64] = &[30, 45, 60, 90, 120, 144, 165, 240];
pub const STORE: &str = "https://store.steampowered.com/";
pub const CLOUD: &str = "https://www.xbox.com/play";
pub const FORTNITE_CLOUD: &str = "https://www.xbox.com/play/games/fortnite/BT5P2X999VH2";
pub const FORTNITE_LINUX: &str =
    "https://www.epicgames.com/help/c-34254770/c-38015632/can-i-play-fortnite-on-linux-a22610900";

pub fn home() -> PathBuf {
    gtk::glib::home_dir()
}
pub fn config() -> PathBuf {
    gtk::glib::user_config_dir()
}
pub fn data() -> PathBuf {
    gtk::glib::user_data_dir()
}
pub fn state() -> PathBuf {
    env::var_os("XDG_STATE_HOME")
        .filter(|item| !item.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| home().join(".local/state"))
        .join("dmon")
}
pub fn cache() -> PathBuf {
    gtk::glib::user_cache_dir().join("dmon")
}
pub fn settings_path() -> PathBuf {
    config().join("dmon/gaming.json")
}
pub fn epic_logs() -> PathBuf {
    state().join("gaming-downloads")
}
pub fn legendary_path() -> PathBuf {
    env::var_os("LEGENDARY_CONFIG_PATH")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| config().join("legendary"))
}
pub fn assets() -> &'static Path {
    static ASSETS: LazyLock<PathBuf> = LazyLock::new(|| {
        [
            data().join("dmon/assets/gaming"),
            PathBuf::from("/usr/share/dmon/assets/gaming"),
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets/gaming"),
        ]
        .into_iter()
        .find(|p| p.join("dashboard.css").is_file())
        .unwrap_or_default()
    });
    ASSETS.as_path()
}
pub fn read(path: impl AsRef<Path>) -> String {
    fs::read_to_string(path)
        .unwrap_or_default()
        .trim()
        .to_owned()
}
pub fn read_json(path: impl AsRef<Path>) -> Value {
    fs::File::open(path)
        .ok()
        .and_then(|f| serde_json::from_reader(f).ok())
        .unwrap_or(Value::Null)
}
pub fn dirs(path: impl AsRef<Path>) -> Vec<PathBuf> {
    let mut list: Vec<_> = fs::read_dir(path)
        .into_iter()
        .flatten()
        .filter_map(Result::ok)
        .map(|entry| entry.path())
        .collect();
    list.sort();
    list
}
pub fn which(program: &str) -> Option<PathBuf> {
    fn executable(path: &Path) -> bool {
        path.metadata()
            .is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
    }
    let path = Path::new(program);
    if program.contains('/') {
        return executable(path).then(|| path.to_owned());
    }
    env::split_paths(&env::var_os("PATH")?)
        .map(|root| root.join(program))
        .find(|p| executable(p))
}

pub fn run(args: &[&str]) -> String {
    Command::new("timeout")
        .arg("2")
        .args(args)
        .env("LC_ALL", "C")
        .stderr(Stdio::null())
        .output()
        .ok()
        .filter(|result| result.status.success())
        .map(|result| String::from_utf8_lossy(&result.stdout).trim().to_owned())
        .unwrap_or_default()
}

pub fn steam_roots() -> Vec<PathBuf> {
    let mut roots = Vec::new();
    for path in [
        data().join("Steam"),
        home().join(".steam/steam"),
        home().join(".steam/root"),
        home().join(".var/app/com.valvesoftware.Steam/.local/share/Steam"),
    ] {
        if path.join("steamapps").is_dir()
            && let Ok(path) = path.canonicalize()
            && !roots.contains(&path)
        {
            roots.push(path);
        }
    }
    roots
}

pub fn profile_name(id: &str) -> &'static str {
    match id {
        "balanced" => "Balanced",
        "performance" => "Performance",
        "power-saver" => "Power Saver",
        _ => "Unavailable",
    }
}
pub fn profiles() -> (String, Vec<String>) {
    let mut current = String::new();
    let mut choices = vec![];
    for line in run(&["powerprofilesctl", "list"]).lines() {
        let row = line.trim();
        let name = row.trim_start_matches('*').trim().trim_end_matches(':');
        if row.ends_with(':') && matches!(name, "balanced" | "performance" | "power-saver") {
            if row.starts_with('*') {
                current = name.to_owned();
            }
            choices.push(name.to_owned());
        }
    }
    (current, choices)
}

#[derive(Clone, Serialize)]
pub struct Gpu {
    pub name: String,
    pub device: PathBuf,
    pub vendor: String,
    pub driver: String,
    pub boot_vga: bool,
}

// The PCI ID database gives us the model without reading PCI configuration
// space, which can resume a device. This runs on every hardware refresh.
fn gpu_model(vendor: &str, device: &str) -> Option<&'static str> {
    static PCI_IDS: LazyLock<String> = LazyLock::new(|| {
        ["/usr/share/hwdata/pci.ids", "/usr/share/misc/pci.ids", "/usr/share/pci.ids"]
            .into_iter()
            .find_map(|path| fs::read_to_string(path).ok())
            .unwrap_or_default()
    });
    pci_model(&PCI_IDS, vendor, device)
}

fn pci_model<'a>(ids: &'a str, vendor: &str, device: &str) -> Option<&'a str> {
    let vendor = vendor.strip_prefix("0x")?;
    let device = device.strip_prefix("0x")?;
    ids.lines()
        .skip_while(|line| !line.strip_prefix(vendor).is_some_and(|name| name.starts_with(' ')))
        .skip(1)
        .take_while(|line| line.is_empty() || line.starts_with(['\t', '#']))
        .find_map(|line| {
            let name = line.strip_prefix('\t')?.strip_prefix(device)?;
            name.starts_with(' ').then(|| name.trim())
        })
}

pub fn gpus() -> Vec<Gpu> {
    dirs("/sys/class/drm")
        .into_iter()
        .filter_map(|card| {
            let name = card.file_name()?.to_str()?.strip_prefix("card")?;
            name.parse::<u32>().ok()?;
            let device = card.join("device").canonicalize().ok()?;
            let vendor = read(device.join("vendor"));
            let driver = device
                .join("driver")
                .canonicalize()
                .ok()
                .and_then(|p| {
                    p.file_name()
                        .map(|name| name.to_string_lossy().into_owned())
                })
                .unwrap_or_default();
            let name = gpu_model(&vendor, &read(device.join("device"))).map(str::to_owned).unwrap_or_else(|| match vendor.as_str() {
                "0x10de" => "NVIDIA graphics".into(),
                "0x1002" => "AMD graphics".into(),
                "0x8086" => "Intel graphics".into(),
                _ => format!("card{name}"),
            });
            let boot_vga = read(device.join("boot_vga")) == "1";
            Some(Gpu {
                name,
                device,
                vendor,
                driver,
                boot_vga,
            })
        })
        .collect()
}
pub fn gpu_metrics(gpu: Option<&Gpu>) -> (Option<f64>, String) {
    gpu_metrics_with(gpu, run)
}

fn gpu_metrics_with(gpu: Option<&Gpu>, probe: impl FnOnce(&[&str]) -> String) -> (Option<f64>, String) {
    let Some(gpu) = gpu else {
        return (None, "No GPU".into());
    };
    match read(gpu.device.join("power/runtime_status")).as_str() {
        "active" => {}
        "suspended" => return (None, "Asleep".into()),
        _ => return (None, "Detected".into()),
    }
    if gpu.driver == "nvidia" {
        // NVML polling can keep refreshing the idle timer even between jobs.
        if read(gpu.device.join("power/control")) != "on" {
            return (None, "Active · Auto sleep".into());
        }
        let pci = gpu
            .device
            .file_name()
            .and_then(|p| p.to_str())
            .unwrap_or_default();
        let output = probe(&[
            "nvidia-smi",
            &format!("--id={pci}"),
            "--query-gpu=utilization.gpu,temperature.gpu",
            "--format=csv,noheader,nounits",
        ]);
        if let Some((load, temp)) = output.split_once(',') {
            let detail = temp
                .trim()
                .parse::<i64>()
                .map(|n| format!("{n} °C"))
                .unwrap_or_else(|_| "Active".into());
            return (load.trim().parse::<f64>().ok().map(|v| v / 100.0), detail);
        }
    }
    (
        read(gpu.device.join("gpu_busy_percent"))
            .parse::<f64>()
            .ok()
            .map(|v| v / 100.0),
        "Active".into(),
    )
}

pub fn fan_control() -> Option<PathBuf> {
    fan_control_in(Path::new("/sys/class/hwmon"))
}
// Only HP's driver takes these two values; on any other driver leave fans alone.
fn fan_control_in(root: &Path) -> Option<PathBuf> {
    dirs(root).into_iter().find_map(|folder| {
        let driver = folder.join("device/driver").canonicalize().ok()?;
        let path = folder.join("pwm1_enable");
        (driver.file_name()?.to_str()? == "hp-wmi" && path.is_file()).then_some(path)
    })
}

pub fn controllers() -> Vec<String> {
    dirs("/sys/class/input")
        .into_iter()
        .filter_map(|path| {
            if !path.file_name()?.to_str()?.starts_with("js") {
                return None;
            }
            let name = read(path.join("device/name"));
            Some(if name.is_empty() {
                "Gamepad".into()
            } else {
                name
            })
        })
        .collect()
}

pub fn sway_command(pid: u32, action: &str) -> bool {
    if env::var_os("SWAYSOCK").is_none() {
        return false;
    }
    let tree =
        serde_json::from_str::<Value>(&run(&["swaymsg", "-rt", "get_tree"])).unwrap_or(Value::Null);
    fn find(node: &Value, pid: u32) -> Option<u64> {
        if node["app_id"] == APP_ID
            && node["pid"].as_u64() == Some(u64::from(pid))
            && node["name"] == "Dmon Gaming Hub"
        {
            return node["id"].as_u64();
        }
        ["nodes", "floating_nodes"]
            .into_iter()
            .filter_map(|key| node[key].as_array())
            .flatten()
            .find_map(|child| find(child, pid))
    }
    let Some(id) = find(&tree, pid) else {
        return false;
    };
    let result = run(&["swaymsg", "-r", &format!("[con_id={id}] {action}")]);
    serde_json::from_str::<Vec<Value>>(&result)
        .is_ok_and(|rows| !rows.is_empty() && rows.iter().all(|row| row["success"] == true))
}

fn window_in_tree(node: &Value, pid: u32, workspace: &Value) -> Option<(Value, Value)> {
    let workspace = if node["type"] == "workspace" {
        node
    } else {
        workspace
    };
    if node["app_id"] == APP_ID
        && node["pid"].as_u64() == Some(u64::from(pid))
        && node["name"] == "Dmon Gaming Hub"
    {
        return Some((node.clone(), workspace.clone()));
    }
    ["nodes", "floating_nodes"]
        .into_iter()
        .filter_map(|key| node[key].as_array())
        .flatten()
        .find_map(|child| window_in_tree(child, pid, workspace))
}
fn sway_view(pid: u32) -> Option<(Value, Value)> {
    env::var_os("SWAYSOCK")?;
    let tree = serde_json::from_str(&run(&["swaymsg", "-rt", "get_tree"])).ok()?;
    window_in_tree(&tree, pid, &Value::Null)
}
pub fn restore_sway(pid: u32) -> bool {
    let Some((_, workspace)) = sway_view(pid) else {
        return false;
    };
    if workspace["name"] == "__i3_scratch" {
        return sway_command(pid, "scratchpad show");
    }
    let workspaces =
        serde_json::from_str::<Vec<Value>>(&run(&["swaymsg", "-rt", "get_workspaces"]))
            .unwrap_or_default();
    let Some(current) = workspaces
        .iter()
        .find(|row| row["focused"] == true)
        .and_then(|row| row["name"].as_str())
    else {
        return false;
    };
    if workspace["name"] != current {
        return sway_command(
            pid,
            &format!("move container to workspace {}", serde_json::json!(current)),
        );
    }
    true
}
pub fn maximize_sway(pid: u32) -> Option<String> {
    let (window, workspace) = sway_view(pid)?;
    let rect = &window["rect"];
    let area = &workspace["rect"];
    let (w, h) = (area["width"].as_u64()?, area["height"].as_u64()?);
    if !sway_command(pid, &format!("resize set {w} {h}, move position center")) {
        return None;
    }
    Some(format!(
        "resize set {} {}, move absolute position {} {}",
        rect["width"], rect["height"], rect["x"], rect["y"]
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pci_name_lookup_stays_inside_the_vendor_section() {
        let ids = "10de  NVIDIA Corporation\n\t28a1  GeForce RTX 4050\n\t\t103c 8bb1  OEM board\n# comment\n8086  Intel Corporation\n\t28a2  Intel graphics\n";
        assert_eq!(pci_model(ids, "0x10de", "0x28a1"), Some("GeForce RTX 4050"));
        assert_eq!(pci_model(ids, "0x10de", "0x28a2"), None);
    }

    #[test]
    fn nvidia_automatic_sleep_avoids_telemetry_even_when_active() {
        let root = tempfile::tempdir().unwrap();
        let device = root.path().join("0000:01:00.0");
        fs::create_dir_all(device.join("power")).unwrap();
        let gpu = Gpu {
            device,
            driver: "nvidia".into(),
            vendor: "0x10de".into(),
            name: "NVIDIA".into(),
            boot_vga: false,
        };
        fs::write(gpu.device.join("power/runtime_status"), "active").unwrap();
        fs::write(gpu.device.join("power/control"), "auto").unwrap();
        assert_eq!(
            gpu_metrics_with(Some(&gpu), |_| panic!("automatic sleep should not poll NVIDIA")),
            (None, "Active · Auto sleep".into())
        );

        fs::write(gpu.device.join("power/runtime_status"), "suspended").unwrap();
        assert_eq!(gpu_metrics_with(Some(&gpu), |_| panic!("sleeping GPU was polled")), (None, "Asleep".into()));

        fs::write(gpu.device.join("power/runtime_status"), "active").unwrap();
        fs::write(gpu.device.join("power/control"), "on").unwrap();
        let (load, temperature) = gpu_metrics_with(Some(&gpu), |args| {
            assert_eq!(args[0], "nvidia-smi");
            "15, 48".into()
        });
        assert_eq!((load, temperature), (Some(0.15), "48 °C".into()));
    }

    #[test]
    fn fan_control_needs_the_hp_driver() {
        let root = tempfile::tempdir().unwrap();
        let folder = root.path().join("hwmon3");
        fs::create_dir_all(folder.join("device")).unwrap();
        fs::write(folder.join("pwm1_enable"), "2").unwrap();
        let driver = folder.join("device/driver");
        for (name, expected) in [("asus-wmi", false), ("hp-wmi", true)] {
            let target = root.path().join(name);
            fs::create_dir_all(&target).unwrap();
            let _ = fs::remove_file(&driver);
            std::os::unix::fs::symlink(&target, &driver).unwrap();
            assert_eq!(fan_control_in(root.path()).is_some(), expected, "{name}");
        }
    }
}
