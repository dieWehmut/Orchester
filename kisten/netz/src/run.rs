//! HTTP boundary for local runs.
//!
//! The first route slice deliberately reports an explicit availability error
//! until a context has a runtime manager.  Keeping the handlers in place makes
//! the wire contract observable and gives later runtime work a stable seam.

use std::collections::VecDeque;
use std::sync::Arc;

use axum::{
    extract::{
        rejection::JsonRejection,
        ws::{Message, WebSocket, WebSocketUpgrade},
        Path, Query, State,
    },
    http::HeaderMap,
    response::{IntoResponse, Response},
    Json,
};
use futures::{FutureExt, StreamExt};
use orchester_anwendung::SelfAgentHost;
use orchester_laufzeit::harness::service::RunEventSink;
use orchester_protokoll::{RunId, StopReason, UiEventKind, UiEventEnvelope};
use serde::Deserialize;

use crate::{
    api_error::{api_error_response, request_id_from_headers, ApiErrorCode, ApiErrorResponse},
    health::no_store_headers,
    run_bridge::{drain_run_events, RegistryRunSink},
    run_contract::{
        ResyncReason, RunReplayRequestDto, RunReplayResponseDto, RunSnapshotDto, RunStateDto,
        RunStreamFrameDto, RunSummaryDto, StartRunRequest, StartRunResponse,
        RUN_IDEMPOTENCY_KEY_MAX_BYTES, RUN_REPLAY_DEFAULT_LIMIT,
    },
    run_registry::{RunCreation, RunHandle, RunLease, RunOutcome, RunRegistryError},
    ServerContext,
};

const MAX_REPLAY_PAGES: usize = 64;
const MAX_DRAIN_PER_POLL: usize = 512;

pub(crate) async fn start_run_handler(
    State(context): State<ServerContext>,
    headers: HeaderMap,
    request: Result<Json<StartRunRequest>, JsonRejection>,
) -> Result<(HeaderMap, Json<StartRunResponse>), ApiErrorResponse> {
    let request_id = request_id_from_headers(&headers);
    let Json(request) =
        request.map_err(|_| api_error_response(ApiErrorCode::BadRequest, request_id))?;
    request
        .validate()
        .map_err(|_| api_error_response(ApiErrorCode::ValidationFailed, request_id))?;
    let idempotency_key = parse_idempotency_key(&headers)
        .map_err(|_| api_error_response(ApiErrorCode::ValidationFailed, request_id))?;

    // Without paths there is no configuration to run: the same availability
    // answer this route gave before a runtime existed.
    let paths = context
        .paths()
        .cloned()
        .ok_or_else(|| api_error_response(ApiErrorCode::Unavailable, request_id))?;

    // Snapshot the selected model before publishing a run. After publication
    // there must be no await before the detached task owns execution, otherwise
    // dropping an HTTP request could leave a permanently unstarted keyed run.
    let selection = context.model_selection().read().await;
    let composer = crate::composer::storage(&context, |s| s.context())
        .await
        .map_err(|code| api_error_response(code, request_id))?;
    let history = context
        .session_history()
        .ok_or_else(|| api_error_response(ApiErrorCode::Unavailable, request_id))?;
    let prior_context = match request.conversation_id.as_deref() {
        Some(id) => history.conversation_context(id).map_err(|error| {
            let code = if matches!(error, orchester_anwendung::SessionHistoryError::NotFound) {
                ApiErrorCode::NotFound
            } else {
                ApiErrorCode::Unavailable
            };
            api_error_response(code, request_id)
        })?,
        None => Vec::new(),
    };
    let mut conversation_id = String::new();
    let creation = context
        .runs()
        .create_or_reuse_initialized(
            idempotency_key.as_deref(),
            request.fingerprint(),
            UiEventKind::UserMessage {
                text: request.prompt.clone(),
            },
            |run| {
                conversation_id = history
                    .begin_conversation_with_event(
                        &run.initial_event()?,
                        request.conversation_id.as_deref(),
                        prior_context.len(),
                    )
                    .map_err(|_| RunRegistryError::HistoryUnavailable)?;
                Ok(())
            },
        )
        .map_err(|error| run_error_response(error, request_id))?;
    let (run_id, run, reused, outcome) = match creation {
        RunCreation::Created(run) => (run.id().clone(), Some(run), false, None),
        RunCreation::Reused(run) => (run.id().clone(), Some(run), true, None),
        RunCreation::ReusedOutcome { run_id, outcome } => {
            let state = match outcome {
                RunOutcome::Finished(state) => Some(state),
                RunOutcome::InFlight => None,
            };
            (run_id, None, true, state)
        }
    };

    let events_url = run.as_ref().map(|_| run_events_url(&headers, &run_id));

    if reused {
        let conversation_id = history
            .conversation_for_run(&run_id)
            .map_err(|_| api_error_response(ApiErrorCode::Unavailable, request_id))?;
        return Ok((
            no_store_headers(),
            Json(StartRunResponse {
                run_id,
                events_url,
                conversation_id,
                state: outcome,
            }),
        ));
    }
    let run = run.expect("created submissions always own a run handle");

    let mut request = request;
    if request.resume.is_none() {
        request.prompt = composer.prompt(&request.prompt);
    }
    tokio::spawn(execute_run_with_history(
        paths,
        selection,
        run,
        request,
        prior_context,
    ));

    Ok((
        no_store_headers(),
        Json(StartRunResponse {
            run_id,
            events_url,
            conversation_id,
            state: None,
        }),
    ))
}

/// Execute a claimed run for either an HTTP submission or the local scheduler.
pub(crate) async fn execute_run(
    paths: orchester_anwendung::OrchesterPaths,
    selection: crate::model_selection::ModelSelection,
    run: RunHandle,
    request: StartRunRequest,
) {
    let history = orchester_anwendung::SessionHistory::for_paths(&paths);
    let prior_context = match request.conversation_id.as_deref() {
        Some(id) => match history.conversation_context(id) {
            Ok(records) => records,
            Err(_) => {
                complete_unfinished_run(&run, Some("history_unavailable")).await;
                return;
            }
        },
        None => Vec::new(),
    };
    let initial = match run.initial_event() {
        Ok(event) => event,
        Err(_) => {
            complete_unfinished_run(&run, Some("history_unavailable")).await;
            return;
        }
    };
    if history
        .begin_conversation_with_event(
            &initial,
            request.conversation_id.as_deref(),
            prior_context.len(),
        )
        .is_err()
    {
        complete_unfinished_run(&run, Some("history_unavailable")).await;
        return;
    }
    execute_run_with_history(paths, selection, run, request, prior_context).await;
}

