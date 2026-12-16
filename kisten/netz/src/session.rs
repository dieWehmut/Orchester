use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use axum::{
    extract::{rejection::JsonRejection, State},
    http::{header, HeaderMap, HeaderValue, StatusCode},
    Json,
};
use cookie::{Cookie, SameSite};
use getrandom::fill as fill_random;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use thiserror::Error;

use crate::{
    api_error::{api_error_response, request_id_from_headers, ApiErrorCode, ApiErrorResponse},
    health::no_store_headers,
    ServerContext,
};

pub const SESSION_COOKIE_NAME: &str = "orchester_session";

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct SessionBootstrapDto {
    pub schema_version: u8,
    pub csrf_token: String,
    pub expires_at: u64,
}

#[derive(Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FragmentTokenExchangeRequestDto {
    pub schema_version: u8,
    pub fragment_token: String,
}

impl std::fmt::Debug for FragmentTokenExchangeRequestDto {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("FragmentTokenExchangeRequestDto")
            .field("schema_version", &self.schema_version)
            .field("fragment_token", &"[REDACTED]")
            .finish()
    }
}

#[derive(Clone, PartialEq, Eq)]
pub struct SessionBootstrap {
    pub session_cookie: String,
    pub csrf_token: String,
    pub expires_at: u64,
}

impl std::fmt::Debug for SessionBootstrap {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("SessionBootstrap")
            .field("session_cookie", &"[REDACTED]")
            .field("csrf_token", &"[REDACTED]")
            .field("expires_at", &self.expires_at)
            .finish()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Error)]
pub enum SessionStoreError {
    #[error("session is unknown or expired")]
    UnknownSession,
    #[error("session token generation failed")]
    Entropy,
}

/// Sessions slide forward by one full TTL once they reach the second half of
/// their lifetime, so active use keeps a session alive while inactivity still
/// expires it.
type SessionClock = Arc<dyn Fn() -> SystemTime + Send + Sync>;

impl std::fmt::Debug for SessionStore {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("SessionStore")
            .field("ttl", &self.ttl)
            .field("renewal_window", &self.renewal_window)
            .field("sessions", &self.sessions)
            .finish_non_exhaustive()
    }
}

pub struct SessionStore {
    ttl: Duration,
    renewal_window: Duration,
    clock: SessionClock,
    sessions: Mutex<HashMap<[u8; 32], StoredSession>>,
}

#[derive(Debug, Clone, Copy)]
struct StoredSession {
    csrf_hash: [u8; 32],
    expires_at: SystemTime,
}

impl SessionStore {
    pub fn new(ttl: Duration) -> Self {
        Self::with_clock(ttl, SystemTime::now)
    }

    /// Build a store with an explicit clock so expiry and sliding renewal can
    /// be verified without waiting for wall-clock time.
    pub fn with_clock(
        ttl: Duration,
        clock: impl Fn() -> SystemTime + Send + Sync + 'static,
    ) -> Self {
        Self {
            ttl,
            renewal_window: ttl / 2,
            clock: Arc::new(clock),
            sessions: Mutex::new(HashMap::new()),
        }
    }

    fn now(&self) -> SystemTime {
        (self.clock)()
    }

    pub fn issue(&self) -> Result<SessionBootstrap, SessionStoreError> {
        let session_cookie = random_token()?;
        let csrf_token = csrf_for_cookie(&session_cookie);
        let expires_at = self.now() + self.ttl;
        let session_hash = digest(&session_cookie);
        let csrf_hash = digest(&csrf_token);
        self.sessions.lock().expect("session store lock").insert(
            session_hash,
            StoredSession {
                csrf_hash,
                expires_at,
            },
        );

        Ok(SessionBootstrap {
            session_cookie,
            csrf_token,
            expires_at: unix_seconds(expires_at),
        })
    }

    /// Slide a live session toward `now + ttl` once it has entered its renewal
    /// window. Returns the extended expiry in Unix seconds when the session was
    /// extended. Unknown, expired and not-yet-due sessions are left alone
    /// (expired entries are pruned); this never creates a new session.
    pub fn renew(&self, session_cookie: &str) -> Option<u64> {
        let hash = digest(session_cookie);
        let now = self.now();
        let mut sessions = self.sessions.lock().expect("session store lock");
        let expired = match sessions.get_mut(&hash) {
            Some(session) if now < session.expires_at => {
                return slide(now, self.ttl, self.renewal_window, session);
            }
            Some(_) => true,
            None => return None,
        };
        if expired {
            sessions.remove(&hash);
        }
        None
    }

