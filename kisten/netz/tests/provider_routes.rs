use axum::{
    body::{to_bytes, Body},
    extract::State,
    http::{header, HeaderMap, Request, StatusCode},
    Json, Router,
};
use orchester_anwendung::OrchesterPaths;
use orchester_laufzeit::harness::config::{ConfigLoader, ConfigValue};
use orchester_netz::{app_router, ServerContext, ServerControl};
use serde_json::{json, Value};
use std::{fs, path::PathBuf, sync::Arc};
use tower::ServiceExt;

struct Workspace(PathBuf);

#[derive(Clone)]
struct TestClient {
    router: Router,
    headers: HeaderMap,
}

impl TestClient {
    async fn new(context: ServerContext) -> Self {
        let router = app_router(context);
        let session = router
            .clone()
            .oneshot(Request::get("/api/v1/session").body(Body::empty()).unwrap())
            .await
            .unwrap();
        assert_eq!(session.status(), StatusCode::OK);
        let cookie = session.headers()[header::SET_COOKIE]
            .to_str()
            .unwrap()
            .split(';')
            .next()
            .unwrap()
            .to_owned();
        let csrf = json_body(session).await["csrf_token"]
            .as_str()
            .unwrap()
            .to_owned();
        let mut headers = HeaderMap::new();
        headers.insert(header::HOST, "127.0.0.1:8123".parse().unwrap());
        headers.insert(header::ORIGIN, "http://127.0.0.1:8123".parse().unwrap());
        headers.insert(header::COOKIE, cookie.parse().unwrap());
        headers.insert("x-csrf-token", csrf.parse().unwrap());
        Self { router, headers }
    }

    async fn oneshot(
        self,
        mut request: Request<Body>,
    ) -> Result<axum::response::Response, std::convert::Infallible> {
        request.headers_mut().extend(self.headers);
        self.router.oneshot(request).await
    }
}

impl Workspace {
    fn new() -> Self {
        let mut random = [0; 16];
        getrandom::fill(&mut random).unwrap();
        let root = std::env::temp_dir().join(format!(
            "orchester-provider-{:x}",
            u128::from_ne_bytes(random)
        ));
        fs::create_dir_all(root.join("workspace")).unwrap();
        fs::create_dir_all(root.join("home")).unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(root.join("home"), fs::Permissions::from_mode(0o700)).unwrap();
        }
        Self(root)
    }

    fn config(&self) -> PathBuf {
        self.0.join("home/orchester.jsonc")
    }

    async fn router(&self) -> TestClient {
        TestClient::new(ServerContext::new(
            Some(OrchesterPaths::new(
                self.0.join("home"),
                self.0.join("workspace"),
            )),
            ServerControl::new(),
        ))
        .await
    }

    fn write(&self, contents: &str) {
        ConfigLoader::for_user_path(self.config())
            .edit_user_config(&[(
                vec!["model".to_owned()],
                ConfigValue::String("test-model".to_owned()),
            )])
            .unwrap();
        fs::write(self.config(), contents).unwrap();
    }
}

