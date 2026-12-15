//! Send text to a clipboard utility only on an explicit /copy command.
use std::io::{self, Write};
use std::process::{Command, Stdio};

pub(crate) fn copy(text: &str) -> io::Result<()> {
    #[cfg(windows)]
    let mut command = Command::new(
        std::path::PathBuf::from(
            std::env::var_os("SystemRoot").unwrap_or_else(|| "C:\\Windows".into()),
        )
        .join("System32")
        .join("clip.exe"),
    );
    #[cfg(target_os = "macos")]
    let mut command = Command::new("pbcopy");
    #[cfg(all(not(windows), not(target_os = "macos")))]
    let mut command = if std::env::var_os("WAYLAND_DISPLAY").is_some() {
        Command::new("wl-copy")
    } else {
        let mut xclip = Command::new("xclip");
        xclip.args(["-selection", "clipboard"]);
        xclip
    };
    let mut child = command
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()?;
    #[cfg(windows)]
    let bytes: Vec<u8> = std::iter::once(0xfeff)
        .chain(text.encode_utf16())
        .flat_map(u16::to_le_bytes)
        .collect();
    #[cfg(not(windows))]
    let bytes = text.as_bytes();
    let sent = child
        .stdin
        .take()
        .expect("piped clipboard")
        .write_all(bytes.as_ref());
    let status = child.wait()?;
    sent?;
    if !status.success() {
        return Err(io::Error::other("clipboard utility failed"));
    }
    Ok(())
}
