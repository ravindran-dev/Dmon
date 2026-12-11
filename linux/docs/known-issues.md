# Known issues and test status (0.2.0)

## Verified

- Desktop unit tests: 80/81 pass (one pre-existing failure:
  `test_clock_anchor_uses_live_bar_extent_without_probes`).
- Installer: 31 tests pass, including real `sfdisk` partitioning of disk images
  that keeps Windows partitions byte-identical, aborts on a changed disk, and
  refuses real disks outside the live environment.
- All Dmon packages and SwayFX 0.6.1 build with `makepkg` (host build, not a
  clean chroot).
- Dmon Core IPC against a live SwayFX session (read-only methods).
- SDK: scaffold, validate, test, preview, build, package and install.

## Not yet verified

- ISO build (`mkarchiso` needs root), ISO boot and VM installs
  (`make test-vm`). Until `linux/out/test-results/vm-passed` exists, nothing
  is promoted to `stable`.
- Clean-chroot package builds (`DMON_CHROOT=1`).
- Installs on real hardware.

## Limitations

- No Secure Boot.
- `dmon-studio` and `dmon-welcome` are not built yet (no implementation).
- `graphite-powerd` and the hotspot integration are not packaged.
- Dmon Gate needs `plasma-workspace` (it imports Plasma QML modules); the
  default greeter is Dmon Lofi.
- No public repository URL yet: `dmon-mirrorlist` is empty until one is set
  with `DMON_REPO_URL`.
