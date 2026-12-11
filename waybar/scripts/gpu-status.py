#!/usr/bin/env python3
"""Dmon Panel NVIDIA runtime power and telemetry."""
import http.client
import json
import os
from pathlib import Path
import subprocess
import sys
import time

PCI = Path("/sys/bus/pci/devices")
RUNTIME = Path(os.environ.get("XDG_RUNTIME_DIR") or f"/run/user/{os.getuid()}")
ICON = "\U000F08AE"
HELPER = Path("/usr/local/libexec/dmon-gpu-control")
PROC = Path("/proc")
IMAGE_SERVICE = "localmind-imagegen.service"


def read(path):
    try:
        return path.read_text().strip()
    except OSError:
        return ""


def nvidia_hardware():
    """Any NVIDIA display controller on the PCI bus, whether or not its driver is loaded."""
    return any(read(device / "vendor") == "0x10de" and read(device / "class").startswith("0x03")
               for device in PCI.glob("*"))


def nvidia_gpu():
    for device in sorted(PCI.glob("*")):
        if (read(device / "vendor") == "0x10de" and read(device / "class").startswith("0x03")
                and (device / "driver").resolve().name == "nvidia"):
            return device
    return None


def set_policy(gpu, action):
    if gpu is None:
        raise ValueError("NVIDIA GPU with a loaded driver was not detected.")
    if not HELPER.is_file():
        raise ValueError("Install Dmon GPU control with nvidia/install-gpu-control.sh.")
    try:
        subprocess.run(["pkexec", "--disable-internal-agent", str(HELPER), gpu.name, action],
                       capture_output=True, text=True, timeout=15, check=True)
    except subprocess.CalledProcessError as error:
        raise ValueError((error.stderr or "").strip() or "The GPU control helper declined the request.") from error


def toggle_gpu(gpu):
    try:
        set_policy(gpu, "toggle")
    except (OSError, ValueError, subprocess.SubprocessError) as error:
        details = getattr(error, "stderr", "") or str(error)
        print(f"Dmon GPU: {details.strip()}", file=sys.stderr)
        try:
            subprocess.run(["notify-send", "-a", "Dmon GPU", "Dmon GPU", details.strip()], timeout=2, check=False)
        except (OSError, subprocess.SubprocessError):
            pass
        return 1
    return 0


def gpu_client(process, gpu):
    nodes = {f"/dev/dri/{path.name}" for path in (gpu / "drm").glob("*")}
    try:
        for fd in (process / "fd").iterdir():
            try:
                target = str(fd.readlink())
            except OSError:
                continue
            if target in nodes or target.startswith("/dev/nvidia"):
                return True
    except OSError:
        pass
    return False


def image_pid():
    result = subprocess.run(["systemctl", "--user", "show", "--property=MainPID", "--value", IMAGE_SERVICE],
                            capture_output=True, text=True, timeout=2, check=False)
    value = result.stdout.strip()
    return int(value) if result.returncode == 0 and value.isdecimal() else 0


def release_idle_image_runtime(gpu):
    """Release an idle LocalMind-managed ComfyUI process, which starts on demand."""
    try:
        pid = image_pid()
        process = PROC / str(pid)
        if not pid or not gpu_client(process, gpu):
            return
        arguments = process.joinpath("cmdline").read_bytes().decode().rstrip("\0").split("\0")
        if ("/localmind/imagegen/" not in arguments[0] or "main.py" not in arguments
                or arguments[arguments.index("--listen") + 1] != "127.0.0.1"):
            return
        port = int(arguments[arguments.index("--port") + 1])
        connection = http.client.HTTPConnection("127.0.0.1", port, timeout=2)
        try:
            connection.request("GET", "/queue")
            response = connection.getresponse()
            if response.status != 200:
                return
            queue = json.loads(response.read(256 * 1024))
        finally:
            connection.close()
        if not isinstance(queue, dict) or any(queue.get(key) != [] for key in ("queue_running", "queue_pending")):
            return
        if image_pid() != pid:
            return
        subprocess.run(["systemctl", "--user", "stop", IMAGE_SERVICE], capture_output=True,
                       text=True, timeout=12, check=True)
        print("Released LocalMind's idle image generator.", flush=True)
    except (OSError, UnicodeError, ValueError, IndexError, http.client.HTTPException, subprocess.SubprocessError):
        return


def wait_for_runtime(gpu, expected, timeout):
    deadline = time.monotonic() + timeout
    path = gpu / "power/runtime_status"
    while time.monotonic() < deadline:
        state = read(path)
        if state == expected:
            return state
        time.sleep(0.2)
    return read(path)


