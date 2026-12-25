# Known issues and test status (0.3.0)

## Verified

- Desktop unit tests and Linux tests pass. Installer coverage includes real
  `sfdisk` partitioning of disk images, preserving existing partition entries
  and data, aborting on a changed disk, and refusing real disks outside the
  live environment.
- All Dmon packages and SwayFX 0.6.1 build with `makepkg` (host build, not a
  clean chroot).
- Dmon Core IPC against a live SwayFX session (read-only methods).
- SDK: scaffold, validate, test, preview, build, package and install.

## Release validation

- Staging promotion requires the VM install and ISO boot reports for the
  candidate, a release signing key, and the public package repository URL.
  See [building.md](building.md) for the test sequence.
- Clean-chroot package builds still need verification. Set `DMON_CHROOT` to an
  initialized chroot directory.
- Installs on real hardware.

## Limitations

- No Secure Boot.
- `dmon-studio` and `dmon-welcome` are not built yet (no implementation).
- The AI usage widgets and voice dictation are not packaged.
- Dmon Jarvis needs LocalMind and Ollama, which are not included.
- Archon builds AUR apps without internet, so recipes that download files while
  they build fail. Their `-bin` versions usually work.
- The phone page needs KDE Connect: `sudo pacman -S kdeconnect`.
- The hotspot shares the Wi-Fi connection only when the Wi-Fi card can do both
  at once. It has been tried on one computer.
- Dmon Gate needs `plasma-workspace` (it imports Plasma QML modules); the
  default greeter is Dmon Lofi.
- No public repository URL yet: `dmon-mirrorlist` is empty until one is set
  with `DMON_REPO_URL`.
