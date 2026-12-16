//! Process-owned desktop server. Only the generated loopback origin can access
//! it, and a one-time launch fragment establishes the existing HTTP session.

use std::{io, net::SocketAddr, path::PathBuf, sync::Arc, time::Duration};

use axum::{
    extract::{Request, State},
    http::{header, HeaderValue, Method, StatusCode, Uri},
    middleware::{self, Next},
    response::{IntoResponse, Response},
};
use cookie::Cookie;
use orchester_anwendung::OrchesterPaths;
use tokio::task::JoinHandle;

use crate::{
    api_error::{api_error_response, request_id_from_headers, ApiErrorCode},
    app_router_with_static_assets, bind_listener,
    session::session_cookie_header,
    wait_for_shutdown, ServerConfig, ServerContext, ServerControl, SessionStore, StaticAssets,
    SESSION_COOKIE_NAME,
};

/// Own this handle for exactly as long as the desktop window is alive.
/// `shutdown` drains active requests; dropping also signals every subscriber.
pub struct EmbeddedServer {
    address: SocketAddr,
    origin: String,
    launch_url: String,
    control: ServerControl,
    task: Option<JoinHandle<io::Result<()>>>,
}

impl std::fmt::Debug for EmbeddedServer {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("EmbeddedServer")
            .field("address", &self.address)
            .field("state", &self.control.state())
            .finish_non_exhaustive()
    }
}

impl EmbeddedServer {
    pub async fn start(paths: OrchesterPaths, assets: PathBuf) -> io::Result<Self> {
        Self::start_with(paths, Some(assets), None, None).await
    }

    /// Serve the API for the Vite development frontend at `dev_url`. The exact
    /// loopback origin of `dev_url` is accepted for CORS, mutations and
    /// WebSocket upgrades; every other origin stays forbidden. The launch URL
    /// points at the Vite frontend with the one-time fragment token.
    pub async fn start_for_dev(paths: OrchesterPaths, dev_url: &str) -> io::Result<Self> {
        Self::start_with(paths, None, Some(dev_url.to_owned()), None).await
    }

    /// Serve the bundled assets with an explicit session store, so tests can
    /// drive expiry and sliding renewal with a fake clock.
    pub async fn start_with_session_store(
        paths: OrchesterPaths,
        assets: PathBuf,
        sessions: Arc<SessionStore>,
    ) -> io::Result<Self> {
        Self::start_with(paths, Some(assets), None, Some(sessions)).await
    }

    async fn start_with(
        paths: OrchesterPaths,
        assets: Option<PathBuf>,
        dev_url: Option<String>,
        sessions: Option<Arc<SessionStore>>,
    ) -> io::Result<Self> {
        let assets = match assets {
            Some(assets) => {
                let assets = tokio::fs::canonicalize(assets).await?;
                if !assets.join("index.html").is_file() {
                    return Err(io::Error::new(
                        io::ErrorKind::NotFound,
                        "Bundled web/index.html is missing",
                    ));
                }
                Some(assets)
            }
            None => None,
        };
        let dev = dev_url.as_deref().map(DevFrontend::parse).transpose()?;
        let listener = bind_listener(&ServerConfig::default()).map_err(|error| {
            io::Error::other(format!("Failed to bind desktop loopback server: {error:?}"))
        })?;
        listener.set_nonblocking(true)?;
        let address = listener.local_addr()?;
        let origin = format!("http://{address}");
        let control = ServerControl::new();
        let gateway_home = paths.home().to_owned();
        let mut context = ServerContext::new(Some(paths), control.clone());
        if let Some(sessions) = sessions {
            context = context.with_session_store(sessions);
        }
        let mut random = [0; 32];
        getrandom::fill(&mut random)
            .map_err(|_| io::Error::other("Failed to generate desktop launch token"))?;
        let token: String = random.iter().map(|byte| format!("{byte:02x}")).collect();
        context
            .provision_fragment_token(&token)
            .map_err(io::Error::other)?;
        let launch_origin = dev
            .as_ref()
            .map(|dev| dev.origin.as_str())
            .unwrap_or(&origin);
        let launch_url = format!("{launch_origin}/#fragment_token={token}");
        let policy = DesktopPolicy {
            host: address.to_string(),
            origin: origin.clone(),
            dev_origin: dev.as_ref().map(|dev| dev.origin.clone()),
            csp: HeaderValue::from_str(&format!(
                "default-src 'self'; script-src 'self'; style-src 'self' 'unsafe-inline'; img-src 'self' data: blob:; font-src 'self'; connect-src 'self' ws://{address} ipc: http://ipc.localhost; object-src 'none'; base-uri 'self'; form-action 'self'; frame-src 'none'; frame-ancestors 'none'; navigate-to 'self'"
            )).map_err(io::Error::other)?,
            context: context.clone(),
        };
        let static_assets = match assets {
            Some(assets) => StaticAssets::Directory(assets),
            None => StaticAssets::Disabled,
        };
        let router = app_router_with_static_assets(context.clone(), static_assets)
            .layer(middleware::from_fn_with_state(policy, desktop_boundary));
        let listener = tokio::net::TcpListener::from_std(listener)?;
        control.start().map_err(|error| {
            io::Error::other(format!("Failed to start desktop server: {error:?}"))
        })?;
        if crate::chatgpt::gateway::start(&gateway_home, &context)
            .await
            .is_err()
        {
            eprintln!("Orchester: local Codex model gateway unavailable");
        }
        context.start_agent_process_monitor();
        context.start_scheduler();
        let shutdown = control.subscribe_shutdown();
        let task_control = control.clone();
        let task = tokio::spawn(async move {
            let result = axum::serve(listener, router)
                .with_graceful_shutdown(wait_for_shutdown(shutdown))
                .await;
            let _ = task_control.request_shutdown();
            let _ = task_control.complete_shutdown();
            result
        });
        Ok(Self {
            address,
            origin,
            launch_url,
            control,
            task: Some(task),
        })
    }

