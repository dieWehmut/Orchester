#![forbid(unsafe_code)]

//! Loopback HTTP and WebSocket service for Orchester frontends.

mod agent_activity;
mod agent_catalog;
mod agent_process;
mod agent_status;
mod api_error;
mod bootstrap;
mod chatgpt;
pub use chatgpt::worker::run_chatgpt_worker;
mod composer;
mod config;
#[cfg(feature = "static-files")]
mod embedded;
mod fragment;
mod health;
mod lifecycle;
mod listener;
mod mcp;
mod model_catalog;
mod model_selection;
mod plugins;
mod router;
mod run;
mod run_bridge;
mod run_contract;
mod run_registry;
mod schedule_store;
mod schedules;
mod session;
mod session_history;
mod workspace;
mod workspace_review;

pub use agent_activity::{
    ActivityDetail, ActivityEntry, ActivitySource, ActivitySummary, ActivityTurn,
    AgentActivityRoots, LocalAgentActivity, LocalAgentActivityError, LocalAgentActivitySnapshot,
};
pub use agent_catalog::{
    agent_catalog_response, AgentAvailabilityDto, AgentCatalogDto, AgentSummaryDto,
    AGENT_CATALOG_SCHEMA_VERSION,
};
pub use agent_process::{
    provider_for_process_name, AgentProcessSnapshot, AgentProcessSource, SystemAgentProcessSource,
};
pub use agent_status::{
    agent_status_response, AgentRuntimeStatusError, AgentRuntimeStatusStore,
    AgentRuntimeStatusUpdate, AGENT_STATUS_ROUTE_SCHEMA_VERSION,
};
pub use api_error::{api_error_response, ApiErrorBody, ApiErrorCode, ApiErrorResponse};
pub use bootstrap::{bootstrap_response, BootstrapDto, BootstrapWorkspaceDto, ServerContext};
pub use config::{ServerConfig, ServerConfigError, StaticAssets};
#[cfg(feature = "static-files")]
pub use embedded::EmbeddedServer;
pub use fragment::{FragmentTokenStore, FragmentTokenStoreError};
pub use health::{health_handler, health_response, HealthDto};
pub use lifecycle::{
    wait_for_shutdown, LifecycleError, ServerControl, ServerLifecycle, ServerState,
};
pub use listener::{bind_listener, ServerBindError};
pub use model_catalog::{
    model_catalog_response, ActiveModelDto, ModelCatalogDto, ModelChoiceDto, ModelProfileDto,
    ModelSelectionRequestDto, ProviderChoiceDto, ProviderChoiceStateDto,
    MODEL_CATALOG_SCHEMA_VERSION,
};
pub use model_selection::{ModelSelection, ModelSelectionStore, MODEL_SELECTION_FIELD_MAX_CHARS};
pub use router::{app_router, app_router_with_static_assets};
pub use run_contract::{
    state_from_stop_reason, ResyncReason, RunReplayRequestDto, RunReplayResponseDto,
    RunRequestValidationError, RunSnapshotDto, RunStateDto, RunStreamFrameDto, RunSummaryDto,
    StartRunRequest, StartRunResponse, RUN_PROMPT_MAX_CHARS, RUN_REPLAY_DEFAULT_LIMIT,
    RUN_REPLAY_MAX_LIMIT, RUN_RESUME_MAX_CHARS, RUN_SCHEMA_VERSION,
};
pub use session::{
    fragment_exchange_handler, session_bootstrap_handler, session_revoke_handler,
    FragmentTokenExchangeRequestDto, SessionBootstrap, SessionBootstrapDto, SessionStore,
    SessionStoreError, SESSION_COOKIE_NAME,
};
pub use session_history::{
    session_detail_response, session_page_response, SessionDetailDto, SessionOutcomeDto,
    SessionPageDto, SessionSummaryDto, SESSION_HISTORY_SCHEMA_VERSION, SESSION_LIST_DEFAULT_LIMIT,
    SESSION_PROMPT_MAX_CHARS, SESSION_RESULT_MAX_CHARS,
};
pub use workspace::{select_workspace, WorkspaceSelectionError};
pub use workspace_review::{
    workspace_review_response, WorkspaceReviewChangeDto, WorkspaceReviewDto,
    WorkspaceReviewKindDto, WORKSPACE_REVIEW_SCHEMA_VERSION,
};

mod library;

mod remote;
pub use remote::{RemoteControl, RemoteDevice};