async fn execute_run_with_history(
    paths: orchester_anwendung::OrchesterPaths,
    selection: crate::model_selection::ModelSelection,
    run: RunHandle,
    request: StartRunRequest,
    prior_context: Vec<orchester_laufzeit::harness::transcript::TranscriptRecord>,
) {
    let run_id = run.id().clone();
    let cancel = run.cancellation_token();
    let StartRunRequest { prompt, resume, .. } = request;
    let (sink, receiver) = RegistryRunSink::channel();
    let drain = drain_run_events(run.clone(), run_id.clone(), receiver);

    let run_task = async move {
        // One host per run: the host's run entry points take `&mut self`, and
        // sharing it would serialise runs the registry keeps independent.
        let mut host = SelfAgentHost::for_paths(&paths);
        // The model is the one the reader chose in the browser, applied to
        // this host exactly as the catalog route applies it to describe the
        // next run. A choice the configuration no longer supports stops the
        // run with an error event rather than quietly running on another
        // model.
        if selection.apply(&mut host).is_err() {
            return Some("model_unavailable");
        }
        let assigned_run_id = orchester_anwendung::SessionHistory::planned_runtime_run_id(&run_id);
        let sink: Arc<dyn RunEventSink> = Arc::new(sink);
        let result = match resume {
            Some(handle) => {
                host.resume_narrated(&handle, cancel, None, Some(sink))
                    .await
            }
            None => {
                host.submit_conversation_narrated(
                    prompt,
                    prior_context,
                    Some(assigned_run_id),
                    cancel,
                    None,
                    Some(sink),
                )
                .await
            }
        };
        // `sink` is dropped here, which closes the channel and lets the
        // drain task finish; `run_task` owns it so this is the only copy.
        result.err().map(|_| "runtime")
    };
    // Consume narration while execution is in progress, not after it has
    // finished. Once all retained events have drained, a startup failure or
    // a missing terminal event must not leave the browser waiting forever.
    let (failure_code, ()) = tokio::join!(run_task, drain);
    complete_unfinished_run(&run, failure_code).await;
}

async fn complete_unfinished_run(run: &RunHandle, failure_code: Option<&str>) {
    let Ok(summary) = run.summary().await else {
        return;
    };
    if summary.stopped {
        return;
    }
    let Ok(snapshot) = run.snapshot().await else {
        return;
    };
    if !snapshot
        .events
        .iter()
        .any(|event| matches!(event.kind, UiEventKind::Error { .. }))
    {
        // Configuration and runtime errors can contain paths, provider details
        // or credentials. The public fallback never formats the source error.
        let code = failure_code.unwrap_or("runtime");
        let message = if code == "model_unavailable" {
            "The selected model is unavailable."
        } else {
            "The run could not be completed."
        };
        let _ = run
            .append(UiEventKind::Error {
                code: code.to_owned(),
                message: message.to_owned(),
            })
            .await;
    }
    let _ = run
        .append(UiEventKind::RunStopped {
            reason: StopReason::Failed,
        })
        .await;
}

/// The absolute socket URL for a run, built from the request the client made so
/// it never has to reconstruct a URL from a port it guessed.
pub(crate) fn run_events_url(headers: &HeaderMap, run_id: &RunId) -> String {
    let host = headers
        .get(axum::http::header::HOST)
        .and_then(|value| value.to_str().ok())
        .map(str::trim)
        .filter(|host| !host.is_empty())
        .unwrap_or("127.0.0.1");
    format!("ws://{host}/api/v1/runs/{}/events", run_id.0)
}

fn parse_idempotency_key(headers: &HeaderMap) -> Result<Option<String>, ()> {
    let mut values = headers.get_all("idempotency-key").iter();
    let Some(value) = values.next() else {
        return Ok(None);
    };
    if values.next().is_some() {
        return Err(());
    }
    let value = value.to_str().map_err(|_| ())?;
    if value.is_empty()
        || value.len() > RUN_IDEMPOTENCY_KEY_MAX_BYTES
        || !value.bytes().all(|byte| byte.is_ascii_graphic())
    {
        return Err(());
    }
    Ok(Some(value.to_owned()))
}

pub(crate) async fn snapshot_run_handler(
    State(context): State<ServerContext>,
    headers: HeaderMap,
    Path(run_id): Path<String>,
) -> Result<(HeaderMap, Json<RunSnapshotDto>), ApiErrorResponse> {
    let request_id = request_id_from_headers(&headers);
    let run_id = RunId::from(run_id);
    let snapshot = match context.runs().lease(&run_id) {
        Ok(run) => run
            .snapshot()
            .await
            .map_err(|error| run_error_response(error, request_id))?,
        Err(RunRegistryError::NotFound) => match tombstone_state(&context, &run_id, request_id)? {
            Some(state) => tombstone_snapshot(&context, run_id, state),
            None => return Err(run_error_response(RunRegistryError::NotFound, request_id)),
        },
        Err(error) => return Err(run_error_response(error, request_id)),
    };
    Ok((no_store_headers(), Json(snapshot)))
}

pub(crate) async fn replay_run_handler(
    State(context): State<ServerContext>,
    headers: HeaderMap,
    Path(run_id): Path<String>,
    request: Result<Json<RunReplayRequestDto>, JsonRejection>,
) -> Result<(HeaderMap, Json<RunReplayResponseDto>), ApiErrorResponse> {
    let request_id = request_id_from_headers(&headers);
    let Json(request) =
        request.map_err(|_| api_error_response(ApiErrorCode::BadRequest, request_id))?;
    let limit = request
        .bounded_limit()
        .map_err(|_| api_error_response(ApiErrorCode::ValidationFailed, request_id))?;
    let run_id = RunId::from(run_id);
    let replay = match context.runs().lease(&run_id) {
        Ok(run) => run
            .replay(request.after_sequence, Some(limit))
            .await
            .map_err(|error| run_error_response(error, request_id))?,
        Err(RunRegistryError::NotFound) => match tombstone_state(&context, &run_id, request_id)? {
            Some(state) => {
                tombstone_replay(&context, run_id, state, request.after_sequence, limit)
            }
            None => return Err(run_error_response(RunRegistryError::NotFound, request_id)),
        },
        Err(error) => return Err(run_error_response(error, request_id)),
    };
    Ok((no_store_headers(), Json(replay)))
}

fn tombstone_state(
    context: &ServerContext,
    run_id: &RunId,
    request_id: Option<&str>,
) -> Result<Option<RunStateDto>, ApiErrorResponse> {
    context
        .runs()
        .tombstone_state(run_id)
        .map_err(|error| run_error_response(error, request_id))
}

fn tombstone_events(context: &ServerContext, run_id: &RunId) -> Vec<UiEventEnvelope> {
    context
        .session_history()
        .and_then(|history| history.conversation_run_events(run_id).ok())
        .unwrap_or_default()
}

fn tombstone_snapshot(
    context: &ServerContext,
    run_id: RunId,
    state: RunStateDto,
) -> RunSnapshotDto {
    let events = tombstone_events(context, &run_id);
    let oldest_sequence = events.first().map(|event| event.sequence).unwrap_or(0);
    let latest_sequence = events.last().map(|event| event.sequence).unwrap_or(0);
    let updated_at = events
        .last()
        .map(|event| event.occurred_at.clone())
        .unwrap_or_default();
    RunSnapshotDto {
        run_id,
        state,
        events,
        pending_approvals: Vec::new(),
        oldest_sequence,
        latest_sequence,
        next_sequence: latest_sequence.saturating_add(1),
        updated_at,
    }
}

fn tombstone_replay(
    context: &ServerContext,
    run_id: RunId,
    state: RunStateDto,
    after_sequence: u64,
    limit: u32,
) -> RunReplayResponseDto {
    let mut events = tombstone_events(context, &run_id)
        .into_iter()
        .filter(|event| event.sequence > after_sequence)
        .collect::<Vec<_>>();
    let has_more = events.len() > limit as usize;
    events.truncate(limit as usize);
    RunReplayResponseDto {
        run_id,
        first_sequence: events.first().map(|event| event.sequence),
        last_sequence: events.last().map(|event| event.sequence),
        events,
        has_more,
        state: Some(state),
    }
}

