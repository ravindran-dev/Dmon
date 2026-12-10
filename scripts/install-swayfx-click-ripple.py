#!/usr/bin/env python3
"""Build the optional Dmon click ripple against SwayFX 0.6.1."""

import shutil
import subprocess
from pathlib import Path
from tempfile import TemporaryDirectory


def run(*command, **kwargs):
    subprocess.run(command, check=True, **kwargs)


def main():
    patch = Path(__file__).resolve().with_name("swayfx-click-ripple.patch")
    destination = Path.home() / ".local/libexec/dmon/click-ripple/sway"

    with TemporaryDirectory(prefix="dmon-swayfx-") as directory:
        workspace = Path(directory)
        upstream = workspace / "upstream"
        source = workspace / "source"
        build = workspace / "build"
        run("git", "clone", "--quiet", "--depth", "1", "--branch", "0.6.1",
            "https://github.com/wlrfx/swayfx.git", upstream)
        commit = subprocess.check_output(["git", "-C", upstream, "rev-parse", "HEAD"], text=True).strip()
        if commit != "98429c6f98f77b08b10e8cedd780966a4fe446fc":
            raise SystemExit("The upstream SwayFX 0.6.1 tag does not match the expected commit.")

        source.mkdir()
        archive = workspace / "swayfx.tar"
        run("git", "-C", upstream, "archive", "--output", archive, "HEAD")
        run("tar", "-xf", archive, "-C", source)
        run("git", "-C", source, "apply", "--whitespace=error", patch)
        run("meson", "setup", "--prefix=/usr", "--sysconfdir=/etc", "--buildtype=release",
            "--wrap-mode=nodownload", "-Dsd-bus-provider=libsystemd", "-Dman-pages=disabled",
            "-Dwerror=false", build, source)
        run("meson", "compile", "-C", build, "-j", "4", "sway")
        executable = build / "sway/sway"
        run(executable, "--version")

        destination.parent.mkdir(parents=True, exist_ok=True)
        with TemporaryDirectory(dir=destination.parent) as staging:
            staged = Path(staging) / "sway"
            shutil.copy2(executable, staged)
            staged.replace(destination)

    print(f"Installed {destination}. The updated Dmon SwayFX session loads it at sign-in.")


if __name__ == "__main__":
    main()
