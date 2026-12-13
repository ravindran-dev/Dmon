//! What a Dmon extension needs: the active theme's colours and Dmon Core.
//!
//! ```no_run
//! let accent = dmon_sdk::theme::hex("accent");
//! let mut core = dmon_sdk::ipc::Client::connect()?;
//! let status = core.call("system.status", serde_json::json!({}))?;
//! # Ok::<(), dmon_sdk::ipc::Error>(())
//! ```

pub mod ipc;
pub mod theme;

pub use serde_json::{self, Value, json};
