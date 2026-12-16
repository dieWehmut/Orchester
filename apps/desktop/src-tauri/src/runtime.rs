use std::{io, path::PathBuf};

use orchester_anwendung::OrchesterPaths;
use tauri::{ipc::CapabilityBuilder, Url};

pub(crate) fn desktop_paths() -> io::Result<OrchesterPaths> {
    let home = orchester_laufzeit::harness::orchester_home()
        .filter(|path| path.is_absolute())
        .ok_or_else(|| io::Error::other("Orchester requires an absolute user home directory"))?;
    // A shortcut's working directory may be the installation directory or
    // System32. Keep the initial workspace in writable per-user storage.
    let workspace = home.join("workspaces").join("default");
    std::fs::create_dir_all(&workspace)?;
    Ok(OrchesterPaths::new(home, workspace))
}

pub(crate) fn web_assets(resource_directory: PathBuf) -> io::Result<PathBuf> {
    let packaged = resource_directory.join("web");
    if packaged.join("index.html").is_file() {
        return Ok(packaged);
    }
    Err(io::Error::new(
        io::ErrorKind::NotFound,
        "Bundled web/index.html is missing",
    ))
}

/// The checked-in `build.devUrl` is only used when Tauri runs in development
/// mode; `tauri build` always serves the bundled assets through the embedded
/// runtime. The URL must stay on loopback without credentials.
pub(crate) fn dev_frontend_url(dev_url: Option<&Url>) -> Option<Url> {
    if !tauri::is_dev() {
        return None;
    }
    let url = dev_url?;
    if !matches!(url.scheme(), "http" | "https")
        || !url.username().is_empty()
        || url.password().is_some()
    {
        return None;
    }
    if !matches!(url.host_str(), Some("127.0.0.1") | Some("localhost")) {
        return None;
    }
    Some(url.clone())
}

/// The origin the webview navigates and grants Tauri IPC to. Development binds
/// it to the Vite dev server; every other build binds it to the embedded
/// runtime origin that also serves the bundled web assets.
pub(crate) fn frontend_origin(dev_frontend: Option<&Url>, embedded: &Url) -> Url {
    let Some(dev) = dev_frontend else {
        return embedded.clone();
    };
    let mut origin = dev.clone();
    origin.set_path("/");
    origin.set_query(None);
    origin.set_fragment(None);
    origin
}

/// In development the Vite page lives on the dev origin while the API stays on
/// the embedded origin. The injected bridge rewrites only `/api/v1` HTTP and
/// WebSocket targets to the embedded origin with credentials, so the web app
/// keeps using its same-origin relative paths during HMR development.
pub(crate) fn dev_api_bridge_script(api_origin: &Url) -> String {
    DEV_API_BRIDGE.replace("__API_ORIGIN__", &api_origin.origin().ascii_serialization())
}

const DEV_API_BRIDGE: &str = r#"(() => {
  const apiOrigin = "__API_ORIGIN__";
  const pageOrigin = window.location.origin;
  if (pageOrigin === apiOrigin) return;
  const apiPath = /^\/api\/v1(?:\/|$)/;
  function rewrite(raw) {
    try {
      const url = new URL(raw, window.location.href);
      if (url.origin === pageOrigin && apiPath.test(url.pathname)) {
        return apiOrigin + url.pathname + url.search + url.hash;
      }
      const wsOrigin = pageOrigin.replace(/^http/, 'ws');
      if ((url.protocol === 'ws:' || url.protocol === 'wss:') && url.origin === wsOrigin && apiPath.test(url.pathname)) {
        return apiOrigin.replace(/^http/, 'ws') + url.pathname + url.search + url.hash;
      }
    } catch (_) {}
    return null;
  }
  const nativeFetch = window.fetch.bind(window);
  window.fetch = function(input, init) {
    let raw = null;
    if (typeof input === 'string') raw = input;
    else if (input instanceof URL) raw = input.href;
    else if (input && typeof input.url === 'string') raw = input.url;
    const target = raw === null ? null : rewrite(raw);
    if (target === null) return nativeFetch(input, init);
    const options = Object.assign({}, init);
    options.credentials = 'include';
    if (input && typeof input === 'object' && typeof input.url === 'string' && !(input instanceof URL)) {
      return nativeFetch(new Request(target, input), options);
    }
    return nativeFetch(target, options);
  };
  const NativeWebSocket = window.WebSocket;
  function BridgedWebSocket(url, protocols) {
    const target = rewrite(String(url));
    const finalUrl = target === null ? url : target;
    if (protocols === undefined) return new NativeWebSocket(finalUrl);
    return new NativeWebSocket(finalUrl, protocols);
  }
  BridgedWebSocket.prototype = NativeWebSocket.prototype;
  BridgedWebSocket.CONNECTING = NativeWebSocket.CONNECTING;
  BridgedWebSocket.OPEN = NativeWebSocket.OPEN;
  BridgedWebSocket.CLOSING = NativeWebSocket.CLOSING;
  BridgedWebSocket.CLOSED = NativeWebSocket.CLOSED;
  window.WebSocket = BridgedWebSocket;
})();"#;

