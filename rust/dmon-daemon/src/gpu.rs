//! NVIDIA runtime power and telemetry for the bar.
use crate::util::{self, read_trim, run};
use serde_json::{Value, json};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, Instant};

const PCI: &str = "/sys/bus/pci/devices";
const ICON: &str = "\u{F08AE}";
pub fn helper() -> String {
    util::root_helper("dmon-gpu-control", "libexec")
}
const IMAGE_SERVICE: &str = "localmind-imagegen.service";

fn is_nvidia_display(device: &Path) -> bool {
    read_trim(device.join("vendor")) == "0x10de" && read_trim(device.join("class")).starts_with("0x03")
}

fn pci_devices() -> Vec<PathBuf> {
    let mut all: Vec<PathBuf> = std::fs::read_dir(PCI).into_iter().flatten().flatten().map(|e| e.path()).collect();
    all.sort();
    all
}

pub fn nvidia_gpu() -> Option<PathBuf> {
    pci_devices().into_iter().find(|d| {
        is_nvidia_display(d)
            && std::fs::canonicalize(d.join("driver")).is_ok_and(|p| p.file_name().is_some_and(|n| n == "nvidia"))
    })
}

pub fn pci_name(gpu: &Path) -> String {
    gpu.file_name().unwrap_or_default().to_string_lossy().into_owned()
}

/// The HDMI audio function next to the GPU (function .1).
pub fn audio_function(gpu: &Path) -> PathBuf {
    let name = pci_name(gpu);
    gpu.with_file_name(format!("{}.1", name.rsplit_once('.').map_or(name.as_str(), |p| p.0)))
}

