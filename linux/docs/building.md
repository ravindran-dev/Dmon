# Building Dmon Linux

Everything is driven by the top-level `Makefile`.

| Target | Needs | Result |
| --- | --- | --- |
| `make deps` | sudo | Installs `base-devel archiso devtools qemu-full edk2-ovmf mtools shellcheck` |
| `make lint` | | shellcheck, `bash -n`, Python compile, JSON schema checks |
| `make test` | | Unit tests (desktop + installer on disk images) |
| `make packages` | | `linux/out/packages/*.pkg.tar.zst` (set `DMON_CHROOT` to an initialized chroot directory for release builds) |
| `make repository` | signing key | Signed repo in `linux/out/repo/staging/x86_64` |
| `make iso-net` / `iso-full` / `iso` | archiso, root or user namespaces | `linux/out/iso/*.iso` + `.sha256` |
| `make test-vm ISO=...` | qemu, OVMF | Boot + unattended installs on virtual disks |
| `make release RELEASE_ISO=...` | signed ISO, package signing key, public repo URL and passing VM checks | Promotes the tested staging repository to stable |
| `make clean` | | Removes default build outputs and keeps signing keys |

## Signing keys

    linux/build/keys.sh dev        # local development key (git-ignored, linux/out/keys)
    linux/build/keys.sh show

Release keys never live in the repository. Set `DMON_GNUPGHOME` and
`DMON_SIGN_KEY` to use a key from a hardware token or a separate keyring.
Set `DMON_OUT` to a fresh output directory for a public release and export its
public key with `linux/build/keys.sh export` before building packages. Set
`DMON_REPO_URL` to the public `Server` URL for the stable package repository so
the installed system receives Dmon updates.

## SwayFX

`linux/packages/swayfx/PKGBUILD` pins SwayFX 0.6.1 by SHA-512. Rebuild it
whenever `scenefx` or `wlroots0.20` change ABI (pacman will report a missing
`libscenefx-*.so`).

## Archon

`linux/packages/archon/PKGBUILD` builds the Archon store from one commit of its
repository, pinned by SHA-256. To update it, raise `_commit`, the checksum and
`pkgrel` (or `pkgver`), then run `linux/build/build-packages.sh archon`.

## ISO

`linux/build/build-iso.sh` copies the installed archiso `releng` profile,
removes what Dmon does not ship and overlays `linux/iso/profile`. The Full ISO
also runs `offline-repo.sh`, which resolves the packages for Standard and
Minimal installations with Mesa, verifies their signatures and signs a
`dmon-offline` database.

Build the installer-test image separately with `DMON_TEST_HOOKS=1 make iso-full`.
Run `make test-vm ISO=path/to/full-test.iso` to test disk installs without a network.
Build the regular ISO with `make iso-full` and boot it with
`linux/build/test-vm.sh boot path/to/full.iso` before promotion. The regular image
omits the unattended test service. Builds made with a release key also produce
a detached `.sig` for the regular ISO.

Images are named by date. For a second image on the same day, set
`DMON_ISO_VERSION`, for example `2026.12.25.1`.

Set `DMON_OFFLINE_REPO` to the tested image profile's `airootfs/opt/dmon/repo/offline`
directory to reuse its signed package snapshot in the regular Full ISO. Promotion
checks that the Full ISO contains the same offline database as the Full test ISO.

## CI

`.github/workflows/ci.yml` runs lint, tests and package builds in an
`archlinux:base-devel` container on pushes and pull requests.
