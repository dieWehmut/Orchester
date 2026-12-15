//! The desktop pairing view needs no embedded browser frame. Only the trusted
//! embedded runtime can call this command. Neither URLs nor extra headers
//! can be supplied by the renderer.
use reqwest::{redirect::Policy, Client};
use serde_json::Value;
use std::{net::Ipv4Addr, time::Duration};

const PANEL: &str = "http://127.0.0.1:7337/pairing";
const MAX_REPLY: usize = 128 * 1024;

fn allowed(action: &str, address: Option<&str>) -> bool {
    match action {
        "state" | "browser" => address.is_none(),
        "show" | "renew" => address
            .and_then(|ip| ip.parse::<Ipv4Addr>().ok())
            .is_some_and(|ip| ip.is_private()),
        _ => false,
    }
}

#[cfg(windows)]
fn open_panel() -> Result<Value, &'static str> {
    use std::os::windows::process::CommandExt;
    let root = std::env::var_os("SystemRoot").ok_or("unavailable")?;
    std::process::Command::new(std::path::PathBuf::from(root).join("System32/rundll32.exe"))
        .args(["url.dll,FileProtocolHandler", PANEL])
        .creation_flags(0x08000000)
        .spawn()
        .map_err(|_| "unavailable")?;
    Ok(Value::Null)
}

#[cfg(not(windows))]
fn open_panel() -> Result<Value, &'static str> {
    Err("unavailable")
}

#[tauri::command]
pub(crate) async fn phone_pairing(
    action: String,
    address: Option<String>,
) -> Result<Value, &'static str> {
    if !allowed(&action, address.as_deref()) {
        return Err("invalid");
    }
    if action == "browser" {
        return open_panel();
    }
    let client = Client::builder()
        .no_proxy()
        .redirect(Policy::none())
        .connect_timeout(Duration::from_secs(2))
        .timeout(Duration::from_secs(if action == "state" { 5 } else { 48 }))
        .build()
        .map_err(|_| "unavailable")?;
    let mut request = client
        .post(format!("{PANEL}/{action}"))
        .header("x-orchester-desktop", "pairing-v1");
    if let Some(ip) = address {
        request = request.header("x-pairing-address", ip);
    }
    let mut response = request.send().await.map_err(|_| "unavailable")?;
    let ok = response.status().is_success();
    let mut bytes = Vec::new();
    while let Some(chunk) = response.chunk().await.map_err(|_| "unavailable")? {
        if bytes.len() + chunk.len() > MAX_REPLY {
            return Err("invalid");
        }
        bytes.extend_from_slice(&chunk);
    }
    let data: Value = serde_json::from_slice(&bytes).map_err(|_| "invalid")?;
    if !ok {
        return Err(match data.get("error").and_then(Value::as_str) {
            Some("busy") => "busy",
            Some("used") => "used",
            Some("expired") => "expired",
            _ => "unavailable",
        });
    }
    Ok(data)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn limits_targets_to_the_pairing_service() {
        assert!(allowed("browser", None));
        assert!(allowed("state", None));
        assert!(allowed("renew", Some("192.168.1.8")));
        assert!(allowed("show", Some("10.1.0.1")));
        for entry in [
            "127.0.0.1",
            "1.2.3.4",
            "10.0.0.2:7337",
            "10.0.0.5\r\nx: y",
            "",
        ] {
            assert!(!allowed("show", Some(entry)));
        }
        assert!(!allowed("../admin", None));
        assert!(!allowed("state", Some("10.1.2.3")));
        assert!(!allowed("renew", None));
    }
}
