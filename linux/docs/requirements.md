# System requirements and hardware

| | Minimum | Recommended |
| --- | --- | --- |
| CPU | x86_64 (x86-64-v1) | 4+ cores |
| Memory | 4 GiB (live desktop needs ~2.5 GiB) | 8 GiB+ |
| Storage | 20 GiB (minimal profile), 30 GiB (standard) | 64 GiB+ SSD |
| Firmware | UEFI (BIOS boots the ISO; installs are UEFI-first) | UEFI, Secure Boot **off** |
| Graphics | Anything with a KMS driver, or the firmware framebuffer (Safe graphics mode) | Intel, AMD |

The installer checks the target size before it writes anything and refuses
plans that do not fit (the per-profile sizes are in
`linux/installer/dmon_installer/packages.py`).

## Graphics drivers

`dmon-install` detects GPUs from `/sys/bus/pci` and selects:

- **Intel**: `mesa vulkan-intel intel-media-driver`
- **AMD**: `mesa vulkan-radeon`
- **Virtual machines**: `mesa`
- **NVIDIA**: nothing proprietary is ever installed automatically (Mesa /
  Nouveau is the default). The GPU step offers `nvidia-open` (Turing / GTX 16xx
  and newer; `nvidia-open-dkms` with non-default kernels) plus `nvidia-utils`. With the
  proprietary driver, Dmon adds `nvidia_drm.modeset=1` and the session starts
  SwayFX with `--unsupported-gpu` (SwayFX does not support NVIDIA officially).
  Hybrid laptops render on the integrated GPU; `dmon gpu` wakes the dGPU on demand.

If the desktop does not start, boot **Safe graphics mode** from the ISO or add
`dmon.safe-graphics` to the kernel command line of an installed system: the
session falls back to software rendering (pixman).

## Secure Boot

Not supported in 0.2.0 (no signed shim). Disable Secure Boot to boot the ISO.
Windows keeps booting with Secure Boot off; BitLocker may ask for its recovery
key once, so **have your BitLocker recovery key before you start**.
