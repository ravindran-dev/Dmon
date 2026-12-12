mod discovery;
mod downloads;
mod launch;
mod state;
mod telemetry;

use serde::Deserialize;
use serde_json::{Value, json};
use std::io::{self, Write};
use std::path::PathBuf;

#[derive(Deserialize)]
#[serde(tag = "operation", rename_all = "snake_case")]
enum Request {
    InstalledTitles {
        home: PathBuf,
        config: PathBuf,
        data: PathBuf,
        legendary: PathBuf,
    },
    SteamTitles {
        roots: Vec<PathBuf>,
    },
    Telemetry {
        proc: PathBuf,
        sensors: Vec<PathBuf>,
    },
    LaunchPrefix {
        options: launch::Options,
    },
    EpicProcesses {
        legendary: PathBuf,
        directory: PathBuf,
        proc: PathBuf,
    },
    LoadState {
        path: PathBuf,
    },
    SaveState {
        path: PathBuf,
        data: Value,
    },
    DownloadStatus {
        log: PathBuf,
    },
    Fans {
        hwmon: PathBuf,
    },
}

fn respond(request: Request) -> Value {
    match request {
        Request::InstalledTitles {
            home,
            config,
            data,
            legendary,
        } => json!(discovery::installed_titles(
            &home, &config, &data, &legendary
        )),
        Request::SteamTitles { roots } => json!(discovery::steam_titles(&roots)),
        Request::Telemetry { proc, sensors } => json!(telemetry::snapshot(&proc, &sensors)),
        Request::LaunchPrefix { options } => launch::launch_prefix(options),
        Request::EpicProcesses {
            legendary,
            directory,
            proc,
        } => json!(downloads::epic_processes(&legendary, &directory, &proc)),
        Request::LoadState { path } => state::load(&path),
        Request::SaveState { path, data } => state::save(&path, data),
        Request::DownloadStatus { log } => json!(downloads::download_status(&log)),
        Request::Fans { hwmon } => json!(telemetry::fans(&hwmon)),
    }
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let request = serde_json::from_reader(io::stdin().lock())?;
    let mut stdout = io::stdout().lock();
    serde_json::to_writer(&mut stdout, &respond(request))?;
    writeln!(stdout)?;
    Ok(())
}
