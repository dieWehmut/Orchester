#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]
#![forbid(unsafe_code)]

fn main() {
    if std::env::args_os().nth(1).as_deref() == Some(std::ffi::OsStr::new("--chatgpt-worker")) {
        return orchester_netz::run_chatgpt_worker();
    }
    orchester_desktop::run().expect("failed to run the Orchester desktop shell");
}