impl Drop for Workspace {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn draft() -> Value {
    // No key is passed: this exercises the existing CLI workflow where a key
    // may have been stored separately, without touching the OS credential store.
    json!({"provider": "relay", "name": "Test relay", "base_url": "https://example.com/v1", "wire_api": "responses", "model": "test-model"})
}

fn request(body: String) -> Request<Body> {
    Request::post("/api/v1/models/providers")
        .header(header::CONTENT_TYPE, "application/json")
        .header("x-request-id", "provider-test")
        .body(Body::from(body))
        .unwrap()
}

async fn json_body(response: axum::response::Response) -> Value {
    let bytes = to_bytes(response.into_body(), 64 * 1024).await.unwrap();
    serde_json::from_slice(&bytes).unwrap()
}

type DiscoveryCapture = Arc<tokio::sync::Mutex<Option<Option<String>>>>;

async fn fake_model_directory(
    State(capture): State<DiscoveryCapture>,
    headers: HeaderMap,
) -> Json<Value> {
    let authorization = headers
        .get(header::AUTHORIZATION)
        .and_then(|value| value.to_str().ok())
        .map(str::to_owned);
    *capture.lock().await = Some(authorization);
    Json(json!({
        "data": [
            {"id": "draft-model", "display_name": "Draft model"},
            {"id": "second-model"}
        ]
    }))
}

fn discovery_request(body: Value) -> Request<Body> {
    Request::post("/api/v1/models/discover")
        .header(header::CONTENT_TYPE, "application/json")
        .header("x-request-id", "provider-discovery-test")
        .body(Body::from(body.to_string()))
        .unwrap()
}

#[tokio::test]
async fn adding_a_provider_persists_only_a_reference_and_matches_the_next_catalog() {
    let workspace = Workspace::new();
    let router = workspace.router().await;
    let response = router
        .clone()
        .oneshot(request(draft().to_string()))
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(response.headers()[header::CACHE_CONTROL], "no-store");
    let saved = json_body(response).await;
    assert_eq!(saved["active"]["state"], "configured");
    assert_eq!(saved["active"]["choice"]["provider"], "relay");
    assert_eq!(saved["active"]["choice"]["model"], "test-model");
    let text = fs::read_to_string(workspace.config()).unwrap();
    assert!(text.contains("${secret:relay}"));
    assert!(!saved.to_string().contains("api_key"));
    assert!(!saved.to_string().contains("secret:"));
    let next = router
        .oneshot(Request::get("/api/v1/models").body(Body::empty()).unwrap())
        .await
        .unwrap();
    assert_eq!(saved, json_body(next).await);
}

#[tokio::test]
async fn draft_discovery_uses_local_http_and_never_persists_or_returns_the_key() {
    let listener = tokio::net::TcpListener::bind(("127.0.0.1", 0))
        .await
        .unwrap();
    let address = listener.local_addr().unwrap();
    let capture: DiscoveryCapture = Arc::new(tokio::sync::Mutex::new(None));
    let server = tokio::spawn({
        let capture = capture.clone();
        async move {
            axum::serve(
                listener,
                Router::new()
                    .route("/v1/models", axum::routing::get(fake_model_directory))
                    .with_state(capture),
            )
            .await
            .unwrap();
        }
    });
    let workspace = Workspace::new();
    let before = fs::read(workspace.config()).ok();
    let response = workspace
        .router()
        .await
        .oneshot(discovery_request(json!({
            "provider": "local-draft",
            "name": "Local draft",
            "base_url": format!("http://{address}/v1"),
            "wire_api": "responses",
            "api_key": "draft-route-canary"
        })))
        .await
        .unwrap();

    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(response.headers()[header::CACHE_CONTROL], "no-store");
    let response = json_body(response).await;
    assert_eq!(response["models"][0]["model"], "draft-model");
    assert_eq!(response["models"][0]["display_name"], "Draft model");
    assert_eq!(response["models"][1]["model"], "second-model");
    assert!(!response.to_string().contains("draft-route-canary"));
    assert_eq!(before, fs::read(workspace.config()).ok());
    assert_eq!(
        *capture.lock().await,
        Some(Some("Bearer draft-route-canary".to_owned()))
    );
    server.abort();
}

#[tokio::test]
async fn draft_discovery_refuses_non_loopback_http_and_url_authority_injection() {
    let workspace = Workspace::new();
    let client = workspace.router().await;
    for base_url in [
        "http://provider.example/v1",
        "https://user:password@provider.example/v1",
        "https://@provider.example/v1",
        "https://:@provider.example/v1",
        "https://provider.example/v1?token=private",
        "https://provider.example/v1#private",
    ] {
        let response = client
            .clone()
            .oneshot(discovery_request(json!({
                "provider": "unsafe-draft",
                "name": "Unsafe draft",
                "base_url": base_url,
                "wire_api": "responses",
                "api_key": "draft-route-canary"
            })))
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::UNPROCESSABLE_ENTITY);
        let error = json_body(response).await;
        assert_eq!(error["code"], "validation_failed");
        assert!(!error.to_string().contains("draft-route-canary"));
    }
}

