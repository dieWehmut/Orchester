#![cfg(feature = "static-files")]

use std::{
    path::PathBuf,
    sync::{Arc, Mutex},
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use futures::StreamExt;
use orchester_anwendung::OrchesterPaths;
use orchester_netz::{EmbeddedServer, SessionStore};
use reqwest::{Client, StatusCode};
use serde_json::{json, Value};
use tokio_tungstenite::{connect_async, tungstenite::client::IntoClientRequest};

struct Assets(PathBuf);

impl Assets {
    fn new() -> Self {
        let mut random = [0; 16];
        getrandom::fill(&mut random).unwrap();
        let root = std::env::temp_dir().join(format!(
            "orchester-embedded-{:x}",
            u128::from_ne_bytes(random)
        ));
        std::fs::create_dir_all(&root).unwrap();
        std::fs::write(
            root.join("index.html"),
            "<!doctype html><title>Orchester</title>",
        )
        .unwrap();
        Self(root)
    }
}

impl Drop for Assets {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

async fn start(assets: &Assets) -> EmbeddedServer {
    EmbeddedServer::start(
        OrchesterPaths::new(assets.0.join("home"), assets.0.join("workspace")),
        assets.0.clone(),
    )
    .await
    .expect("start embedded server")
}

async fn authenticate(client: &Client, server: &EmbeddedServer) -> (String, String) {
    let (cookie, csrf, _) = authenticate_session(client, server).await;
    (cookie, csrf)
}

async fn authenticate_session(client: &Client, server: &EmbeddedServer) -> (String, String, u64) {
    let launch = server.launch_url();
    let token = launch
        .split("#fragment_token=")
        .nth(1)
        .expect("launch token");
    let response = client
        .post(format!("{}/api/v1/auth/fragment", server.origin()))
        .header("origin", server.origin())
        .json(&json!({"schema_version": 1, "fragment_token": token}))
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let cookie = response.headers()["set-cookie"]
        .to_str()
        .unwrap()
        .split(';')
        .next()
        .unwrap()
        .to_owned();
    let session: Value = response.json().await.unwrap();
    (
        cookie,
        session["csrf_token"].as_str().unwrap().to_owned(),
        session["expires_at"].as_u64().unwrap(),
    )
}

fn desktop_clock() -> (
    Arc<Mutex<SystemTime>>,
    impl Fn() -> SystemTime + Send + Sync + 'static,
) {
    let clock = Arc::new(Mutex::new(UNIX_EPOCH + Duration::from_secs(1_700_000_000)));
    let reader = Arc::clone(&clock);
    (clock, move || *reader.lock().expect("desktop clock"))
}

async fn start_with_sessions(assets: &Assets, sessions: Arc<SessionStore>) -> EmbeddedServer {
    EmbeddedServer::start_with_session_store(
        OrchesterPaths::new(assets.0.join("home"), assets.0.join("workspace")),
        assets.0.clone(),
        sessions,
    )
    .await
    .expect("start embedded server")
}

#[tokio::test]
async fn management_mutations_share_the_desktop_session_and_csrf_boundary() {
    let assets = Assets::new();
    let mut server = start(&assets).await;
    let client = Client::new();
    for resource in ["schedules", "plugins"] {
        let response = client
            .post(format!("{}/api/v1/{resource}", server.origin()))
            .header("origin", server.origin())
            .json(&json!({}))
            .send()
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::UNAUTHORIZED);
    }
    let (cookie, csrf) = authenticate(&client, &server).await;
    let body = json!({"name":"Private schedule","prompt":"Local check","enabled":false,"first_run_at":1800000000,"interval_seconds":null});
    let endpoint = format!("{}/api/v1/schedules", server.origin());
    let response = client
        .post(&endpoint)
        .header("origin", server.origin())
        .header("cookie", &cookie)
        .json(&body)
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::FORBIDDEN);
    let response = client
        .post(&endpoint)
        .header("origin", server.origin())
        .header("cookie", &cookie)
        .header("x-csrf-token", &csrf)
        .json(&body)
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::CREATED);
    let response = client
        .get(&endpoint)
        .header("cookie", &cookie)
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let data: Value = response.json().await.unwrap();
    assert_eq!(data["schedules"][0]["name"], "Private schedule");
    server.shutdown().await.unwrap();
}