pub(crate) async fn cancel_run_handler(
    State(context): State<ServerContext>,
    headers: HeaderMap,
    Path(run_id): Path<String>,
) -> Result<(HeaderMap, Json<RunSummaryDto>), ApiErrorResponse> {
    let request_id = request_id_from_headers(&headers);
    let run = registered_run(&context, run_id, request_id)?;
    let summary = run
        .cancel()
        .await
        .map_err(|error| run_error_response(error, request_id))?;
    Ok((no_store_headers(), Json(summary)))
}

#[derive(Debug, Deserialize)]
pub(crate) struct RunEventQuery {
    #[serde(default)]
    after_sequence: Option<u64>,
}

/// Replay the retained window from the client cursor, then stream live frames.
///
/// Replay and subscription happen before any frame is written so a run cannot
/// slip an event between the replay response and the live subscription.
pub(crate) async fn run_events_socket_handler(
    State(context): State<ServerContext>,
    headers: HeaderMap,
    Path(run_id): Path<String>,
    Query(query): Query<RunEventQuery>,
    upgrade: WebSocketUpgrade,
) -> Response {
    let request_id = request_id_from_headers(&headers);
    let after_sequence = query.after_sequence.unwrap_or(0);
    let run = match registered_run(&context, run_id, request_id) {
        Ok(run) => run,
        Err(error) => return error.into_response(),
    };
    let receiver = run.subscribe();
    // Recheck before upgrading: if registration or subscription raced with
    // eviction, fail the handshake instead of closing a freshly upgraded socket.
    if let Err(error) = run.ensure_registered() {
        return run_error_response(error, request_id).into_response();
    }
    upgrade.on_upgrade(move |socket| stream_run_events(socket, run, receiver, after_sequence))
}

fn drain_receiver(
    receiver: &mut tokio::sync::broadcast::Receiver<RunStreamFrameDto>,
    pending: &mut VecDeque<UiEventEnvelope>,
    lagged: &mut bool,
) {
    for _ in 0..MAX_DRAIN_PER_POLL {
        match receiver.try_recv() {
            Ok(RunStreamFrameDto::Event { event }) => {
                if pending
                    .back()
                    .map_or(true, |last| event.sequence > last.sequence)
                {
                    pending.push_back(event);
                }
            }
            Ok(RunStreamFrameDto::ResyncRequired { .. }) => {}
            Err(tokio::sync::broadcast::error::TryRecvError::Lagged(_)) => {
                *lagged = true;
            }
            Err(tokio::sync::broadcast::error::TryRecvError::Empty)
            | Err(tokio::sync::broadcast::error::TryRecvError::Closed) => break,
        }
    }
}

fn discard_pending_through(pending: &mut VecDeque<UiEventEnvelope>, sequence: u64) {
    while pending
        .front()
        .map_or(false, |event| event.sequence <= sequence)
    {
        pending.pop_front();
    }
}

/// Poll the socket without blocking replay so client Close/Ping frames are
/// handled while pages are being written. Returns false when the socket ended.
async fn replay_socket_open(socket: &mut WebSocket) -> bool {
    for _ in 0..32 {
        let incoming = socket.next().now_or_never();
        match incoming {
            None => return true,
            Some(None) => return false,
            Some(Some(Err(_))) => return false,
            Some(Some(Ok(Message::Close(_)))) => return false,
            Some(Some(Ok(Message::Ping(payload)))) => {
                if socket.send(Message::Pong(payload)).await.is_err() {
                    return false;
                }
            }
            Some(Some(Ok(_))) => {}
        }
    }
    true
}

async fn send_resync_required(
    socket: &mut WebSocket,
    run_id: RunId,
    requested_after_sequence: u64,
    oldest_sequence: u64,
    latest_sequence: u64,
    reason: ResyncReason,
) -> bool {
    let frame = RunStreamFrameDto::ResyncRequired {
        run_id,
        requested_after_sequence,
        oldest_sequence,
        latest_sequence,
        reason,
    };
    send_run_frame(socket, frame).await.is_ok()
}

/// Deliver live frames that were drained ahead of replay. A gap that remains
/// after replay/bounded pagination requires a fresh snapshot instead of a
/// silently skipped sequence.
async fn flush_pending(
    socket: &mut WebSocket,
    run: &RunHandle,
    pending: &mut VecDeque<UiEventEnvelope>,
    latest_sequence: &mut u64,
) -> bool {
    while let Some(event) = pending.pop_front() {
        if event.sequence <= *latest_sequence {
            continue;
        }
        if event.sequence > latest_sequence.saturating_add(1) {
            let Ok(snapshot) = run.snapshot().await else {
                return false;
            };
            let _ = send_resync_required(
                socket,
                run.id().clone(),
                *latest_sequence,
                snapshot.oldest_sequence,
                snapshot.latest_sequence,
                ResyncReason::SequenceGap,
            )
            .await;
            return false;
        }
        *latest_sequence = event.sequence;
        if send_run_frame(socket, RunStreamFrameDto::Event { event })
            .await
            .is_err()
        {
            return false;
        }
    }
    true
}

async fn stream_run_events(
    mut socket: WebSocket,
    lease: RunLease,
    mut receiver: tokio::sync::broadcast::Receiver<RunStreamFrameDto>,
    after_sequence: u64,
) {
    let run = lease.run().clone();
    let _lease = lease;
    let mut latest_sequence = after_sequence;
    let mut pending = VecDeque::new();
    let mut receiver_lagged = false;
    let mut pages = 0_usize;
    // A reconnecting client can lag further than one replay page. Follow the
    // cursor page by page until the journal is caught up so intermediate
    // events and the terminal frame are never skipped. Live frames arriving
    // during replay are drained into `pending` so the broadcast buffer cannot
    // overflow, and pagination is bounded so a fast producer cannot spin here
    // forever.
    loop {
        drain_receiver(&mut receiver, &mut pending, &mut receiver_lagged);
        if !replay_socket_open(&mut socket).await {
            return;
        }
        let replay = match run
            .replay(latest_sequence, Some(RUN_REPLAY_DEFAULT_LIMIT))
            .await
        {
            Ok(replay) => replay,
            Err(RunRegistryError::RetentionExceeded {
                requested_after_sequence,
                oldest_sequence,
                latest_sequence,
            }) => {
                let _ = send_resync_required(
                    &mut socket,
                    run.id().clone(),
                    requested_after_sequence,
                    oldest_sequence,
                    latest_sequence,
                    ResyncReason::RetentionExceeded,
                )
                .await;
                return;
            }
            Err(_) => return,
        };
        let has_more = replay.has_more;
        let mut advanced = false;
        for event in replay.events {
            drain_receiver(&mut receiver, &mut pending, &mut receiver_lagged);
            if !replay_socket_open(&mut socket).await {
                return;
            }
            discard_pending_through(&mut pending, event.sequence);
            latest_sequence = event.sequence;
            advanced = true;
            if send_run_frame(&mut socket, RunStreamFrameDto::Event { event })
                .await
                .is_err()
            {
                return;
            }
        }
        discard_pending_through(&mut pending, latest_sequence);
        if !has_more {
            break;
        }
        if !advanced {
            return;
        }
        pages = pages.saturating_add(1);
        if pages >= MAX_REPLAY_PAGES {
            break;
        }
    }

    if !flush_pending(&mut socket, &run, &mut pending, &mut latest_sequence).await {
        return;
    }
    if receiver_lagged {
        let Ok(snapshot) = run.snapshot().await else {
            return;
        };
        if snapshot.latest_sequence > latest_sequence {
            let _ = send_resync_required(
                &mut socket,
                run.id().clone(),
                latest_sequence,
                snapshot.oldest_sequence,
                snapshot.latest_sequence,
                ResyncReason::RetentionExceeded,
            )
            .await;
            return;
        }
    }

    loop {
        tokio::select! {
            incoming = socket.recv() => match incoming {
                Some(Ok(Message::Close(_))) | None => break,
                Some(Ok(Message::Ping(payload))) => {
                    if socket.send(Message::Pong(payload)).await.is_err() {
                        break;
                    }
                }
                Some(Ok(_)) => {}
                Some(Err(_)) => break,
            },
            frame = receiver.recv() => match frame {
                Ok(RunStreamFrameDto::Event { event }) => {
                    if event.sequence <= latest_sequence {
                        continue;
                    }
                    if event.sequence > latest_sequence.saturating_add(1) {
                        if let Ok(snapshot) = run.snapshot().await {
                            let _ = send_resync_required(
                                &mut socket,
                                run.id().clone(),
                                latest_sequence,
                                snapshot.oldest_sequence,
                                snapshot.latest_sequence,
                                ResyncReason::SequenceGap,
                            )
                            .await;
                        }
                        break;
                    }
                    latest_sequence = event.sequence;
                    if send_run_frame(&mut socket, RunStreamFrameDto::Event { event })
                        .await
                        .is_err()
                    {
                        break;
                    }
                }
                Ok(frame @ RunStreamFrameDto::ResyncRequired { .. }) => {
                    if send_run_frame(&mut socket, frame).await.is_err() {
                        break;
                    }
                    break;
                }
                Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => {
                    let Ok(snapshot) = run.snapshot().await else {
                        break;
                    };
                    if snapshot.latest_sequence > latest_sequence {
                        let _ = send_resync_required(
                            &mut socket,
                            run.id().clone(),
                            latest_sequence,
                            snapshot.oldest_sequence,
                            snapshot.latest_sequence,
                            ResyncReason::RetentionExceeded,
                        )
                        .await;
                        break;
                    }
                    // The dropped frames were already delivered by replay; the
                    // client is caught up, so keep streaming instead of closing
                    // with a stale resync.
                }
                Err(tokio::sync::broadcast::error::RecvError::Closed) => break,
            },
        }
    }
}