#[cfg(windows)]
#[tokio::test]
async fn a_key_is_saved_in_the_windows_credential_store_and_never_returned_or_written_to_config() {
    use orchester_laufzeit::harness::credentials::{CredentialStore, KeyringCredentialStore};
    use secrecy::ExposeSecret;

    struct TestCredential(String);
    impl Drop for TestCredential {
        fn drop(&mut self) {
            let _ = KeyringCredentialStore::new().clear(&self.0);
        }
    }
    let workspace = Workspace::new();
    let mut random = [0; 16];
    getrandom::fill(&mut random).unwrap();
    let credential = TestCredential(format!(
        "orchester-provider-test-{:x}",
        u128::from_ne_bytes(random)
    ));
    let store = KeyringCredentialStore::new();
    assert!(!store.present(&credential.0).unwrap());
    let mut input = draft();
    input["provider"] = json!(credential.0);
    input["api_key"] = json!("fake-provider-route-test-key");
    let response = workspace
        .router()
        .await
        .oneshot(request(input.to_string()))
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let saved = json_body(response).await;
    assert!(!saved.to_string().contains("fake-provider-route-test-key"));
    assert!(!fs::read_to_string(workspace.config())
        .unwrap()
        .contains("fake-provider-route-test-key"));
    assert_eq!(
        store.get(&credential.0).unwrap().unwrap().expose_secret(),
        "fake-provider-route-test-key"
    );
    store.clear(&credential.0).unwrap();
    assert!(!store.present(&credential.0).unwrap());
}

#[tokio::test]
async fn saving_a_provider_keeps_comments_and_clears_the_previous_session_override() {
    let workspace = Workspace::new();
    workspace.write(r#"{
      // retain this comment
      "model_provider": "previous", "model": "old-model",
      "model_providers": {"previous": {"base_url": "https://example.com/v1", "wire_api": "responses"}}
    }"#);
    let router = workspace.router().await;
    let selected = router
        .clone()
        .oneshot(
            Request::put("/api/v1/models/selection")
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(r#"{"provider":"previous","effort":"high"}"#))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(selected.status(), StatusCode::OK);
    let response = router
        .clone()
        .oneshot(request(draft().to_string()))
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let saved = json_body(response).await;
    assert_eq!(saved["active"]["choice"]["provider"], "relay");
    assert_eq!(saved["active"]["choice"]["reasoning_effort"], Value::Null);
    assert!(fs::read_to_string(workspace.config())
        .unwrap()
        .contains("// retain this comment"));
    let next = router
        .oneshot(Request::get("/api/v1/models").body(Body::empty()).unwrap())
        .await
        .unwrap();
    assert_eq!(saved, json_body(next).await);
}

#[tokio::test]
async fn duplicate_provider_is_refused_without_replacing_configuration_or_echoing_a_key() {
    let workspace = Workspace::new();
    let router = workspace.router().await;
    assert_eq!(
        router
            .clone()
            .oneshot(request(draft().to_string()))
            .await
            .unwrap()
            .status(),
        StatusCode::OK
    );
    let before = fs::read(workspace.config()).unwrap();
    let mut duplicate = draft();
    duplicate["api_key"] = json!("private-canary-key");
    let response = router
        .oneshot(request(duplicate.to_string()))
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::CONFLICT);
    let error = json_body(response).await;
    assert_eq!(error["code"], "conflict");
    assert_eq!(error["request_id"], "provider-test");
    assert!(!error.to_string().contains("private-canary-key"));
    assert_eq!(before, fs::read(workspace.config()).unwrap());
}

#[tokio::test]
async fn invalid_drafts_leave_both_configuration_and_credentials_untouched() {
    let workspace = Workspace::new();
    for (field, value) in [
        ("provider", json!("../outside")),
        ("wire_api", json!("unknown")),
        ("model", json!("")),
        ("base_url", json!("http://external.example/v1")),
        ("api_key", json!("x".repeat(4097))),
    ] {
        let mut invalid = draft();
        invalid["api_key"] = json!("private-canary-key");
        invalid[field] = value;
        let response = workspace
            .router()
            .await
            .oneshot(request(invalid.to_string()))
            .await
            .unwrap();
        assert_eq!(
            response.status(),
            StatusCode::UNPROCESSABLE_ENTITY,
            "{field}"
        );
        let error = json_body(response).await;
        assert_eq!(error["code"], "validation_failed");
        assert!(!error.to_string().contains("private-canary-key"));
        assert!(!workspace.config().exists());
    }
}

#[tokio::test]
async fn malformed_unknown_and_oversized_bodies_are_rejected_without_echoing_input() {
    let workspace = Workspace::new();
    let mut unknown = draft();
    unknown["private-canary-key"] = json!(true);
    for body in [
        "{private-canary-key".to_owned(),
        unknown.to_string(),
        "private-canary-key".repeat(3000),
    ] {
        let response = workspace
            .router()
            .await
            .oneshot(request(body))
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::BAD_REQUEST);
        assert!(!json_body(response)
            .await
            .to_string()
            .contains("private-canary-key"));
        assert!(!workspace.config().exists());
    }
}