#[tokio::test]
async fn provider_setup_requires_session_origin_and_csrf_before_writing() {
    let assets = Assets::new();
    let mut server = start(&assets).await;
    let client = Client::new();
    let endpoint = format!("{}/api/v1/models/providers", server.origin());
    let body = json!({"provider":"test", "name":"Test", "base_url":"https://example.com/v1", "wire_api":"responses", "model":"test-model"});
    let response = client
        .post(&endpoint)
        .header("origin", server.origin())
        .json(&body)
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::UNAUTHORIZED);
    let (cookie, csrf) = authenticate(&client, &server).await;
    for (origin, token) in [
        (server.origin().to_owned(), "".to_owned()),
        (server.origin().to_owned(), "incorrect".to_owned()),
        ("https://attacker.example".to_owned(), csrf.clone()),
        ("null".to_owned(), csrf.clone()),
    ] {
        let response = client
            .post(&endpoint)
            .header("cookie", &cookie)
            .header("origin", origin)
            .header("x-csrf-token", token)
            .json(&body)
            .send()
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::FORBIDDEN);
        assert!(!assets.0.join("home/orchester.jsonc").exists());
    }
    // An authenticated validation failure reaches the route, but cannot save.
    let mut invalid = body;
    invalid["wire_api"] = json!("invalid");
    let response = client
        .post(&endpoint)
        .header("cookie", cookie)
        .header("origin", server.origin())
        .header("x-csrf-token", csrf)
        .json(&invalid)
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::UNPROCESSABLE_ENTITY);
    assert!(!assets.0.join("home/orchester.jsonc").exists());
    server.shutdown().await.unwrap();
}

#[tokio::test]
async fn embedded_runtime_serves_assets_authenticated_api_and_websocket_then_releases_port() {
    let assets = Assets::new();
    let mut server = start(&assets).await;
    let address = server.address();
    assert_eq!(address.ip().to_string(), "127.0.0.1");
    assert_ne!(address.port(), 0);
    let client = Client::new();
    let response = client.get(server.origin()).send().await.unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let csp = response.headers()["content-security-policy"]
        .to_str()
        .unwrap();
    assert!(csp.contains(&format!("ws://{address}")));
    assert!(!csp.contains("127.0.0.1:*"));
    assert!(response.text().await.unwrap().contains("Orchester"));
    let (cookie, _) = authenticate(&client, &server).await;
    for path in [
        "bootstrap",
        "agents",
        "agents/status",
        "models",
        "sessions",
        "session",
    ] {
        let response = client
            .get(format!("{}/api/v1/{path}", server.origin()))
            .header("cookie", &cookie)
            .send()
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::OK, "{path}");
    }
    let mut request = format!("ws://{address}/api/v1/agents/status/ws")
        .into_client_request()
        .unwrap();
    request
        .headers_mut()
        .insert("origin", server.origin().parse().unwrap());
    request
        .headers_mut()
        .insert("cookie", cookie.parse().unwrap());
    let (mut socket, _) = connect_async(request)
        .await
        .expect("authenticated websocket");
    let frame = tokio::time::timeout(Duration::from_secs(5), socket.next())
        .await
        .unwrap()
        .unwrap()
        .unwrap();
    let frame: Value = serde_json::from_str(frame.to_text().unwrap()).unwrap();
    assert_eq!(frame["type"], "snapshot");
    server.shutdown().await.unwrap();
    assert!(tokio::net::TcpStream::connect(address).await.is_err());
    assert!(tokio::net::TcpListener::bind(address).await.is_ok());
}

