use std::{
    collections::{HashMap, HashSet, VecDeque},
    sync::{
        atomic::{AtomicBool, AtomicU64, AtomicU8, AtomicUsize, Ordering},
        Arc, Mutex as StdMutex, Weak,
    },
    time::{Duration, Instant},
};

use getrandom::fill as fill_random;
use orchester_protokoll::{
    EventId, RunId, StopReason, UiApprovalRequest, UiEventEnvelope, UiEventKind, Usage,
    UI_SCHEMA_VERSION,
};
use thiserror::Error;
use time::{format_description::well_known::Rfc3339, OffsetDateTime};
use tokio::sync::{broadcast, Mutex};
use tokio_util::sync::CancellationToken;

use crate::run_contract::{
    state_from_stop_reason, RunReplayResponseDto, RunSnapshotDto, RunStateDto, RunStreamFrameDto,
    RunSummaryDto, RUN_REPLAY_DEFAULT_LIMIT, RUN_REPLAY_MAX_LIMIT,
};

const DEFAULT_RETENTION: usize = 256;
const DEFAULT_MAX_TERMINAL_RUNS: usize = 64;
const DEFAULT_IDEMPOTENCY_TTL: Duration = Duration::from_secs(60 * 60);
const DEFAULT_MAX_IDEMPOTENCY_KEYS: usize = 1_024;

#[derive(Clone, Copy)]
struct RegistryLimits {
    max_terminal_runs: usize,
    idempotency_ttl: Duration,
    max_idempotency_keys: usize,
}

impl Default for RegistryLimits {
    fn default() -> Self {
        Self {
            max_terminal_runs: DEFAULT_MAX_TERMINAL_RUNS,
            idempotency_ttl: DEFAULT_IDEMPOTENCY_TTL,
            max_idempotency_keys: DEFAULT_MAX_IDEMPOTENCY_KEYS,
        }
    }
}

#[derive(Clone)]
pub(crate) struct RunRegistry {
    inner: Arc<RegistryInner>,
}

impl Default for RunRegistry {
    fn default() -> Self {
        Self::new(DEFAULT_RETENTION)
    }
}

struct RegistryInner {
    history: Option<Arc<orchester_anwendung::SessionHistory>>,
    retention: usize,
    limits: RegistryLimits,
    terminal_clock: Arc<AtomicU64>,
    state: StdMutex<RegistryState>,
}

struct RegistryState {
    runs: HashMap<RunId, Arc<RunEntry>>,
    idempotency: HashMap<String, IdempotencyEntry>,
}

struct IdempotencyEntry {
    fingerprint: [u8; 32],
    run_id: RunId,
    outcome: RunOutcome,
    created_at: Instant,
}

/// Compact outcome remembered by an idempotency tombstone after a run body has
/// been evicted. It deliberately contains no journal or event data.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum RunOutcome {
    InFlight,
    Finished(RunStateDto),
}

struct RunEntry {
    registry: Weak<RegistryInner>,
    history: Option<Arc<orchester_anwendung::SessionHistory>>,
    id: RunId,
    retention: usize,
    state: Mutex<RunMutable>,
    frames: broadcast::Sender<RunStreamFrameDto>,
    cancellation: CancellationToken,
    evicted: AtomicBool,
    terminal_order: AtomicU64,
    terminal_state: AtomicU8,
    lease_count: AtomicUsize,
    terminal_clock: Arc<AtomicU64>,
}

#[derive(Clone)]
struct RunMutable {
    events: VecDeque<UiEventEnvelope>,
    pending_approvals: Vec<UiApprovalRequest>,
    state: RunStateDto,
    usage: Usage,
    oldest_sequence: u64,
    latest_sequence: u64,
    next_sequence: u64,
    updated_at: String,
    stopped: bool,
}

#[derive(Debug, Error, PartialEq, Eq)]
pub(crate) enum RunRegistryError {
    #[error("run was not found")]
    NotFound,
    #[error("run event retention no longer covers sequence {requested_after_sequence}")]
    RetentionExceeded {
        requested_after_sequence: u64,
        oldest_sequence: u64,
        latest_sequence: u64,
    },
    #[error("run replay limit is invalid")]
    InvalidLimit,
    #[error("run event cannot be appended after termination")]
    Terminal,
    #[error("run event id generation failed")]
    Entropy,
    #[error("run event violates the UI protocol: {0}")]
    InvalidEvent(String),
    #[error("run registry lock is poisoned")]
    LockPoisoned,
    #[error("idempotency key was already used for a different request")]
    IdempotencyConflict,
    #[error("idempotency key capacity is exhausted")]
    IdempotencyCapacity,
    #[error("conversation history could not be written")]
    HistoryUnavailable,
}

#[derive(Clone)]
pub(crate) struct RunHandle {
    entry: Arc<RunEntry>,
}

pub(crate) enum RunCreation {
    Created(RunHandle),
    Reused(RunHandle),
    /// The run body was evicted, but its idempotency tombstone still remembers
    /// the original submission and terminal outcome.
    ReusedOutcome { run_id: RunId, outcome: RunOutcome },
}

/// Pins a run against terminal eviction while a replay or event stream is
/// using it. Dropping the lease releases the pin and prunes eligible runs.
pub(crate) struct RunLease {
    run: RunHandle,
}

impl RunLease {
    pub(crate) fn run(&self) -> &RunHandle {
        &self.run
    }
}

impl std::ops::Deref for RunLease {
    type Target = RunHandle;

    fn deref(&self) -> &Self::Target {
        &self.run
    }
}

impl Drop for RunLease {
    fn drop(&mut self) {
        self.run.release_lease();
    }
}

impl RunRegistry {
    pub(crate) fn new(retention: usize) -> Self {
        Self::with_history(retention, None)
    }

    pub(crate) fn with_history(
        retention: usize,
        history: Option<Arc<orchester_anwendung::SessionHistory>>,
    ) -> Self {
        Self::with_limits(retention, history, RegistryLimits::default())
    }

    fn with_limits(
        retention: usize,
        history: Option<Arc<orchester_anwendung::SessionHistory>>,
        limits: RegistryLimits,
    ) -> Self {
        let retention = if retention == 0 {
            DEFAULT_RETENTION
        } else {
            retention.min(4_096)
        };
        Self {
            inner: Arc::new(RegistryInner {
                retention,
                history,
                limits,
                terminal_clock: Arc::new(AtomicU64::new(0)),
                state: StdMutex::new(RegistryState {
                    runs: HashMap::new(),
                    idempotency: HashMap::new(),
                }),
            }),
        }
    }