    /// Reuse a live browser session without rotating its shared cookie. A
    /// session that already entered its renewal window slides forward, so a
    /// reload or bootstrap keeps an active session alive; expired sessions are
    /// pruned and never revived. Only hashes remain in the store.
    pub fn bootstrap_existing(&self, session_cookie: &str) -> Option<SessionBootstrap> {
        let hash = digest(session_cookie);
        let now = self.now();
        let mut sessions = self.sessions.lock().expect("session store lock");
        let expired = match sessions.get_mut(&hash) {
            Some(session) if now < session.expires_at => {
                let _ = slide(now, self.ttl, self.renewal_window, session);
                return Some(SessionBootstrap {
                    session_cookie: session_cookie.to_owned(),
                    csrf_token: csrf_for_cookie(session_cookie),
                    expires_at: unix_seconds(session.expires_at),
                });
            }
            Some(_) => true,
            None => return None,
        };
        if expired {
            sessions.remove(&hash);
        }
        None
    }

    pub fn validate(&self, session_cookie: &str, csrf_token: &str) -> bool {
        self.validate_result(session_cookie, csrf_token).is_ok()
    }

    /// Authenticate read requests and WebSocket upgrades without exposing the
    /// CSRF token to a URL. Mutations must additionally call `validate`.
    pub fn validate_cookie(&self, session_cookie: &str) -> bool {
        let hash = digest(session_cookie);
        let now = self.now();
        let mut sessions = self.sessions.lock().expect("session store lock");
        match sessions.get(&hash) {
            Some(session) if now < session.expires_at => true,
            Some(_) => {
                sessions.remove(&hash);
                false
            }
            None => false,
        }
    }

    pub fn validate_result(
        &self,
        session_cookie: &str,
        csrf_token: &str,
    ) -> Result<(), SessionStoreError> {
        let session_hash = digest(session_cookie);
        let csrf_hash = digest(csrf_token);
        let now = self.now();
        let mut sessions = self.sessions.lock().expect("session store lock");
        let Some(session) = sessions.get(&session_hash).copied() else {
            return Err(SessionStoreError::UnknownSession);
        };
        if now >= session.expires_at || session.csrf_hash != csrf_hash {
            if now >= session.expires_at {
                sessions.remove(&session_hash);
            }
            return Err(SessionStoreError::UnknownSession);
        }
        Ok(())
    }

    pub fn revoke(&self, session_cookie: &str) -> bool {
        self.sessions
            .lock()
            .expect("session store lock")
            .remove(&digest(session_cookie))
            .is_some()
    }
}

fn slide(
    now: SystemTime,
    ttl: Duration,
    renewal_window: Duration,
    session: &mut StoredSession,
) -> Option<u64> {
    let remaining = session.expires_at.duration_since(now).unwrap_or_default();
    if remaining > renewal_window {
        return None;
    }
    let extended = now.checked_add(ttl)?;
    if extended <= session.expires_at {
        return None;
    }
    session.expires_at = extended;
    Some(unix_seconds(extended))
}

pub async fn session_bootstrap_handler(
    State(context): State<ServerContext>,
    headers: HeaderMap,
) -> Result<(HeaderMap, Json<SessionBootstrapDto>), ApiErrorResponse> {
    issue_session_response(&context, &headers, request_id_from_headers(&headers))
}

pub async fn fragment_exchange_handler(
    State(context): State<ServerContext>,
    headers: HeaderMap,
    request: Result<Json<FragmentTokenExchangeRequestDto>, JsonRejection>,
) -> Result<(HeaderMap, Json<SessionBootstrapDto>), ApiErrorResponse> {
    let request_id = request_id_from_headers(&headers);
    let Json(request) =
        request.map_err(|_| api_error_response(ApiErrorCode::BadRequest, request_id))?;
    if request.schema_version != 1 {
        return Err(api_error_response(ApiErrorCode::BadRequest, request_id));
    }
    if !context.fragments().consume(&request.fragment_token) {
        return Err(api_error_response(ApiErrorCode::Unauthorized, request_id));
    }
    issue_session_response(&context, &headers, request_id)
}

