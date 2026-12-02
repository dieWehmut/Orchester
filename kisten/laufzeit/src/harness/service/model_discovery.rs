//! Bounded, read-only discovery from configured and draft model providers.
use std::{collections::BTreeSet, time::Duration};

use secrecy::{ExposeSecret, SecretString};
use serde::{Deserialize, Serialize};
use thiserror::Error;
use tokio_util::sync::CancellationToken;
use url::Url;

use crate::harness::{
    config::{ConfigError, UserConfig, ANTHROPIC_WIRE_API, RESPONSES_WIRE_API},
    credentials::{CredentialStore, ProviderSecret},
    provider::{CredentialHeader, HttpRequest, HttpTransport, HttpTransportError},
};

use super::provider_editor::ProviderDraft;

const RESPONSE_LIMIT: usize = 2 * 1024 * 1024;
const MODEL_LIMIT: usize = 1000;

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct DiscoveredProviderModel {
    pub model: String,
    pub display_name: Option<String>,
}

#[derive(Debug, Error)]
pub enum ModelDiscoveryError {
    #[error(transparent)]
    Config(#[from] ConfigError),
    #[error(transparent)]
    Transport(#[from] HttpTransportError),
    #[error("provider discovery draft is invalid")]
    InvalidDraft,
    #[error("provider did not return an available model directory")]
    Unavailable,
    #[error("provider returned an invalid or oversized model directory")]
    InvalidDirectory,
}

/// The caller supplies only a configured provider ID. Endpoint and credential
/// are resolved together from protected configuration, never from response data.
/// Discovery does not change the saved catalog; the editor previews any merge.
pub async fn discover_provider_models<S, T>(
    config: &UserConfig,
    credentials: &S,
    provider: &str,
    transport: &T,
    cancel: CancellationToken,
) -> Result<Vec<DiscoveredProviderModel>, ModelDiscoveryError>
where
    S: CredentialStore + ?Sized,
    T: HttpTransport + ?Sized,
{
    let selected = config.with_model_provider(provider)?;
    let profile = selected.resolve_model_profile()?;
    let authorization = if profile.requires_auth {
        Some(selected.resolve_provider_secret(provider, credentials)?)
    } else {
        None
    };
    discover_models(
        &profile.base_url,
        &profile.wire_api,
        authorization,
        transport,
        cancel,
    )
    .await
}

/// Discover models for the values currently held by a provider editor.
///
/// A non-empty draft key is used only for this request. An empty key falls back
/// to a credential already stored under the same provider identifier, which is
/// the safe workflow when an editor reuses an existing provider ID. Neither path
/// writes configuration or retains the secret after the request.
pub async fn discover_draft_provider_models<S, T>(
    credentials: &S,
    draft: &ProviderDraft,
    draft_api_key: Option<SecretString>,
    transport: &T,
    cancel: CancellationToken,
) -> Result<Vec<DiscoveredProviderModel>, ModelDiscoveryError>
where
    S: CredentialStore + ?Sized,
    T: HttpTransport + ?Sized,
{
    let provider = draft.provider.trim();
    let base_url = draft.base_url.trim();
    if provider.is_empty()
        || provider.len() > 120
        || !provider
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-'))
        || base_url.is_empty()
        || base_url.len() > 256
        || base_url.chars().any(char::is_control)
    {
        return Err(ModelDiscoveryError::InvalidDraft);
    }

    let draft_api_key = match draft_api_key {
        Some(key) if key.expose_secret().trim().is_empty() => None,
        Some(key)
            if key.expose_secret().len() > 4096
                || key.expose_secret().chars().any(char::is_control) =>
        {
            return Err(ModelDiscoveryError::InvalidDraft);
        }
        key => key,
    };
    let authorization = match draft_api_key {
        Some(key) => Some(ProviderSecret::new(key)),
        None => credentials
            .get(provider)
            .map_err(ConfigError::from)?
            .map(ProviderSecret::new),
    };

    discover_models(
        base_url,
        draft.wire_api.trim(),
        authorization,
        transport,
        cancel,
    )
    .await
}

async fn discover_models<T>(
    base_url: &str,
    wire_api: &str,
    authorization: Option<ProviderSecret>,
    transport: &T,
    cancel: CancellationToken,
) -> Result<Vec<DiscoveredProviderModel>, ModelDiscoveryError>
where
    T: HttpTransport + ?Sized,
{
    if !matches!(wire_api, RESPONSES_WIRE_API | ANTHROPIC_WIRE_API) {
        return Err(ModelDiscoveryError::InvalidDraft);
    }
    let mut request = HttpRequest::get(models_endpoint(base_url)?, authorization)?
        .with_timeout(Duration::from_secs(15))?
        .with_response_limit(RESPONSE_LIMIT)?;
    if wire_api == ANTHROPIC_WIRE_API {
        request = request
            .with_credential_header(CredentialHeader::ApiKey)
            .with_protocol_headers(vec![("anthropic-version", "2023-06-01")])?;
    }
    let response = transport.send(request, cancel).await?;
    if !(200..300).contains(&response.status()) {
        return Err(ModelDiscoveryError::Unavailable);
    }
    parse_directory(response.body())
}

fn models_endpoint(base_url: &str) -> Result<Url, ModelDiscoveryError> {
    if has_authority_userinfo(base_url) {
        return Err(ModelDiscoveryError::InvalidDraft);
    }
    let mut endpoint = Url::parse(base_url).map_err(|_| ModelDiscoveryError::InvalidDraft)?;
    // Match the inference adapter's handling of root, /v1, relay prefixes and
    // complete inference endpoints without accepting a provider-supplied URL.
    let base = endpoint.path().trim_end_matches('/');
    let path = if let Some(prefix) = base
        .strip_suffix("/responses")
        .or_else(|| base.strip_suffix("/messages"))
    {
        format!("{prefix}/models")
    } else if base.ends_with("/models") {
        base.to_owned()
    } else if base.ends_with("/v1") {
        format!("{base}/models")
    } else {
        format!("{base}/v1/models")
    };
    endpoint.set_path(&path);
    HttpRequest::get(endpoint.clone(), None).map_err(|_| ModelDiscoveryError::InvalidDraft)?;
    Ok(endpoint)
}

fn has_authority_userinfo(value: &str) -> bool {
    let Some((_, authority_and_path)) = value.split_once("://") else {
        return false;
    };
    authority_and_path
        .split(['/', '?', '#'])
        .next()
        .is_some_and(|authority| authority.contains('@'))
}

#[derive(Deserialize)]
struct Directory {
    data: Vec<DirectoryEntry>,
}

#[derive(Deserialize)]
struct DirectoryEntry {
    id: String,
    #[serde(default)]
    display_name: Option<String>,
}

fn parse_directory(bytes: &[u8]) -> Result<Vec<DiscoveredProviderModel>, ModelDiscoveryError> {
    if bytes.len() > RESPONSE_LIMIT {
        return Err(ModelDiscoveryError::InvalidDirectory);
    }
    let directory: Directory =
        serde_json::from_slice(bytes).map_err(|_| ModelDiscoveryError::InvalidDirectory)?;
    if directory.data.len() > MODEL_LIMIT {
        return Err(ModelDiscoveryError::InvalidDirectory);
    }
    let mut ids = BTreeSet::new();
    let mut models = Vec::new();
    for entry in directory.data {
        let id = entry.id.trim();
        if id.is_empty() || id.len() > 256 || id.chars().any(char::is_control) {
            return Err(ModelDiscoveryError::InvalidDirectory);
        }
        let name = entry
            .display_name
            .map(|value| value.trim().to_owned())
            .filter(|value| !value.is_empty());
        if name
            .as_ref()
            .is_some_and(|value| value.len() > 256 || value.chars().any(char::is_control))
        {
            return Err(ModelDiscoveryError::InvalidDirectory);
        }
        if ids.insert(id.to_owned()) {
            models.push(DiscoveredProviderModel {
                model: id.to_owned(),
                display_name: name,
            });
        }
    }
    Ok(models)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::harness::credentials::InMemoryCredentialStore;
    use async_trait::async_trait;
    use std::sync::Mutex;

    struct CapturingTransport {
        request: Mutex<Option<HttpRequest>>,
    }

    impl CapturingTransport {
        fn new() -> Self {
            Self {
                request: Mutex::new(None),
            }
        }

        fn take_request(&self) -> HttpRequest {
            self.request
                .lock()
                .expect("captured request lock")
                .take()
                .expect("transport captured one request")
        }
    }

    #[async_trait]
    impl HttpTransport for CapturingTransport {
        async fn send(
            &self,
            request: HttpRequest,
            _cancel: CancellationToken,
        ) -> Result<crate::harness::provider::HttpResponse, HttpTransportError> {
            *self.request.lock().expect("captured request lock") = Some(request);
            crate::harness::provider::HttpResponse::new(
                200,
                None,
                br#"{"data":[{"id":"draft-model","display_name":"Draft model"}]}"#.to_vec(),
            )
        }
    }

    fn draft(wire_api: &str) -> ProviderDraft {
        ProviderDraft {
            provider: "relay".to_owned(),
            name: "Relay".to_owned(),
            base_url: "https://relay.test/v1".to_owned(),
            wire_api: wire_api.to_owned(),
            model: String::new(),
            activate: false,
        }
    }

    #[test]
    fn discovery_stays_on_the_configured_origin_and_inference_prefix() {
        for (base, expected) in [
            ("https://relay.test", "https://relay.test/v1/models"),
            ("https://relay.test/v1/", "https://relay.test/v1/models"),
            (
                "https://relay.test/anthropic",
                "https://relay.test/anthropic/v1/models",
            ),
            (
                "https://relay.test/v1/messages",
                "https://relay.test/v1/models",
            ),
            (
                "https://relay.test/openai/v1/responses",
                "https://relay.test/openai/v1/models",
            ),
            (
                "http://localhost:11434/v1",
                "http://localhost:11434/v1/models",
            ),
            ("http://127.0.0.1:8080", "http://127.0.0.1:8080/v1/models"),
        ] {
            assert_eq!(models_endpoint(base).unwrap().as_str(), expected);
        }
        for bad in [
            "http://public.test/v1",
            "https://user:pass@relay.test",
            "https://@relay.test/v1",
            "https://:@relay.test/v1",
            "https://relay.test?token=secret",
            "https://relay.test/#private",
        ] {
            assert!(models_endpoint(bad).is_err());
        }
    }

    #[tokio::test]
    async fn draft_discovery_prefers_the_request_key_and_keeps_it_out_of_debug_output() {
        let credentials = InMemoryCredentialStore::with("relay", "stored-draft-secret");
        let transport = CapturingTransport::new();
        let models = discover_draft_provider_models(
            &credentials,
            &draft(RESPONSES_WIRE_API),
            Some(SecretString::new(
                "request-draft-secret".to_owned().into_boxed_str(),
            )),
            &transport,
            CancellationToken::new(),
        )
        .await
        .unwrap();

        let request = transport.take_request();
        assert_eq!(request.method(), "GET");
        assert_eq!(request.endpoint().as_str(), "https://relay.test/v1/models");
        assert_eq!(request.timeout(), Duration::from_secs(15));
        assert_eq!(request.response_limit(), RESPONSE_LIMIT);
        assert_eq!(request.credential_header(), CredentialHeader::Bearer);
        assert_eq!(
            request.authorization().unwrap().as_ref(),
            "request-draft-secret"
        );
        assert!(!format!("{request:?}").contains("request-draft-secret"));
        assert!(!format!("{request:?}").contains("stored-draft-secret"));
        assert_eq!(models[0].model, "draft-model");
        assert_eq!(models[0].display_name.as_deref(), Some("Draft model"));
    }

    #[tokio::test]
    async fn empty_draft_key_uses_the_same_provider_id_from_credentials_and_anthropic_headers() {
        let credentials = InMemoryCredentialStore::with("relay", "stored-draft-secret");
        let transport = CapturingTransport::new();
        discover_draft_provider_models(
            &credentials,
            &draft(ANTHROPIC_WIRE_API),
            Some(SecretString::new("   ".to_owned().into_boxed_str())),
            &transport,
            CancellationToken::new(),
        )
        .await
        .unwrap();

        let request = transport.take_request();
        assert_eq!(request.credential_header(), CredentialHeader::ApiKey);
        assert_eq!(
            request.authorization().unwrap().as_ref(),
            "stored-draft-secret"
        );
        assert_eq!(
            request.protocol_headers(),
            &[("anthropic-version", "2023-06-01")]
        );
    }

    #[test]
    fn directory_deduplicates_ids_and_rejects_unbounded_or_malformed_data() {
        let models = parse_directory(br#"{"data":[{"id":"first","display_name":"First model"},{"id":"first"},{"id":"second","extra":"ignored"}]}"#).unwrap();
        assert_eq!(models.len(), 2);
        assert_eq!(models[0].display_name.as_deref(), Some("First model"));
        for bad in [
            br#"{"data":[{"id":""}]}"#.as_slice(),
            br#"{"data":[{"id":"model\nname"}]}"#,
            br#"{"error":"not available"}"#,
        ] {
            assert!(parse_directory(bad).is_err());
        }
        assert!(parse_directory(&vec![b' '; RESPONSE_LIMIT + 1]).is_err());
        let excessive = serde_json::json!({"data": (0..=MODEL_LIMIT).map(|i| serde_json::json!({"id":format!("m{i}")})).collect::<Vec<_>>()});
        assert!(parse_directory(&serde_json::to_vec(&excessive).unwrap()).is_err());
    }
}