    pub fn address(&self) -> SocketAddr {
        self.address
    }
    pub fn origin(&self) -> &str {
        &self.origin
    }

    /// Contains a secret; only pass it directly to the first desktop navigation.
    pub fn launch_url(&self) -> &str {
        &self.launch_url
    }

    pub async fn shutdown(&mut self) -> io::Result<()> {
        let _ = self.control.request_shutdown();
        let Some(mut task) = self.task.take() else {
            return Ok(());
        };
        match tokio::time::timeout(Duration::from_secs(5), &mut task).await {
            Ok(result) => result.map_err(io::Error::other)?,
            Err(_) => {
                task.abort();
                let _ = task.await;
                let _ = self.control.complete_shutdown();
                Err(io::Error::new(
                    io::ErrorKind::TimedOut,
                    "Desktop server shutdown timed out",
                ))
            }
        }
    }
}

impl Drop for EmbeddedServer {
    fn drop(&mut self) {
        let _ = self.control.request_shutdown();
    }
}

/// The loopback Vite development frontend (`build.devUrl`). Only its exact
/// origin is trusted in addition to the embedded origin.
#[derive(Clone, Debug)]
struct DevFrontend {
    origin: String,
}

impl DevFrontend {
    fn parse(dev_url: &str) -> io::Result<Self> {
        let invalid = |message: &str| io::Error::new(io::ErrorKind::InvalidInput, message);
        let uri: Uri = dev_url
            .parse()
            .map_err(|_| invalid("Invalid desktop development URL"))?;
        let scheme = uri
            .scheme_str()
            .ok_or_else(|| invalid("Desktop development URL needs a scheme"))?;
        if scheme != "http" && scheme != "https" {
            return Err(invalid("Desktop development URL must use http or https"));
        }
        let authority = uri
            .authority()
            .ok_or_else(|| invalid("Desktop development URL needs an authority"))?;
        if authority.as_str().contains('@') {
            return Err(invalid(
                "Desktop development URL must not contain credentials",
            ));
        }
        if !matches!(uri.host(), Some("127.0.0.1") | Some("localhost")) {
            return Err(invalid("Desktop development URL must be loopback"));
        }
        Ok(Self {
            origin: format!("{scheme}://{authority}"),
        })
    }
}

#[derive(Clone)]
struct DesktopPolicy {
    host: String,
    origin: String,
    dev_origin: Option<String>,
    csp: HeaderValue,
    context: ServerContext,
}

impl DesktopPolicy {
    fn is_dev_origin(&self, origin: &str) -> bool {
        self.dev_origin.as_deref() == Some(origin)
    }

    fn origin_allowed(&self, origin: &str) -> bool {
        origin == self.origin || self.is_dev_origin(origin)
    }
}

