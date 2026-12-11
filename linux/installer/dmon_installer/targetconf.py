"""Contents of the target system's configuration files. Pure functions: the
executor writes what these return below the target root, never into the
live system.
"""
from __future__ import annotations

import re

from .model import InstallPlan

VALID_HOSTNAME = re.compile(r"^(?!-)[a-z0-9-]{1,63}(?<!-)$")
VALID_USER = re.compile(r"^[a-z_][a-z0-9_-]{0,31}$")
RESERVED_USERS = {"root", "bin", "daemon", "mail", "ftp", "http", "nobody", "dbus", "sddm", "systemd-network",
                  "systemd-resolve", "polkitd", "rtkit", "git", "avahi", "colord", "dmon-live"}


def validate_identity(plan: InstallPlan) -> list[str]:
    errs = []
    if not VALID_HOSTNAME.match(plan.hostname):
        errs.append("hostname: 1-63 lowercase letters, digits or '-', not starting/ending with '-'")
    u = plan.user.username
    if not VALID_USER.match(u):
        errs.append("username: lowercase letters, digits, '_' or '-', starting with a letter or '_'")
    elif u in RESERVED_USERS:
        errs.append(f"username {u!r} is reserved by the system")
    if any(c in plan.user.full_name for c in ":\n,"):
        errs.append("full name must not contain ':' ',' or newlines")
    if not re.match(r"^[A-Za-z0-9_+-]+(/[A-Za-z0-9_+-]+)*$", plan.timezone):
        errs.append("timezone must look like Region/City")
    if not re.match(r"^[A-Za-z0-9_.@-]+$", plan.language):
        errs.append("invalid language/locale")
    for name, v in (("keyboard", plan.keyboard), ("xkb_layout", plan.xkb_layout)):
        if not re.match(r"^[A-Za-z0-9_,()-]+$", v):
            errs.append(f"invalid {name}")
    return errs


def mkinitcpio_dropin(encrypt: bool, portable: bool) -> str:
    hooks = ["base", "systemd", "plymouth", "autodetect", "microcode", "modconf", "kms", "keyboard",
             "sd-vconsole", "block", "sd-encrypt", "filesystems", "fsck"]
    if portable:
        # a portable system must boot on other machines: keep every storage/USB driver
        hooks.remove("autodetect")
    if not encrypt:
        hooks.remove("sd-encrypt")
    note = "# portable install: no autodetect, so the image boots on other hardware\n" if portable else ""
    return f"# Written by the Dmon installer.\n{note}HOOKS=({' '.join(hooks)})\n"


def kernel_cmdline(*, luks: list[tuple[str, str]], btrfs: bool, nvidia: bool, console: str = "") -> str:
    """Extra GRUB_CMDLINE_LINUX: LUKS mappings (uuid, name), btrfs root subvol, NVIDIA KMS."""
    args = [f"rd.luks.name={uuid}={name}" for uuid, name in luks]
    if any(name == "cryptroot" for _, name in luks):
        args.append("root=/dev/mapper/cryptroot")
    if btrfs:
        args.append("rootflags=subvol=@")
    if nvidia:
        args.append("nvidia_drm.modeset=1")
    if console:
        if not re.match(r"^tty[A-Za-z0-9]+(,\d+)?$", console):
            raise ValueError(f"invalid console {console!r}")
        args += [f"console={console}", "console=tty0"]
    return " ".join(args)


def edit_default_grub(text: str, settings: dict[str, str]) -> str:
    """Set KEY="value" lines in /etc/default/grub, keeping everything else."""
    lines = text.splitlines()
    for key, value in settings.items():
        line = f'{key}="{value}"'
        pat = re.compile(rf"^\s*#?\s*{re.escape(key)}=")
        for i, ln in enumerate(lines):
            if pat.match(ln):
                lines[i] = line
                break
        else:
            lines.append(line)
    return "\n".join(lines) + "\n"


def grub_settings(cmdline: str, os_prober: bool, theme: str) -> dict[str, str]:
    s = {"GRUB_DISTRIBUTOR": "Dmon", "GRUB_TIMEOUT": "5", "GRUB_TIMEOUT_STYLE": "menu",
         "GRUB_CMDLINE_LINUX_DEFAULT": "loglevel=3 quiet splash", "GRUB_CMDLINE_LINUX": cmdline,
         "GRUB_GFXMODE": "auto", "GRUB_GFXPAYLOAD_LINUX": "keep",
         "GRUB_DISABLE_OS_PROBER": "false" if os_prober else "true"}
    if theme:
        s["GRUB_THEME"] = theme
    return s


def locale_gen(text: str, locales: list[str]) -> str:
    out = []
    for ln in text.splitlines():
        stripped = ln.lstrip("#").strip()
        if any(stripped.startswith(f"{loc} ") for loc in locales):
            out.append(stripped)
        else:
            out.append(ln)
    present = {ln.split()[0] for ln in out if ln and not ln.startswith("#")}
    for loc in locales:
        if loc not in present:
            out.append(f"{loc} UTF-8" if loc.endswith("UTF-8") else f"{loc} ISO-8859-1")
    return "\n".join(out) + "\n"


def hosts(hostname: str) -> str:
    return ("127.0.0.1\tlocalhost\n::1\t\tlocalhost\n"
            f"127.0.1.1\t{hostname}.localdomain\t{hostname}\n")


def sudoers_wheel() -> str:
    return "# Written by the Dmon installer: members of wheel may use sudo.\n%wheel ALL=(ALL:ALL) ALL\n"


def sway_keyboard(layout: str) -> str:
    return f'# Written by the Dmon installer.\ninput type:keyboard {{\n    xkb_layout "{layout}"\n}}\n'


def xorg_keyboard(layout: str) -> str:
    return ('# Written by the Dmon installer (keyboard on the login screen).\n'
            'Section "InputClass"\n    Identifier "system-keyboard"\n    MatchIsKeyboard "on"\n'
            f'    Option "XkbLayout" "{layout}"\nEndSection\n')


def sddm_conf() -> str:
    return ("# Written by the Dmon installer.\n[Theme]\nCurrent=dmon-lofi\n\n"
            "[General]\n# The greeter runs on X11 (xorg-server); the Dmon session itself is Wayland.\n"
            "DisplayServer=x11\n")


def plymouth_conf() -> str:
    return "[Daemon]\nTheme=dmon\nShowDelay=0\n"


def zram_conf() -> str:
    return "[zram0]\nzram-size = min(ram / 2, 8192)\ncompression-algorithm = zstd\n"


def pacman_dmon_section(text: str) -> str:
    """Add the [dmon] repository ahead of [core], once."""
    if re.search(r"^\[dmon\]", text, re.M):
        return text
    block = ("# Dmon Linux packages (signed; key in dmon-keyring)\n[dmon]\n"
             "Include = /etc/pacman.d/dmon-mirrorlist\n\n")
    m = re.search(r"^\[core\]", text, re.M)
    if not m:
        return text + "\n" + block
    return text[:m.start()] + block + text[m.start():]


def pacman_enable_multilib(text: str) -> str:
    return re.sub(r"^#\[multilib\]\n#Include = (.*)$", r"[multilib]\nInclude = \1", text, flags=re.M)


def mirrorlist_has_server(text: str) -> bool:
    return any(ln.strip().startswith("Server") for ln in text.splitlines())