    #[cfg(test)]
    fn with_limits_for_test(
        retention: usize,
        max_terminal_runs: usize,
        idempotency_ttl: Duration,
        max_idempotency_keys: usize,
    ) -> Self {
        Self::with_limits(
            retention,
            None,
            RegistryLimits {
                max_terminal_runs,
                idempotency_ttl,
                max_idempotency_keys,
            },
        )
    }

    #[cfg(test)]
    fn prune_at(&self, now: Instant) {
        if let Ok(mut state) = self.inner.state.lock() {
            self.inner.prune(&mut state, now, None);
        }
    }

    #[cfg(test)]
    pub(crate) fn create(&self) -> Result<RunHandle, RunRegistryError> {
        self.create_inner(None)
    }

    /// Publish a run and its first event together with its submission key.
    pub(crate) fn create_or_reuse(
        &self,
        idempotency_key: Option<&str>,
        fingerprint: [u8; 32],
        initial_kind: UiEventKind,
    ) -> Result<RunCreation, RunRegistryError> {
        self.create_or_reuse_initialized(idempotency_key, fingerprint, initial_kind, |_| Ok(()))
    }

    /// Complete durable initialization before another thread can observe the
    /// run or reuse its key. The initializer is synchronous and must not call
    /// back into this registry. Failed initialization publishes neither map.
    pub(crate) fn create_or_reuse_initialized(
        &self,
        idempotency_key: Option<&str>,
        fingerprint: [u8; 32],
        initial_kind: UiEventKind,
        initialize: impl FnOnce(&RunHandle) -> Result<(), RunRegistryError>,
    ) -> Result<RunCreation, RunRegistryError> {
        let mut state = self
            .inner
            .state
            .lock()
            .map_err(|_| RunRegistryError::LockPoisoned)?;
        let now = Instant::now();
        self.inner.prune(&mut state, now, None);

        if let Some(tombstone) = idempotency_key.and_then(|key| state.idempotency.get(key)) {
            if tombstone.fingerprint != fingerprint {
                return Err(RunRegistryError::IdempotencyConflict);
            }
            let run_id = tombstone.run_id.clone();
            let outcome = tombstone.outcome;
            if let Some(entry) = state.runs.get(&run_id).cloned() {
                return Ok(RunCreation::Reused(RunHandle { entry }));
            }
            return Ok(RunCreation::ReusedOutcome { run_id, outcome });
        }

        if idempotency_key.is_some()
            && state.idempotency.len() >= self.inner.limits.max_idempotency_keys
        {
            // Never forget an unexpired idempotency key just to make room for a
            // new one: that would let a retry within the TTL start a second run.
            return Err(RunRegistryError::IdempotencyCapacity);
        }

        let run = create_entry_locked(&self.inner, &mut state, Some(initial_kind))?;
        if let Err(error) = initialize(&run) {
            state.runs.remove(run.id());
            return Err(error);
        }
        if let Some(key) = idempotency_key {
            state.idempotency.insert(
                key.to_owned(),
                IdempotencyEntry {
                    fingerprint,
                    run_id: run.id().clone(),
                    outcome: run.entry.outcome(),
                    created_at: now,
                },
            );
            self.inner.prune(&mut state, now, Some(key));
        }
        Ok(RunCreation::Created(run))
    }

    #[cfg(test)]
    fn create_inner(
        &self,
        initial_kind: Option<UiEventKind>,
    ) -> Result<RunHandle, RunRegistryError> {
        let mut state = self
            .inner
            .state
            .lock()
            .map_err(|_| RunRegistryError::LockPoisoned)?;
        let now = Instant::now();
        self.inner.prune(&mut state, now, None);
        create_entry_locked(&self.inner, &mut state, initial_kind)
    }

    pub(crate) fn get(&self, run_id: &RunId) -> Result<RunHandle, RunRegistryError> {
        let mut state = self
            .inner
            .state
            .lock()
            .map_err(|_| RunRegistryError::LockPoisoned)?;
        self.inner.prune(&mut state, Instant::now(), None);
        state
            .runs
            .get(run_id)
            .cloned()
            .map(|entry| RunHandle { entry })
            .ok_or(RunRegistryError::NotFound)
    }

    /// Look up a run and pin it for the duration of a replay or event stream.
    /// Registration and pinning happen under the registry lock so eviction can
    /// never remove the run between lookup and subscription.
    pub(crate) fn lease(&self, run_id: &RunId) -> Result<RunLease, RunRegistryError> {
        let mut state = self
            .inner
            .state
            .lock()
            .map_err(|_| RunRegistryError::LockPoisoned)?;
        self.inner.prune(&mut state, Instant::now(), None);
        let entry = state
            .runs
            .get(run_id)
            .cloned()
            .ok_or(RunRegistryError::NotFound)?;
        entry.lease_count.fetch_add(1, Ordering::AcqRel);
        Ok(RunLease {
            run: RunHandle { entry },
        })
    }

    /// Return the terminal state remembered by an idempotency tombstone after
    /// its run body was evicted. Unexpired keys are pruned first so an expired
    /// tombstone is indistinguishable from an unknown run.
    pub(crate) fn tombstone_state(
        &self,
        run_id: &RunId,
    ) -> Result<Option<RunStateDto>, RunRegistryError> {
        let mut state = self
            .inner
            .state
            .lock()
            .map_err(|_| RunRegistryError::LockPoisoned)?;
        self.inner.prune(&mut state, Instant::now(), None);
        Ok(state.idempotency.values().find_map(|entry| {
            if &entry.run_id != run_id {
                return None;
            }
            match entry.outcome {
                RunOutcome::Finished(state) => Some(state),
                RunOutcome::InFlight => None,
            }
        }))
    }

    pub(crate) fn all(&self) -> Result<Vec<RunHandle>, RunRegistryError> {
        let mut state = self
            .inner
            .state
            .lock()
            .map_err(|_| RunRegistryError::LockPoisoned)?;
        self.inner.prune(&mut state, Instant::now(), None);
        Ok(state
            .runs
            .values()
            .map(|entry| RunHandle {
                entry: Arc::clone(entry),
            })
            .collect())
    }
}

