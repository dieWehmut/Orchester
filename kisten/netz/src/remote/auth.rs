use super::*;
use axum::http::{header, HeaderMap, HeaderValue};
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Pair {
    code: String,
    device_name: String,
}
type PairError = (StatusCode, HeaderMap);
fn failure(status: StatusCode) -> PairError {
    (status, HeaderMap::new())
}
fn rate_limited(retry_after: u64) -> PairError {
    let mut headers = HeaderMap::new();
    headers.insert(
        header::RETRY_AFTER,
        HeaderValue::from_str(&retry_after.to_string())
            .unwrap_or_else(|_| HeaderValue::from_static("60")),
    );
    (StatusCode::TOO_MANY_REQUESTS, headers)
}
pub(super) async fn pair(
    State(s): State<RemoteControl>,
    Json(p): Json<Pair>,
) -> Result<Json<Value>, PairError> {
    if p.device_name.trim().is_empty() || p.device_name.len() > 100 {
        return Err(failure(StatusCode::UNPROCESSABLE_ENTITY));
    }
    let mut a = s.0.auth.lock().unwrap();
    let current = now();
    if current >= a.expires {
        return Err(failure(StatusCode::GONE));
    }
    if a.attempts >= 10 {
        let retry_after = a.expires.saturating_sub(current).max(1);
        return Err(rate_limited(retry_after));
    }
    a.attempts += 1;
    if hash(&p.code.trim().to_ascii_lowercase()) != hash(&a.code) {
        return Err(failure(StatusCode::UNAUTHORIZED));
    }
    let token = random().map_err(|_| failure(StatusCode::INTERNAL_SERVER_ERROR))?;
    let id = random().map_err(|_| failure(StatusCode::INTERNAL_SERVER_ERROR))?;
    let expires = current + 86400 * 30;
    let invitation_expires_at = a.expires;
    let invitation_code = a.code.clone();
    a.tokens.retain(|_, d| d.info.expires_at > current);
    if a.tokens.len() >= 64 {
        return Err(failure(StatusCode::TOO_MANY_REQUESTS));
    }
    a.tokens.insert(
        hash(&token),
        Device {
            info: RemoteDevice {
                device_id: id.clone(),
                device_name: p.device_name,
                expires_at: expires,
            },
        },
    );
    if s.save("auth", &*a).is_err() {
        a.tokens.remove(&hash(&token));
        return Err(failure(StatusCode::INTERNAL_SERVER_ERROR));
    }
    a.expires = 0;
    drop(a);
    s.emit_event(json!({
        "event":"pairing_used",
        "pairing_code":invitation_code,
        "pairing_expires_at":invitation_expires_at,
    }));
    Ok(Json(json!({"token":token,"device_id":id,"expires_at":expires,"host_id":s.0.host_id,"invitation_expires_at":invitation_expires_at})))
}
pub(super) async fn revoke(
    State(s): State<RemoteControl>,
    h: HeaderMap,
) -> Result<StatusCode, StatusCode> {
    s.authorize(&h)?;
    let token = h["authorization"]
        .to_str()
        .unwrap()
        .strip_prefix("Bearer ")
        .unwrap();
    let mut a = s.0.auth.lock().unwrap();
    let previous = a.clone();
    a.tokens.remove(&hash(token));
    if s.save("auth", &*a).is_err() {
        *a = previous;
        return Err(StatusCode::INTERNAL_SERVER_ERROR);
    }
    drop(a);
    s.0.terminals.revoke(&hash(token));
    Ok(StatusCode::NO_CONTENT)
}