pub(crate) fn navigation_allowed(origin: &Url, target: &Url) -> bool {
    target.origin() == origin.origin()
        && target.username().is_empty()
        && target.password().is_none()
}

pub(crate) fn window_capability(origin: &Url) -> CapabilityBuilder {
    CapabilityBuilder::new("embedded-runtime-window")
        .local(false)
        .window("main")
        .window("conversation-*")
        .remote(format!("{}/*", origin.origin().ascii_serialization()))
        .permission("allow-open-conversation-window")
        .permission("allow-phone-pairing")
        .permission("core:window:allow-close")
        .permission("core:window:allow-minimize")
        .permission("core:window:allow-toggle-maximize")
        .permission("core:window:allow-start-dragging")
        .permission("core:window:allow-is-maximized")
        .permission("core:event:allow-listen")
        .permission("core:event:allow-unlisten")
}

#[cfg(test)]
mod tests {
    use super::*;
    use tauri::ipc::RuntimeCapability;
    use tauri::utils::acl::capability::CapabilityFile;

    #[test]
    fn navigation_is_bound_to_the_actual_runtime_origin() {
        let origin = Url::parse("http://127.0.0.1:49152").unwrap();
        assert!(navigation_allowed(
            &origin,
            &origin.join("/settings").unwrap()
        ));
        for target in [
            "https://example.com",
            "http://127.0.0.1:49153",
            "http://localhost:49152",
            "https://127.0.0.1:49152",
            "http://user@127.0.0.1:49152",
            "file:///index.html",
            "data:text/html,test",
            "javascript:alert(1)",
        ] {
            assert!(
                !navigation_allowed(&origin, &Url::parse(target).unwrap()),
                "{target}"
            );
        }
    }

    #[test]
    fn dev_frontend_origin_is_loopback_bounded_and_becomes_the_policy_origin() {
        let embedded = Url::parse("http://127.0.0.1:49152").unwrap();
        let dev = Url::parse("http://127.0.0.1:4173").unwrap();
        let origin = frontend_origin(Some(&dev), &embedded);
        assert_eq!(
            origin.origin().ascii_serialization(),
            "http://127.0.0.1:4173"
        );
        assert_eq!(frontend_origin(None, &embedded), embedded);
        assert!(navigation_allowed(
            &origin,
            &origin.join("/workspace?session=1").unwrap()
        ));
        assert!(!navigation_allowed(
            &origin,
            &Url::parse("http://127.0.0.1:49152/").unwrap()
        ));
        let script = dev_api_bridge_script(&embedded);
        assert!(!script.contains("__API_ORIGIN__"));
        assert!(script.contains("http://127.0.0.1:49152"));
        if tauri::is_dev() {
            assert_eq!(
                dev_frontend_url(Some(&dev)).map(|url| url.origin().ascii_serialization()),
                Some("http://127.0.0.1:4173".to_owned())
            );
            for external in [
                "https://example.com",
                "http://user@127.0.0.1:4173",
                "file:///tmp/index.html",
            ] {
                assert!(
                    dev_frontend_url(Some(&Url::parse(external).unwrap())).is_none(),
                    "{external}"
                );
            }
        } else {
            assert!(dev_frontend_url(Some(&dev)).is_none());
        }
    }

    #[test]
    fn capability_grants_only_window_controls_to_the_exact_local_runtime() {
        let origin = Url::parse("http://127.0.0.1:49152").unwrap();
        let CapabilityFile::Capability(capability) = window_capability(&origin).build() else {
            panic!("the desktop capability must be a single capability");
        };
        assert_eq!(capability.identifier, "embedded-runtime-window");
        assert!(!capability.local);
        assert_eq!(capability.windows, ["main", "conversation-*"]);
        assert_eq!(
            capability
                .remote
                .as_ref()
                .map(|remote| remote.urls.as_slice()),
            Some(["http://127.0.0.1:49152/*".to_owned()].as_slice())
        );
        let rendered = serde_json::to_value(&capability).unwrap();
        assert_eq!(rendered["permissions"].as_array().unwrap().len(), 9);
        for permission in rendered["permissions"].as_array().unwrap() {
            let permission = permission.as_str().unwrap();
            assert!(
                permission == "allow-open-conversation-window"
                    || permission == "allow-phone-pairing"
                    || permission.starts_with("core:window:")
                    || permission == "core:event:allow-listen"
                    || permission == "core:event:allow-unlisten"
            );
        }
    }
}
