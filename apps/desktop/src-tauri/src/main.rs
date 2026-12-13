#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]
#![forbid(unsafe_code)]

fn main() {
    if std::env::args_os().nth(1).as_deref() == Some(std::ffi::OsStr::new("--chatgpt-worker")) {
        return orchester_netz::run_chatgpt_worker();
    }
    #[cfg(windows)]
    if let Ok(path) = std::env::current_exe() {
        let companion = path.with_file_name("Orchester.ModelDock.exe");
        if companion.is_file() {
            // The optional per-user companion reads the authorized chooser only.
            // Do not launch it on the --chatgpt-worker path above.
            let _ = std::process::Command::new(companion).spawn();
        }
    }
    orchester_desktop::run().expect("failed to run the Orchester desktop shell");
}
