# Security

- Packages and repository databases are signed; pacman runs with
  `SigLevel = Required`.
- The installer never writes passwords to disk logs or saved plans; secrets are
  passed on stdin.
- Real disks are only writable from the live medium; partition tables are
  re-verified immediately before writing.
- Dmon Core listens on a per-user socket (`$XDG_RUNTIME_DIR/dmon/core.sock`,
  mode 0600) and rejects connections from other uids (`SO_PEERCRED`).
- Extensions started by Core get tokens limited to the permissions in their
  manifest. `dmon sdk install` shows the permissions and asks first, and
  refuses archives with absolute paths, `..` or links.
- No telemetry.

## Reporting a vulnerability

Open a private security advisory on the GitHub repository. Please do not file
public issues for vulnerabilities.
