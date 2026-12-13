//! The user explicitly grants a desktop collaborator access to one saved model.
//! A grant contains a fingerprint, never an endpoint or credential reference.
use crate::{
    api_error::{api_error_response, request_id_from_headers, ApiErrorCode, ApiErrorResponse},
    health::no_store_headers,
    model_catalog::require_provider_setup_session,
    session::SESSION_COOKIE_NAME,
    ServerContext,
};
use axum::{
    extract::{rejection::JsonRejection, State},
    http::{header, HeaderMap},
    Json,
};
use cookie::Cookie;
use orchester_laufzeit::harness::{
    require_user_permissions, ConfigLoader, SecretReference, USER_CONFIG,
};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    collections::HashSet,
    fs,
    io::{self, Write},
    path::Path,
};
use ApiErrorCode::{Unavailable, ValidationFailed};

#[cfg(feature = "static-files")]
pub(crate) mod gateway;
mod picker;
pub mod worker;

const GRANTS: &str = "chatgpt-models.json";

#[derive(Serialize, Clone)]
struct Model {
    id: String,
    provider: String,
    provider_name: String,
    display_name: String,
    protocol: String,
    model: String,
    destination: String,
    #[serde(skip)]
    base_url: String,
    #[serde(skip)]
    credential: String,
}

#[derive(Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Grant {
    id: String,
    alias: String,
    role: String,
    max_tokens: u32,
    timeout_ms: u32,
    #[serde(default)]
    picker: bool,
}

#[derive(Serialize, Deserialize, Default)]
#[serde(deny_unknown_fields)]
pub(crate) struct Settings {
    revision: u64,
    collaborators: Vec<Grant>,
}

#[derive(Serialize)]
pub(crate) struct Catalog {
    schema_version: u8,
    gateway_running: bool,
    models: Vec<Model>,
    #[serde(flatten)]
    settings: Settings,
}

fn models(home: &Path) -> Result<Vec<Model>, ApiErrorCode> {
    let user = ConfigLoader::for_user_path(home.join(USER_CONFIG))
        .load_user_path()
        .map_err(|_| Unavailable)?;
    let mut list = Vec::new();
    let mut seen = HashSet::new();
    let profiles = user
        .model_profiles()
        .values()
        .map(|p| (&p.model_provider, &p.model, p.display_name.as_deref()));
    let current = user
        .model_provider
        .as_ref()
        .zip(user.model.as_ref())
        .map(|(p, m)| (p, m, None));
    for (provider, model, name) in profiles.chain(current) {
        if !seen.insert((provider, model)) {
            continue;
        }
        let Some(entry) = user.model_providers().get(provider) else {
            continue;
        };
        let Some(SecretReference::Provider(credential)) = entry
            .api_key
            .as_deref()
            .and_then(|v| SecretReference::parse(v).ok().flatten())
        else {
            continue;
        };
        let Some(base) = entry.base_url.as_deref() else {
            continue;
        };
        let protocol = entry.wire_api.as_deref().unwrap_or("responses");
        if !matches!(protocol, "responses" | "anthropic") {
            continue;
        }
        let Ok(url) = reqwest::Url::parse(base) else {
            continue;
        };
        if !(url.scheme() == "https"
            || url.scheme() == "http"
                && matches!(url.host_str(), Some("127.0.0.1" | "[::1]" | "localhost")))
            || !url.username().is_empty()
            || url.password().is_some()
            || url.query().is_some()
            || url.fragment().is_some()
            || url.host().is_none()
        {
            continue;
        }
        let binding = serde_json::to_vec(&(provider, model, protocol, base, &credential))
            .map_err(|_| Unavailable)?;
        list.push(Model {
            id: format!("{:x}", Sha256::digest(binding)),
            provider: provider.clone(),
            provider_name: entry.name.clone().unwrap_or_else(|| provider.clone()),
            display_name: name.unwrap_or(model).to_owned(),
            model: model.clone(),
            protocol: protocol.to_owned(),
            destination: url.origin().ascii_serialization(),
            base_url: base.to_owned(),
            credential,
        });
    }
    Ok(list)
}

impl Settings {
    fn valid(&self) -> bool {
        let mut aliases = HashSet::new();
        self.collaborators.len() <= 32
            && self.collaborators.iter().all(|g| {
                (1..=64).contains(&g.alias.len())
                    && g.alias.as_bytes()[0].is_ascii_alphanumeric()
                    && g.alias
                        .bytes()
                        .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))
                    && aliases.insert(&g.alias)
                    && g.id.len() == 64
                    && g.id.bytes().all(|b| b.is_ascii_hexdigit())
                    && !g.role.trim().is_empty()
                    && g.role.chars().count() <= 128
                    && !g.role.chars().any(char::is_control)
                    && (1..=8192).contains(&g.max_tokens)
                    && (100..=120000).contains(&g.timeout_ms)
            })
    }
    fn read(home: &Path) -> Result<Self, ApiErrorCode> {
        let path = home.join(GRANTS);
        match fs::symlink_metadata(&path) {
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(Self::default()),
            Ok(meta) if meta.is_file() && meta.len() <= 65536 => {}
            _ => return Err(Unavailable),
        }
        require_user_permissions(&path).map_err(|_| Unavailable)?;
        let state: Self = serde_json::from_slice(&fs::read(path).map_err(|_| Unavailable)?)
            .map_err(|_| Unavailable)?;
        if !state.valid() {
            return Err(Unavailable);
        }
        Ok(state)
    }
}

