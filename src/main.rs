#![windows_subsystem = "windows"]

fn main() {
    let args: Vec<std::path::PathBuf> = std::env::args_os().skip(1).map(Into::into).collect();
    if args.first().is_some_and(|a| a.as_os_str() == "--uninstall") {
        return quire::shell::separate();
    }
    if let Err(e) = quire::win::run(args) {
        quire::shell::fatal(&format!("Quire could not start.\n\n{}", e.message()));
    }
}
