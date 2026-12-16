use std::{
    fmt,
    path::Path,
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, RwLock,
    },
    time::Duration,
};

use orchester_anwendung::{OrchesterPaths, SelfAgentHost, SessionHistory};
use orchester_verzeichnis::{standard_plugin_roots, Registry};
use serde::Serialize;

use crate::{
    agent_process::{AgentProcessSource, SystemAgentProcessSource},
    agent_status::{agent_status_response, AgentRuntimeStatusStore},
    model_selection::ModelSelectionStore,
    run_registry::RunRegistry,
    FragmentTokenStore, FragmentTokenStoreError, ServerControl, ServerState, SessionStore,
};

#[derive(Clone)]
pub struct ServerContext {
    agent_activity: crate::agent_activity::AgentActivityStore,
    paths: Option<OrchesterPaths>,
    control: ServerControl,
    registry: Arc<RwLock<Registry>>,
    plugin_mutation: Arc<tokio::sync::Mutex<()>>,
    pub(crate) scheduler_started: Arc<AtomicBool>,
    pub(crate) codex_gateway_running: Arc<AtomicBool>,
    pub(crate) scheduler_owner: Arc<String>,
    agent_status: Arc<AgentRuntimeStatusStore>,
    agent_process_source: Arc<dyn AgentProcessSource>,
    agent_process_monitor_started: Arc<AtomicBool>,
    model_host: Option<Arc<SelfAgentHost>>,
    /// The model the following runs use, chosen in the browser.
    model_selection: ModelSelectionStore,
    session_history: Option<Arc<SessionHistory>>,
    runs: RunRegistry,
    sessions: Arc<SessionStore>,
    fragments: Arc<FragmentTokenStore>,
}

impl ServerContext {
    pub fn new(paths: Option<OrchesterPaths>, control: ServerControl) -> Self {
        Self::with_agent_process_source(paths, control, Arc::new(SystemAgentProcessSource))
    }

    pub fn with_agent_process_source(
        paths: Option<OrchesterPaths>,
        control: ServerControl,
        agent_process_source: Arc<dyn AgentProcessSource>,
    ) -> Self {
        let registry = Arc::new(discover_registry(paths.as_ref()));
        let agent_status = Arc::new(
            AgentRuntimeStatusStore::new(agent_status_response(&registry))
                .expect("registry status projection must validate"),
        );
        let model_host = paths.as_ref().map(SelfAgentHost::for_paths).map(Arc::new);
        let session_history = paths.as_ref().map(SessionHistory::for_paths).map(Arc::new);
        Self {
            agent_activity: crate::agent_activity::AgentActivityStore::new(
                crate::AgentActivityRoots::from_environment(),
            ),
            paths,
            control,
            registry: Arc::new(RwLock::new((*registry).clone())),
            plugin_mutation: Arc::new(tokio::sync::Mutex::new(())),
            scheduler_started: Arc::new(AtomicBool::new(false)),
            codex_gateway_running: Arc::new(AtomicBool::new(false)),
            scheduler_owner: Arc::new(
                crate::schedule_store::identifier().expect("local scheduler identifier"),
            ),
            agent_status,
            agent_process_source,
            agent_process_monitor_started: Arc::new(AtomicBool::new(false)),
            model_host,
            model_selection: ModelSelectionStore::new(),
            runs: RunRegistry::with_history(256, session_history.clone()),
            session_history,
            sessions: Arc::new(SessionStore::new(Duration::from_secs(8 * 60 * 60))),
            fragments: Arc::new(FragmentTokenStore::new(Duration::from_secs(5 * 60))),
        }
    }

    pub fn paths(&self) -> Option<&OrchesterPaths> {
        self.paths.as_ref()
    }

    /// Replace the session store, for example an embedded deployment or test
    /// that needs an explicit lifetime or clock.
    pub fn with_session_store(mut self, sessions: Arc<SessionStore>) -> Self {
        self.sessions = sessions;
        self
    }

    /// Override provider locations for an embedded deployment or isolated checks.
    pub fn with_agent_activity_roots(mut self, roots: crate::AgentActivityRoots) -> Self {
        self.agent_activity = crate::agent_activity::AgentActivityStore::new(roots);
        self
    }

    pub(crate) fn agent_activity(&self) -> &crate::agent_activity::AgentActivityStore {
        &self.agent_activity
    }

    pub fn control(&self) -> &ServerControl {
        &self.control
    }

    /// Supply an embedded adapter catalog, including isolated test fixtures.
    pub fn with_registry(self, registry: Registry) -> Self {
        let _ = self
            .agent_status
            .refresh_catalog(agent_status_response(&registry));
        *self.registry.write().unwrap_or_else(|e| e.into_inner()) = registry;
        self
    }

    pub fn registry(&self) -> Registry {
        self.registry
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
    }

    pub(crate) fn plugin_mutation(&self) -> Arc<tokio::sync::Mutex<()>> {
        self.plugin_mutation.clone()
    }

    pub(crate) fn refresh_registry(&self) {
        let registry = discover_registry(self.paths());
        let _ = self
            .agent_status
            .refresh_catalog(agent_status_response(&registry));
        *self.registry.write().unwrap_or_else(|e| e.into_inner()) = registry;
    }