#[tokio::test]
async fn embedded_runtime_rejects_unauthenticated_cross_origin_and_replayed_requests() {
    let assets = Assets::new();
    let mut server = start(&assets).await;
    let client = Client::new();
    for path in ["agents", "agents/status", "models", "sessions", "session"] {
        assert_eq!(
            client
                .get(format!("{}/api/v1/{path}", server.origin()))
                .send()
                .await
                .unwrap()
                .status(),
            StatusCode::UNAUTHORIZED
        );
    }
    assert_eq!(
        client
            .get(server.origin())
            .header("host", "attacker.example")
            .send()
            .await
            .unwrap()
            .status(),
        StatusCode::FORBIDDEN
    );
    let (cookie, csrf) = authenticate(&client, &server).await;
    let fragment = server
        .launch_url()
        .split("#fragment_token=")
        .nth(1)
        .unwrap()
        .to_owned();
    assert_eq!(
        client
            .post(format!("{}/api/v1/auth/fragment", server.origin()))
            .header("origin", server.origin())
            .json(&json!({"schema_version": 1, "fragment_token": fragment}))
            .send()
            .await
            .unwrap()
            .status(),
        StatusCode::UNAUTHORIZED
    );
    for origin in [
        "https://attacker.example",
        "null",
        "http://127.0.0.1:1",
        "http://127.0.0.1:4173",
    ] {
        assert_eq!(
            client
                .get(format!("{}/api/v1/agents", server.origin()))
                .header("cookie", &cookie)
                .header("origin", origin)
                .send()
                .await
                .unwrap()
                .status(),
            StatusCode::FORBIDDEN
        );
    }
    let revoke = format!("{}/api/v1/session/revoke", server.origin());
    assert_eq!(
        client
            .post(&revoke)
            .header("origin", server.origin())
            .header("cookie", &cookie)
            .send()
            .await
            .unwrap()
            .status(),
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        client
            .post(&revoke)
            .header("cookie", &cookie)
            .header("x-csrf-token", &csrf)
            .send()
            .await
            .unwrap()
            .status(),
        StatusCode::FORBIDDEN
    );
    let ws_url = format!("ws://{}/api/v1/agents/status/ws", server.address());
    assert!(connect_async(&ws_url).await.is_err());
    let mut request = ws_url.into_client_request().unwrap();
    request
        .headers_mut()
        .insert("cookie", cookie.parse().unwrap());
    request
        .headers_mut()
        .insert("origin", "https://attacker.example".parse().unwrap());
    assert!(connect_async(request).await.is_err());
    assert_eq!(
        client
            .post(&revoke)
            .header("origin", server.origin())
            .header("cookie", &cookie)
            .header("x-csrf-token", csrf)
            .send()
            .await
            .unwrap()
            .status(),
        StatusCode::NO_CONTENT
    );
    assert_eq!(
        client
            .get(format!("{}/api/v1/agents", server.origin()))
            .header("cookie", &cookie)
            .send()
            .await
            .unwrap()
            .status(),
        StatusCode::UNAUTHORIZED
    );
    server.shutdown().await.unwrap();
}

#[tokio::test]
async fn authenticated_requests_slide_the_desktop_session_near_expiry() {
    let assets = Assets::new();
    let (clock, now) = desktop_clock();
    let ttl = Duration::from_secs(8 * 60 * 60);
    let sessions = Arc::new(SessionStore::with_clock(ttl, now));
    let mut server = start_with_sessions(&assets, sessions).await;
    let client = Client::new();
    let (cookie, csrf, expires_at) = authenticate_session(&client, &server).await;
    assert_eq!(expires_at, 1_700_000_000 + 8 * 60 * 60);

    // Near expiry, unauthenticated and forged-cookie requests are rejected
    // without receiving a session cookie or extending any session.
    *clock.lock().unwrap() = UNIX_EPOCH + Duration::from_secs(expires_at - 30);
    for cookie_header in [None, Some("orchester_session=forged")] {
        let mut request = client.get(format!("{}/api/v1/session", server.origin()));
        if let Some(value) = cookie_header {
            request = request.header("cookie", value);
        }
        let response = request.send().await.unwrap();
        assert_eq!(response.status(), StatusCode::UNAUTHORIZED);
        assert!(response.headers().get("set-cookie").is_none());
    }

    // An authenticated same-origin request slides the session and re-emits the
    // same HTTP-only cookie with the new expiry.
    let response = client
        .get(format!("{}/api/v1/session", server.origin()))
        .header("cookie", &cookie)
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let set_cookie = response.headers()["set-cookie"].to_str().unwrap();
    assert!(set_cookie.starts_with(&format!("{cookie};")));
    assert!(set_cookie.contains("HttpOnly"));
    let renewed: Value = response.json().await.unwrap();
    let renewed_expiry = expires_at - 30 + 8 * 60 * 60;
    assert_eq!(renewed["expires_at"].as_u64(), Some(renewed_expiry));
    assert_eq!(renewed["csrf_token"].as_str(), Some(csrf.as_str()));

    // Past the original expiry the slid session still authenticates.
    *clock.lock().unwrap() = UNIX_EPOCH + Duration::from_secs(expires_at + 10);
    let response = client
        .get(format!("{}/api/v1/agents", server.origin()))
        .header("cookie", &cookie)
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    drop(client);
    server.shutdown().await.unwrap();
}