#[tokio::test]
async fn missing_workspace_and_uneditable_configuration_return_retryable_unavailable_errors() {
    let router = TestClient::new(ServerContext::new(None, ServerControl::new())).await;
    let response = router.oneshot(request(draft().to_string())).await.unwrap();
    assert_eq!(response.status(), StatusCode::SERVICE_UNAVAILABLE);
    assert_eq!(json_body(response).await["retryable"], true);
    let workspace = Workspace::new();
    workspace.write("{invalid private-config-canary}");
    let response = workspace
        .router()
        .await
        .oneshot(request(draft().to_string()))
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::SERVICE_UNAVAILABLE);
    assert!(!json_body(response)
        .await
        .to_string()
        .contains("private-config-canary"));
}

#[tokio::test]
async fn simultaneous_duplicate_additions_are_serialized() {
    let workspace = Workspace::new();
    let router = workspace.router().await;
    let (first, second) = tokio::join!(
        router.clone().oneshot(request(draft().to_string())),
        router.oneshot(request(draft().to_string()))
    );
    let mut statuses = [
        first.unwrap().status().as_u16(),
        second.unwrap().status().as_u16(),
    ];
    statuses.sort();
    assert_eq!(statuses, [200, 409]);
}

#[tokio::test]
async fn provider_setup_refuses_untrusted_host_origin_and_missing_session_or_csrf_without_outer_middleware(
) {
    let workspace = Workspace::new();
    let client = workspace.router().await;
    for (header, value, status) in [
        ("host", None, StatusCode::FORBIDDEN),
        ("host", Some("attacker.example:8123"), StatusCode::FORBIDDEN),
        ("origin", None, StatusCode::FORBIDDEN),
        (
            "origin",
            Some("https://attacker.example"),
            StatusCode::FORBIDDEN,
        ),
        ("cookie", None, StatusCode::UNAUTHORIZED),
        ("x-csrf-token", None, StatusCode::FORBIDDEN),
        ("x-csrf-token", Some("incorrect"), StatusCode::FORBIDDEN),
        ("sec-fetch-site", Some("cross-site"), StatusCode::FORBIDDEN),
    ] {
        let mut request = request(draft().to_string());
        request.headers_mut().extend(client.headers.clone());
        if let Some(value) = value {
            request.headers_mut().insert(header, value.parse().unwrap());
        } else {
            request.headers_mut().remove(header);
        }
        let response = client.router.clone().oneshot(request).await.unwrap();
        assert_eq!(response.status(), status, "{header}");
        assert!(!workspace.config().exists());
    }
}

fn rich_draft() -> Value {
    json!({"provider":"relay","name":"Renamed relay","base_url":"https://example.com/v1","wire_api":"responses","api_key":"","models":[{"profile":"relay.custom","model":"custom-model","display_name":"Custom model","context_window":1000000,"max_output_tokens":64000,"input_types":["text","image"],"reasoning_levels":[{"level":"max","api_value":"high"}]}]})
}
fn rich_request(body: Value) -> Request<Body> {
    Request::put("/api/v1/models/providers/relay")
        .header(header::CONTENT_TYPE, "application/json")
        .body(Body::from(body.to_string()))
        .unwrap()
}
fn existing_provider_fixture(workspace: &Workspace) {
    workspace.write(r#"{
      // private existing config
      "model_provider":"relay","model":"old-model",
      "model_providers":{
        "relay":{"name":"Relay","base_url":"https://example.com/v1","wire_api":"responses","api_key":"private-existing-credential"},
        "other":{"base_url":"https://other.example/v1","wire_api":"responses"}
      },
      "model_profiles":{"other.stable":{"model_provider":"other","model":"other-model"}}
    }"#);
}