def cli(action):
    gpu = nvidia_gpu()
    if gpu is None:
        print("Dmon GPU: NVIDIA GPU with a loaded driver was not detected.", file=sys.stderr)
        return 1
    try:
        if action == "sleep":
            set_policy(gpu, "auto")
            if read(gpu / "power/runtime_status") != "suspended":
                release_idle_image_runtime(gpu)
            state = wait_for_runtime(gpu, "suspended", 30)
        elif action == "wake":
            set_policy(gpu, "on")
            state = wait_for_runtime(gpu, "active", 5)
        else:
            state = read(gpu / "power/runtime_status")
    except (OSError, ValueError, subprocess.SubprocessError) as error:
        print(f"Dmon GPU: {error}", file=sys.stderr)
        return 1

    policy = read(gpu / "power/control") or "unknown"
    print(f"NVIDIA GPU {gpu.name} · {state or 'unknown'} · policy {policy}")
    if action == "sleep" and state != "suspended":
        audio = gpu.with_name(gpu.name.rsplit(".", 1)[0] + ".1")
        if read(audio / "power/runtime_status") == "active":
            print("NVIDIA HDMI audio is active.")
        clients = [f"{read(process / 'comm') or 'process'} ({process.name})"
                   for process in PROC.glob("[0-9]*") if gpu_client(process, gpu)][:5]
        if clients:
            print("GPU device open in " + ", ".join(clients))
        print("Automatic sleep is enabled. The GPU can suspend once it is idle.")
        return 1
    return int((action == "wake" and state != "active") or not state)


def telemetry(gpu):
    try:
        query = subprocess.run(
            ["nvidia-smi", f"--id={gpu.name}", "--query-gpu=utilization.gpu,temperature.gpu",
             "--format=csv,noheader,nounits"],
            capture_output=True, text=True, timeout=2, check=True,
        )
        usage, temp = (part.strip() for part in query.stdout.strip().split(","))
        load = f"{usage}%" if usage.isdecimal() else "—%"
        temperature = f"{temp}°C" if temp.isdecimal() else "—°C"
        return f"{load} {temperature}"
    except (OSError, ValueError, subprocess.SubprocessError):
        return None


def status(gpu):
    if gpu is None:
        return "n/a", "missing", ("NVIDIA GPU found, but its driver is not loaded.\n"
                                  "Install the NVIDIA driver (dmon: nvidia/install-nvidia.sh) and reboot.")

    state = read(gpu / "power/runtime_status") or "unknown"
    policy = read(gpu / "power/control") or "unknown"
    audio = gpu.with_name(gpu.name.rsplit(".", 1)[0] + ".1")
    audio_state = read(audio / "power/runtime_status")
    text = {
        "active": "awake", "suspended": "sleep", "suspending": "suspending", "resuming": "waking",
    }.get(state, "n/a")
    css_class = state
    message = [f"NVIDIA GPU {gpu.name} · {state}"]
    if audio_state:
        message.append(f"HDMI audio · {audio_state}")
    if policy == "on":
        css_class = "forced-on"
        message.append("Mode: Always awake")
        if state == "active":
            sample = telemetry(gpu)
            if sample:
                text = sample
                message.append(f"Utilization and temperature: {sample}")
            else:
                message.append("GPU metrics are temporarily unavailable.")
    elif policy == "auto":
        message.append("Mode: Automatic sleep. Telemetry is paused.")
        if state == "active":
            message.append("The driver can suspend the GPU when its clients and devices are idle.")
    else:
        message.append("Runtime power policy is unavailable.")

    if HELPER.is_file():
        message.append("Click to switch between Always awake and Automatic sleep.")
    else:
        message.append("Dmon GPU control needs its administrator-installed helper.")
    return text, css_class, "\n".join(message)


def main():
    if sys.argv[1:] == ["--toggle"]:
        return toggle_gpu(nvidia_gpu())
    if len(sys.argv) == 2 and sys.argv[1] in ("--sleep", "--wake", "--status"):
        return cli(sys.argv[1][2:])
    if sys.argv[1:]:
        print("usage: gpu-status.py [--toggle|--sleep|--wake|--status]", file=sys.stderr)
        return 2

    cache = RUNTIME / "graphite-bar-gpu.txt"
    if not nvidia_hardware():
        # No NVIDIA GPU in this computer (Intel/AMD graphics only, a VM, ...):
        # empty text makes Waybar hide the module; the empty cache tells the
        # popup positioning code that the module takes no space.
        try:
            if cache.exists() is False or read(cache):
                cache.write_text("")
        except OSError:
            pass
        print(json.dumps({"text": "", "class": "absent", "tooltip": ""}))
        return 0
    value, css_class, tooltip = status(nvidia_gpu())
    plain = f"{ICON} {value}"
    try:
        if read(cache) != plain:
            cache.write_text(plain)
    except OSError:
        pass
    icon = f"<span font_family='JetBrainsMono Nerd Font' fgalpha='78%'>{ICON} </span>"
    print(json.dumps({"text": icon + value, "class": css_class, "tooltip": tooltip}))
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