#[tokio::test]
async fn unauthenticated_and_expired_sessions_are_not_revived_by_the_boundary() {
    let assets = Assets::new();
    let (clock, now) = desktop_clock();
    let sessions = Arc::new(SessionStore::with_clock(
        Duration::from_secs(8 * 60 * 60),
        now,
    ));
    let mut server = start_with_sessions(&assets, sessions.clone()).await;
    let client = Client::new();

    // Public bootstrap reads never mint or advertise a session.
    for path in ["health", "bootstrap"] {
        let response = client
            .get(format!("{}/api/v1/{path}", server.origin()))
            .send()
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        assert!(response.headers().get("set-cookie").is_none());
    }

    let (cookie, _, expires_at) = authenticate_session(&client, &server).await;
    *clock.lock().unwrap() = UNIX_EPOCH + Duration::from_secs(expires_at + 1);
    for path in ["agents", "session"] {
        let response = client
            .get(format!("{}/api/v1/{path}", server.origin()))
            .header("cookie", &cookie)
            .send()
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::UNAUTHORIZED, "{path}");
        assert!(response.headers().get("set-cookie").is_none());
    }
    assert!(sessions.bootstrap_existing(&cookie).is_none());
    assert_eq!(sessions.renew(&cookie), None);
    drop(client);
    server.shutdown().await.unwrap();
}

#[tokio::test]
async fn dev_frontend_origin_is_scoped_to_explicit_development_servers() {
    let assets = Assets::new();
    let dev_origin = "http://127.0.0.1:4173";
    let mut dev = EmbeddedServer::start_for_dev(
        OrchesterPaths::new(assets.0.join("home"), assets.0.join("workspace")),
        dev_origin,
    )
    .await
    .expect("start dev server");
    assert!(dev
        .launch_url()
        .starts_with("http://127.0.0.1:4173/#fragment_token="));
    let client = Client::new();
    let endpoint = format!("{}/api/v1/schedules", dev.origin());

    let preflight = client
        .request(reqwest::Method::OPTIONS, &endpoint)
        .header("origin", dev_origin)
        .header("access-control-request-method", "POST")
        .header(
            "access-control-request-headers",
            "content-type, x-csrf-token",
        )
        .send()
        .await
        .unwrap();
    assert_eq!(preflight.status(), StatusCode::NO_CONTENT);
    assert_eq!(
        preflight.headers()["access-control-allow-origin"],
        dev_origin
    );
    assert_eq!(
        preflight.headers()["access-control-allow-credentials"],
        "true"
    );

    // Unauthenticated mutations are rejected, with CORS headers on the error.
    let response = client
        .post(&endpoint)
        .header("origin", dev_origin)
        .header("sec-fetch-site", "same-site")
        .json(&json!({}))
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::UNAUTHORIZED);
    assert_eq!(
        response.headers()["access-control-allow-origin"],
        dev_origin
    );

    let token = dev
        .launch_url()
        .split("#fragment_token=")
        .nth(1)
        .unwrap()
        .to_owned();
    let response = client
        .post(format!("{}/api/v1/auth/fragment", dev.origin()))
        .header("origin", dev_origin)
        .header("sec-fetch-site", "same-site")
        .json(&json!({"schema_version": 1, "fragment_token": token}))
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let cookie = response.headers()["set-cookie"]
        .to_str()
        .unwrap()
        .split(';')
        .next()
        .unwrap()
        .to_owned();
    let session: Value = response.json().await.unwrap();
    let csrf = session["csrf_token"].as_str().unwrap().to_owned();

    let response = client
        .get(format!("{}/api/v1/agents", dev.origin()))
        .header("origin", dev_origin)
        .header("sec-fetch-site", "same-site")
        .header("cookie", &cookie)
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(
        response.headers()["access-control-allow-origin"],
        dev_origin
    );

    let response = client
        .get(format!("{}/api/v1/agents", dev.origin()))
        .header("origin", "http://127.0.0.1:4174")
        .header("sec-fetch-site", "same-site")
        .header("cookie", &cookie)
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::FORBIDDEN);

    let body = json!({"name":"Dev schedule","prompt":"Local check","enabled":false,"first_run_at":1800000000,"interval_seconds":null});
    let response = client
        .post(&endpoint)
        .header("origin", dev_origin)
        .header("sec-fetch-site", "same-site")
        .header("cookie", &cookie)
        .header("x-csrf-token", &csrf)
        .json(&body)
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::CREATED);
    drop(client);
    dev.shutdown().await.unwrap();

    // The same Vite origin is rejected when the server was not started for dev.
    let mut embedded = start(&assets).await;
    let client = Client::new();
    let response = client
        .get(format!("{}/api/v1/agents", embedded.origin()))
        .header("origin", dev_origin)
        .header("cookie", "orchester_session=forged")
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::FORBIDDEN);
    drop(client);
    embedded.shutdown().await.unwrap();
}

#[tokio::test]
async fn missing_bundle_assets_fail_startup() {
    let assets = Assets::new();
    assert!(EmbeddedServer::start(
        OrchesterPaths::new(&assets.0, &assets.0),
        assets.0.join("missing")
    )
    .await
    .is_err());
}
