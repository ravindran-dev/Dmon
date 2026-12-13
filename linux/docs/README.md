# Dmon Linux

**Own your space.** Dmon Linux is a rolling-release distribution **based on
Arch Linux**, with the Dmon Desktop on the SwayFX Wayland compositor. It is an
independent project and not an official Arch Linux product.

| Product | What it is | Where |
| --- | --- | --- |
| Dmon Linux | Bootable, installable distribution (ISO) | `linux/iso`, `linux/build/build-iso.sh` |
| Dmon Desktop | The desktop as pacman packages, also for existing Arch systems | `linux/packages/dmon` |
| Dmon Installer | Guided installer, terminal frontend | `rust/dmon-installer` (`dmon-install`) |
| Dmon Core | Desktop services and IPC (`dmon-core`, `dmon` CLI) | `rust/dmon-cli`, `linux/core` |
| Dmon SDK | Extension toolkit (`dmon sdk`) | `rust/dmon-cli`, templates in `linux/sdk`, `docs/sdk/` |
| Dmon Repository | Signed pacman repository | `linux/build/repo.sh` |
| Dmon Build | Package, repository, ISO and VM-test tooling | `Makefile`, `linux/build` |
| Dmon Recovery | Recovery environment and tools | `rust/dmon-installer` (`dmon-recovery`), ISO "Recovery" entry |

The path from download to desktop:

    ISO -> USB -> live environment -> "Start Dmon Installer" -> choose a disk mode
    -> install -> remove USB -> Dmon Genesis (GRUB) -> Dmon Awakening (Plymouth)
    -> Dmon Gate (SDDM) -> Dmon Desktop

## Documentation

| Topic | File |
| --- | --- |
| System requirements and hardware (incl. NVIDIA) | [requirements.md](requirements.md) |
| Download verification and bootable USB | [usb.md](usb.md) |
| Live desktop and installation (free space, dual boot, external SSD, manual, encryption) | [installation.md](installation.md) |
| Package repository; Dmon Desktop on existing Arch | [repository.md](repository.md) |
| Customisation (themes, profiles, configuration layers) | [customization.md](customization.md) |
| Updating | [updating.md](updating.md) |
| Troubleshooting and recovery | [recovery.md](recovery.md) |
| Building packages and ISOs, CI, releases | [building.md](building.md) |
| Security and vulnerability reporting | [security.md](security.md) |
| Contributing | [contributing.md](contributing.md) |
| Licensing | [licensing.md](licensing.md) |
| Known issues and test status | [known-issues.md](known-issues.md) |
| Repository audit / package map | [inventory.md](inventory.md) |
| SDK | [sdk/overview.md](sdk/overview.md) |
