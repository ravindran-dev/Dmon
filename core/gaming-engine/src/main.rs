//! Dmon Gaming Hub. `dmon gaming` opens it.
mod diagnostics;
mod discovery;
mod downloads;
mod launch;
mod platform;
mod state;
mod stores;
mod telemetry;
mod ui;

fn main() {
    std::process::exit(diagnostics::ui_session(ui::run));
}