pub fn set_policy(gpu: &Path, action: &str) -> Result<(), String> {
    let helper = helper();
    if !Path::new(&helper).is_file() {
        return Err("Install Dmon GPU control with nvidia/install-gpu-control.sh.".into());
    }
    let mut child = Command::new("pkexec")
        .args(["--disable-internal-agent", &helper, &pci_name(gpu), action])
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .map_err(|e| e.to_string())?;
    let deadline = Instant::now() + Duration::from_secs(15);
    while matches!(child.try_wait(), Ok(None)) {
        if Instant::now() > deadline {
            let _ = child.kill();
            let _ = child.wait();
            return Err("The GPU control helper did not answer.".into());
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    let out = child.wait_with_output().map_err(|e| e.to_string())?;
    if out.status.success() {
        return Ok(());
    }
    let err = String::from_utf8_lossy(&out.stderr).trim().to_string();
    Err(if err.is_empty() { "The GPU control helper declined the request.".into() } else { err })
}

fn toggle(gpu: Option<PathBuf>) -> i32 {
    let result = gpu
        .ok_or_else(|| "NVIDIA GPU with a loaded driver was not detected.".to_string())
        .and_then(|g| set_policy(&g, "toggle"));
    match result {
        Ok(()) => 0,
        Err(details) => {
            eprintln!("Dmon GPU: {details}");
            run(&["notify-send", "-a", "Dmon GPU", "Dmon GPU", &details], Duration::from_secs(2));
            1
        }
    }
}

pub fn gpu_client(process: &Path, gpu: &Path) -> bool {
    let nodes: Vec<String> = std::fs::read_dir(gpu.join("drm"))
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| format!("/dev/dri/{}", e.file_name().to_string_lossy()))
        .collect();
    std::fs::read_dir(process.join("fd")).into_iter().flatten().flatten().any(|fd| {
        std::fs::read_link(fd.path()).is_ok_and(|t| {
            let t = t.to_string_lossy();
            t.starts_with("/dev/nvidia") || nodes.iter().any(|n| *n == t)
        })
    })
}

fn image_pid() -> u32 {
    let (ok, out) = run(
        &["systemctl", "--user", "show", "--property=MainPID", "--value", IMAGE_SERVICE],
        Duration::from_secs(2),
    );
    if ok { out.trim().parse().unwrap_or(0) } else { 0 }
}

/// Port of the LocalMind ComfyUI server, only if this command line really is it.
fn comfy_port(cmdline: &[u8]) -> Option<u16> {
    let text = std::str::from_utf8(cmdline).ok()?;
    let args: Vec<&str> = text.trim_end_matches('\0').split('\0').collect();
    let after = |flag: &str| args.iter().position(|a| *a == flag).and_then(|i| args.get(i + 1));
    if !args.first()?.contains("/localmind/imagegen/") || !args.contains(&"main.py") || after("--listen")? != &"127.0.0.1" {
        return None;
    }
    after("--port")?.parse().ok()
}

fn queue_is_idle(body: &[u8]) -> bool {
    let queue: Value = serde_json::from_slice(body).unwrap_or(Value::Null);
    ["queue_running", "queue_pending"].iter().all(|k| queue[k].as_array().is_some_and(Vec::is_empty))
}

/// Stop an idle LocalMind image server (it starts again on demand).
pub fn release_idle_image_runtime(gpu: &Path) {
    let pid = image_pid();
    let process = PathBuf::from(format!("/proc/{pid}"));
    if pid == 0 || !gpu_client(&process, gpu) {
        return;
    }
    let Some(port) = std::fs::read(process.join("cmdline")).ok().and_then(|c| comfy_port(&c)) else { return };
    let reply = util::http_get("127.0.0.1", port, "/queue", Duration::from_secs(2), 256 * 1024);
    if !reply.is_some_and(|(status, body)| status == 200 && queue_is_idle(&body)) || image_pid() != pid {
        return;
    }
    if run(&["systemctl", "--user", "stop", IMAGE_SERVICE], Duration::from_secs(12)).0 {
        println!("Released LocalMind's idle image generator.");
    }
}

pub fn wait_for_runtime(gpu: &Path, expected: &str, timeout: Duration) -> String {
    let deadline = Instant::now() + timeout;
    let path = gpu.join("power/runtime_status");
    while Instant::now() < deadline && read_trim(&path) != expected {
        std::thread::sleep(Duration::from_millis(200));
    }
    read_trim(&path)
}

pub fn or_unknown(s: String) -> String {
    if s.is_empty() { "unknown".into() } else { s }
}

fn cli(action: &str) -> i32 {
    let Some(gpu) = nvidia_gpu() else {
        eprintln!("Dmon GPU: NVIDIA GPU with a loaded driver was not detected.");
        return 1;
    };
    let status = gpu.join("power/runtime_status");
    let state = match action {
        "sleep" => set_policy(&gpu, "auto").map(|_| {
            if read_trim(&status) != "suspended" {
                release_idle_image_runtime(&gpu);
            }
            wait_for_runtime(&gpu, "suspended", Duration::from_secs(30))
        }),
        "wake" => set_policy(&gpu, "on").map(|_| wait_for_runtime(&gpu, "active", Duration::from_secs(5))),
        _ => Ok(read_trim(&status)),
    };
    let state = match state {
        Ok(s) => s,
        Err(e) => {
            eprintln!("Dmon GPU: {e}");
            return 1;
        }
    };
    let policy = or_unknown(read_trim(gpu.join("power/control")));
    println!("NVIDIA GPU {} · {} · policy {policy}", pci_name(&gpu), or_unknown(state.clone()));
    if action == "sleep" && state != "suspended" {
        if read_trim(audio_function(&gpu).join("power/runtime_status")) == "active" {
            println!("NVIDIA HDMI audio is active.");
        }
        let clients: Vec<String> = std::fs::read_dir("/proc")
            .into_iter()
            .flatten()
            .flatten()
            .filter(|e| e.file_name().to_string_lossy().bytes().all(|b| b.is_ascii_digit()))
            .filter(|e| gpu_client(&e.path(), &gpu))
            .take(5)
            .map(|e| {
                let comm = read_trim(e.path().join("comm"));
                let comm = if comm.is_empty() { "process".into() } else { comm };
                format!("{comm} ({})", e.file_name().to_string_lossy())
            })
            .collect();
        if !clients.is_empty() {
            println!("GPU device open in {}", clients.join(", "));
        }
        println!("Automatic sleep is enabled. The GPU can suspend once it is idle.");
        return 1;
    }
    i32::from((action == "wake" && state != "active") || state.is_empty())
}

pub fn telemetry(gpu: &Path) -> Option<String> {
    let id = format!("--id={}", pci_name(gpu));
    let (ok, out) = run(
        &["nvidia-smi", &id, "--query-gpu=utilization.gpu,temperature.gpu", "--format=csv,noheader,nounits"],
        Duration::from_secs(2),
    );
    let (usage, temp) = out.trim().split_once(',')?;
    let number = |s: &str| {
        let s = s.trim();
        if !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit()) { s.to_string() } else { "—".to_string() }
    };
    ok.then(|| format!("{}% {}°C", number(usage), number(temp)))
}

