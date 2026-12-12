"""Read Linux gaming hardware state and build argument lists for game launches."""
from dataclasses import asdict, dataclass
from pathlib import Path
import os
import re
import shlex
import shutil
import subprocess
import tempfile

import dmon_gaming_native as native


PROFILE_NAMES = {"power-saver": "Power Saver", "balanced": "Balanced", "performance": "Performance"}
FPS_LIMITS = (30, 45, 60, 90, 120, 144, 165, 240)
HP_FAN_MODES = {"auto": 2, "max": 0}


def sway_app_views(tree, app_id, pid):
    """Find the app's windows and their owning workspaces, including scratchpad."""
    def walk(node, workspace=None, floating=False):
        if node.get("type") == "workspace":
            workspace = node
        if node.get("app_id") == app_id and node.get("pid") == pid:
            yield node, workspace, floating
        for child in node.get("nodes", []):
            yield from walk(child, workspace, floating)
        for child in node.get("floating_nodes", []):
            yield from walk(child, workspace, True)
    return list(walk(tree))


def themed_logo(source, accent):
    """Extract the gamepad from the lime artwork and recolor its transparent mask."""
    import gi
    gi.require_version("GdkPixbuf", "2.0")
    from gi.repository import GdkPixbuf, GLib

    image = GdkPixbuf.Pixbuf.new_from_file(str(source)).add_alpha(False, 0, 0, 0)
    width, height, stride = image.get_width(), image.get_height(), image.get_rowstride()
    pixels = image.get_pixels()
    color = bytes.fromhex(accent.removeprefix("#"))
    if len(color) != 3:
        raise ValueError("The icon accent must be an RGB color.")
    mask = bytearray(width * height)
    left, top, right, bottom = width, height, 0, 0
    for y in range(height):
        for x in range(width):
            index = y * stride + x * 4
            red, green, blue, alpha = pixels[index:index+4]
            if green < red - 10 or green - blue <= 42:
                continue
            opacity = round(alpha * min(1, (green - blue - 42) / 113))
            if opacity:
                mask[y * width + x] = opacity
                left, top = min(left, x), min(top, y)
                right, bottom = max(right, x + 1), max(bottom, y + 1)
    if left >= right or top >= bottom:
        raise ValueError("The source artwork contains no gamepad mask.")
    crop_width, crop_height = right - left, bottom - top
    rgba = b"".join(color + bytes((mask[y * width + x],))
                    for y in range(top, bottom) for x in range(left, right))
    sprite = GdkPixbuf.Pixbuf.new_from_bytes(GLib.Bytes.new(rgba), GdkPixbuf.Colorspace.RGB,
                                           True, 8, crop_width, crop_height, 4 * crop_width)
    scale = 208 / max(crop_width, crop_height)
    fitted_width, fitted_height = round(crop_width * scale), round(crop_height * scale)
    sprite = sprite.scale_simple(fitted_width, fitted_height, GdkPixbuf.InterpType.BILINEAR)
    canvas = GdkPixbuf.Pixbuf.new(GdkPixbuf.Colorspace.RGB, True, 8, 256, 256)
    canvas.fill(0)
    sprite.copy_area(0, 0, fitted_width, fitted_height, canvas,
                     (256 - fitted_width) // 2, (256 - fitted_height) // 2)
    return canvas


def render_launcher_icon(source, destination, accent):
    icon = themed_logo(source, accent)
    ok, png = icon.save_to_bufferv("png", [], [])
    if not ok:
        raise OSError("Could not encode the themed Gaming Hub icon.")
    if destination.is_file() and destination.read_bytes() == png:
        return False
    destination.parent.mkdir(parents=True, exist_ok=True)
    with tempfile.NamedTemporaryFile(mode="wb", dir=destination.parent, delete=False) as stream:
        temporary = Path(stream.name)
        try:
            stream.write(png)
            stream.close()
            temporary.chmod(0o644)
            temporary.replace(destination)
        finally:
            temporary.unlink(missing_ok=True)
    return True


def read(path):
    try:
        return path.read_text().strip()
    except OSError:
        return ""


def number(path):
    try:
        return int(read(path))
    except ValueError:
        return None


def command_output(*argv):
    try:
        return subprocess.check_output(argv, text=True, timeout=1.5, stderr=subprocess.DEVNULL,
                                       env={**os.environ, "LC_ALL": "C"})
    except (OSError, subprocess.SubprocessError):
        return ""


def parse_profiles(output):
    rows = re.findall(r"^([* ])\s+(performance|balanced|power-saver):\s*$", output, re.MULTILINE)
    return next((name for mark, name in rows if mark == "*"), None), [name for _, name in rows]


def profiles():
    return parse_profiles(command_output("powerprofilesctl", "list"))


@dataclass(frozen=True)
class GPU:
    name: str
    device: Path
    vendor: str
    driver: str
    boot_vga: bool

    def state(self):
        runtime = read(self.device / "power/runtime_status")
        if runtime == "suspended":
            return "Asleep"
        # Only read utilization when the kernel reports an active device.
        busy = number(self.device / "gpu_busy_percent") if runtime == "active" else None
        if busy is not None:
            return f"{busy}% load"
        return "Active" if runtime == "active" else "Detected"

    def metrics(self):
        if read(self.device / "power/runtime_status") != "active":
            return None, None
        if self.driver == "nvidia":
            data = command_output("nvidia-smi", f"--id={self.device.name}",
                                  "--query-gpu=utilization.gpu,temperature.gpu",
                                  "--format=csv,noheader,nounits").strip().split(",")
            if len(data) == 2:
                return tuple(int(value) if value.strip().isdecimal() else None for value in data)
        return number(self.device / "gpu_busy_percent"), None


def gpus(drm=Path("/sys/class/drm")):
    found = []
    for card in sorted(drm.glob("card*")):
        if not card.name[4:].isdigit() or not (card / "device").exists():
            continue
        device = (card / "device").resolve()
        vendor = read(device / "vendor")
        driver_link = device / "driver"
        driver = driver_link.resolve().name if driver_link.is_symlink() else ""
        name = ""
        if re.fullmatch(r"[0-9a-f]{4}:[0-9a-f]{2}:[0-9a-f]{2}\.[0-7]", device.name):
            fields = shlex.split(command_output("lspci", "-mm", "-s", device.name))
            if len(fields) >= 4:
                name = fields[3]
        if not name:
            name = {"0x10de": "NVIDIA graphics", "0x1002": "AMD graphics",
                    "0x8086": "Intel graphics"}.get(vendor, card.name)
        found.append(GPU(name, device, vendor, driver, read(device / "boot_vga") == "1"))
    return found


def offload(devices):
    if len(devices) < 2:
        return []
    candidates = [gpu for gpu in devices if not gpu.boot_vga]
    for gpu in candidates:
        if gpu.vendor == "0x10de" and gpu.driver == "nvidia":
            return ["env", "__NV_PRIME_RENDER_OFFLOAD=1", "__GLX_VENDOR_LIBRARY_NAME=nvidia",
                    "__VK_LAYER_NV_optimus=NVIDIA_only"]
    for gpu in candidates:
        if gpu.driver in ("amdgpu", "radeon", "nouveau", "i915", "xe"):
            address = gpu.device.name.replace(":", "_").replace(".", "_")
            if re.fullmatch(r"[0-9a-f]{4}_[0-9a-f]{2}_[0-9a-f]{2}_[0-7]", address):
                return ["env", f"DRI_PRIME=pci-{address}"]
    return []


def launch_prefix(*, performance=False, boost=False, hud=False, discrete=False, fps=None,
                  devices=None, available_profiles=None):
    """Compose outer wrappers first, using only explicitly requested capabilities."""
    supported = (profiles()[1] if available_profiles is None else available_profiles) if performance else []
    graphics = (gpus() if devices is None else devices) if discrete else []
    result = native.request("launch_prefix", options={
        "performance": performance, "boost": boost, "hud": hud, "discrete": discrete, "fps": fps,
        "profiles": list(supported), "devices": [asdict(gpu) for gpu in graphics],
        "gamemode_available": boost and bool(shutil.which("gamemoderun")),
        "mangohud_available": (hud or fps is not None) and bool(shutil.which("mangohud")),
    })
    if isinstance(result, dict):
        if "error" in result:
            raise ValueError(result["error"])
        return result["argv"]
    return _python_launch_prefix(performance, boost, hud, discrete, fps, graphics, supported)


def _python_launch_prefix(performance, boost, hud, discrete, fps, devices, available_profiles):
    prefix = []
    if performance:
        if "performance" not in available_profiles:
            raise ValueError("The performance power profile is unavailable.")
        prefix += ["powerprofilesctl", "launch", "--profile", "performance",
                   "--appid", "org.dmon.Gaming", "--reason", "Dmon Gaming Hub", "--"]
    if discrete:
        gpu_prefix = offload(devices)
        if not gpu_prefix:
            raise ValueError("PRIME offload is unavailable on this graphics setup.")
        prefix += gpu_prefix
    if fps is not None:
        if fps not in FPS_LIMITS:
            raise ValueError("Unsupported FPS limit.")
        config = f"read_cfg,fps_limit={fps}" + ("" if hud else ",no_display")
        prefix += ["env", f"MANGOHUD_CONFIG={config}"]
    for enabled, binary, label in ((boost, "gamemoderun", "GameMode"), (hud or fps is not None, "mangohud", "MangoHud")):
        if enabled:
            if not shutil.which(binary):
                raise ValueError(f"{label} is unavailable. Install the {label.lower()} package.")
            prefix.append(binary)
    return prefix


def hp_fan_control(hwmon=Path("/sys/class/hwmon")):
    for folder in hwmon.glob("hwmon*"):
        control = folder / "pwm1_enable"
        driver = folder / "device/driver"
        if driver.is_symlink() and driver.resolve().name == "hp-wmi" and control.is_file():
            return control
    return None


def hp_fan_payload(control, choice):
    if choice not in HP_FAN_MODES:
        raise ValueError("Choose Auto or Max for the HP fans.")
    if control is None or control != hp_fan_control(control.parent.parent):
        raise ValueError("The HP fan mode is unavailable.")
    return f"{HP_FAN_MODES[choice]}\n"


class Telemetry:
    def __init__(self, proc=Path("/proc"), hwmon=Path("/sys/class/hwmon")):
        self.proc = proc
        self.previous = None
        self.hwmon = hwmon
        self.sensors = [folder for folder in hwmon.glob("hwmon*")
                        if read(folder / "name") in ("coretemp", "k10temp", "zenpower", "cpu_thermal")]

    def cpu_load(self):
        line = read(self.proc / "stat").partition("\n")[0].split()
        try:
            times = [int(value) for value in line[1:9]]
            current = sum(times), sum(times[3:5])
        except ValueError:
            return None
        if len(times) < 5:
            return None
        return self.cpu_delta(current)

    def cpu_delta(self, current):
        previous, self.previous = self.previous, current
        if previous is None or current[0] <= previous[0]:
            return None
        idle = (current[1] - previous[1]) / (current[0] - previous[0])
        return max(0.0, min(1.0, 1.0 - idle))

    def snapshot(self):
        data = native.request("telemetry", proc=self.proc, sensors=self.sensors)
        if not isinstance(data, dict):
            return self.cpu_load(), self.cpu_temp(), self.memory()
        counters = data["cpu"]
        load = self.cpu_delta(counters) if counters is not None else None
        return load, data["temperature"], tuple(data["memory"]) if data["memory"] is not None else None

    def cpu_temp(self):
        values = [number(path) for folder in self.sensors for path in folder.glob("temp*_input")]
        return max((value / 1000 for value in values if value is not None), default=None)

    def memory(self):
        mem = dict(re.findall(r"^(MemTotal|MemAvailable):\s+(\d+)\s+kB", read(self.proc / "meminfo"), re.M))
        total = int(mem.get("MemTotal", 0))
        if not total or "MemAvailable" not in mem:
            return None
        return max(0, total - int(mem["MemAvailable"])), total

    def fans(self):
        values = native.request("fans", hwmon=self.hwmon)
        if isinstance(values, list):
            return values
        return [rpm for folder in sorted(self.hwmon.glob("hwmon*"))
                if read(folder / "name") in ("hp", "asus", "dell_smm", "thinkpad", "ideapad")
                for path in sorted(folder.glob("fan*_input")) if (rpm := number(path)) is not None]
