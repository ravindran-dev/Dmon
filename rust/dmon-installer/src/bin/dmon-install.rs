//! dmon-install - the Dmon Linux installer.
use clap::Parser;
use dmon_installer::executor::{Executor, Runner, select_packages};
use dmon_installer::hardware::{self, Hardware};
use dmon_installer::model::{Disk, InstallPlan, Secrets, human};
use dmon_installer::storage::plan_storage;
use dmon_installer::term::{Stop, catch_interrupts};
use dmon_installer::wizard::Wizard;
use dmon_installer::{VERSION, log};
use std::fs::File;
use std::io::Read;
use std::os::fd::FromRawFd;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

const EXAMPLES: &str = r#"  dmon-install                       guided installation (live environment, as root)
  dmon-install --dry-run             walk through everything; print commands, change nothing
  dmon-install --image disk.img      offer a disk image file as a target (VM fixtures, tests)
  dmon-install --list-disks [--json] show disks, partitions and free space (read-only)
  dmon-install --hardware [--json]   show detected hardware (read-only)
  dmon-install --plan plan.json --check        validate a saved plan against this machine
  dmon-install --plan plan.json --secrets-fd 3 unattended install; secrets as JSON
                                               {"user": ..., "root": ..., "luks": ...} on fd 3"#;

/// Dmon Linux installer
#[derive(Parser)]
#[command(name = "dmon-install", version = VERSION, after_help = EXAMPLES)]
struct Options {
    /// print commands to the log, change nothing
    #[arg(short = 'n', long)]
    dry_run: bool,
    /// disk image file to offer as a target
    #[arg(long)]
    image: Vec<String>,
    /// show disks, partitions and free space
    #[arg(long)]
    list_disks: bool,
    /// show detected hardware
    #[arg(long)]
    hardware: bool,
    #[arg(long)]
    json: bool,
    /// a saved plan
    #[arg(long)]
    plan: Option<PathBuf>,
    /// with --plan: validate only
    #[arg(long)]
    check: bool,
    /// file descriptor to read the passwords from
    #[arg(long)]
    secrets_fd: Option<i32>,
    #[arg(short, long)]
    verbose: bool,
}

/// An exit code with a message for the terminal.
type Outcome = Result<u8, (u8, String)>;

fn print_disks(disks: &[Disk]) {
    for d in disks {
        let flags = [(d.live_medium, "LIVE MEDIUM"), (d.external(), "external"), (d.readonly, "read-only")];
        let flags: Vec<&str> = flags.iter().filter(|f| f.0).map(|f| f.1).collect();
        println!("{}  {}  {}", d.title(), if d.pttype.is_empty() { "no table" } else { &d.pttype }, flags.join(" "));
        for p in &d.partitions {
            let size = if p.size == 0 { "?".into() } else { human(p.size * d.sector_size) };
            println!("   {:<20} {size:>10}  {}  {}", p.path, p.describe(), p.mountpoints.join(" "));
        }
        for f in &d.free {
            println!("   {:<20} {:>10}  (sector {})", "unallocated", human(f.size * d.sector_size), f.start);
        }
        for h in &d.holders {
            println!("   ! {h}");
        }
    }
}

fn print_hardware(hw: &Hardware) {
    let yes = |on: bool| if on { "yes" } else { "no" };
    println!("firmware: {}\nefi_bits: {}\nsecure_boot: {}", hw.firmware, hw.efi_bits, hw.secure_boot.map_or("unknown", yes));
    println!("cpu_vendor: {}\ncpu_model: {}\nmemory: {}", hw.cpu_vendor, hw.cpu_model, hw.memory);
    let gpus: Vec<String> = hw.gpus.iter().map(|g| format!("{} {} at {}", g.vendor, g.id, g.slot)).collect();
    println!("gpus: {}\nbattery: {}\nbluetooth: {}", gpus.join(", "), yes(hw.battery), yes(hw.bluetooth));
    println!("wireless: {}\nvirtual: {}", yes(hw.wireless), hw.virtual_machine);
}

fn json(value: &impl serde::Serialize) -> String {
    serde_json::to_string_pretty(value).unwrap_or_default()
}

fn with_images(hw: &Hardware, images: &[String]) -> Result<Vec<Disk>, (u8, String)> {
    let mut disks = hw.disks.clone();
    for image in images {
        disks.push(hardware::read_image(image).map_err(|why| (1, why))?);
    }
    Ok(disks)
}