fn load(home: &Path, update: Option<Settings>) -> Result<Catalog, ApiErrorCode> {
    let _guard = if update.is_some() {
        let lock = fs::OpenOptions::new()
            .create(true)
            .truncate(false)
            .write(true)
            .open(home.join("chatgpt-models.lock"))
            .map_err(|_| Unavailable)?;
        fs2::FileExt::lock_exclusive(&lock).map_err(|_| Unavailable)?;
        Some(lock)
    } else {
        None
    };
    let mut settings = Settings::read(home)?;
    let models = models(home)?;
    if let Some(mut input) = update {
        if input.revision != settings.revision {
            return Err(ApiErrorCode::Conflict);
        }
        if !input.valid()
            || input.collaborators.iter().any(|c| {
                !models
                    .iter()
                    .any(|m| m.id == c.id && (!c.picker || m.protocol == "responses"))
            })
        {
            return Err(ValidationFailed);
        }
        input.revision = input.revision.checked_add(1).ok_or(Unavailable)?;
        let data = serde_json::to_vec(&input).map_err(|_| Unavailable)?;
        if data.len() > 65536 {
            return Err(ValidationFailed);
        }
        let mut file = tempfile::NamedTempFile::new_in(home).map_err(|_| Unavailable)?;
        file.write_all(&data)
            .and_then(|_| file.as_file().sync_all())
            .map_err(|_| Unavailable)?;
        file.persist(home.join(GRANTS)).map_err(|_| Unavailable)?;
        settings = input;
    }
    Ok(Catalog {
        schema_version: 1,
        gateway_running: false,
        models,
        settings,
    })
}

type Response = Result<(HeaderMap, Json<Catalog>), ApiErrorResponse>;
async fn handle(ctx: ServerContext, headers: HeaderMap, update: Option<Settings>) -> Response {
    let err = |code| api_error_response(code, request_id_from_headers(&headers));
    let paths = ctx.paths().cloned().ok_or_else(|| err(Unavailable))?;
    let mut result = tokio::task::spawn_blocking(move || load(paths.home(), update))
        .await
        .map_err(|_| err(ApiErrorCode::Internal))?
        .map_err(err)?;
    result.gateway_running = ctx
        .codex_gateway_running
        .load(std::sync::atomic::Ordering::Acquire);
    Ok((no_store_headers(), Json(result)))
}
pub(crate) async fn get(State(ctx): State<ServerContext>, headers: HeaderMap) -> Response {
    let authenticated = headers
        .get(header::COOKIE)
        .and_then(|v| v.to_str().ok())
        .is_some_and(|value| {
            Cookie::split_parse(value).flatten().any(|c| {
                c.name() == SESSION_COOKIE_NAME && ctx.sessions().validate_cookie(c.value())
            })
        });
    if !authenticated {
        return Err(api_error_response(
            ApiErrorCode::Unauthorized,
            request_id_from_headers(&headers),
        ));
    }
    handle(ctx, headers, None).await
}
pub(crate) async fn put(
    State(ctx): State<ServerContext>,
    headers: HeaderMap,
    input: Result<Json<Settings>, JsonRejection>,
) -> Response {
    let err = |code| api_error_response(code, request_id_from_headers(&headers));
    require_provider_setup_session(&ctx, &headers).map_err(err)?;
    let Json(input) = input.map_err(|_| err(ApiErrorCode::BadRequest))?;
    handle(ctx, headers, Some(input)).await
}

/// Only the authenticated desktop is allowed to launch an external conversation.
pub(crate) async fn chooser(
    State(ctx): State<ServerContext>,
    headers: HeaderMap,
    input: Result<Json<worker::PickerAction>, JsonRejection>,
) -> Result<(HeaderMap, Json<serde_json::Value>), ApiErrorResponse> {
    let err = |code| api_error_response(code, request_id_from_headers(&headers));
    require_provider_setup_session(&ctx, &headers).map_err(err)?;
    let Json(input) = input.map_err(|_| err(ApiErrorCode::BadRequest))?;
    let paths = ctx.paths().cloned().ok_or_else(|| err(Unavailable))?;
    let online = ctx
        .codex_gateway_running
        .load(std::sync::atomic::Ordering::Acquire);
    let result = worker::pick(paths.home(), input, online)
        .await
        .unwrap_or_else(|e| serde_json::json!({"error":e}));
    Ok((no_store_headers(), Json(result)))
}
