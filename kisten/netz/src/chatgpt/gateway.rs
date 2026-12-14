//! An optional per-user, loopback-only Codex provider. This is separate from
//! the management API and does not accept or forward ChatGPT authorization.
use super::{load, picker::slug, Grant, Model};
use axum::{
    body::Body,
    extract::{DefaultBodyLimit, State},
    http::{header, HeaderMap, StatusCode},
    response::{IntoResponse, Response},
    routing::{get, post},
    Json, Router,
};
use futures::StreamExt;
use orchester_laufzeit::harness::{
    credentials::{provider_secret, CredentialStore, KeyringCredentialStore},
    provider::{responses::responses_endpoint, HttpRequest, HttpTransport, ReqwestHttpTransport},
    require_user_permissions,
};
use serde::Deserialize;
use serde_json::{json, Value};
use std::{
    path::{Path, PathBuf},
    sync::{atomic::Ordering, Arc},
    time::Duration,
};
use tokio::net::TcpListener;
use tokio_util::sync::CancellationToken;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Pairing {
    port: u16,
    token: String,
}

#[derive(Clone)]
struct Gateway {
    home: PathBuf,
    host: String,
    token: String,
    store: Arc<dyn CredentialStore>,
}

impl Gateway {
    fn authorize(&self, h: &HeaderMap) -> Result<(), StatusCode> {
        if h.contains_key(header::ORIGIN)
            || h.get(header::HOST).and_then(|s| s.to_str().ok()) != Some(&self.host)
            || h.get("x-orchester-client").map(|s| s.as_bytes()) != Some(self.token.as_bytes())
        {
            return Err(StatusCode::FORBIDDEN);
        }
        Ok(())
    }
    async fn models(&self) -> Result<Vec<(Grant, Model)>, StatusCode> {
        let home = self.home.clone();
        tokio::task::spawn_blocking(move || {
            let snapshot = load(&home, None).map_err(|_| StatusCode::SERVICE_UNAVAILABLE)?;
            Ok(snapshot
                .settings
                .collaborators
                .into_iter()
                .filter(|g| g.picker)
                .filter_map(|g| {
                    snapshot
                        .models
                        .iter()
                        .find(|m| m.id == g.id && m.protocol == "responses")
                        .cloned()
                        .map(|m| (g, m))
                })
                .collect())
        })
        .await
        .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?
    }
}

fn catalog_display_name(display: &str, alias: &str) -> String {
    let display = display.trim();
    let alias = alias.trim();
    if display.is_empty() {
        alias.to_owned()
    } else if alias.is_empty() || display.eq_ignore_ascii_case(alias) {
        display.to_owned()
    } else {
        format!("{display} · {alias}")
    }
}

async fn catalog(State(g): State<Gateway>, h: HeaderMap) -> Result<Response, StatusCode> {
    g.authorize(&h)?;
    let entries: Vec<_> = g.models().await?.iter().enumerate().map(|(i, (grant, m))| json!({
        "slug":slug(grant),"display_name":catalog_display_name(&m.display_name, &grant.alias),
        "description":format!("Orchester · {} · {}",m.provider_name,m.destination),
        "visibility":"list","supported_in_api":true,"priority":i+1,"shell_type":"shell_command",
        "supported_reasoning_levels":[],"base_instructions":"You are a coding assistant. Follow the user's instructions and the permissions of this environment.",
        "truncation_policy":{"mode":"tokens","limit":10000},"experimental_supported_tools":[],
        "support_verbosity":false,"input_modalities":["text"],"supports_reasoning_summaries":false
    })).collect();
    Ok((
        [(header::CACHE_CONTROL, "no-store")],
        Json(json!({"models":entries})),
    )
        .into_response())
}