impl RegistryInner {
    fn prune(&self, state: &mut RegistryState, now: Instant, protect: Option<&str>) {
        self.prune_idempotency(state, now, protect);
        self.prune_terminal_runs(state);
    }

    fn prune_idempotency(&self, state: &mut RegistryState, now: Instant, protect: Option<&str>) {
        // Keys of active runs never expire: forgetting one would let a retry
        // start the same in-flight submission twice. Unexpired keys are never
        // dropped by the capacity bound; tombstones live for the full TTL.
        let active_runs: HashSet<RunId> = state
            .runs
            .iter()
            .filter(|(_, entry)| entry.is_active())
            .map(|(id, _)| id.clone())
            .collect();
        let ttl = self.limits.idempotency_ttl;
        state.idempotency.retain(|key, entry| {
            Some(key.as_str()) == protect
                || now.saturating_duration_since(entry.created_at) < ttl
                || active_runs.contains(&entry.run_id)
        });
    }

    fn prune_terminal_runs(&self, state: &mut RegistryState) {
        let mut terminal: Vec<(u64, RunId)> = state
            .runs
            .iter()
            .filter_map(|(id, entry)| {
                let order = entry.terminal_order();
                (order != 0 && !entry.is_pinned()).then(|| (order, id.clone()))
            })
            .collect();
        if terminal.len() <= self.limits.max_terminal_runs {
            return;
        }
        // Pinned runs with active replay or stream leases are never candidates.
        // Evict the oldest unpinned terminal bodies while keeping their compact
        // idempotency tombstones (with the prior outcome) for the full TTL.
        terminal.sort_unstable_by_key(|(order, _)| *order);
        let excess = terminal.len().saturating_sub(self.limits.max_terminal_runs);
        for (_, id) in terminal.into_iter().take(excess) {
            if let Some(entry) = state.runs.remove(&id) {
                let outcome = entry.outcome();
                entry.evicted.store(true, Ordering::Release);
                for tombstone in state.idempotency.values_mut() {
                    if tombstone.run_id == id {
                        tombstone.outcome = outcome;
                    }
                }
            }
        }
    }
}

fn state_code(state: RunStateDto) -> u8 {
    match state {
        RunStateDto::Created => 0,
        RunStateDto::Running => 1,
        RunStateDto::AwaitingApproval => 2,
        RunStateDto::Validating => 3,
        RunStateDto::Succeeded => 4,
        RunStateDto::Failed => 5,
        RunStateDto::Cancelled => 6,
        RunStateDto::Paused => 7,
    }
}

fn state_from_code(code: u8) -> RunStateDto {
    match code {
        1 => RunStateDto::Running,
        2 => RunStateDto::AwaitingApproval,
        3 => RunStateDto::Validating,
        4 => RunStateDto::Succeeded,
        5 => RunStateDto::Failed,
        6 => RunStateDto::Cancelled,
        7 => RunStateDto::Paused,
        _ => RunStateDto::Created,
    }
}

impl RunEntry {
    fn is_active(&self) -> bool {
        self.terminal_order() == 0
    }

    fn is_pinned(&self) -> bool {
        self.lease_count.load(Ordering::Acquire) > 0
    }

    fn terminal_order(&self) -> u64 {
        self.terminal_order.load(Ordering::Acquire)
    }

    fn outcome(&self) -> RunOutcome {
        if self.terminal_order() == 0 {
            RunOutcome::InFlight
        } else {
            RunOutcome::Finished(state_from_code(
                self.terminal_state.load(Ordering::Acquire),
            ))
        }
    }

    fn mark_terminal(&self, state: RunStateDto) {
        if self.terminal_order() != 0 {
            return;
        }
        self.terminal_state.store(state_code(state), Ordering::Release);
        let order = self
            .terminal_clock
            .fetch_add(1, Ordering::Relaxed)
            .saturating_add(1);
        let _ = self
            .terminal_order
            .compare_exchange(0, order, Ordering::AcqRel, Ordering::Acquire);
    }
}

fn create_entry_locked(
    inner: &Arc<RegistryInner>,
    state: &mut RegistryState,
    initial_kind: Option<UiEventKind>,
) -> Result<RunHandle, RunRegistryError> {
    for _ in 0..8 {
        let id = RunId::from(random_id("run")?);
        if state.runs.contains_key(&id) {
            continue;
        }
        let mut mutable = RunMutable::new();
        if let Some(kind) = initial_kind.clone() {
            append_to_state(&id, inner.retention, &mut mutable, kind)?;
        }
        let initial_terminal_order = if mutable.stopped {
            inner
                .terminal_clock
                .fetch_add(1, Ordering::Relaxed)
                .saturating_add(1)
        } else {
            0
        };
        let initial_terminal_state = mutable.state;
        let (frames, _) = broadcast::channel(inner.retention.max(32));
        let entry = Arc::new(RunEntry {
            registry: Arc::downgrade(inner),
            history: inner.history.clone(),
            id: id.clone(),
            retention: inner.retention,
            state: Mutex::new(mutable),
            frames,
            cancellation: CancellationToken::new(),
            evicted: AtomicBool::new(false),
            terminal_order: AtomicU64::new(initial_terminal_order),
            terminal_state: AtomicU8::new(state_code(initial_terminal_state)),
            lease_count: AtomicUsize::new(0),
            terminal_clock: Arc::clone(&inner.terminal_clock),
        });
        state.runs.insert(id, Arc::clone(&entry));
        return Ok(RunHandle { entry });
    }
    Err(RunRegistryError::Entropy)
}

impl RunHandle {
    pub(crate) fn id(&self) -> &RunId {
        &self.entry.id
    }

    pub(crate) fn ensure_registered(&self) -> Result<(), RunRegistryError> {
        if self.entry.evicted.load(Ordering::Acquire) {
            Err(RunRegistryError::NotFound)
        } else {
            Ok(())
        }
    }

