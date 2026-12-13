# Contributing

1. `make lint test` must pass.
2. Installer changes need a test in `rust/dmon-installer` (see `src/executor/tests.rs`);
   destructive behaviour is tested **only on disk image files**, never on real
   disks.
3. New user-visible files: add them to `rust/dmon-build/src/stage.rs` so they are
   packaged, and keep paths free of any home directory.
4. Commits: imperative subject, explain *why* in the body.