async fn desktop_boundary(
    State(policy): State<DesktopPolicy>,
    request: Request,
    next: Next,
) -> Response {
    let headers = request.headers();
    let host = headers
        .get(header::HOST)
        .and_then(|value| value.to_str().ok());
    let origin = headers
        .get(header::ORIGIN)
        .and_then(|value| value.to_str().ok());
    let websocket = headers.contains_key(header::UPGRADE);
    let mutation = !matches!(
        *request.method(),
        Method::GET | Method::HEAD | Method::OPTIONS
    );
    // Validate Host even when Origin is absent, preventing DNS rebinding. The
    // browser must send one of our exact origins on upgrades and state-changing
    // calls. The Vite development origin is only trusted when the desktop shell
    // explicitly started in development mode.
    let origin_allowed = origin.is_some_and(|origin| policy.origin_allowed(origin));
    let invalid_origin = (headers.contains_key(header::ORIGIN) && !origin_allowed)
        || ((websocket || mutation) && !origin_allowed);
    let site = headers
        .get("sec-fetch-site")
        .and_then(|value| value.to_str().ok());
    let cross_site = site == Some("cross-site");
    let same_site = site == Some("same-site");
    // The Vite frontend runs on another loopback port, so the browser labels
    // its API calls `same-site`; only the exact development origin may do so.
    let same_site_allowed = same_site && origin.is_some_and(|origin| policy.is_dev_origin(origin));
    let preflight = *request.method() == Method::OPTIONS
        && headers.contains_key("access-control-request-method");
    let dev_cors = origin
        .filter(|origin| policy.is_dev_origin(origin))
        .map(str::to_owned);
    let mut response = if host != Some(policy.host.as_str())
        || invalid_origin
        || cross_site
        || (same_site && !same_site_allowed)
    {
        StatusCode::FORBIDDEN.into_response()
    } else if preflight {
        if dev_cors.is_some() {
            let mut response = StatusCode::NO_CONTENT.into_response();
            let headers = response.headers_mut();
            headers.insert(
                header::ACCESS_CONTROL_ALLOW_METHODS,
                HeaderValue::from_static("GET, HEAD, OPTIONS, POST, PUT, PATCH, DELETE"),
            );
            headers.insert(
                header::ACCESS_CONTROL_ALLOW_HEADERS,
                HeaderValue::from_static("accept, content-type, x-csrf-token, x-request-id"),
            );
            headers.insert(
                header::ACCESS_CONTROL_MAX_AGE,
                HeaderValue::from_static("600"),
            );
            response
        } else {
            StatusCode::FORBIDDEN.into_response()
        }
    } else {
        let path = request.uri().path();
        let api = path == "/api/v1" || path.starts_with("/api/v1/");
        let bootstrap = (request.method() == Method::GET
            && matches!(path, "/api/v1/health" | "/api/v1/bootstrap"))
            || (request.method() == Method::POST && path == "/api/v1/auth/fragment");
        let session = headers
            .get(header::COOKIE)
            .and_then(|value| value.to_str().ok())
            .and_then(|value| {
                Cookie::split_parse(value)
                    .filter_map(Result::ok)
                    .find(|cookie| cookie.name() == SESSION_COOKIE_NAME)
                    .map(|cookie| cookie.value().to_owned())
            });
        let authenticated = session
            .as_deref()
            .is_some_and(|cookie| policy.context.sessions().validate_cookie(cookie));
        let csrf_valid = session
            .as_deref()
            .zip(
                headers
                    .get("x-csrf-token")
                    .and_then(|value| value.to_str().ok()),
            )
            .is_some_and(|(cookie, csrf)| policy.context.sessions().validate(cookie, csrf));
        if api && !bootstrap && !authenticated {
            api_error_response(ApiErrorCode::Unauthorized, request_id_from_headers(headers))
                .into_response()
        } else if api && !bootstrap && mutation && !csrf_valid {
            api_error_response(ApiErrorCode::Forbidden, request_id_from_headers(headers))
                .into_response()
        } else {
            // Only a request that already passed the same-origin and session
            // checks slides the session. Unauthenticated or rejected requests
            // never create or extend a session.
            let renewal_cookie = if authenticated {
                session.as_deref().and_then(|cookie| {
                    policy
                        .context
                        .sessions()
                        .renew(cookie)
                        .and_then(|_| session_cookie_header(cookie))
                })
            } else {
                None
            };
            let mut response = next.run(request).await;
            if let Some(cookie) = renewal_cookie {
                response.headers_mut().append(header::SET_COOKIE, cookie);
            }
            response
        }
    };
    let headers = response.headers_mut();
    if let Some(dev_origin) = dev_cors {
        if let Ok(value) = HeaderValue::from_str(&dev_origin) {
            headers.insert(header::ACCESS_CONTROL_ALLOW_ORIGIN, value);
        }
        headers.insert(
            header::ACCESS_CONTROL_ALLOW_CREDENTIALS,
            HeaderValue::from_static("true"),
        );
        headers.append(header::VARY, HeaderValue::from_static("Origin"));
    }
    headers.insert(header::CONTENT_SECURITY_POLICY, policy.csp);
    headers.insert(
        header::X_CONTENT_TYPE_OPTIONS,
        HeaderValue::from_static("nosniff"),
    );
    headers.insert(
        header::REFERRER_POLICY,
        HeaderValue::from_static("no-referrer"),
    );
    headers.insert(header::X_FRAME_OPTIONS, HeaderValue::from_static("DENY"));
    headers.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    response
}
