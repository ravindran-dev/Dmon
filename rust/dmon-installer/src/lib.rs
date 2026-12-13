//! Dmon Installer - guided installation shared by the menu and unattended runs.
//!
//!   hardware   discovery (read-only: lsblk, sfdisk -J, /sys, /proc)
//!   model      disks, the declarative plan, secrets
//!   storage    planning and validation of the four storage modes (pure)
//!   packages   profile / kernel / driver package selection (pure)
//!   targetconf file contents for the target system (pure)
//!   executor   performs a validated plan against an explicit target
//!   validate   checks the installed target
//!   wizard     the terminal screens, with `menu` for the arrow keys
pub mod executor;
pub mod hardware;
pub mod log;
pub mod menu;
pub mod model;
pub mod packages;
pub mod storage;
pub mod targetconf;
pub mod term;
pub mod validate;
pub mod wizard;

pub const VERSION: &str = env!("CARGO_PKG_VERSION");