async fn responses(
    State(g): State<Gateway>,
    h: HeaderMap,
    Json(mut value): Json<Value>,
) -> Result<Response, StatusCode> {
    g.authorize(&h)?;
    let object = value.as_object_mut().ok_or(StatusCode::BAD_REQUEST)?;
    let requested = object
        .get("model")
        .and_then(Value::as_str)
        .ok_or(StatusCode::BAD_REQUEST)?;
    let (grant, m) = g
        .models()
        .await?
        .into_iter()
        .find(|(binding, _)| slug(binding) == requested)
        .ok_or(StatusCode::NOT_FOUND)?;
    let streaming = object
        .get("stream")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    object.insert("model".into(), json!(m.model));
    object.insert("store".into(), Value::Bool(false));
    // A native turn includes the Codex context and tools, unlike an excerpt-only delegation.
    let limit = u64::from(grant.max_tokens);
    let budget = object
        .get("max_output_tokens")
        .and_then(Value::as_u64)
        .unwrap_or(limit)
        .min(limit);
    object.insert("max_output_tokens".into(), json!(budget));
    let secret =
        tokio::task::spawn_blocking(move || provider_secret(g.store.as_ref(), &m.credential))
            .await
            .map_err(|_| StatusCode::SERVICE_UNAVAILABLE)?
            .ok()
            .flatten()
            .ok_or(StatusCode::SERVICE_UNAVAILABLE)?;
    let endpoint = responses_endpoint(&m.base_url).map_err(|_| StatusCode::BAD_REQUEST)?;
    let request = HttpRequest::new(endpoint, value.to_string().into_bytes(), Some(secret))
        .and_then(|req| req.with_response_limit(16 * 1024 * 1024))
        .and_then(|req| req.with_timeout(Duration::from_millis(grant.timeout_ms.into())))
        .map_err(|_| StatusCode::BAD_REQUEST)?;
    let reply = ReqwestHttpTransport::new()
        .map_err(|_| StatusCode::SERVICE_UNAVAILABLE)?
        .send_stream(request, CancellationToken::new())
        .await
        .map_err(|_| StatusCode::BAD_GATEWAY)?;
    if reply.status() != 200 {
        let code = StatusCode::from_u16(reply.status()).unwrap_or(StatusCode::BAD_GATEWAY);
        return Err(if code.is_redirection() {
            StatusCode::BAD_GATEWAY
        } else {
            code
        });
    }
    let mime = if streaming {
        "text/event-stream"
    } else {
        "application/json"
    };
    let stream =
        reply.map(|chunk| chunk.map_err(|_| std::io::Error::other("provider stream interrupted")));
    Ok((
        [
            (header::CONTENT_TYPE, mime),
            (header::CACHE_CONTROL, "no-store"),
        ],
        Body::from_stream(stream),
    )
        .into_response())
}

fn routes(state: Gateway) -> Router {
    Router::new()
        .route("/v1/models", get(catalog))
        .route("/v1/responses", post(responses))
        .layer(DefaultBodyLimit::max(4 * 1024 * 1024))
        .with_state(state)
}

pub(crate) async fn start(home: &Path, context: &crate::ServerContext) -> std::io::Result<()> {
    let file = home.join("codex-gateway.json");
    if !file.try_exists()? {
        return Ok(());
    }
    let meta = file.symlink_metadata()?;
    if !meta.is_file() || meta.len() > 1024 || require_user_permissions(&file).is_err() {
        return Err(std::io::Error::other("invalid gateway settings"));
    }
    let pair: Pairing = serde_json::from_slice(&std::fs::read(file)?)?;
    if pair.port < 1024
        || pair.token.len() != 64
        || !pair.token.bytes().all(|b| b.is_ascii_hexdigit())
    {
        return Err(std::io::Error::other("invalid pairing"));
    }
    // Use the exact localhost authority registered with Codex. Some Windows
    // clients only honor a literal localhost proxy exclusion, not 127.*.
    let host = format!("localhost:{}", pair.port);
    let listener = TcpListener::bind((std::net::Ipv4Addr::LOCALHOST, pair.port)).await?;
    let router = routes(Gateway {
        home: home.to_owned(),
        host,
        token: pair.token,
        store: Arc::new(KeyringCredentialStore::new()),
    });
    let shutdown = context.control().subscribe_shutdown();
    let running = context.codex_gateway_running.clone();
    running.store(true, Ordering::Release);
    tokio::spawn(async move {
        let _ = axum::serve(listener, router)
            .with_graceful_shutdown(crate::wait_for_shutdown(shutdown))
            .await;
        running.store(false, Ordering::Release);
    });
    Ok(())
}

#[cfg(test)]
mod tests;