    pub fn agent_status_store(&self) -> &AgentRuntimeStatusStore {
        &self.agent_status
    }

    pub async fn refresh_agent_processes(&self) -> Result<bool, crate::AgentRuntimeStatusError> {
        let source = Arc::clone(&self.agent_process_source);
        let snapshot = match tokio::task::spawn_blocking(move || source.snapshot()).await {
            Ok(snapshot) => snapshot,
            Err(_) => {
                self.agent_status.reconcile_external_processes(
                    &crate::AgentProcessSnapshot::unavailable_system(),
                    now_rfc3339(),
                )?;
                return Err(crate::AgentRuntimeStatusError::ProcessRefreshFailed);
            }
        };
        self.agent_status
            .reconcile_external_processes(&snapshot, now_rfc3339())
    }

    /// Start the shared external-process monitor once for this server context.
    /// The task exits when the server lifecycle publishes its shutdown signal.
    pub fn start_agent_process_monitor(&self) -> bool {
        let Ok(runtime) = tokio::runtime::Handle::try_current() else {
            return false;
        };
        if self
            .agent_process_monitor_started
            .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
            .is_err()
        {
            return false;
        }

        let context = self.clone();
        runtime.spawn(async move {
            let mut shutdown = context.control.subscribe_shutdown();
            if *shutdown.borrow() {
                return;
            }

            // Reconcile once at startup so the first observed process state does
            // not depend on when the spawned task gets its first scheduler turn.
            let _ = context.refresh_agent_processes().await;
            if *shutdown.borrow() {
                return;
            }

            let first_tick = tokio::time::Instant::now() + Duration::from_secs(2);
            let mut ticker = tokio::time::interval_at(first_tick, Duration::from_secs(2));
            loop {
                tokio::select! {
                    biased;
                    changed = shutdown.changed() => {
                        if changed.is_err() || *shutdown.borrow() {
                            break;
                        }
                    }
                    _ = ticker.tick() => {
                        let _ = context.refresh_agent_processes().await;
                    }
                }
            }
        });
        true
    }

    pub fn model_host(&self) -> Option<&SelfAgentHost> {
        self.model_host.as_deref()
    }

    /// The model the following runs use, as the browser chose it.
    pub fn model_selection(&self) -> &ModelSelectionStore {
        &self.model_selection
    }

    pub fn session_history(&self) -> Option<&SessionHistory> {
        self.session_history.as_deref()
    }

    pub(crate) fn runs(&self) -> &RunRegistry {
        &self.runs
    }

    pub(crate) fn sessions(&self) -> &SessionStore {
        &self.sessions
    }

    pub fn provision_fragment_token(&self, token: &str) -> Result<(), FragmentTokenStoreError> {
        self.fragments.register(token)
    }

    pub(crate) fn fragments(&self) -> &FragmentTokenStore {
        &self.fragments
    }
}

impl fmt::Debug for ServerContext {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("ServerContext")
            .field("workspace_selected", &self.paths.is_some())
            .field("server_state", &self.control.state())
            .field("agent_count", &self.registry().len())
            .finish_non_exhaustive()
    }
}

fn discover_registry(paths: Option<&OrchesterPaths>) -> Registry {
    let Some(paths) = paths else {
        let mut registry = Registry::new();
        registry.register_builtins();
        return registry;
    };

    match standard_plugin_roots(paths.home(), paths.workspace()) {
        Ok(plugin_roots) => {
            Registry::discover_with_plugin_roots(paths.manifest_dir(), plugin_roots)
        }
        Err(_) => Registry::discover(paths.manifest_dir()),
    }
}

fn now_rfc3339() -> String {
    time::OffsetDateTime::now_utc()
        .format(&time::format_description::well_known::Rfc3339)
        .unwrap_or_else(|_| "1970-01-01T00:00:00Z".to_owned())
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct BootstrapWorkspaceDto {
    pub selected: bool,
    pub name: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct BootstrapDto {
    pub schema_version: u8,
    pub service_version: String,
    pub server_state: ServerState,
    pub workspace: BootstrapWorkspaceDto,
}

pub fn bootstrap_response(context: &ServerContext) -> BootstrapDto {
    let workspace = context
        .paths()
        .map(|paths| BootstrapWorkspaceDto {
            selected: true,
            name: safe_basename(paths.workspace()),
        })
        .unwrap_or(BootstrapWorkspaceDto {
            selected: false,
            name: None,
        });

    BootstrapDto {
        schema_version: 1,
        service_version: env!("CARGO_PKG_VERSION").to_owned(),
        server_state: context.control().state(),
        workspace,
    }
}

fn safe_basename(path: &Path) -> Option<String> {
    let name = path.file_name()?.to_str()?;
    if name.is_empty() || name.chars().any(char::is_control) {
        return None;
    }
    Some(name.to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cloned_contexts_share_the_run_registry() {
        let context = ServerContext::new(None, ServerControl::new());
        let cloned = context.clone();
        let run = context.runs().create().expect("create run");

        let shared = cloned.runs().get(run.id()).expect("shared run");

        assert_eq!(shared.id(), run.id());
    }
}
