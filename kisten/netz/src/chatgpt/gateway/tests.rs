use super::*;
use crate::chatgpt::Settings;
use axum::{body::to_bytes, http::Request};
use orchester_laufzeit::harness::credentials::InMemoryCredentialStore;
use tower::ServiceExt;

fn authenticated(path: &str) -> axum::http::request::Builder {
    Request::builder()
        .uri(path)
        .header(header::HOST, "localhost:9500")
        .header("x-orchester-client", "local-pair")
}

async fn entries(router: &Router) -> Value {
    let req = authenticated("/v1/models").body(Body::empty()).unwrap();
    let reply = router.clone().oneshot(req).await.unwrap();
    assert_eq!(reply.status(), StatusCode::OK);
    let bytes = to_bytes(reply.into_body(), 16384).await.unwrap();
    let body: Value = serde_json::from_slice(&bytes).unwrap();
    assert!(!body.to_string().contains("test-account"));
    body["models"].clone()
}

#[tokio::test]
async fn restricted_catalog_streaming_and_revocation() {
    let home = tempfile::tempdir().unwrap();
    let file = home.path().join("orchester.jsonc");
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}/v1", listener.local_addr().unwrap());
    let config = json!({
        "model_provider":"relay", "model":"actual-model",
        "model_providers":{"relay":{"name":"Test","base_url":base,
            "wire_api":"responses","api_key":"${secret:test-account}"}}
    });
    std::fs::write(&file, config.to_string()).unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(home.path(), std::fs::Permissions::from_mode(0o700)).unwrap();
        std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o600)).unwrap();
    }

    let upstream = Router::new().route(
        "/v1/responses",
        post(|headers: HeaderMap, Json(body): Json<Value>| async move {
            assert_eq!(headers[header::AUTHORIZATION], "Bearer provider-only");
            for key in ["x-orchester-client", "cookie", "chatgpt-account-id"] {
                assert!(!headers.contains_key(key));
            }
            assert_eq!(body["model"], "actual-model");
            assert_eq!(body["max_output_tokens"], 512);
            assert_eq!(body["store"], false);
            assert_eq!(body["tools"][0]["name"], "sample");
            assert_eq!(body["input"], "test");
            if body["stream"] == true {
                "data: {\"type\":\"response.completed\"}\n\n"
            } else {
                "{\"status\":\"completed\"}"
            }
        }),
    );
    let task = tokio::spawn(async move { axum::serve(listener, upstream).await.unwrap() });
    let router = routes(Gateway {
        home: home.path().to_owned(),
        host: "localhost:9500".into(),
        token: "local-pair".into(),
        store: Arc::new(InMemoryCredentialStore::with(
            "test-account",
            "provider-only",
        )),
    });
    for req in [
        Request::get("/v1/models").header(header::HOST, "localhost:9500"),
        Request::get("/v1/models")
            .header(header::HOST, "example.org")
            .header("x-orchester-client", "local-pair"),
        authenticated("/v1/models").header(header::ORIGIN, "https://example.org"),
    ] {
        let reply = router
            .clone()
            .oneshot(req.body(Body::empty()).unwrap())
            .await
            .unwrap();
        assert_eq!(reply.status(), StatusCode::FORBIDDEN);
    }
    let id = load(home.path(), None).unwrap().models[0].id.clone();
    let mut grant = Grant {
        id,
        alias: "review".into(),
        role: "review".into(),
        max_tokens: 512,
        timeout_ms: 10000,
        picker: false,
    };
    let save = |revision, collaborators| {
        load(
            home.path(),
            Some(Settings {
                revision,
                collaborators,
            }),
        )
        .unwrap()
    };
    save(0, vec![grant.clone()]);
    assert_eq!(entries(&router).await, json!([]));
    grant.picker = true;
    save(1, vec![grant.clone()]);
    let list = entries(&router).await;
    assert_eq!(list[0]["slug"], slug(&grant));
    let ask = |stream: bool| {
        authenticated("/v1/responses")
            .method("POST")
            .header(header::CONTENT_TYPE, "application/json")
            .header(header::AUTHORIZATION, "Bearer never-forward")
            .header("chatgpt-account-id", "private")
            .header(header::COOKIE, "private=1")
            .body(Body::from(
                json!({"model":list[0]["slug"],"input":"test","stream":stream,
            "max_output_tokens":8192,"store":true,"tools":[{"name":"sample"}]})
                .to_string(),
            ))
            .unwrap()
    };
    for stream in [true, false] {
        let reply = router.clone().oneshot(ask(stream)).await.unwrap();
        assert_eq!(reply.status(), StatusCode::OK);
        let (kind, content) = if stream {
            (
                "text/event-stream",
                "data: {\"type\":\"response.completed\"}\n\n",
            )
        } else {
            ("application/json", "{\"status\":\"completed\"}")
        };
        assert_eq!(reply.headers()[header::CONTENT_TYPE], kind);
        assert_eq!(to_bytes(reply.into_body(), 1024).await.unwrap(), content);
    }
    save(2, vec![]);
    assert_eq!(entries(&router).await, json!([]));
    assert_eq!(
        router.oneshot(ask(true)).await.unwrap().status(),
        StatusCode::NOT_FOUND
    );
    task.abort();
}

#[test]
fn catalog_names_keep_distinct_aliases_but_never_echo_the_model() {
    for name in ["Qwen4-Max", "deepseek-v4.1-flash"] {
        assert_eq!(super::catalog_display_name(name, name), name);
        assert_eq!(super::catalog_display_name(name, &name.to_uppercase()), name);
    }
    assert_eq!(super::catalog_display_name(" Qwen4-Max ", " Qwen4-Max"), "Qwen4-Max");
    assert_eq!(super::catalog_display_name("Model", "Writer"), "Model · Writer");
    assert_eq!(super::catalog_display_name("", "Writer"), "Writer");
    assert_eq!(super::catalog_display_name("Model", "  "), "Model");
}