    #[cfg(test)]
    pub(crate) fn lease(&self) -> Result<RunLease, RunRegistryError> {
        let inner = self
            .entry
            .registry
            .upgrade()
            .ok_or(RunRegistryError::NotFound)?;
        let state = inner
            .state
            .lock()
            .map_err(|_| RunRegistryError::LockPoisoned)?;
        match state.runs.get(&self.entry.id) {
            Some(entry) if Arc::ptr_eq(entry, &self.entry) => {}
            _ => return Err(RunRegistryError::NotFound),
        }
        self.entry.lease_count.fetch_add(1, Ordering::AcqRel);
        drop(state);
        Ok(RunLease { run: self.clone() })
    }

    fn release_lease(&self) {
        let previous = self.entry.lease_count.fetch_sub(1, Ordering::AcqRel);
        if previous != 1 {
            return;
        }
        if let Some(inner) = self.entry.registry.upgrade() {
            // Use try_lock: dropping a lease must never deadlock if the caller
            // happens to hold the registry lock while releasing it.
            if let Ok(mut state) = inner.state.try_lock() {
                inner.prune(&mut state, Instant::now(), None);
            }
        }
    }

    pub(crate) fn bind_durable_run(&self, durable_id: &str) -> Result<(), RunRegistryError> {
        self.ensure_registered()?;
        if let Some(history) = &self.entry.history {
            history
                .bind_conversation_run(self.id(), durable_id)
                .map_err(|_| RunRegistryError::HistoryUnavailable)?;
        }
        Ok(())
    }

    pub(crate) fn cancellation_token(&self) -> CancellationToken {
        self.entry.cancellation.clone()
    }

    pub(crate) fn subscribe(&self) -> broadcast::Receiver<RunStreamFrameDto> {
        self.entry.frames.subscribe()
    }

    pub(crate) async fn append(
        &self,
        kind: UiEventKind,
    ) -> Result<UiEventEnvelope, RunRegistryError> {
        let mut state = self.entry.state.lock().await;
        self.ensure_registered()?;
        let mut candidate = state.clone();
        let event = append_to_state(self.id(), self.retention(), &mut candidate, kind)?;
        if let Some(history) = &self.entry.history {
            history
                .record_conversation_envelope(&event)
                .map_err(|_| RunRegistryError::HistoryUnavailable)?;
        }
        let terminal = candidate.stopped;
        let terminal_state = candidate.state;
        *state = candidate;
        if terminal {
            self.entry.mark_terminal(terminal_state);
        }
        let frame = RunStreamFrameDto::Event {
            event: event.clone(),
        };
        // Broadcasting is synchronous and non-blocking. Keep it under the
        // sequence lock so cancellation and runtime narration cannot publish
        // sequence N+1 before N, which would make streaming clients skip N.
        let _ = self.entry.frames.send(frame);
        drop(state);
        if terminal {
            if let Some(inner) = self.entry.registry.upgrade() {
                if let Ok(mut registry_state) = inner.state.lock() {
                    let outcome = RunOutcome::Finished(terminal_state);
                    for tombstone in registry_state.idempotency.values_mut() {
                        if &tombstone.run_id == self.id() {
                            tombstone.outcome = outcome;
                        }
                    }
                    inner.prune(&mut registry_state, Instant::now(), None);
                }
            }
        }
        Ok(event)
    }

    pub(crate) async fn snapshot(&self) -> Result<RunSnapshotDto, RunRegistryError> {
        let state = self.entry.state.lock().await;
        self.ensure_registered()?;
        let mut snapshot = snapshot_from_state(self.id().clone(), &state);
        if let Some(history) = &self.entry.history {
            let events = history
                .conversation_run_events(self.id())
                .map_err(|_| RunRegistryError::HistoryUnavailable)?;
            if let Some(first) = events.first() {
                snapshot.oldest_sequence = first.sequence;
                snapshot.events = events;
            }
        }
        Ok(snapshot)
    }

    pub(crate) fn initial_event(&self) -> Result<UiEventEnvelope, RunRegistryError> {
        self.ensure_registered()?;
        self.entry
            .state
            .try_lock()
            .map_err(|_| RunRegistryError::LockPoisoned)?
            .events
            .front()
            .cloned()
            .ok_or(RunRegistryError::NotFound)
    }

    #[cfg(test)]
    pub(crate) fn persist_initial_history(&self) -> Result<(), RunRegistryError> {
        self.ensure_registered()?;
        if let Some(history) = &self.entry.history {
            let state = self
                .entry
                .state
                .try_lock()
                .map_err(|_| RunRegistryError::LockPoisoned)?;
            for event in &state.events {
                history
                    .record_conversation_envelope(event)
                    .map_err(|_| RunRegistryError::HistoryUnavailable)?;
            }
        }
        Ok(())
    }

    pub(crate) async fn replay(
        &self,
        after_sequence: u64,
        limit: Option<u32>,
    ) -> Result<RunReplayResponseDto, RunRegistryError> {
        self.ensure_registered()?;
        let limit = limit.unwrap_or(RUN_REPLAY_DEFAULT_LIMIT);
        if limit == 0 || limit > RUN_REPLAY_MAX_LIMIT {
            return Err(RunRegistryError::InvalidLimit);
        }
        let state = self.entry.state.lock().await;
        self.ensure_registered()?;
        if state.latest_sequence > 0
            && state.oldest_sequence > 1
            && after_sequence.saturating_add(1) < state.oldest_sequence
        {
            return Err(RunRegistryError::RetentionExceeded {
                requested_after_sequence: after_sequence,
                oldest_sequence: state.oldest_sequence,
                latest_sequence: state.latest_sequence,
            });
        }
        let mut events = state
            .events
            .iter()
            .filter(|event| event.sequence > after_sequence)
            .cloned()
            .collect::<Vec<_>>();
        let has_more = events.len() > limit as usize;
        events.truncate(limit as usize);
        Ok(RunReplayResponseDto {
            run_id: self.id().clone(),
            first_sequence: events.first().map(|event| event.sequence),
            last_sequence: events.last().map(|event| event.sequence),
            events,
            has_more,
            state: Some(state.state),
        })
    }

    pub(crate) async fn cancel(&self) -> Result<RunSummaryDto, RunRegistryError> {
        self.ensure_registered()?;
        self.entry.cancellation.cancel();
        let stopped = self.entry.state.lock().await.stopped;
        if !stopped {
            let _ = self
                .append(UiEventKind::RunStopped {
                    reason: StopReason::Cancelled,
                })
                .await;
        }
        self.summary().await
    }

