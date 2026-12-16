#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]
#![forbid(unsafe_code)]

fn main() {
    if std::env::args_os().nth(1).as_deref() == Some(std::ffi::OsStr::new("--chatgpt-worker")) {
        return orchester_netz::run_chatgpt_worker();
    }
    #[cfg(windows)]
    let mut companion = None;
    #[cfg(windows)]
    if let Ok(path) = std::env::current_exe() {
        let companion_path = path.with_file_name("Orchester.ModelDock.exe");
        if companion_path.is_file() {
            // The optional per-user companion reads the authorized chooser only.
            // Do not launch it on the --chatgpt-worker path above. Passing our
            // PID lets the companion exit when this process quits or crashes.
            companion = std::process::Command::new(companion_path)
                .arg("--parent-pid")
                .arg(std::process::id().to_string())
                .spawn()
                .ok();
        }
    }
    let result = orchester_desktop::run();
    #[cfg(windows)]
    if let Some(mut child) = companion {
        let _ = child.kill();
        let _ = child.wait();
    }
    result.expect("failed to run the Orchester desktop shell");
}
