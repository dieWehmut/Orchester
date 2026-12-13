//! One bounded request over inherited pipes. No model turn or arbitrary command.
use super::{load, Grant, Model};
use orchester_laufzeit::harness::{
    credentials::{provider_secret, CredentialStore, KeyringCredentialStore},
    orchester_home,
    provider::{
        anthropic::messages_endpoint, responses::responses_endpoint, CredentialHeader, HttpRequest,
        HttpTransport, HttpTransportError, ReqwestHttpTransport,
    },
};
use serde::Deserialize;
use serde_json::{json, Value};
use std::{io::Read, path::Path, sync::Arc, time::Duration};
use tokio_util::sync::CancellationToken;

#[derive(Deserialize)]
#[serde(tag = "op", rename_all = "snake_case", deny_unknown_fields)]
enum Request {
    List,
    Delegate {
        id: String,
        alias: String,
        role: String,
        #[serde(rename = "maxTokens")]
        max_tokens: u32,
        #[serde(rename = "timeoutMs")]
        timeout_ms: u32,
        task: String,
        material: String,
    },
}

#[derive(Deserialize)]
#[serde(tag = "op", rename_all = "snake_case", deny_unknown_fields)]
pub(crate) enum PickerAction {
    Picker,
    OpenChat { provider: String, model: String },
}

pub(super) async fn pick(home: &Path, action: PickerAction, online: bool) -> Answer {
    match action {
        PickerAction::Picker => {
            let dir = home.to_owned();
            let models = tokio::task::spawn_blocking(move || {
                super::picker::inventory(&dir, &KeyringCredentialStore::new(), online)
            })
            .await
            .map_err(|_| "desktop_unavailable")??;
            Ok(json!({"models":models}))
        }
        PickerAction::OpenChat { model, provider } => {
            if provider == "orchester" && !online {
                return Err("desktop_unavailable");
            }
            super::picker::launch(
                home,
                super::picker::Choice { provider, model },
                &KeyringCredentialStore::new(),
            )
            .await
        }
    }
}

/// A saved pairing can outlive the desktop. Probe only the paired loopback
/// port. Do not send credentials to a process merely listening on that port.
async fn gateway_online(home: &Path) -> bool {
    let path = home.join("codex-gateway.json");
    if !path
        .symlink_metadata()
        .is_ok_and(|m| m.is_file() && m.len() <= 1024)
    {
        return false;
    }
    let Some(port) = std::fs::read(path)
        .ok()
        .and_then(|b| serde_json::from_slice::<Value>(&b).ok())
        .and_then(|v| v["port"].as_u64())
        .and_then(|p| u16::try_from(p).ok())
        .filter(|p| *p >= 1024)
    else {
        return false;
    };
    matches!(
        tokio::time::timeout(
            Duration::from_millis(300),
            tokio::net::TcpStream::connect((std::net::Ipv4Addr::LOCALHOST, port))
        )
        .await,
        Ok(Ok(_))
    )
}

type Answer = Result<Value, &'static str>;

/// Called only by the desktop binary in worker mode.
pub fn run_chatgpt_worker() {
    let run = || -> Answer {
        let mut bytes = Vec::new();
        std::io::stdin()
            .lock()
            .take(262145)
            .read_to_end(&mut bytes)
            .map_err(|_| "invalid_arguments")?;
        if bytes.len() > 262144 {
            return Err("invalid_arguments");
        }
        let request = serde_json::from_slice::<Request>(&bytes);
        let home = orchester_home()
            .filter(|p| p.is_absolute())
            .ok_or("invalid_config")?;
        tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .map_err(|_| "network_error")?
            .block_on(async {
                match request {
                    Ok(r) => handle(&home, r, &KeyringCredentialStore::new()).await,
                    Err(_) => {
                        pick(
                            &home,
                            serde_json::from_slice(&bytes).map_err(|_| "invalid_arguments")?,
                            gateway_online(&home).await,
                        )
                        .await
                    }
                }
            })
    };
    let response = run().unwrap_or_else(|code| json!({"error":code}));
    let _ = serde_json::to_writer(std::io::stdout().lock(), &response);
}