    pub(crate) async fn summary(&self) -> Result<RunSummaryDto, RunRegistryError> {
        let state = self.entry.state.lock().await;
        self.ensure_registered()?;
        Ok(RunSummaryDto {
            run_id: self.id().clone(),
            usage: state.usage,
            stopped: state.stopped,
        })
    }

    fn retention(&self) -> usize {
        self.entry.retention
    }
}

impl RunMutable {
    fn new() -> Self {
        Self {
            events: VecDeque::new(),
            pending_approvals: Vec::new(),
            state: RunStateDto::Created,
            usage: Usage::default(),
            oldest_sequence: 1,
            latest_sequence: 0,
            next_sequence: 1,
            updated_at: now_rfc3339(),
            stopped: false,
        }
    }
}

/// Also used before publication, when there are no async locks or subscribers.
fn append_to_state(
    run_id: &RunId,
    retention: usize,
    state: &mut RunMutable,
    kind: UiEventKind,
) -> Result<UiEventEnvelope, RunRegistryError> {
    if state.stopped {
        return Err(RunRegistryError::Terminal);
    }
    let sequence = state.next_sequence;
    let occurred_at = now_rfc3339();
    let call_id = match &kind {
        UiEventKind::ToolCall { call_id, .. } => Some(call_id.clone()),
        _ => None,
    };
    let event = UiEventEnvelope {
        schema_version: UI_SCHEMA_VERSION,
        event_id: EventId::from(random_id("evt")?),
        run_id: run_id.clone(),
        turn_id: None,
        call_id,
        sequence,
        occurred_at: occurred_at.clone(),
        kind,
    };
    event
        .validate()
        .map_err(|error| RunRegistryError::InvalidEvent(error.to_string()))?;
    apply_kind(state, &event.kind);
    state.events.push_back(event.clone());
    state.latest_sequence = sequence;
    state.next_sequence = sequence.saturating_add(1);
    state.updated_at = occurred_at;
    while state.events.len() > retention {
        state.events.pop_front();
    }
    state.oldest_sequence = state
        .events
        .front()
        .map(|event| event.sequence)
        .unwrap_or(state.next_sequence);
    Ok(event)
}

fn snapshot_from_state(run_id: RunId, state: &RunMutable) -> RunSnapshotDto {
    RunSnapshotDto {
        run_id,
        state: state.state,
        events: state.events.iter().cloned().collect(),
        pending_approvals: state.pending_approvals.clone(),
        oldest_sequence: state.oldest_sequence,
        latest_sequence: state.latest_sequence,
        next_sequence: state.next_sequence,
        updated_at: state.updated_at.clone(),
    }
}

fn apply_kind(state: &mut RunMutable, kind: &UiEventKind) {
    match kind {
        UiEventKind::RunStarted { .. }
        | UiEventKind::TurnStarted {}
        // The reader's own turn is journalled before the runtime has said
        // anything, and the API has already accepted the run by then: a
        // snapshot taken between the two must not claim the run has not begun.
        | UiEventKind::UserMessage { .. }
        | UiEventKind::Message { .. }
        | UiEventKind::MessageDelta { .. }
        | UiEventKind::Reasoning { .. }
        | UiEventKind::ToolCall { .. }
        | UiEventKind::FileChange { .. }
        | UiEventKind::TodoList { .. }
        | UiEventKind::Usage { .. }
        | UiEventKind::Validation { .. } => {
            if state.state == RunStateDto::Created {
                state.state = RunStateDto::Running;
            }
        }
        UiEventKind::ApprovalRequested { approval } => {
            state.state = RunStateDto::AwaitingApproval;
            state.pending_approvals.push(approval.clone());
        }
        UiEventKind::ApprovalResolved { resolution } => {
            state
                .pending_approvals
                .retain(|item| item.approval_id != resolution.approval_id);
            if !state.stopped {
                state.state = RunStateDto::Running;
            }
        }
        UiEventKind::RunStopped { reason } => {
            state.state = state_from_stop_reason(reason);
            state.stopped = true;
        }
        // An error is retained before its stop reason. Only RunStopped may
        // advertise a terminal snapshot, otherwise a reconnecting client can
        // close its socket before the final journal event has been published.
        UiEventKind::Error { .. } => {}
    }
    if let UiEventKind::Usage {
        input_tokens,
        output_tokens,
        cached_input_tokens,
        reasoning_output_tokens,
    } = kind
    {
        state.usage.input_tokens = state.usage.input_tokens.saturating_add(*input_tokens);
        state.usage.output_tokens = state.usage.output_tokens.saturating_add(*output_tokens);
        state.usage.cached_input_tokens = state
            .usage
            .cached_input_tokens
            .saturating_add(*cached_input_tokens);
        state.usage.reasoning_output_tokens = state
            .usage
            .reasoning_output_tokens
            .saturating_add(*reasoning_output_tokens);
    }
}

fn random_id(prefix: &str) -> Result<String, RunRegistryError> {
    let mut bytes = [0_u8; 16];
    fill_random(&mut bytes).map_err(|_| RunRegistryError::Entropy)?;
    let suffix = bytes
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect::<String>();
    Ok(format!("{prefix}-{suffix}"))
}

