# Building Dmon Linux

Everything is driven by the top-level `Makefile`.

| Target | Needs | Result |
| --- | --- | --- |
| `make deps` | sudo | Installs `base-devel archiso devtools qemu-full edk2-ovmf mtools shellcheck` |
| `make lint` | | shellcheck, `bash -n`, Python compile, JSON schema checks |
| `make test` | | Unit tests (desktop + installer on disk images) |
| `make packages` | | `linux/out/packages/*.pkg.tar.zst` (set `DMON_CHROOT=1` for clean-chroot builds) |
| `make repository` | signing key | Signed repo in `linux/out/repo/staging/x86_64` |
| `make iso-net` / `iso-full` / `iso` | sudo, archiso | `linux/out/iso/*.iso` + `.sha256` |
| `make test-vm ISO=...` | qemu, OVMF | Boot + unattended installs on virtual disks |
| `make release` | all of the above | Promotes staging → stable after `vm-passed` |
| `make clean` | | Removes `linux/out` (keeps signing keys) |

## Signing keys

    linux/build/keys.sh dev        # local development key (git-ignored, linux/out/keys)
    linux/build/keys.sh show

Release keys never live in the repository. Set `DMON_GNUPGHOME` and
`DMON_SIGN_KEY` to use a key from a hardware token or a separate keyring.

## SwayFX

`linux/packages/swayfx/PKGBUILD` pins SwayFX 0.6.1 by SHA-512. Rebuild it
whenever `scenefx` or `wlroots0.20` change ABI (pacman will report a missing
`libscenefx-*.so`).

## ISO

`linux/build/build-iso.sh` copies the installed archiso `releng` profile,
removes what Dmon does not ship and overlays `linux/iso/profile`. The Full ISO
additionally runs `offline-repo.sh`, which downloads the installer's complete
dependency closure, verifies every Arch signature and signs a `dmon-offline`
database.

## CI

`.github/workflows/ci.yml` runs lint, tests and package builds in an
`archlinux:base-devel` container on every push; ISO builds run on tags.