/// (text, css class, tooltip)
fn status(gpu: Option<&Path>) -> (String, String, String) {
    let Some(gpu) = gpu else {
        return (
            "n/a".into(),
            "missing".into(),
            "NVIDIA GPU found, but its driver is not loaded.\nInstall the NVIDIA driver (dmon: nvidia/install-nvidia.sh) and reboot.".into(),
        );
    };
    let state = or_unknown(read_trim(gpu.join("power/runtime_status")));
    let policy = or_unknown(read_trim(gpu.join("power/control")));
    let audio = read_trim(audio_function(gpu).join("power/runtime_status"));
    let mut text = match state.as_str() {
        "active" => "awake",
        "suspended" => "sleep",
        "suspending" => "suspending",
        "resuming" => "waking",
        _ => "n/a",
    }
    .to_string();
    let mut class = state.clone();
    let mut message = vec![format!("NVIDIA GPU {} · {state}", pci_name(gpu))];
    if !audio.is_empty() {
        message.push(format!("HDMI audio · {audio}"));
    }
    match policy.as_str() {
        "on" => {
            class = "forced-on".into();
            message.push("Mode: Always awake".into());
            if state == "active" {
                match telemetry(gpu) {
                    Some(sample) => {
                        message.push(format!("Utilization and temperature: {sample}"));
                        text = sample;
                    }
                    None => message.push("GPU metrics are temporarily unavailable.".into()),
                }
            }
        }
        "auto" => {
            message.push("Mode: Automatic sleep. Telemetry is paused.".into());
            if state == "active" {
                message.push("The driver can suspend the GPU when its clients and devices are idle.".into());
            }
        }
        _ => message.push("Runtime power policy is unavailable.".into()),
    }
    message.push(if Path::new(&helper()).is_file() {
        "Click to switch between Always awake and Automatic sleep.".into()
    } else {
        "Dmon GPU control needs its administrator-installed helper.".into()
    });
    (text, class, message.join("\n"))
}

pub fn main(args: &[String]) -> i32 {
    match args.iter().map(String::as_str).collect::<Vec<_>>()[..] {
        ["--toggle"] => return toggle(nvidia_gpu()),
        [a @ ("--sleep" | "--wake" | "--status")] => return cli(&a[2..]),
        [] => {}
        _ => {
            eprintln!("usage: gpu-status [--toggle|--sleep|--wake|--status]");
            return 2;
        }
    }
    // the popup positioning code reads this cache for the module's width
    let cache = util::runtime_dir().join("graphite-bar-gpu.txt");
    if !pci_devices().iter().any(|d| is_nvidia_display(d)) {
        if !cache.exists() || !read_trim(&cache).is_empty() {
            let _ = std::fs::write(&cache, "");
        }
        util::emit(&json!({"text": "", "class": "absent", "tooltip": ""}));
        return 0;
    }
    let (value, class, tooltip) = status(nvidia_gpu().as_deref());
    let plain = format!("{ICON} {value}");
    if read_trim(&cache) != plain {
        let _ = std::fs::write(&cache, &plain);
    }
    let icon = format!("<span font_family='JetBrainsMono Nerd Font' fgalpha='78%'>{ICON} </span>");
    util::emit(&json!({"text": icon + &value, "alt": value, "class": class, "tooltip": tooltip}));
    0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_an_idle_localmind_server_may_be_stopped() {
        let cmd = b"/home/u/.local/share/localmind/imagegen/.venv/bin/python\0main.py\0--listen\x00127.0.0.1\0--port\x008188\0";
        assert_eq!(comfy_port(cmd), Some(8188));
        assert_eq!(comfy_port(b"/usr/bin/python\0main.py\0--listen\x00127.0.0.1\0--port\x008188\0"), None);
        assert!(queue_is_idle(br#"{"queue_running":[],"queue_pending":[]}"#));
        assert!(!queue_is_idle(br#"{"queue_running":["render"],"queue_pending":[]}"#));
        assert!(!queue_is_idle(br#"{"queue_running":[]}"#));
    }
}