fn now_rfc3339() -> String {
    OffsetDateTime::now_utc()
        .format(&Rfc3339)
        .unwrap_or_else(|_| "1970-01-01T00:00:00Z".to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::run_contract::RunStateDto;

    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn concurrent_appends_broadcast_in_journal_sequence_order() {
        let registry = RunRegistry::new(256);
        let run = registry.create().unwrap();
        let mut frames = run.subscribe();
        let barrier = Arc::new(tokio::sync::Barrier::new(256));
        let mut tasks = Vec::new();
        for index in 0..256 {
            let run = run.clone();
            let barrier = barrier.clone();
            tasks.push(tokio::spawn(async move {
                barrier.wait().await;
                run.append(UiEventKind::Message {
                    text: index.to_string(),
                })
                .await
                .unwrap();
            }));
        }
        for task in tasks {
            task.await.unwrap();
        }
        for sequence in 1..=256 {
            let RunStreamFrameDto::Event { event } = frames.try_recv().unwrap() else {
                panic!("expected the append's event frame");
            };
            assert_eq!(event.sequence, sequence);
        }
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn concurrent_retries_publish_one_initialized_run_and_one_execution_owner() {
        let registry = RunRegistry::new(4);
        let barrier = Arc::new(tokio::sync::Barrier::new(32));
        let mut tasks = Vec::new();
        for _ in 0..32 {
            let registry = registry.clone();
            let barrier = barrier.clone();
            tasks.push(tokio::spawn(async move {
                barrier.wait().await;
                let creation = registry
                    .create_or_reuse(
                        Some("one-submission"),
                        [1; 32],
                        UiEventKind::UserMessage {
                            text: "asked once".into(),
                        },
                    )
                    .expect("accepted retry");
                let (run, owner) = match creation {
                    RunCreation::Created(run) => (run, true),
                    RunCreation::Reused(run) => (run, false),
                    RunCreation::ReusedOutcome { .. } => {
                        panic!("an active run must be reused before its body is evicted")
                    }
                };
                // Every response, including those which lost the race, can
                // already replay the reader's turn without waiting for its owner.
                let snapshot = run.snapshot().await.expect("published snapshot");
                assert_eq!(snapshot.events.len(), 1);
                assert_eq!(snapshot.events[0].sequence, 1);
                assert_eq!(
                    snapshot.events[0].kind,
                    UiEventKind::UserMessage {
                        text: "asked once".into(),
                    }
                );
                assert_eq!(snapshot.state, RunStateDto::Running);
                (run.id().clone(), owner)
            }));
        }
        let mut ids = std::collections::HashSet::new();
        let mut owners = 0;
        for task in tasks {
            let (id, owner) = task.await.expect("retry task");
            ids.insert(id);
            owners += usize::from(owner);
        }
        assert_eq!(ids.len(), 1);
        assert_eq!(owners, 1);
    }

    #[tokio::test]
    async fn a_failed_initial_event_publishes_neither_run_nor_key() {
        let registry = RunRegistry::new(4);
        let invalid = registry.create_or_reuse(
            Some("reusable-after-failure"),
            [1; 32],
            UiEventKind::ToolCall {
                call_id: "".into(),
                name: "invalid-call".into(),
                state: orchester_protokoll::UiToolState::Running,
                detail: None,
            },
        );
        assert!(matches!(invalid, Err(RunRegistryError::InvalidEvent(_))));
        {
            let state = registry.inner.state.lock().unwrap();
            assert!(state.runs.is_empty());
            assert!(state.idempotency.is_empty());
        }
        assert!(matches!(
            registry.create_or_reuse(
                Some("reusable-after-failure"),
                [2; 32],
                UiEventKind::UserMessage {
                    text: "accepted".into(),
                },
            ),
            Ok(RunCreation::Created(_))
        ));
    }

    #[test]
    fn durable_initialization_failure_leaves_the_key_retryable() {
        let registry = RunRegistry::new(4);
        let initial = UiEventKind::UserMessage {
            text: "publish after persistence".into(),
        };
        let failed = registry.create_or_reuse_initialized(
            Some("initial-transaction"),
            [1; 32],
            initial.clone(),
            |_| Err(RunRegistryError::HistoryUnavailable),
        );
        assert!(matches!(failed, Err(RunRegistryError::HistoryUnavailable)));
        {
            let state = registry.inner.state.lock().unwrap();
            assert!(state.runs.is_empty());
            assert!(state.idempotency.is_empty());
        }
        let RunCreation::Created(created) = registry
            .create_or_reuse_initialized(
                Some("initial-transaction"),
                [2; 32],
                initial.clone(),
                |run| {
                    assert_eq!(run.initial_event()?.sequence, 1);
                    Ok(())
                },
            )
            .unwrap()
        else {
            panic!("retry must own the unpublished run")
        };
        let RunCreation::Reused(retried) = registry
            .create_or_reuse_initialized(Some("initial-transaction"), [2; 32], initial, |_| {
                panic!("a reused run must not repeat initialization")
            })
            .unwrap()
        else {
            panic!("initialized run must be reused")
        };
        assert_eq!(created.id(), retried.id());
    }

    #[tokio::test(start_paused = true)]
    async fn keys_survive_the_retry_window_event_eviction_and_termination() {
        let registry = RunRegistry::new(2);
        let initial_kind = UiEventKind::UserMessage {
            text: "retained identity".into(),
        };
        let RunCreation::Created(run) = registry
            .create_or_reuse(Some("long-lived-key"), [3; 32], initial_kind.clone())
            .unwrap()
        else {
            panic!("first submission owns execution");
        };
        run.append(UiEventKind::Message { text: "one".into() })
            .await
            .unwrap();
        run.cancel().await.unwrap();
        tokio::time::advance(std::time::Duration::from_secs(16 * 60)).await;
        let before = run.snapshot().await.unwrap();
        assert!(before.oldest_sequence > 1);
        let RunCreation::Reused(retried) = registry
            .create_or_reuse(Some("long-lived-key"), [3; 32], initial_kind.clone())
            .unwrap()
        else {
            panic!("a retained run must never execute again");
        };
        assert_eq!(retried.id(), run.id());
        assert_eq!(retried.snapshot().await.unwrap(), before);
        assert!(matches!(
            registry.create_or_reuse(Some("long-lived-key"), [4; 32], initial_kind),
            Err(RunRegistryError::IdempotencyConflict)
        ));
    }

    #[tokio::test]
    async fn a_registry_assigns_monotonic_sequences_and_replays_events() {
        let registry = RunRegistry::new(4);
        let run = registry.create().expect("run");
        let first = run
            .append(UiEventKind::RunStarted { title: None })
            .await
            .expect("first event");
        let second = run
            .append(UiEventKind::Message {
                text: "hello".into(),
            })
            .await
            .expect("second event");

        assert_eq!(first.sequence, 1);
        assert_eq!(second.sequence, 2);
        let snapshot = run.snapshot().await.expect("snapshot");
        assert_eq!(snapshot.state, RunStateDto::Running);
        assert_eq!(snapshot.next_sequence, 3);
        assert_eq!(snapshot.latest_sequence, 2);
        assert_eq!(snapshot.events.len(), 2);

        let replay = run.replay(1, Some(10)).await.expect("replay");
        assert_eq!(replay.events.len(), 1);
        assert_eq!(replay.first_sequence, Some(2));
        assert_eq!(replay.last_sequence, Some(2));
        assert!(!replay.has_more);
    }

    #[tokio::test]
    async fn retention_reports_a_resync_boundary_instead_of_silent_loss() {
        let registry = RunRegistry::new(2);
        let run = registry.create().expect("run");
        for text in ["one", "two", "three"] {
            run.append(UiEventKind::Message { text: text.into() })
                .await
                .expect("event");
        }

        let error = run.replay(0, None).await.expect_err("retention error");
        assert!(matches!(error, RunRegistryError::RetentionExceeded { .. }));
        let snapshot = run.snapshot().await.expect("snapshot");
        assert_eq!(snapshot.oldest_sequence, 2);
        assert_eq!(snapshot.latest_sequence, 3);
    }

    #[tokio::test]
    async fn an_error_does_not_advertise_a_terminal_snapshot_before_its_stop_frame() {
        for reason in [StopReason::Failed, StopReason::Succeeded] {
            let registry = RunRegistry::new(8);
            let run = registry.create().expect("run");
            run.append(UiEventKind::UserMessage {
                text: "asked".into(),
            })
            .await
            .unwrap();
            run.append(UiEventKind::Error {
                code: "runtime".into(),
                message: "a retained error".into(),
            })
            .await
            .unwrap();
            assert_eq!(run.snapshot().await.unwrap().state, RunStateDto::Running);
            assert!(!run.summary().await.unwrap().stopped);

            run.append(UiEventKind::RunStopped {
                reason: reason.clone(),
            })
            .await
            .unwrap();
            let snapshot = run.snapshot().await.unwrap();
            assert_eq!(snapshot.state, state_from_stop_reason(&reason));
            assert!(run.summary().await.unwrap().stopped);
            assert!(matches!(
                snapshot.events.last().unwrap().kind,
                UiEventKind::RunStopped { .. }
            ));
        }
    }

    #[tokio::test]
    async fn cancellation_is_idempotent_and_marks_the_run_terminal() {
        let registry = RunRegistry::new(4);
        let run = registry.create().expect("run");
        let first = run.cancel().await.expect("cancel");
        let second = run.cancel().await.expect("repeat cancel");
        assert!(first.stopped);
        assert!(second.stopped);
        assert_eq!(first.run_id, second.run_id);
        assert!(run.cancellation_token().is_cancelled());
        assert_eq!(
            run.snapshot().await.expect("snapshot").state,
            RunStateDto::Cancelled
        );
    }

    #[tokio::test]
    async fn terminal_runs_are_bounded_and_active_runs_are_never_evicted() {
        let registry =
            RunRegistry::with_limits_for_test(16, 3, Duration::from_secs(60), 16);
        let active = registry.create().expect("active run");
        active
            .append(UiEventKind::UserMessage {
                text: "in flight".into(),
            })
            .await
            .unwrap();
        let mut terminal = Vec::new();
        for index in 0..6 {
            let run = registry.create().expect("terminal run");
            run.append(UiEventKind::Message {
                text: format!("run {index}"),
            })
            .await
            .unwrap();
            run.cancel().await.unwrap();
            terminal.push(run);
        }
        for run in &terminal[..3] {
            assert!(matches!(
                registry.get(run.id()),
                Err(RunRegistryError::NotFound)
            ));
            assert!(matches!(
                run.snapshot().await,
                Err(RunRegistryError::NotFound)
            ));
            assert!(matches!(
                run.replay(0, None).await,
                Err(RunRegistryError::NotFound)
            ));
            assert!(matches!(
                run.append(UiEventKind::Message { text: "late".into() }).await,
                Err(RunRegistryError::NotFound)
            ));
        }
        for run in &terminal[3..] {
            let retained = registry.get(run.id()).expect("recent terminal run retained");
            assert!(retained.summary().await.unwrap().stopped);
        }
        assert_eq!(registry.all().unwrap().len(), 4);
        let still_active = registry.get(active.id()).expect("active run retained");
        assert_eq!(
            still_active.snapshot().await.unwrap().state,
            RunStateDto::Running
        );
        assert!(!still_active.summary().await.unwrap().stopped);
    }

    #[tokio::test]
    async fn idempotency_tombstones_survive_terminal_and_key_eviction_for_the_full_ttl() {
        let registry =
            RunRegistry::with_limits_for_test(16, 1, Duration::from_secs(60), 8);
        let initial = UiEventKind::UserMessage {
            text: "keyed".into(),
        };
        let RunCreation::Created(old) = registry
            .create_or_reuse(Some("old-key"), [1; 32], initial.clone())
            .unwrap()
        else {
            panic!("first keyed run");
        };
        old.append(UiEventKind::RunStopped {
            reason: StopReason::Succeeded,
        })
        .await
        .unwrap();
        let RunCreation::Created(newer) = registry
            .create_or_reuse(Some("newer-key"), [2; 32], initial.clone())
            .unwrap()
        else {
            panic!("second keyed run");
        };
        newer
            .append(UiEventKind::RunStopped {
                reason: StopReason::Succeeded,
            })
            .await
            .unwrap();
        // Only one terminal body fits: the old keyed run body is evicted, but
        // its compact tombstone keeps the prior outcome for the full TTL.
        assert!(matches!(registry.get(old.id()), Err(RunRegistryError::NotFound)));
        assert!(matches!(old.replay(0, None).await, Err(RunRegistryError::NotFound)));
        assert_eq!(
            registry.tombstone_state(old.id()).unwrap(),
            Some(RunStateDto::Succeeded)
        );
        let runs_before = registry.all().unwrap().len();
        let RunCreation::ReusedOutcome { run_id, outcome } = registry
            .create_or_reuse(Some("old-key"), [1; 32], initial.clone())
            .unwrap()
        else {
            panic!("evicted keyed run must reuse its tombstone");
        };
        assert_eq!(run_id, *old.id());
        assert_eq!(outcome, RunOutcome::Finished(RunStateDto::Succeeded));
        assert_eq!(
            registry.all().unwrap().len(),
            runs_before,
            "a tombstoned retry must never create a new run"
        );
        assert!(matches!(
            registry.create_or_reuse(Some("old-key"), [9; 32], initial.clone()),
            Err(RunRegistryError::IdempotencyConflict)
        ));
        let RunCreation::Reused(reused) = registry
            .create_or_reuse(Some("newer-key"), [2; 32], initial.clone())
            .unwrap()
        else {
            panic!("retained keyed run must be reused");
        };
        assert_eq!(reused.id(), newer.id());
        assert_eq!(
            reused.replay(0, None).await.unwrap().events.last().unwrap().kind,
            UiEventKind::RunStopped {
                reason: StopReason::Succeeded
            }
        );

        let ttl_registry =
            RunRegistry::with_limits_for_test(16, 8, Duration::from_secs(60), 8);
        let RunCreation::Created(expiring) = ttl_registry
            .create_or_reuse(Some("ttl-key"), [3; 32], initial.clone())
            .unwrap()
        else {
            panic!("ttl run");
        };
        expiring.cancel().await.unwrap();
        ttl_registry.prune_at(Instant::now() + Duration::from_secs(61));
        // The key expired after the TTL even though its run body remains
        // replayable; a new submission may now start a fresh run.
        let replayable = ttl_registry.get(expiring.id()).expect("run retained");
        assert!(replayable.summary().await.unwrap().stopped);
        let RunCreation::Created(fresh) = ttl_registry
            .create_or_reuse(Some("ttl-key"), [3; 32], initial.clone())
            .unwrap()
        else {
            panic!("expired key must not reuse the terminal run");
        };
        assert_ne!(fresh.id(), expiring.id());
    }

    #[tokio::test]
    async fn idempotency_capacity_preserves_unexpired_keys_and_never_starts_a_duplicate_run() {
        let registry =
            RunRegistry::with_limits_for_test(16, 8, Duration::from_secs(60), 2);
        let initial = UiEventKind::UserMessage {
            text: "bounded".into(),
        };
        let RunCreation::Created(first) = registry
            .create_or_reuse(Some("key-one"), [1; 32], initial.clone())
            .unwrap()
        else {
            panic!("first bounded run");
        };
        first.cancel().await.unwrap();
        let RunCreation::Created(second) = registry
            .create_or_reuse(Some("key-two"), [2; 32], initial.clone())
            .unwrap()
        else {
            panic!("second bounded run");
        };
        second.cancel().await.unwrap();
        let runs_before = registry.all().unwrap().len();
        // At key capacity a new keyed submission is refused instead of
        // forgetting an unexpired key and allowing a duplicate retry later.
        assert!(matches!(
            registry.create_or_reuse(Some("key-three"), [3; 32], initial.clone()),
            Err(RunRegistryError::IdempotencyCapacity)
        ));
        assert_eq!(registry.all().unwrap().len(), runs_before);
        let RunCreation::Reused(first_again) = registry
            .create_or_reuse(Some("key-one"), [1; 32], initial.clone())
            .unwrap()
        else {
            panic!("unexpired key-one must still deduplicate");
        };
        assert_eq!(first_again.id(), first.id());
        let RunCreation::Reused(second_again) = registry
            .create_or_reuse(Some("key-two"), [2; 32], initial.clone())
            .unwrap()
        else {
            panic!("unexpired key-two must still deduplicate");
        };
        assert_eq!(second_again.id(), second.id());
        assert!(matches!(
            registry.create_or_reuse(Some("key-one"), [9; 32], initial.clone()),
            Err(RunRegistryError::IdempotencyConflict)
        ));
        registry.prune_at(Instant::now() + Duration::from_secs(61));
        let RunCreation::Created(third) = registry
            .create_or_reuse(Some("key-three"), [3; 32], initial)
            .unwrap()
        else {
            panic!("expired keys free capacity for a new key");
        };
        assert_ne!(third.id(), first.id());
        assert_ne!(third.id(), second.id());
    }

    #[tokio::test]
    async fn an_active_runs_key_never_expires_while_it_is_in_flight() {
        let registry =
            RunRegistry::with_limits_for_test(16, 1, Duration::from_secs(60), 1);
        let active_kind = UiEventKind::UserMessage {
            text: "long in flight".into(),
        };
        let RunCreation::Created(active) = registry
            .create_or_reuse(Some("active-key"), [4; 32], active_kind.clone())
            .unwrap()
        else {
            panic!("active keyed run");
        };
        registry.prune_at(Instant::now() + Duration::from_secs(3600));
        let RunCreation::Reused(still_active) = registry
            .create_or_reuse(Some("active-key"), [4; 32], active_kind)
            .unwrap()
        else {
            panic!("an active run's key must survive TTL pruning");
        };
        assert_eq!(still_active.id(), active.id());
    }

    #[tokio::test]
    async fn leased_terminal_runs_are_pinned_against_eviction_until_released() {
        let registry =
            RunRegistry::with_limits_for_test(16, 1, Duration::from_secs(60), 8);
        let pinned = registry.create().unwrap();
        pinned
            .append(UiEventKind::RunStopped {
                reason: StopReason::Succeeded,
            })
            .await
            .unwrap();
        let lease = registry.lease(pinned.id()).unwrap();
        let mut others = Vec::new();
        for _ in 0..2 {
            let run = registry.create().unwrap();
            run.append(UiEventKind::RunStopped {
                reason: StopReason::Succeeded,
            })
            .await
            .unwrap();
            others.push(run);
        }
        // The oldest terminal run is pinned, so eviction skipped it and chose
        // the oldest unpinned terminal run instead.
        assert!(registry.get(pinned.id()).is_ok());
        assert!(matches!(
            registry.get(others[0].id()),
            Err(RunRegistryError::NotFound)
        ));
        assert!(registry.get(others[1].id()).is_ok());
        let nested = registry.lease(pinned.id()).unwrap();
        let replay = nested.replay(0, None).await.expect("pinned replay");
        assert_eq!(replay.events.len(), 1);
        drop(nested);
        assert!(registry.get(pinned.id()).is_ok(), "outer lease remains held");
        drop(lease);
        registry.prune_at(Instant::now());
        assert!(matches!(
            registry.get(pinned.id()),
            Err(RunRegistryError::NotFound)
        ));
        assert!(matches!(
            pinned.replay(0, None).await,
            Err(RunRegistryError::NotFound)
        ));
        assert!(matches!(
            registry.lease(pinned.id()),
            Err(RunRegistryError::NotFound)
        ));
        assert!(registry.get(others[1].id()).is_ok());
    }
}
