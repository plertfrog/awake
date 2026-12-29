//! Entry point. One program serves the tray app, the hook and setup helpers.
#![cfg_attr(windows, windows_subsystem = "windows")]

#[cfg(windows)]
fn main() {
    use awake::{hooks, sim, win};
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.first().map(String::as_str) {
        // First, because it runs often and must be fast.
        Some(a) if a == hooks::HOOK_ARG => win::hook::run(),
        None => win::app::run(false),
        Some("--autostart") => win::app::run(true),
        Some("--quit") => win::app::quit_running(),
        Some("--enable-autostart") => exit_on_error(win::startup::set(true)),
        Some("--uninstall-cleanup") => exit_on_error(win::startup::set(false)),
        Some("--setup-hooks") => win::review::setup_hooks(),
        Some("--has-hooks") => std::process::exit(!win::review::any_hooks() as i32),
        Some("--remove-hooks") => win::review::remove_all_silently(),
        Some("--simulate") => match args.get(1) {
            Some(file) => exit_on_error(std::fs::write(file, sim::report())),
            None => std::process::exit(2),
        },
        Some(_) => std::process::exit(2),
    }
}

#[cfg(windows)]
fn exit_on_error(r: std::io::Result<()>) {
    if r.is_err() {
        std::process::exit(1);
    }
}

#[cfg(not(windows))]
fn main() {
    eprintln!("Awake runs on Windows only.");
}
