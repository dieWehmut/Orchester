fn main() {
    tauri_build::try_build(tauri_build::Attributes::new().app_manifest(
        tauri_build::AppManifest::new().commands(&["open_conversation_window", "phone_pairing"]),
    ))
    .expect("desktop build failed");
}