async fn handle(home: &Path, req: Request, store: &dyn CredentialStore) -> Answer {
    // Read again on every call, including after the host listed the collaborators.
    let state = load(home, None).map_err(|_| "invalid_config")?;
    let mut selected = state
        .settings
        .collaborators
        .iter()
        .filter_map(|g| state.models.iter().find(|m| m.id == g.id).map(|m| (g, m)));
    match req {
        Request::List => {
            let entries:Vec<_>=selected.map(|(g,m)|json!({
                "id":g.id,"alias":g.alias,"role":g.role,"protocol":m.protocol,"provider":m.provider_name,
                "model":m.model,"destination":m.destination,"maxTokens":g.max_tokens,"timeoutMs":g.timeout_ms,
                "keyConfigured":store.present(&m.credential).unwrap_or(false)
            })).collect();
            Ok(
                json!({"collaborators":entries,"unavailable":state.settings.collaborators.len()-entries.len()}),
            )
        }
        Request::Delegate {
            id,
            alias,
            role,
            max_tokens,
            timeout_ms,
            task,
            material,
        } => {
            let (grant, model) = selected
                .find(|(g, _)| {
                    g.id == id
                        && g.alias == alias
                        && g.role == role
                        && g.max_tokens == max_tokens
                        && g.timeout_ms == timeout_ms
                })
                .ok_or("stale_selection")?;
            if task.trim().is_empty()
                || material.trim().is_empty()
                || task.encode_utf16().count() > 4096
                || material.encode_utf16().count() > 32768
            {
                return Err("invalid_arguments");
            }
            let input = json!({"task":task,"material":material}).to_string();
            send(grant, model, store, input).await
        }
    }
}

async fn send(g: &Grant, m: &Model, store: &dyn CredentialStore, input: String) -> Answer {
    let auth = Arc::new(
        provider_secret(store, &m.credential)
            .ok()
            .flatten()
            .ok_or("missing_or_invalid_key")?,
    );
    let responses = m.protocol == "responses";
    let (endpoint, body) = if responses {
        (
            responses_endpoint(&m.base_url).map_err(|_| "invalid_config")?,
            json!({
                "model":m.model,"input":input,"store":false,"stream":false,"max_output_tokens":g.max_tokens
            }),
        )
    } else {
        (
            messages_endpoint(&m.base_url).map_err(|_| "invalid_config")?,
            json!({
                "model":m.model,"messages":[{"role":"user","content":input}],"stream":false,"max_tokens":g.max_tokens
            }),
        )
    };
    let mut req = HttpRequest::new(endpoint, body.to_string().into_bytes(), None)
        .and_then(|r| r.with_response_limit(256 * 1024))
        .and_then(|r| r.with_timeout(Duration::from_millis(g.timeout_ms.into())))
        .map_err(|_| "invalid_config")?
        .with_shared_authorization(Some(auth.clone()));
    if !responses {
        req = req
            .with_credential_header(CredentialHeader::ApiKey)
            .with_protocol_headers(vec![("anthropic-version", "2023-06-01")])
            .map_err(|_| "invalid_config")?;
    }
    // Exactly one POST. No retry, continuation or tools.
    let reply = ReqwestHttpTransport::new()
        .map_err(|_| "network_error")?
        .send(req, CancellationToken::new())
        .await
        .map_err(|e| match e {
            HttpTransportError::ResponseTooLarge => "response_too_large",
            _ => "network_error",
        })?;
    if reply.status() != 200 {
        return Ok(json!({"error":format!("provider_http_{}",reply.status())}));
    }
    let value: Value = serde_json::from_slice(reply.body()).map_err(|_| "invalid_response")?;
    extract(&value, responses, auth.expose_for_provider())
}

// Keep raw provider responses, tool calls and the credential on the native side of the pipe.
fn extract(reply: &Value, responses: bool, key: &str) -> Answer {
    let invalid = "invalid_response";
    if !reply["error"].is_null() {
        return Err(invalid);
    }
    let mut parts = Vec::new();
    let truncated = if responses {
        let state = reply["status"].as_str().unwrap_or("completed");
        let partial =
            state == "incomplete" && reply["incomplete_details"]["reason"] == "max_output_tokens";
        if !partial && (state != "completed" || !reply["incomplete_details"].is_null()) {
            return Err(invalid);
        }
        for msg in reply["output"].as_array().ok_or(invalid)? {
            if msg["type"] != "message" {
                continue;
            }
            if msg["role"].as_str().unwrap_or("assistant") != "assistant"
                || msg["status"]
                    .as_str()
                    .is_some_and(|s| s != "completed" && s != state)
            {
                return Err(invalid);
            }
            for part in msg["content"].as_array().ok_or(invalid)? {
                if part["type"] == "refusal" {
                    return Err(invalid);
                }
                if part["type"] == "output_text" {
                    parts.push(part["text"].as_str().ok_or(invalid)?)
                }
            }
        }
        partial
    } else {
        for part in reply["content"].as_array().ok_or(invalid)? {
            if part["type"] == "text" {
                parts.push(part["text"].as_str().ok_or(invalid)?)
            }
        }
        reply["stop_reason"] == "max_tokens"
    };
    let output = parts.join(if responses { "" } else { "\n" });
    if output.trim().is_empty() || output.contains(key) {
        return Err(invalid);
    }
    if output.encode_utf16().count() > 16384 {
        return Err("output_too_large");
    }
    let input = reply["usage"]["input_tokens"].as_u64();
    let tokens = reply["usage"]["output_tokens"].as_u64();
    Ok(json!({"output":output,"truncated":truncated,"usage":{
        "source":if input.is_some()||tokens.is_some(){"provider"}else{"unavailable"},
        "inputTokens":input,"outputTokens":tokens}}))
}