#[tokio::test]
async fn rich_provider_routes_edit_reload_and_delete_preserve_other_provider_and_private_key() {
    let workspace = Workspace::new();
    existing_provider_fixture(&workspace);
    let client = workspace.router().await;
    let details = client
        .clone()
        .oneshot(
            Request::get("/api/v1/models/providers/relay")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(details.status(), StatusCode::OK);
    let details = json_body(details).await;
    assert_eq!(details["models"][0]["model"], "old-model");
    assert!(!details.to_string().contains("private-existing-credential"));
    let response = client
        .clone()
        .oneshot(rich_request(rich_draft()))
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let catalog = json_body(response).await;
    assert_eq!(catalog["active"]["choice"]["model"], "custom-model");
    let text = fs::read_to_string(workspace.config()).unwrap();
    assert!(text.contains("private-existing-credential"));
    assert!(text.contains("// private existing config"));
    let details = json_body(
        client
            .clone()
            .oneshot(
                Request::get("/api/v1/models/providers/relay")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap(),
    )
    .await;
    assert_eq!(details["models"][0]["max_output_tokens"], 64000);
    assert_eq!(
        details["models"][0]["reasoning_levels"][0]["api_value"],
        "high"
    );
    let removed = client
        .oneshot(
            Request::delete("/api/v1/models/providers/relay")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(removed.status(), StatusCode::OK);
    let config = ConfigLoader::for_user_path(workspace.config())
        .load_effective(workspace.0.join("workspace"))
        .unwrap();
    assert!(config.model_providers().contains_key("other"));
    assert!(!config.model_providers().contains_key("relay"));
    assert!(config.model_profiles().contains_key("other.stable"));
    assert!(!config.model_profiles().contains_key("relay.custom"));
}

#[tokio::test]
async fn rich_provider_invalid_update_is_atomic_and_cannot_overwrite_another_provider_profile() {
    let workspace = Workspace::new();
    existing_provider_fixture(&workspace);
    let before = fs::read(workspace.config()).unwrap();
    let client = workspace.router().await;
    for field in ["context_window", "profile"] {
        let mut value = rich_draft();
        value["models"][0][field] = if field == "profile" {
            json!("other.stable")
        } else {
            json!(0)
        };
        let response = client.clone().oneshot(rich_request(value)).await.unwrap();
        assert_eq!(response.status(), StatusCode::UNPROCESSABLE_ENTITY);
        assert_eq!(fs::read(workspace.config()).unwrap(), before);
    }
}

#[tokio::test]
async fn rich_provider_mutations_require_session_and_csrf_and_details_require_session() {
    let workspace = Workspace::new();
    existing_provider_fixture(&workspace);
    let before = fs::read(workspace.config()).unwrap();
    let client = workspace.router().await;
    for method in ["PUT", "DELETE"] {
        for missing in ["cookie", "x-csrf-token"] {
            let mut request = Request::builder()
                .method(method)
                .uri("/api/v1/models/providers/relay")
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(rich_draft().to_string()))
                .unwrap();
            request.headers_mut().extend(client.headers.clone());
            request.headers_mut().remove(missing);
            let response = client.router.clone().oneshot(request).await.unwrap();
            assert_eq!(
                response.status(),
                if missing == "cookie" {
                    StatusCode::UNAUTHORIZED
                } else {
                    StatusCode::FORBIDDEN
                }
            );
            assert_eq!(fs::read(workspace.config()).unwrap(), before);
        }
    }
    let response = client
        .router
        .oneshot(
            Request::get("/api/v1/models/providers/relay")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn rich_provider_optional_blank_display_name_is_normalized() {
    let workspace = Workspace::new();
    existing_provider_fixture(&workspace);
    let client = workspace.router().await;
    let mut value = rich_draft();
    value["models"][0]["display_name"] = json!("  ");
    let response = client.clone().oneshot(rich_request(value)).await.unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let details = json_body(
        client
            .oneshot(
                Request::get("/api/v1/models/providers/relay")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap(),
    )
    .await;
    assert!(details["models"][0]["display_name"].is_null());
}

#[tokio::test]
async fn editing_and_deleting_an_unrelated_provider_preserves_session_model() {
    let workspace = Workspace::new();
    existing_provider_fixture(&workspace);
    let client = workspace.router().await;
    let selected = client
        .clone()
        .oneshot(
            Request::put("/api/v1/models/selection")
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(r#"{"profile":"other.stable","effort":"high"}"#))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(selected.status(), StatusCode::OK);
    let edited = client
        .clone()
        .oneshot(rich_request(rich_draft()))
        .await
        .unwrap();
    assert_eq!(edited.status(), StatusCode::OK);
    let catalog = json_body(edited).await;
    assert_eq!(catalog["active"]["choice"]["profile"], "other.stable");
    assert_eq!(catalog["active"]["choice"]["reasoning_effort"], "high");
    let deleted = client
        .oneshot(
            Request::delete("/api/v1/models/providers/relay")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(deleted.status(), StatusCode::OK);
    assert_eq!(
        json_body(deleted).await["active"]["choice"]["profile"],
        "other.stable"
    );
}

#[tokio::test]
async fn chatgpt_grants_are_explicit_revocable_and_bound_to_the_endpoint() {
    let ws = Workspace::new();
    let data = r#"{"model_provider":"relay","model":"demo","model_providers":{"relay":{"name":"Relay","wire_api":"responses","base_url":"https://example.com/v1","api_key":"${secret:stored-account}"}},"model_profiles":{"test":{"model_provider":"relay","model":"demo"}}}"#;
    ws.write(data);
    let client = ws.router().await;
    let path = "/api/v1/models/chatgpt";
    let read = || Request::get(path).body(Body::empty()).unwrap();
    let write = |revision: u64, grants: Value| {
        Request::put(path)
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(
                json!({"revision":revision,"collaborators":grants}).to_string(),
            ))
            .unwrap()
    };
    assert_eq!(
        client
            .router
            .clone()
            .oneshot(read())
            .await
            .unwrap()
            .status(),
        StatusCode::UNAUTHORIZED
    );
    let mut bad = client.clone();
    bad.headers.remove("x-csrf-token");
    assert_eq!(
        bad.oneshot(write(0, json!([]))).await.unwrap().status(),
        StatusCode::FORBIDDEN
    );
    let before = json_body(client.clone().oneshot(read()).await.unwrap()).await;
    assert!(!before.to_string().contains("stored-account"));
    assert_eq!(before["models"].as_array().unwrap().len(), 1);
    assert_eq!(before["models"][0]["destination"], "https://example.com");
    let grant = json!({"id":before["models"][0]["id"],"role":"审稿","alias":"review","max_tokens":1024,"timeout_ms":15000});
    assert_eq!(
        client
            .clone()
            .oneshot(write(0, json!([grant, grant])))
            .await
            .unwrap()
            .status(),
        StatusCode::UNPROCESSABLE_ENTITY
    );
    let saved = client
        .clone()
        .oneshot(write(0, json!([grant])))
        .await
        .unwrap();
    assert_eq!(saved.status(), StatusCode::OK);
    let state = fs::read_to_string(ws.0.join("home/chatgpt-models.json")).unwrap();
    assert!(!state.contains("example.com") && !state.contains("stored-account"));
    assert_eq!(fs::read_to_string(ws.config()).unwrap(), data);
    assert_eq!(
        client
            .clone()
            .oneshot(write(0, json!([])))
            .await
            .unwrap()
            .status(),
        StatusCode::CONFLICT
    );
    ws.write(&data.replace("example.com", "other.example"));
    let after = json_body(client.clone().oneshot(read()).await.unwrap()).await;
    assert_ne!(after["models"][0]["id"], grant["id"]);
    assert_eq!(
        client
            .clone()
            .oneshot(write(1, json!([grant])))
            .await
            .unwrap()
            .status(),
        StatusCode::UNPROCESSABLE_ENTITY
    );
    assert_eq!(
        client
            .clone()
            .oneshot(write(1, json!([])))
            .await
            .unwrap()
            .status(),
        StatusCode::OK
    );
    assert_eq!(
        json_body(client.oneshot(read()).await.unwrap()).await["collaborators"],
        json!([])
    );
}
