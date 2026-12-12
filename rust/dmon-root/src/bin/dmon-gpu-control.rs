fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    std::process::exit(dmon_root::gpu::main(&args));
}