async fn send_run_frame(socket: &mut WebSocket, frame: RunStreamFrameDto) -> Result<(), ()> {
    let text = serde_json::to_string(&frame).map_err(|_| ())?;
    socket
        .send(Message::Text(text.into()))
        .await
        .map_err(|_| ())
}

fn registered_run(
    context: &ServerContext,
    run_id: String,
    request_id: Option<&str>,
) -> Result<RunLease, ApiErrorResponse> {
    context
        .runs()
        .lease(&RunId::from(run_id))
        .map_err(|error| run_error_response(error, request_id))
}

fn run_error_response(error: RunRegistryError, request_id: Option<&str>) -> ApiErrorResponse {
    let code = match error {
        RunRegistryError::NotFound => ApiErrorCode::NotFound,
        RunRegistryError::RetentionExceeded { .. } => ApiErrorCode::ResyncRequired,
        RunRegistryError::InvalidLimit => ApiErrorCode::ValidationFailed,
        RunRegistryError::Terminal => ApiErrorCode::Conflict,
        RunRegistryError::IdempotencyConflict => ApiErrorCode::Conflict,
        RunRegistryError::IdempotencyCapacity => ApiErrorCode::Unavailable,
        RunRegistryError::HistoryUnavailable => ApiErrorCode::Unavailable,
        RunRegistryError::Entropy
        | RunRegistryError::InvalidEvent(_)
        | RunRegistryError::LockPoisoned => ApiErrorCode::Internal,
    };
    api_error_response(code, request_id)
}

#[cfg(test)]
mod tests {

    use std::net::SocketAddr;

    use axum::{
        body::{to_bytes, Body},
        http::{header, Request, StatusCode},
        response::Response,
    };
    use futures::StreamExt;
    use orchester_protokoll::UiEventKind;
    use serde_json::Value;
    use tokio::net::TcpListener;
    use tokio_tungstenite::{connect_async, tungstenite::Message as TungsteniteMessage};
    use tower::ServiceExt;

    use super::*;
    use crate::{app_router, ServerControl};

    #[tokio::test]
    async fn failed_journal_write_does_not_advance_sequence_or_make_a_stop_unretryable() {
        let nonce = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let base = std::env::temp_dir().join(format!("orchester-journal-rollback-{nonce}"));
        std::fs::create_dir_all(base.join("workspace")).unwrap();
        let paths =
            orchester_anwendung::OrchesterPaths::new(base.join("home"), base.join("workspace"));
        let context = ServerContext::new(Some(paths.clone()), ServerControl::new());
        let RunCreation::Created(run) = context
            .runs()
            .create_or_reuse(
                None,
                [0; 32],
                UiEventKind::UserMessage {
                    text: "saved question".into(),
                },
            )
            .unwrap()
        else {
            panic!("new run")
        };
        let history = context.session_history().unwrap();
        let id = history
            .begin_conversation_turn(run.id(), None, "saved question", None, 0)
            .unwrap();
        run.persist_initial_history().unwrap();
        let mut subscriber = run.subscribe();
        let before = run.snapshot().await.unwrap();
        let connection = rusqlite::Connection::open(
            paths
                .run_database()
                .with_file_name("conversation-history.db"),
        )
        .unwrap();
        connection.execute_batch("CREATE TRIGGER reject_history BEFORE INSERT ON conversation_ui_events BEGIN SELECT RAISE(ABORT, 'injected storage failure'); END;").unwrap();
        let RunCreation::Created(unpublished) = context
            .runs()
            .create_or_reuse(
                None,
                [1; 32],
                UiEventKind::UserMessage {
                    text: "must roll back together".into(),
                },
            )
            .unwrap()
        else {
            panic!("new run")
        };
        assert!(history
            .begin_conversation_with_event(&unpublished.initial_event().unwrap(), None, 0)
            .is_err());
        assert_eq!(
            history.page(None, 20).unwrap().items.len(),
            1,
            "a failed initial envelope must not leave a second conversation"
        );
        assert!(history.conversation_for_run(unpublished.id()).is_err());
        assert_eq!(
            run.append(UiEventKind::RunStopped {
                reason: StopReason::Failed
            })
            .await
            .unwrap_err(),
            RunRegistryError::HistoryUnavailable
        );
        assert_eq!(run.snapshot().await.unwrap(), before);
        assert!(!run.summary().await.unwrap().stopped);
        assert!(subscriber.try_recv().is_err());
        assert_eq!(
            history.detail(&id).unwrap().events.len(),
            1,
            "terminal metadata must roll back with the envelope"
        );
        connection
            .execute_batch("DROP TRIGGER reject_history;")
            .unwrap();
        let event = run
            .append(UiEventKind::RunStopped {
                reason: StopReason::Failed,
            })
            .await
            .unwrap();
        assert_eq!(event.sequence, 2);
        assert!(run.summary().await.unwrap().stopped);
        assert_eq!(history.detail(&id).unwrap().events.len(), 2);
        drop(connection);
        drop(run);
        drop(context);
        std::fs::remove_dir_all(base).unwrap();
    }