fn from_plan(options: &Options, file: &Path, hw: Hardware, log_dir: PathBuf) -> Outcome {
    let failed = |why: String| (1, why);
    let text = std::fs::read_to_string(file).map_err(|e| failed(format!("{}: {e}", file.display())))?;
    let mut plan = InstallPlan::from_json(&text).map_err(failed)?;
    plan.firmware = hw.firmware.clone();
    let disk = with_images(&hw, &options.image)?.into_iter().find(|d| d.path == plan.disk);
    let disk = disk.ok_or_else(|| failed(format!("disk {} not found", plan.disk)))?;
    if disk.identity() != plan.disk_identity {
        return Err(failed(format!("{} does not match the identity saved in the plan", plan.disk)));
    }
    let sp = plan_storage(&mut plan, &disk, hw.uefi());
    sp.summary().iter().for_each(|line| println!("{line}"));
    sp.warnings.iter().for_each(|w| println!("warning: {w}"));
    if !sp.ok() {
        sp.errors.iter().for_each(|e| eprintln!("error: {e}"));
        return Ok(3);
    }
    if options.check {
        let packages = select_packages(&plan, &hw).map_err(failed)?;
        println!("plan is valid; {} packages: {}", packages.len(), packages.join(" "));
        return Ok(0);
    }
    let fd = options.secrets_fd.filter(|fd| *fd >= 0).ok_or((2, "unattended installs need --secrets-fd".to_string()))?;
    let mut secrets = String::new();
    // SAFETY: the caller opened this descriptor for us, and nothing else uses it
    unsafe { File::from_raw_fd(fd) }.read_to_string(&mut secrets).map_err(|e| failed(format!("cannot read the secrets: {e}")))?;
    let secrets = Secrets::from_json(&secrets).map_err(failed)?;
    log::hide(&secrets);
    let log_file = log_dir.join("install.log");
    let stopped = |stop: Stop| match stop {
        Stop::Interrupted => (130, "cancelled".to_string()),
        why => failed(format!("{why}\nlog: {}", log_file.display())),
    };
    let mut executor = Executor::new(plan, sp, secrets, hw, Runner::new(options.dry_run), log_dir).map_err(stopped)?;
    executor.run(Box::new(|i, n, title| println!("[{i}/{n}] {title}"))).map_err(stopped)?;
    if options.dry_run {
        executor.runner.history.iter().for_each(|command| println!("  {}", command.join(" ")));
    }
    Ok(0)
}

fn guided(options: Options, hw: Hardware, log_dir: PathBuf) -> Outcome {
    let log_file = log_dir.join("install.log");
    let mut wizard = Wizard::new(hw, options.image, options.dry_run, log_dir);
    wizard.welcome();
    if options.dry_run {
        println!("  DRY RUN: commands are printed to the log, nothing is executed.\n");
    }
    wizard.requirements();
    match wizard.menu() {
        Ok(done) => {
            println!("log: {}", log_file.display());
            Ok(if done { 0 } else { 1 })
        }
        Err(Stop::Interrupted) => {
            println!("\ncancelled; nothing was changed unless the installation had started");
            Ok(130)
        }
        Err(Stop::EndOfInput) => Ok(1),
        Err(Stop::Failed(why)) => Err((1, why)),
    }
}

fn run(options: Options) -> Outcome {
    if options.list_disks || options.hardware {
        let hw = hardware::detect();
        if options.hardware {
            if options.json { println!("{}", json(&hw)) } else { print_hardware(&hw) }
        }
        if options.list_disks {
            let disks = with_images(&hw, &options.image)?;
            if options.json { println!("{}", json(&disks)) } else { print_disks(&disks) }
        }
        return Ok(0);
    }
    let log_dir = log::start(options.verbose).map_err(|why| (1, why))?;
    log::info(format!("dmon-install {VERSION} (dry_run={})", options.dry_run));
    catch_interrupts();
    let hw = hardware::detect();
    match options.plan.clone() {
        Some(plan) => from_plan(&options, &plan, hw, log_dir),
        None => guided(options, hw, log_dir),
    }
}

fn main() -> ExitCode {
    match run(Options::parse()) {
        Ok(code) => code.into(),
        Err((code, why)) => {
            eprintln!("dmon-install: {why}");
            code.into()
        }
    }
}