fn issue_session_response(
    context: &ServerContext,
    request_headers: &HeaderMap,
    request_id: Option<&str>,
) -> Result<(HeaderMap, Json<SessionBootstrapDto>), ApiErrorResponse> {
    let existing = request_headers
        .get(header::COOKIE)
        .and_then(|value| value.to_str().ok())
        .and_then(|value| {
            Cookie::split_parse(value)
                .filter_map(Result::ok)
                .find(|cookie| cookie.name() == SESSION_COOKIE_NAME)
        })
        .and_then(|cookie| context.sessions().bootstrap_existing(cookie.value()));
    let issued = match existing {
        Some(issued) => issued,
        None => context
            .sessions()
            .issue()
            .map_err(|_| api_error_response(ApiErrorCode::Unavailable, request_id))?,
    };
    let cookie = build_session_cookie(&issued.session_cookie);
    let mut headers = no_store_headers();
    headers.insert(
        header::SET_COOKIE,
        cookie
            .to_string()
            .parse()
            .map_err(|_| api_error_response(ApiErrorCode::Internal, request_id))?,
    );
    Ok((
        headers,
        Json(SessionBootstrapDto {
            schema_version: 1,
            csrf_token: issued.csrf_token,
            expires_at: issued.expires_at,
        }),
    ))
}

pub async fn session_revoke_handler(
    State(context): State<ServerContext>,
    headers: HeaderMap,
) -> Result<StatusCode, ApiErrorResponse> {
    let request_id = request_id_from_headers(&headers);
    let Some(cookie_header) = headers
        .get(header::COOKIE)
        .and_then(|value| value.to_str().ok())
    else {
        return Err(api_error_response(ApiErrorCode::Forbidden, request_id));
    };
    let Some(session_cookie) = Cookie::split_parse(cookie_header)
        .filter_map(Result::ok)
        .find(|cookie| cookie.name() == SESSION_COOKIE_NAME)
    else {
        return Err(api_error_response(ApiErrorCode::Forbidden, request_id));
    };
    let Some(csrf_token) = headers
        .get("x-csrf-token")
        .and_then(|value| value.to_str().ok())
    else {
        return Err(api_error_response(ApiErrorCode::Forbidden, request_id));
    };
    if !context
        .sessions()
        .validate(session_cookie.value(), csrf_token)
    {
        return Err(api_error_response(ApiErrorCode::Forbidden, request_id));
    }
    if context.sessions().revoke(session_cookie.value()) {
        Ok(StatusCode::NO_CONTENT)
    } else {
        Err(api_error_response(ApiErrorCode::Forbidden, request_id))
    }
}

/// Build the `Set-Cookie` value for a live session. Renewal re-emits the same
/// opaque cookie with the same attributes the bootstrap response uses.
pub(crate) fn session_cookie_header(session_cookie: &str) -> Option<HeaderValue> {
    build_session_cookie(session_cookie)
        .to_string()
        .parse()
        .ok()
}

fn build_session_cookie(session_cookie: &str) -> Cookie<'static> {
    Cookie::build((SESSION_COOKIE_NAME, session_cookie.to_owned()))
        .http_only(true)
        .same_site(SameSite::Lax)
        .path("/")
        .build()
}

fn random_token() -> Result<String, SessionStoreError> {
    let mut bytes = [0_u8; 32];
    fill_random(&mut bytes).map_err(|_| SessionStoreError::Entropy)?;
    Ok(bytes.iter().map(|byte| format!("{byte:02x}")).collect())
}

fn digest(value: &str) -> [u8; 32] {
    Sha256::digest(value.as_bytes()).into()
}

fn csrf_for_cookie(session_cookie: &str) -> String {
    // A domain-separated one-way derivation from the random HttpOnly cookie
    // lets another authenticated view recover the same CSRF token without
    // storing either raw token. It differs from the session lookup hash.
    let bytes = Sha256::new()
        .chain_update(b"orchester-csrf-v1\0")
        .chain_update(session_cookie.as_bytes())
        .finalize();
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

fn unix_seconds(value: SystemTime) -> u64 {
    value
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}