    #[tokio::test]
    async fn long_conversation_keeps_all_events_on_reload_and_server_restart() {
        let nonce = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let base = std::env::temp_dir().join(format!("orchester-durable-ui-{nonce}"));
        std::fs::create_dir_all(base.join("workspace")).unwrap();
        let paths =
            orchester_anwendung::OrchesterPaths::new(base.join("home"), base.join("workspace"));
        let context = ServerContext::new(Some(paths.clone()), ServerControl::new());
        let RunCreation::Created(run) = context
            .runs()
            .create_or_reuse(
                None,
                [0; 32],
                UiEventKind::UserMessage {
                    text: "keep the entire conversation".into(),
                },
            )
            .unwrap()
        else {
            panic!("new run")
        };
        let history = context.session_history().unwrap();
        let conversation_id = history
            .begin_conversation_turn(run.id(), None, "keep the entire conversation", None, 0)
            .unwrap();
        run.persist_initial_history().unwrap();
        for index in 0..300 {
            run.append(UiEventKind::Reasoning {
                text: format!("reasoning {index}"),
            })
            .await
            .unwrap();
        }
        let snapshot = run.snapshot().await.unwrap();
        assert_eq!(
            snapshot.events.len(),
            301,
            "reload snapshot must include events evicted from the socket ring"
        );
        assert_eq!(snapshot.oldest_sequence, 1);
        assert!(matches!(
            snapshot.events[0].kind,
            UiEventKind::UserMessage { .. }
        ));
        let response = app_router(context.clone())
            .oneshot(
                Request::get(format!("/api/v1/sessions/{conversation_id}"))
                    .header(header::HOST, "127.0.0.1:9090")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        let detail = json_body(response).await;
        assert_eq!(detail["active_run"]["run_id"], run.id().0);
        assert_eq!(detail["active_run"]["conversation_id"], conversation_id);
        assert!(detail["active_run"]["events_url"]
            .as_str()
            .unwrap()
            .starts_with("ws://127.0.0.1:9090/"));
        run.append(UiEventKind::Message {
            text: "The complete answer".into(),
        })
        .await
        .unwrap();
        run.append(UiEventKind::RunStopped {
            reason: StopReason::Succeeded,
        })
        .await
        .unwrap();
        let live_ids = run
            .snapshot()
            .await
            .unwrap()
            .events
            .into_iter()
            .map(|event| event.event_id)
            .collect::<Vec<_>>();
        drop(run);
        drop(context);
        let restarted = ServerContext::new(Some(paths), ServerControl::new());
        let detail = restarted
            .session_history()
            .unwrap()
            .detail(&conversation_id)
            .unwrap();
        assert_eq!(detail.events.len(), 303);
        assert_eq!(
            detail
                .events
                .iter()
                .map(|event| event.event_id.clone())
                .collect::<Vec<_>>(),
            live_ids
        );
        let response = app_router(restarted)
            .oneshot(
                Request::get(format!("/api/v1/sessions/{conversation_id}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert!(json_body(response).await.get("active_run").is_none());
        std::fs::remove_dir_all(base).unwrap();
    }

    #[tokio::test]
    async fn failed_http_submission_is_saved_and_can_continue_after_server_restart() {
        let nonce = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let base = std::env::temp_dir().join(format!("orchester-failed-ui-{nonce}"));
        std::fs::create_dir_all(base.join("workspace")).unwrap();
        let paths =
            orchester_anwendung::OrchesterPaths::new(base.join("home"), base.join("workspace"));
        let context = ServerContext::new(Some(paths.clone()), ServerControl::new());
        let (_, Json(started)) = start_run_handler(
            State(context.clone()),
            HeaderMap::new(),
            Ok(Json(StartRunRequest {
                prompt: "keep my failed request".into(),
                resume: None,
                conversation_id: None,
            })),
        )
        .await
        .unwrap();
        let run = context.runs().get(&started.run_id).unwrap();
        tokio::time::timeout(std::time::Duration::from_secs(5), async {
            while !run.summary().await.unwrap().stopped {
                tokio::task::yield_now().await;
            }
        })
        .await
        .unwrap();
        let restarted = ServerContext::new(Some(paths), ServerControl::new());
        let detail = restarted
            .session_history()
            .unwrap()
            .detail(&started.conversation_id)
            .unwrap();
        assert_eq!(detail.prompt, "keep my failed request");
        assert!(detail
            .events
            .iter()
            .any(|event| matches!(event.kind, UiEventKind::Error { .. })));
        assert!(detail.events.iter().any(|event| matches!(
            event.kind,
            UiEventKind::RunStopped {
                reason: StopReason::Failed
            }
        )));
        assert_eq!(
            restarted
                .session_history()
                .unwrap()
                .conversation_context(&started.conversation_id)
                .unwrap(),
            vec![
                orchester_laufzeit::harness::transcript::TranscriptRecord::user(
                    "keep my failed request"
                )
            ]
        );
        drop(run);
        drop(context);
        drop(restarted);
        std::fs::remove_dir_all(base).unwrap();
    }

    #[tokio::test]
    async fn dropping_a_request_waiting_for_model_selection_does_not_reserve_its_key() {
        let base = std::env::temp_dir().join("orchester-unpublished-run-test");
        let context = ServerContext::new(
            Some(orchester_anwendung::OrchesterPaths::new(
                base.join("home"),
                &base,
            )),
            ServerControl::new(),
        );
        let guard = context.model_selection().edit().await;
        let mut headers = HeaderMap::new();
        headers.insert(
            "idempotency-key",
            "aborted-before-publication".parse().unwrap(),
        );
        {
            let pending = start_run_handler(
                State(context.clone()),
                headers.clone(),
                Ok(Json(StartRunRequest {
                    prompt: "first".into(),
                    resume: None,
                    conversation_id: None,
                })),
            );
            tokio::pin!(pending);
            assert!(
                tokio::time::timeout(std::time::Duration::from_millis(20), pending)
                    .await
                    .is_err()
            );
        }
        drop(guard);
        // A changed request is accepted under the same key: the dropped first
        // HTTP future never exposed a run or took ownership of the submission.
        let (_, Json(response)) = start_run_handler(
            State(context),
            headers,
            Ok(Json(StartRunRequest {
                prompt: "second".into(),
                resume: None,
                conversation_id: None,
            })),
        )
        .await
        .expect("new request after the original future was dropped");
        assert!(!response.run_id.0.is_empty());
    }

    #[tokio::test]
    async fn unfinished_failure_keeps_one_error_and_broadcasts_one_terminal_frame() {
        let registry = crate::run_registry::RunRegistry::new(8);
        let run = registry.create().unwrap();
        run.append(UiEventKind::UserMessage {
            text: "asked".into(),
        })
        .await
        .unwrap();
        run.append(UiEventKind::Error {
            code: "runtime".into(),
            message: "failed".into(),
        })
        .await
        .unwrap();
        let mut frames = run.subscribe();
        complete_unfinished_run(&run, Some("runtime")).await;
        complete_unfinished_run(&run, Some("runtime")).await;
        let snapshot = run.snapshot().await.unwrap();
        assert_eq!(snapshot.state, crate::run_contract::RunStateDto::Failed);
        assert_eq!(snapshot.events.len(), 3);
        assert!(run.summary().await.unwrap().stopped);
        assert!(matches!(
            frames.try_recv(),
            Ok(RunStreamFrameDto::Event {
                event: orchester_protokoll::UiEventEnvelope {
                    kind: UiEventKind::RunStopped {
                        reason: StopReason::Failed
                    },
                    ..
                }
            })
        ));
        assert!(frames.try_recv().is_err());
    }

    #[tokio::test]
    async fn the_failure_fallback_preserves_a_cancelled_run() {
        let registry = crate::run_registry::RunRegistry::new(8);
        let run = registry.create().unwrap();
        run.cancel().await.unwrap();
        let before = run.snapshot().await.unwrap();
        complete_unfinished_run(&run, Some("model_unavailable")).await;
        assert_eq!(run.snapshot().await.unwrap(), before);
    }

    #[tokio::test]
    async fn snapshot_returns_the_registered_run_state() {
        let context = ServerContext::new(None, ServerControl::new());
        let run = context.runs().create().expect("create run");
        run.append(UiEventKind::RunStarted {
            title: Some("Inspect workspace".into()),
        })
        .await
        .expect("append run start");

        let response = app_router(context)
            .oneshot(
                Request::get(format!("/api/v1/runs/{}", run.id().0))
                    .body(Body::empty())
                    .expect("snapshot request"),
            )
            .await
            .expect("snapshot response");

        assert_eq!(response.status(), StatusCode::OK);
        assert_eq!(
            response.headers().get(header::CACHE_CONTROL),
            Some(&header::HeaderValue::from_static("no-store"))
        );
        let snapshot = json_body(response).await;
        assert_eq!(snapshot["run_id"], run.id().0);
        assert_eq!(snapshot["state"], "running");
        assert_eq!(snapshot["oldest_sequence"], 1);
        assert_eq!(snapshot["latest_sequence"], 1);
        assert_eq!(snapshot["next_sequence"], 2);
        assert_eq!(snapshot["events"][0]["kind"]["type"], "run_started");
    }

    #[tokio::test]
    async fn replay_returns_a_bounded_page_after_the_requested_sequence() {
        let context = ServerContext::new(None, ServerControl::new());
        let run = context.runs().create().expect("create run");
        for text in ["one", "two", "three"] {
            run.append(UiEventKind::Message { text: text.into() })
                .await
                .expect("append message");
        }

        let response = app_router(context)
            .oneshot(
                Request::post(format!("/api/v1/runs/{}/replay", run.id().0))
                    .header(header::CONTENT_TYPE, "application/json")
                    .body(Body::from(r#"{"after_sequence":1,"limit":1}"#))
                    .expect("replay request"),
            )
            .await
            .expect("replay response");

        assert_eq!(response.status(), StatusCode::OK);
        assert_eq!(
            response.headers().get(header::CACHE_CONTROL),
            Some(&header::HeaderValue::from_static("no-store"))
        );
        let replay = json_body(response).await;
        assert_eq!(replay["run_id"], run.id().0);
        assert_eq!(replay["first_sequence"], 2);
        assert_eq!(replay["last_sequence"], 2);
        assert_eq!(replay["events"][0]["kind"]["text"], "two");
        assert_eq!(replay["has_more"], true);
    }

    #[tokio::test]
    async fn replay_requires_resync_when_the_requested_sequence_was_evicted() {
        let context = ServerContext::new(None, ServerControl::new());
        let run = context.runs().create().expect("create run");
        for index in 0..257 {
            run.append(UiEventKind::Message {
                text: format!("event {index}"),
            })
            .await
            .expect("append retained event");
        }

        let response = app_router(context)
            .oneshot(
                Request::post(format!("/api/v1/runs/{}/replay", run.id().0))
                    .header(header::CONTENT_TYPE, "application/json")
                    .body(Body::from(r#"{"after_sequence":0}"#))
                    .expect("replay request"),
            )
            .await
            .expect("replay response");

        assert_eq!(response.status(), StatusCode::CONFLICT);
        let error = json_body(response).await;
        assert_eq!(error["code"], "resync_required");
    }

    #[tokio::test]
    async fn cancel_is_idempotent_and_emits_one_terminal_event() {
        let context = ServerContext::new(None, ServerControl::new());
        let run = context.runs().create().expect("create run");
        run.append(UiEventKind::RunStarted { title: None })
            .await
            .expect("append run start");
        let path = format!("/api/v1/runs/{}/cancel", run.id().0);

        for _ in 0..2 {
            let response = app_router(context.clone())
                .oneshot(
                    Request::post(&path)
                        .body(Body::empty())
                        .expect("cancel request"),
                )
                .await
                .expect("cancel response");

            assert_eq!(response.status(), StatusCode::OK);
            assert_eq!(
                response.headers().get(header::CACHE_CONTROL),
                Some(&header::HeaderValue::from_static("no-store"))
            );
            let summary = json_body(response).await;
            assert_eq!(summary["run_id"], run.id().0);
            assert_eq!(summary["stopped"], true);
        }

        let snapshot = run.snapshot().await.expect("cancelled snapshot");
        assert_eq!(snapshot.state, crate::run_contract::RunStateDto::Cancelled);
        assert_eq!(snapshot.events.len(), 2);
        assert!(run.cancellation_token().is_cancelled());
    }

    #[tokio::test]
    async fn event_socket_replays_from_the_cursor_then_streams_live_events() {
        let context = ServerContext::new(None, ServerControl::new());
        let run = context.runs().create().expect("create run");
        run.append(UiEventKind::Message { text: "one".into() })
            .await
            .expect("append first event");
        run.append(UiEventKind::Message { text: "two".into() })
            .await
            .expect("append second event");
        let address = serve(context.clone()).await;

        let (mut socket, _) = connect_async(format!(
            "ws://{address}/api/v1/runs/{}/events?after_sequence=1",
            run.id().0
        ))
        .await
        .expect("connect run socket");
        let replayed = read_socket_json(&mut socket).await;
        assert_eq!(replayed["type"], "event");
        assert_eq!(replayed["event"]["sequence"], 2);
        assert_eq!(replayed["event"]["kind"]["text"], "two");

        run.append(UiEventKind::Message {
            text: "three".into(),
        })
        .await
        .expect("append live event");
        let live = read_socket_json(&mut socket).await;
        assert_eq!(live["type"], "event");
        assert_eq!(live["event"]["sequence"], 3);
        assert_eq!(live["event"]["kind"]["text"], "three");

        let _ = socket.close(None).await;
    }

    #[tokio::test]
    async fn event_socket_requests_resync_for_an_evicted_cursor() {
        let context = ServerContext::new(None, ServerControl::new());
        let run = context.runs().create().expect("create run");
        for index in 0..257 {
            run.append(UiEventKind::Message {
                text: format!("event {index}"),
            })
            .await
            .expect("append retained event");
        }
        let address = serve(context.clone()).await;

        let (mut socket, _) = connect_async(format!(
            "ws://{address}/api/v1/runs/{}/events?after_sequence=0",
            run.id().0
        ))
        .await
        .expect("connect run socket");
        let frame = read_socket_json(&mut socket).await;
        assert_eq!(frame["type"], "resync_required");
        assert_eq!(frame["run_id"], run.id().0);
        assert_eq!(frame["requested_after_sequence"], 0);
        assert_eq!(frame["oldest_sequence"], 2);
        assert_eq!(frame["latest_sequence"], 257);
        assert_eq!(frame["reason"], "retention_exceeded");

        let _ = socket.close(None).await;
    }

    #[tokio::test]
    async fn event_socket_paginates_replay_beyond_one_page_through_the_terminal_frame() {
        let context = ServerContext::new(None, ServerControl::new());
        let run = context.runs().create().expect("create run");
        let total = 230_u64;
        for sequence in 1..=total {
            let kind = if sequence == total {
                UiEventKind::RunStopped {
                    reason: StopReason::Succeeded,
                }
            } else {
                UiEventKind::Message {
                    text: format!("event {sequence}"),
                }
            };
            run.append(kind).await.expect("append event");
        }
        let address = serve(context.clone()).await;
        let cursor = 5_u64;
        let (mut socket, _) = connect_async(format!(
            "ws://{address}/api/v1/runs/{}/events?after_sequence={cursor}",
            run.id().0
        ))
        .await
        .expect("connect run socket");
        let mut sequences = Vec::new();
        for expected in (cursor + 1)..=total {
            let frame = tokio::time::timeout(
                std::time::Duration::from_secs(2),
                read_socket_json(&mut socket),
            )
            .await
            .unwrap_or_else(|_| panic!("missing replay frame {expected}"));
            assert_eq!(frame["type"], "event");
            assert_eq!(frame["event"]["sequence"], expected);
            if expected == total {
                assert_eq!(frame["event"]["kind"]["type"], "run_stopped");
                assert_eq!(frame["event"]["kind"]["reason"], "succeeded");
            }
            sequences.push(frame["event"]["sequence"].as_u64().unwrap());
        }
        assert_eq!(
            sequences,
            ((cursor + 1)..=total).collect::<Vec<_>>(),
            "every event after the cursor arrives once and in order"
        );
        let _ = socket.close(None).await;
    }

    #[tokio::test]
    async fn evicted_runs_report_not_found_over_http_replay_and_socket() {
        let context = ServerContext::new(None, ServerControl::new());
        let active = context.runs().create().expect("create active run");
        active
            .append(UiEventKind::Message {
                text: "still running".into(),
            })
            .await
            .expect("append active event");
        let mut oldest = None;
        for index in 0..70 {
            let run = context.runs().create().expect("create terminal run");
            run.append(UiEventKind::RunStopped {
                reason: StopReason::Succeeded,
            })
            .await
            .expect("append terminal event");
            if index == 0 {
                oldest = Some(run.id().0.clone());
            }
        }
        let evicted = oldest.expect("first terminal run");
        let snapshot = app_router(context.clone())
            .oneshot(
                Request::get(format!("/api/v1/runs/{evicted}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(snapshot.status(), StatusCode::NOT_FOUND);
        assert_eq!(json_body(snapshot).await["code"], "not_found");
        let replay = app_router(context.clone())
            .oneshot(
                Request::post(format!("/api/v1/runs/{evicted}/replay"))
                    .header(header::CONTENT_TYPE, "application/json")
                    .body(Body::from(r#"{"after_sequence":0}"#))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(replay.status(), StatusCode::NOT_FOUND);
        assert_eq!(json_body(replay).await["code"], "not_found");
        let active_snapshot = app_router(context.clone())
            .oneshot(
                Request::get(format!("/api/v1/runs/{}", active.id().0))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(active_snapshot.status(), StatusCode::OK);
        let address = serve(context).await;
        let error = connect_async(format!("ws://{address}/api/v1/runs/{evicted}/events"))
            .await
            .expect_err("evicted runs must not upgrade");
        assert!(
            error.to_string().contains("404") || format!("{error:?}").contains("404"),
            "{error:?}"
        );
    }

    #[tokio::test]
    async fn event_socket_leases_pin_terminal_runs_until_the_socket_closes() {
        let context = ServerContext::new(None, ServerControl::new());
        let run = context.runs().create().expect("create pinned run");
        let total = 230_u64;
        for sequence in 1..=total {
            let kind = if sequence == total {
                UiEventKind::RunStopped {
                    reason: StopReason::Succeeded,
                }
            } else {
                UiEventKind::Message {
                    text: format!("event {sequence}"),
                }
            };
            run.append(kind).await.expect("append event");
        }
        let address = serve(context.clone()).await;
        let (mut socket, _) = connect_async(format!(
            "ws://{address}/api/v1/runs/{}/events?after_sequence=0",
            run.id().0
        ))
        .await
        .expect("connect pinned socket");
        // Push the registry far past its terminal-run bound while the replay
        // socket is open. The leased target must not be evicted mid-replay.
        for _ in 0..70 {
            let other = context.runs().create().expect("terminal run");
            other
                .append(UiEventKind::RunStopped {
                    reason: StopReason::Succeeded,
                })
                .await
                .expect("terminal append");
        }
        assert!(
            context.runs().get(run.id()).is_ok(),
            "a leased run must survive terminal eviction"
        );
        for expected in 1..=total {
            let frame = tokio::time::timeout(
                std::time::Duration::from_secs(2),
                read_socket_json(&mut socket),
            )
            .await
            .unwrap_or_else(|_| panic!("missing replayed frame {expected}"));
            assert_eq!(frame["type"], "event");
            assert_eq!(frame["event"]["sequence"], expected);
        }
        let _ = socket.close(None).await;
        tokio::time::timeout(std::time::Duration::from_secs(2), async {
            loop {
                if matches!(
                    context.runs().get(run.id()),
                    Err(RunRegistryError::NotFound)
                ) {
                    break;
                }
                tokio::time::sleep(std::time::Duration::from_millis(10)).await;
            }
        })
        .await
        .expect("closing the socket releases the lease and permits eviction");
    }

    #[tokio::test]
    async fn pre_subscribed_lagged_receiver_caught_up_does_not_send_stale_resync() {
        let registry = crate::run_registry::RunRegistry::new(512);
        let run = registry.create().expect("create run");
        for sequence in 1..=231_u64 {
            run.append(UiEventKind::Message {
                text: format!("event {sequence}"),
            })
            .await
            .expect("initial event");
        }
        // Subscribe before a burst larger than the broadcast buffer, then let
        // replay catch the cursor up to every retained event.
        let receiver = run.subscribe();
        for sequence in 232..=744_u64 {
            run.append(UiEventKind::Message {
                text: format!("event {sequence}"),
            })
            .await
            .expect("burst event");
        }
        let address = serve_stream(run.clone(), receiver, 232).await;
        let (mut socket, _) = connect_async(format!("ws://{address}/events"))
            .await
            .expect("connect replay socket");
        for expected in 233..=744_u64 {
            let frame = tokio::time::timeout(
                std::time::Duration::from_secs(2),
                read_socket_json(&mut socket),
            )
            .await
            .unwrap_or_else(|_| panic!("missing replay frame {expected}"));
            assert_eq!(frame["type"], "event");
            assert_eq!(frame["event"]["sequence"], expected);
        }
        run.append(UiEventKind::Message {
            text: "live after lag".into(),
        })
        .await
        .expect("live event");
        let live = tokio::time::timeout(
            std::time::Duration::from_secs(2),
            read_socket_json(&mut socket),
        )
        .await
        .expect("live frame after caught-up lag");
        assert_eq!(live["type"], "event");
        assert_eq!(live["event"]["sequence"], 745);
        let _ = socket.close(None).await;
    }

    #[tokio::test]
    async fn multi_page_replay_streams_an_ordered_fast_producer() {
        let registry = crate::run_registry::RunRegistry::new(2048);
        let run = registry.create().expect("create run");
        for sequence in 1..=230_u64 {
            run.append(UiEventKind::Message {
                text: format!("event {sequence}"),
            })
            .await
            .expect("initial event");
        }
        let receiver = run.subscribe();
        let address = serve_stream(run.clone(), receiver, 0).await;
        let (mut socket, _) = connect_async(format!("ws://{address}/events"))
            .await
            .expect("connect replay socket");
        let producer_run = run.clone();
        let producer = tokio::spawn(async move {
            for sequence in 231..=900_u64 {
                producer_run
                    .append(UiEventKind::Message {
                        text: format!("event {sequence}"),
                    })
                    .await
                    .expect("fast event");
                if sequence % 7 == 0 {
                    tokio::task::yield_now().await;
                }
            }
            producer_run
                .append(UiEventKind::RunStopped {
                    reason: StopReason::Succeeded,
                })
                .await
                .expect("terminal event");
        });
        let mut expected = 1_u64;
        loop {
            let frame = tokio::time::timeout(
                std::time::Duration::from_secs(5),
                read_socket_json(&mut socket),
            )
            .await
            .unwrap_or_else(|_| panic!("missing frame {expected}"));
            assert_eq!(frame["type"], "event");
            assert_eq!(frame["event"]["sequence"], expected);
            expected += 1;
            if frame["event"]["kind"]["type"] == "run_stopped" {
                break;
            }
        }
        assert_eq!(expected, 902);
        producer.await.expect("producer task");
        let _ = socket.close(None).await;
    }

    #[tokio::test]
    async fn evicted_keyed_run_retry_returns_prior_response_without_new_run() {
        let nonce = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let base = std::env::temp_dir().join(format!("orchester-idempotency-tombstone-{nonce}"));
        std::fs::create_dir_all(base.join("workspace")).unwrap();
        let paths =
            orchester_anwendung::OrchesterPaths::new(base.join("home"), base.join("workspace"));
        let context = ServerContext::new(Some(paths), ServerControl::new());
        let headers = {
            let mut headers = HeaderMap::new();
            headers.insert("idempotency-key", "evicted-key".parse().unwrap());
            headers
        };
        let payload = StartRunRequest {
            prompt: "remember this submission".into(),
            resume: None,
            conversation_id: None,
        };
        let (_, Json(first)) = start_run_handler(
            State(context.clone()),
            headers.clone(),
            Ok(Json(payload.clone())),
        )
        .await
        .expect("first accepted");
        let run = context.runs().get(&first.run_id).expect("created run");
        tokio::time::timeout(std::time::Duration::from_secs(5), async {
            while !run.summary().await.unwrap().stopped {
                tokio::task::yield_now().await;
            }
        })
        .await
        .expect("first run terminates");
        let terminal_state = run.snapshot().await.expect("terminal snapshot").state;
        for _ in 0..70 {
            let other = context.runs().create().expect("terminal run");
            other
                .append(UiEventKind::RunStopped {
                    reason: StopReason::Succeeded,
                })
                .await
                .expect("terminal append");
        }
        assert!(matches!(
            context.runs().get(&first.run_id),
            Err(RunRegistryError::NotFound)
        ));
        let runs_before = context.runs().all().unwrap().len();
        let (_, Json(retried)) =
            start_run_handler(State(context.clone()), headers.clone(), Ok(Json(payload.clone())))
                .await
                .expect("tombstoned retry returns the prior outcome");
        assert_eq!(retried.run_id, first.run_id);
        assert_eq!(retried.conversation_id, first.conversation_id);
        assert_eq!(retried.state, Some(terminal_state));
        assert!(
            retried.events_url.is_none(),
            "a tombstoned retry must not advertise a dead event socket"
        );
        assert_eq!(
            context.runs().all().unwrap().len(),
            runs_before,
            "retrying an evicted keyed run must not create another run"
        );
        let snapshot = app_router(context.clone())
            .oneshot(
                Request::get(format!("/api/v1/runs/{}", first.run_id.0))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(snapshot.status(), StatusCode::OK);
        let snapshot = json_body(snapshot).await;
        assert_eq!(snapshot["run_id"], first.run_id.0);
        assert_eq!(
            snapshot["state"],
            serde_json::to_value(terminal_state).unwrap()
        );
        assert_eq!(
            snapshot["events"]
                .as_array()
                .unwrap()
                .last()
                .unwrap()["kind"]["type"],
            "run_stopped"
        );
        let replay = app_router(context.clone())
            .oneshot(
                Request::post(format!("/api/v1/runs/{}/replay", first.run_id.0))
                    .header(header::CONTENT_TYPE, "application/json")
                    .body(Body::from(r#"{"after_sequence":0}"#))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(replay.status(), StatusCode::OK);
        let replay = json_body(replay).await;
        assert_eq!(replay["run_id"], first.run_id.0);
        assert_eq!(
            replay["state"],
            serde_json::to_value(terminal_state).unwrap()
        );
        assert_eq!(
            replay["events"]
                .as_array()
                .unwrap()
                .last()
                .unwrap()["kind"]["type"],
            "run_stopped"
        );
        let conflict = start_run_handler(
            State(context.clone()),
            headers,
            Ok(Json(StartRunRequest {
                prompt: "different request".into(),
                resume: None,
                conversation_id: None,
            })),
        )
        .await
        .expect_err("changed fingerprint conflicts");
        assert_eq!(conflict.status, StatusCode::CONFLICT);
        assert_eq!(conflict.body.code, "conflict");
        drop(run);
        drop(context);
        let _ = std::fs::remove_dir_all(base);
    }

    #[tokio::test]
    async fn event_socket_reports_an_unknown_run_as_not_found() {
        let context = ServerContext::new(None, ServerControl::new());
        let address = serve(context.clone()).await;

        let error = connect_async(format!("ws://{address}/api/v1/runs/run-missing/events"))
            .await
            .expect_err("unknown runs must not upgrade");
        assert!(
            error.to_string().contains("404") || format!("{error:?}").contains("404"),
            "{error:?}"
        );
    }

    async fn serve(context: ServerContext) -> SocketAddr {
        let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind socket");
        let address = listener.local_addr().expect("socket address");
        tokio::spawn(async move {
            let _ = axum::serve(listener, app_router(context)).await;
        });
        address
    }

    async fn serve_stream(
        run: RunHandle,
        receiver: tokio::sync::broadcast::Receiver<RunStreamFrameDto>,
        after_sequence: u64,
    ) -> SocketAddr {
        let receiver = Arc::new(tokio::sync::Mutex::new(Some(receiver)));
        let app = axum::Router::new().route(
            "/events",
            axum::routing::get(
                move |upgrade: WebSocketUpgrade| {
                    let run = run.clone();
                    let receiver = receiver.clone();
                    async move {
                        let lease = run.lease().expect("lease replay run");
                        let receiver = receiver
                            .lock()
                            .await
                            .take()
                            .expect("single replay receiver");
                        upgrade.on_upgrade(move |socket| async move {
                            stream_run_events(socket, lease, receiver, after_sequence).await
                        })
                    }
                },
            ),
        );
        let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind socket");
        let address = listener.local_addr().expect("socket address");
        tokio::spawn(async move {
            let _ = axum::serve(listener, app).await;
        });
        address
    }

    async fn read_socket_json<S>(stream: &mut tokio_tungstenite::WebSocketStream<S>) -> Value
    where
        S: tokio::io::AsyncRead + tokio::io::AsyncWrite + Unpin,
    {
        match stream
            .next()
            .await
            .expect("socket frame")
            .expect("socket message")
        {
            TungsteniteMessage::Text(text) => serde_json::from_str(&text).expect("socket JSON"),
            other => panic!("expected text frame, got {other:?}"),
        }
    }

    async fn json_body(response: Response) -> Value {
        let body = to_bytes(response.into_body(), usize::MAX)
            .await
            .expect("response body");
        serde_json::from_slice::<Value>(&body).expect("response JSON")
    }
}
