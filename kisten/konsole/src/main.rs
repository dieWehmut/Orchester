//! `orchester` — the CLI entry point.
//!
//! Flow: parse args → discover adapters into a [`Registry`] → either print the
//! adapter list, or build a [`Task`] and drive it through the [`Conductor`],
//! rendering each event (or emitting Event JSONL under `--json`). The process
//! exit code reflects the run outcome so scripts can branch on success/failure.

mod args;
mod changes;
mod command_center;
mod command_center_data;
mod conversation;
mod exec;
mod interactive;
mod model_manager;
mod plugin;
mod process;
mod remote;
mod render;
mod self_agent;
mod text;
mod theme;
mod update;
mod workspace_overlay;

use std::collections::{HashMap, VecDeque};
use std::io::{self, BufRead, IsTerminal, Read, Write};
use std::path::PathBuf;
use std::process::ExitCode;
use std::process::{Command as ProcessCommand, Stdio};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use clap::{CommandFactory, Parser};

use orchester_anwendung::OrchesterPaths;
use orchester_laufzeit::harness::service::{
    ProviderDraft, SelfAgentActiveModel, SelfAgentModelCatalog, SelfAgentModelChoice,
    SelfAgentProviderState, SelfAgentResumeAvailability, SelfAgentResumeCatalog,
    SelfAgentRunOutcome,
};
use orchester_laufzeit::harness::StreamingRedactor;
use orchester_laufzeit::{Conductor, ConductorError, SessionRecord, SessionStore};
use orchester_modell::ModelEventSink;
use orchester_protokoll::{Outcome, RunResult, Task};
use orchester_verzeichnis::{standard_plugin_roots, PluginRoot, PluginRootError, Registry};

use args::{Cli, Command, PluginCommand, PluginInstallArgs, PluginRemoveArgs, PluginStatusArgs};
use interactive::{
    AgentChoice, ChatHomeView, CommandOverlay, CredentialCommand, ModelCommand, OverlayInput,
    OverlayItem, PluginAction, PromptAction, SessionAction, ThemeCommand, TranscriptEntry,
    WorkspaceCommand,
};
use process::{command_invocation, is_cancelled_status, resolve_command};
use self_agent::{SelfAgentHost, SelfAgentHostError};
use tokio::sync::watch;
use tokio_util::sync::CancellationToken;
use workspace_overlay::WorkspaceInspection;

/// Directory holding on-disk manifests, relative to the current working dir.
const MANIFEST_DIR: &str = "manifeste";

#[tokio::main]
async fn main() -> ExitCode {
    let cli = Cli::parse();
    match run(cli).await {
        Ok(code) => code,
        Err(e) => {
            eprintln!("orchester: {e}");
            ExitCode::FAILURE
        }
    }
}

async fn run(cli: Cli) -> Result<ExitCode, CliError> {
    let Cli {
        command,
        agent,
        resume,
        model,
        json,
        agents,
        parallel,
        auto,
        prompt,
        cd,
        config,
        profile,
        no_alt_screen,
    } = cli;

    if let Some(path) = cd {
        std::env::set_current_dir(path)?;
    }
    let settings = exec::Settings::parse(model, profile, config)?;
    let tty = io::stdin().is_terminal() && io::stdout().is_terminal();

    if let Some(Command::Completion { shell }) = &command {
        clap_complete::generate(*shell, &mut Cli::command(), "orchester", &mut io::stdout());
        return Ok(ExitCode::SUCCESS);
    }

    if orchester_laufzeit::harness::orchester_home().is_none()
        && !matches!(&command, Some(Command::List | Command::Doctor(_)))
    {
        return Err(CliError::MissingOrchesterHome);
    }

    let registry = if matches!(&command, Some(Command::List | Command::Doctor(_))) {
        discover_inventory_registry()?
    } else {
        discover_registry()?
    };

    if agents.is_some() || parallel || auto {
        return Err(CliError::Usage(
            "multi-agent / --auto modes are not yet implemented",
        ));
    }

    let fork = matches!(&command, Some(Command::Fork(_)));
    let prompt = match command {
        Some(Command::Completion { .. }) => unreachable!("handled before loading the workspace"),
        Some(Command::Update { check }) => {
            let result = update::check().await;
            if check || !tty {
                render_release_check(&mut io::stdout(), &result)?;
            } else {
                offer_update_on_terminal(
                    &mut io::stdin().lock(),
                    &mut io::stdout().lock(),
                    &result,
                )?;
            }
            return Ok(if result.is_ok() {
                ExitCode::SUCCESS
            } else {
                ExitCode::FAILURE
            });
        }
        Some(Command::Review(review)) => {
            let args = args::ExecArgs {
                command: Some(args::ExecCommand::Review(review)),
                ..Default::default()
            };
            return exec::run(registry, args, settings, agent, json, resume).await;
        }
        Some(Command::Exec(args)) => {
            return exec::run(registry, args, settings, agent, json, resume).await;
        }
        Some(Command::Resume(args) | Command::Fork(args)) => {
            if resume.is_some() {
                return Err(CliError::Usage("pass a session id after resume"));
            }
            if !tty || json || agent.is_some() {
                let args = args::ExecArgs {
                    command: Some(if fork {
                        args::ExecCommand::Fork(args)
                    } else {
                        args::ExecCommand::Resume(args)
                    }),
                    skip_git_repo_check: true,
                    ..Default::default()
                };
                return exec::run(registry, args, settings, agent, json, None).await;
            }
            let (conversation, prompt) = conversation::select(args)?;
            let picker = conversation.is_none();
            let startup = Startup {
                conversation,
                prompt,
                no_alt_screen,
                picker,
                fork,
                ..Default::default()
            };
            return run_terminal_interactive(registry, settings, startup).await;
        }
        Some(Command::Agents) => {
            if !tty {
                return Err(CliError::Usage(
                    "the agent command center needs a terminal, use orchester list for scripts",
                ));
            }
            return run_terminal_interactive(
                registry,
                settings,
                Startup {
                    agents: true,
                    no_alt_screen,
                    ..Default::default()
                },
            )
            .await;
        }
        Some(Command::List) => {
            let mut out = io::stdout().lock();
            let caps = registry.list();
            if json {
                render::render_list_json(&mut out, &caps)?;
            } else {
                render::render_list(&mut out, &caps)?;
            }
            return Ok(ExitCode::SUCCESS);
        }
        Some(Command::Doctor(doctor)) => {
            let checks = registry.availability();
            let strict_failed = doctor.strict && checks.iter().any(|check| check.is_missing());
            let mut out = io::stdout().lock();
            render::render_doctor(&mut out, &checks)?;
            return Ok(if strict_failed {
                ExitCode::FAILURE
            } else {
                ExitCode::SUCCESS
            });
        }
        Some(Command::Sessions) => {
            let records = session_store().load()?;
            let conversations = conversation::recent(usize::MAX)?;
            let mut out = io::stdout().lock();
            render::render_conversations(&mut out, &conversations, json)?;
            if json {
                render::render_sessions_json(&mut out, &records)?;
            } else if conversations.is_empty() || !records.is_empty() {
                render::render_sessions(&mut out, &records)?;
            }
            return Ok(ExitCode::SUCCESS);
        }
        Some(Command::Plugin(plugin_args)) => {
            return plugin::run(&registry, plugin_args.command, json, &orchester_home())
                .map(ExitCode::from)
                .map_err(CliError::Io);
        }
        Some(Command::Config) => {
            let mut self_agent = self_agent_host()?;
            render_workspace_command(&mut self_agent, WorkspaceCommand::Config)?;
            return Ok(ExitCode::SUCCESS);
        }
        Some(Command::Login(args)) => {
            let mut self_agent = self_agent_host()?;
            render_workspace_command(
                &mut self_agent,
                WorkspaceCommand::Credential(CredentialCommand::Login {
                    provider: args.provider,
                }),
            )?;
            return Ok(ExitCode::SUCCESS);
        }
        Some(Command::Logout(args)) => {
            let mut self_agent = self_agent_host()?;
            render_workspace_command(
                &mut self_agent,
                WorkspaceCommand::Credential(CredentialCommand::Logout {
                    provider: args.provider,
                }),
            )?;
            return Ok(ExitCode::SUCCESS);
        }
        Some(Command::Run(run)) => run.prompt,
        Some(Command::Remote(args)) => {
            remote::serve(args, json).await?;
            return Ok(ExitCode::SUCCESS);
        }
        None if agent.is_none() => {
            if tty && !json && prompt.as_deref() != Some("-") {
                let startup = Startup {
                    prompt,
                    conversation: resume,
                    no_alt_screen,
                    ..Default::default()
                };
                return run_terminal_interactive(registry, settings, startup).await;
            }
            if prompt.is_none() && !json && resume.is_none() {
                let mut host = self_agent_host()?;
                settings.configure_host(&mut host)?;
                return run_line_interactive_with_host(registry, host, true).await;
            }
            let args = args::ExecArgs {
                prompt,
                skip_git_repo_check: true,
                ..Default::default()
            };
            return exec::run(registry, args, settings, None, json, resume).await;
        }
        None => prompt,
    };

    // Default mode: run one agent.
    settings.check_adapter()?;
    let model = settings.model;
    let agent = agent.ok_or(CliError::MissingAgent)?;
    let prompt = read_prompt(prompt)?;

    let conductor = Conductor::new(registry);
    let (record_task, result) =
        drive_agent_run(&conductor, &agent, prompt, resume, model, json).await?;

    if let Err(e) = record_session(&agent, &record_task, &result) {
        eprintln!("orchester: failed to record session metadata: {e}");
    }

    // In rendered mode, print a dim usage/outcome footer.
    if !json {
        let mut err = io::stderr().lock();
        let _ = writeln!(
            err,
            "\x1b[2m-> {:?} | tokens in {} / out {}\x1b[0m",
            result.outcome, result.usage.input_tokens, result.usage.output_tokens
        );
    }

    Ok(match result.outcome {
        Outcome::Success => ExitCode::SUCCESS,
        Outcome::Failed | Outcome::Cancelled => ExitCode::FAILURE,
    })
}

#[derive(Default)]
struct Startup {
    prompt: Option<String>,
    conversation: Option<String>,
    fork: bool,
    no_alt_screen: bool,
    picker: bool,
    agents: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum ModelTurnRequest {
    Approve(Box<orchester_laufzeit::harness::service::SelfAgentPendingApproval>),
    Prompt(String),
    Resume(String),
}

enum QueuedChatAction {
    Turn(ModelTurnRequest),
    Command(interactive::HomeAction),
}

#[derive(Debug, Clone)]
enum OverlayAction {
    Mention(String),
    Conversation(String, bool),
    ApprovePending(orchester_laufzeit::harness::service::SelfAgentPendingApproval),
    DenyPending(orchester_laufzeit::harness::service::SelfAgentPendingApproval),
    Close,
    Inspect(Vec<String>),
    Resume(String),
    PermissionMode(orchester_laufzeit::harness::config::PermissionMode),
    ManageProviders,
    ManageProvider(String),
    ManageModel(String, String, String),
    EditProvider(Option<String>),
    EditModel(String, String, String),
    DeleteModel(String, String),
    ConfirmDeleteModel(String, String),
    ModelOptionsModels,
    ModelOptionsEffort,
    ModelOptionsProviders,
    ModelConfigured,
    ModelProfile(String),
    ModelProvider(String),
    ModelEffort {
        target: ModelSelectionTarget,
        effort: Option<String>,
    },
    Update(update::Version),
    Theme(theme::Theme),
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum ModelSelectionTarget {
    Configured,
    Profile(String),
    Provider(String),
}

#[derive(Debug, Clone)]
struct TerminalOverlay {
    view: CommandOverlay,
    actions: Vec<OverlayAction>,
    parent: Option<Box<TerminalOverlay>>,
}

impl TerminalOverlay {
    fn report(label: &str, output: &str) -> Self {
        let cleaned = interactive::clean_transcript_text(output);
        let rows = cleaned
            .lines()
            .map(str::trim)
            .filter(|line| !line.is_empty())
            .collect::<Vec<_>>();
        let mut items = rows
            .iter()
            .map(|line| report_overlay_item(line))
            .collect::<Vec<_>>();
        if items.is_empty() {
            items.push(OverlayItem::new("No results", ""));
        }
        let mut actions = rows
            .into_iter()
            .map(|line| OverlayAction::Inspect(vec![line.to_owned()]))
            .collect::<Vec<_>>();
        if actions.is_empty() {
            actions.push(OverlayAction::Inspect(vec!["No results".into()]));
        }
        Self {
            view: CommandOverlay::new(
                format!("{label} result"),
                "This result remains visible until you close it.",
                items,
            )
            .with_footer("Up/Down select  |  Enter inspect  |  Esc close"),
            actions,
            parent: None,
        }
    }

    fn inspect(&mut self, index: usize) -> bool {
        let Some(OverlayAction::Inspect(details)) = self.actions.get(index) else {
            return false;
        };
        self.view.details = details.clone();
        true
    }

    fn error(label: &str, error: &impl std::fmt::Display) -> Self {
        Self::report(label, &format!("Error\n{error}"))
    }

    fn inspection(inspection: WorkspaceInspection) -> Self {
        let WorkspaceInspection {
            title,
            description,
            entries,
            footer,
        } = inspection;
        let mut items = Vec::with_capacity(entries.len().max(1));
        let mut actions = Vec::with_capacity(entries.len().max(1));
        for entry in entries {
            items.push(OverlayItem::new(entry.label, entry.detail).current(entry.current));
            actions.push(OverlayAction::Inspect(entry.details));
        }
        if items.is_empty() {
            items.push(OverlayItem::new("No results", ""));
            actions.push(OverlayAction::Inspect(vec![
                "No results are available for this workspace.".into(),
            ]));
        }
        Self {
            view: CommandOverlay::new(title, description, items).with_footer(footer),
            actions,
            parent: None,
        }
    }

    fn resume(catalog: &SelfAgentResumeCatalog) -> Self {
        let mut overlay = Self::inspection(workspace_overlay::resume(catalog));
        for (index, entry) in catalog.entries.iter().enumerate() {
            if entry.availability == SelfAgentResumeAvailability::Ready {
                overlay.actions[index] = OverlayAction::Resume(entry.handle.clone());
            }
        }
        overlay
    }

    fn conversations(host: &SelfAgentHost, fork: bool) -> Result<Self, CliError> {
        let catalog = host.resume_catalog()?;
        let mut overlay = Self::resume(&catalog);
        let conversations = conversation::recent(100)?;
        if conversations.is_empty() {
            if fork {
                return Err(CliError::Usage(
                    "no conversations to fork in this workspace",
                ));
            }
            return Ok(overlay);
        }
        if fork || catalog.entries.is_empty() {
            overlay.actions.clear();
            overlay.view.items.clear();
        }
        for conversation in conversations.into_iter().rev() {
            overlay
                .view
                .items
                .insert(0, OverlayItem::new(conversation.title, &conversation.id));
            overlay
                .actions
                .insert(0, OverlayAction::Conversation(conversation.id, fork));
        }
        overlay.view.title = "Resume a conversation".into();
        overlay.view.description =
            "Recent conversations and unfinished runs in this workspace".into();
        overlay.view.footer = "↑/↓ select  ·  Enter resume  ·  Esc close".into();
        if fork {
            overlay.view.title = "Fork a conversation".into();
            overlay.view.description = "Choose a conversation to branch from".into();
            overlay.view.footer = "↑/↓ select  ·  Enter fork  ·  Esc close".into();
        }
        Ok(overlay)
    }

    fn model_options(catalog: &SelfAgentModelCatalog) -> Self {
        let choice = catalog.active.choice();
        let model = choice
            .map(|item| format!("{} | {}", item.model, item.provider_name))
            .unwrap_or_else(|| "Choose a configured model or provider".into());
        let effort = choice
            .and_then(|item| item.reasoning_effort.as_deref())
            .unwrap_or("provider default");
        Self {
            view: CommandOverlay::new(
                "Model options",
                "Applies to future turns.",
                vec![
                    OverlayItem::new("Model", model),
                    OverlayItem::new("Reasoning level", effort),
                    OverlayItem::new(
                        "Provider",
                        choice
                            .map(|item| item.provider_name.as_str())
                            .unwrap_or("Choose a configured provider"),
                    ),
                    OverlayItem::new("Provider settings", "Add providers and manage their models"),
                ],
            )
            .with_footer("Up/Down select  |  Enter open  |  Esc close"),
            actions: vec![
                OverlayAction::ModelOptionsModels,
                OverlayAction::ModelOptionsEffort,
                OverlayAction::ModelOptionsProviders,
                OverlayAction::ManageProviders,
            ],
            parent: None,
        }
    }

    fn approval(pending: orchester_laufzeit::harness::service::SelfAgentPendingApproval) -> Self {
        let mut view = CommandOverlay::new(
            "Approval required",
            &pending.summary,
            vec![
                OverlayItem::new("Deny", "Do not run this action"),
                OverlayItem::new("Approve once", &pending.risk),
            ],
        )
        .with_footer("Enter confirm  |  Esc deny");
        view.details = pending.details.clone();
        Self {
            view,
            actions: vec![
                OverlayAction::DenyPending(pending.clone()),
                OverlayAction::ApprovePending(pending),
            ],
            parent: None,
        }
    }

    fn permissions(
        snapshot: &orchester_laufzeit::harness::service::SelfAgentPermissionSnapshot,
    ) -> Self {
        use orchester_laufzeit::harness::config::PermissionMode;
        let modes = [
            PermissionMode::AskForApproval,
            PermissionMode::ApproveForMe,
            PermissionMode::FullAccess,
            PermissionMode::ReadOnly,
        ];
        let items = modes
            .iter()
            .enumerate()
            .map(|(i, mode)| {
                OverlayItem::new(format!("{}. {}", i + 1, mode.label()), mode.description())
                    .current(snapshot.mode == Some(*mode))
            })
            .collect();
        Self {
            view: CommandOverlay::new("Permissions", "Applies to future turns.", items)
                .with_footer("Up/Down select  |  Enter apply  |  Esc close")
                .focus_current(),
            actions: modes
                .into_iter()
                .map(OverlayAction::PermissionMode)
                .collect(),
            parent: None,
        }
    }

    fn manage_providers(catalog: &SelfAgentModelCatalog, provider: Option<&str>) -> Self {
        let mut items = Vec::new();
        let mut actions = Vec::new();
        if let Some(provider) = provider {
            items.push(OverlayItem::new("Use provider", provider));
            actions.push(OverlayAction::ModelProvider(provider.into()));
            items.push(OverlayItem::new(
                "Edit provider",
                "Endpoint, credentials and default model",
            ));
            actions.push(OverlayAction::EditProvider(Some(provider.into())));
            items.push(OverlayItem::new(
                "Add model",
                "Add a model to this provider",
            ));
            actions.push(OverlayAction::EditModel(
                provider.into(),
                String::new(),
                String::new(),
            ));
            for model in catalog.profiles.iter().filter(|m| m.provider == provider) {
                let name = model.profile.as_deref().unwrap_or_default();
                items.push(OverlayItem::new(
                    &model.model,
                    name.strip_prefix(&format!("{provider}.")).unwrap_or(name),
                ));
                actions.push(OverlayAction::ManageModel(
                    provider.into(),
                    name.into(),
                    model.model.clone(),
                ));
            }
        } else {
            for provider in &catalog.providers {
                items.push(OverlayItem::new(
                    &provider.provider_name,
                    &provider.provider,
                ));
                actions.push(OverlayAction::ManageProvider(provider.provider.clone()));
            }
            items.push(OverlayItem::new(
                "Add provider",
                "Configure a new model provider",
            ));
            actions.push(OverlayAction::EditProvider(None));
        }
        Self {
            view: CommandOverlay::new(
                provider.unwrap_or("Provider settings"),
                "Manage provider models",
                items,
            )
            .with_footer("Enter open  |  Esc back"),
            actions,
            parent: None,
        }
    }

    fn providers(catalog: &SelfAgentModelCatalog) -> Self {
        // Reuse the model catalog's validated provider actions, including repair
        // explanations for unavailable entries; never infer IDs from labels.
        let models = Self::models(catalog);
        let skip = 1 + catalog.profiles.len();
        let mut items: Vec<_> = models.view.items.into_iter().skip(skip).collect();
        let mut actions: Vec<_> = models.actions.into_iter().skip(skip).collect();
        for (item, provider) in items.iter_mut().zip(&catalog.providers) {
            item.current = catalog
                .active
                .choice()
                .is_some_and(|choice| choice.provider == provider.provider);
        }
        if items.is_empty() {
            items.push(OverlayItem::new(
                "No providers configured",
                "Use /model add to configure a provider",
            ));
            actions.push(OverlayAction::Inspect(vec![
                "Use /model add to configure a provider.".into(),
            ]));
        }
        Self {
            view: CommandOverlay::new(
                "Select provider",
                "Choose a configured provider for future turns in this session.",
                items,
            )
            .with_footer("Up/Down select  |  Enter apply  |  Esc back")
            .focus_current(),
            actions,
            parent: None,
        }
    }

    fn models(catalog: &SelfAgentModelCatalog) -> Self {
        // Compared as a target rather than by name: a provider key is free to
        // match a profile name, and a string compare would mark the wrong row.
        let current = model_selection_current(catalog);
        let mut items =
            vec![
                OverlayItem::new("configured", "Use the model resolved from configuration")
                    .current(current.as_ref() == Some(&ModelSelectionTarget::Configured)),
            ];
        let mut actions = vec![OverlayAction::ModelConfigured];
        for choice in &catalog.profiles {
            let name = choice.profile.as_deref().unwrap_or("unnamed");
            let detail = format!(
                "{} | {} | reasoning {}",
                choice.model,
                choice.provider_name,
                choice.reasoning_effort.as_deref().unwrap_or("default")
            );
            let target = ModelSelectionTarget::Profile(name.to_owned());
            items.push(OverlayItem::new(name, detail).current(current.as_ref() == Some(&target)));
            actions.push(OverlayAction::ModelProfile(name.to_owned()));
        }
        for provider in &catalog.providers {
            let target = ModelSelectionTarget::Provider(provider.provider.clone());
            let (detail, action) = match &provider.state {
                SelfAgentProviderState::Selectable { model, wire_api } => (
                    format!("{model} | {} | {wire_api}", provider.provider_name),
                    OverlayAction::ModelProvider(provider.provider.clone()),
                ),
                // An entry that cannot be used is still listed, so Enter
                // explains what to repair instead of failing the selection.
                SelfAgentProviderState::Unavailable { path, message } => (
                    format!("unavailable | {path}"),
                    OverlayAction::Inspect(vec![format!("{path}: {message}")]),
                ),
            };
            items.push(
                OverlayItem::new(format!("provider {}", provider.provider), detail)
                    .current(current.as_ref() == Some(&target)),
            );
            actions.push(action);
        }
        Self {
            view: CommandOverlay::new(
                "Select model",
                "Choose the model used for future turns in this session.",
                items,
            )
            .with_footer("Up/Down select  |  Enter apply  |  Esc back")
            .focus_current(),
            actions,
            parent: None,
        }
    }

    fn model_efforts(target: ModelSelectionTarget, choice: &SelfAgentModelChoice) -> Self {
        const EFFORTS: [(&str, Option<&str>, &str); 8] = [
            ("default", None, "Provider default"),
            ("minimal", Some("minimal"), "Minimal reasoning"),
            ("low", Some("low"), "Light reasoning"),
            ("medium", Some("medium"), "Balanced reasoning"),
            ("high", Some("high"), "Deeper reasoning"),
            ("xhigh", Some("xhigh"), "Extended reasoning"),
            ("max", Some("max"), "Max reasoning"),
            ("ultra", Some("ultra"), "Ultra reasoning"),
        ];
        let current = choice.reasoning_effort.as_deref();
        let mut items = Vec::with_capacity(EFFORTS.len());
        let mut actions = Vec::with_capacity(EFFORTS.len());
        for (label, effort, detail) in EFFORTS {
            items.push(OverlayItem::new(label, detail).current(current == effort));
            actions.push(OverlayAction::ModelEffort {
                target: target.clone(),
                effort: effort.map(str::to_owned),
            });
        }
        if let Some(value) =
            current.filter(|value| !EFFORTS.iter().any(|(_, effort, _)| *effort == Some(value)))
        {
            items.push(OverlayItem::new(value, "Configured reasoning value").current(true));
            actions.push(OverlayAction::ModelEffort {
                target,
                effort: Some(value.to_owned()),
            });
        }
        Self {
            view: CommandOverlay::new(
                "Select reasoning effort",
                format!("{} for {}", choice.model, choice.provider_name),
                items,
            )
            .with_footer("Up/Down select  |  Enter apply  |  Esc back")
            .focus_current(),
            actions,
            parent: None,
        }
    }

    fn with_parent(mut self, parent: TerminalOverlay) -> Self {
        self.parent = Some(Box::new(parent));
        self
    }

    /// Offer the published release as a choice between installing and skipping.
    fn update_offer(status: &update::ReleaseStatus) -> Self {
        let items = vec![
            OverlayItem::new(
                "Update now",
                format!("runs `{}`", update::update_command(&status.latest)),
            ),
            OverlayItem::new("Skip", format!("keep running {}", status.running)),
        ];
        // Skipping closes rather than installing nothing, so Esc and the second
        // row mean the same thing — which is what a human expects of a footer
        // that says Esc skips.
        let actions = vec![
            OverlayAction::Update(status.latest.clone()),
            OverlayAction::Close,
        ];
        Self {
            view: CommandOverlay::new(
                format!(
                    "\u{2728} Update available! {} -> {}",
                    status.running, status.latest
                ),
                match status.notes_url() {
                    Some(notes) => format!("Release notes: {notes}"),
                    None => "A newer Orchester has been published.".into(),
                },
                items,
            )
            .with_footer("Up/Down select  |  Enter choose  |  Esc skip"),
            actions,
            parent: None,
        }
    }

    fn themes(current: theme::Theme) -> Self {
        let mut items = Vec::new();
        let mut actions = Vec::new();
        for candidate in theme::Theme::all() {
            items.push(
                OverlayItem::new(candidate.label(), candidate.name()).current(candidate == current),
            );
            actions.push(OverlayAction::Theme(candidate));
        }
        let mut overlay = Self {
            view: CommandOverlay::new(
                "Select theme",
                "Preview colors live; Esc restores the previous theme.",
                items,
            )
            .with_footer("Up/Down preview  |  Enter save  |  Esc cancel"),
            actions,
            parent: None,
        };
        overlay.view.selected = overlay
            .actions
            .iter()
            .position(|action| matches!(action, OverlayAction::Theme(theme) if *theme == current))
            .unwrap_or_default();
        overlay.refresh_theme_preview(current);
        overlay
    }

    fn refresh_theme_preview(&mut self, selected: theme::Theme) {
        self.view.details = vec![
            format!("Preview: {} ({})", selected.label(), selected.name()),
            "  accent: headings and active controls".into(),
            "  selection: current option and focus".into(),
            "  + assistant output remains readable".into(),
            "  - inactive text stays dimmed".into(),
        ];
    }
}

fn report_overlay_item(line: &str) -> OverlayItem {
    match line.split_once(':') {
        Some((label, detail)) if !label.trim().is_empty() => {
            OverlayItem::new(label.trim(), detail.trim())
        }
        _ => OverlayItem::new(line, ""),
    }
}

/// Which row of the model overlay reflects the session's selection.
///
/// A provider switch keeps the configured model, so the active choice alone
/// cannot distinguish it from the configured default; `selected_provider` is
/// the only field that can, and it therefore wins.
fn model_selection_current(catalog: &SelfAgentModelCatalog) -> Option<ModelSelectionTarget> {
    if let Some(provider) = catalog.selected_provider.as_deref() {
        return Some(ModelSelectionTarget::Provider(provider.to_owned()));
    }
    match &catalog.active {
        SelfAgentActiveModel::Configured(choice) => Some(match choice.profile.as_deref() {
            Some(name) => ModelSelectionTarget::Profile(name.to_owned()),
            None => ModelSelectionTarget::Configured,
        }),
        SelfAgentActiveModel::Unresolved { .. } | SelfAgentActiveModel::NotConfigured => None,
    }
}

fn model_effort_overlay_for_target(
    catalog: &SelfAgentModelCatalog,
    resolved: Option<&SelfAgentModelChoice>,
    target: ModelSelectionTarget,
) -> Option<TerminalOverlay> {
    let choice = match &target {
        // Both are resolved by the caller: neither has a row in `profiles`,
        // and a provider switch is only visible once it has been applied.
        ModelSelectionTarget::Configured | ModelSelectionTarget::Provider(_) => resolved.cloned(),
        ModelSelectionTarget::Profile(name) => catalog
            .active
            .choice()
            .filter(|choice| choice.profile.as_deref() == Some(name))
            .cloned()
            .or_else(|| {
                catalog
                    .profiles
                    .iter()
                    .find(|choice| choice.profile.as_deref() == Some(name))
                    .cloned()
            }),
    }?;
    Some(TerminalOverlay::model_efforts(target, &choice))
}

fn load_model_effort_overlay(
    self_agent: &SelfAgentHost,
    target: ModelSelectionTarget,
) -> Result<Option<TerminalOverlay>, SelfAgentHostError> {
    let catalog = self_agent.model_catalog()?;
    let resolved = match &target {
        ModelSelectionTarget::Configured => Some(self_agent.configured_model_choice()?),
        ModelSelectionTarget::Provider(provider) => {
            Some(self_agent.provider_model_choice(provider)?)
        }
        ModelSelectionTarget::Profile(_) => None,
    };
    Ok(model_effort_overlay_for_target(
        &catalog,
        resolved.as_ref(),
        target,
    ))
}

#[derive(Default)]
struct TerminalChatState {
    conversation: Option<String>,
    fork_on_submit: bool,
    last_reply: Option<String>,
    input: interactive::Composer,
    command_selected: usize,
    show_help: bool,
    transcript: Vec<TranscriptEntry>,
    pending: VecDeque<QueuedChatAction>,
    busy: Option<String>,
    scroll_offset: usize,
    overlay: Option<TerminalOverlay>,
    active_theme: theme::Theme,
    theme_before_overlay: Option<theme::Theme>,
}

impl TerminalChatState {
    fn open(&mut self, id: String, fork: bool) -> Result<(), CliError> {
        self.transcript = conversation::transcript(&id)?;
        self.input = interactive::Composer::default();
        self.last_reply = None;
        for entry in &self.transcript {
            match entry.role {
                interactive::TranscriptRole::User => {
                    self.input.insert(&entry.text);
                    self.input.remember_submission();
                    self.input.clear();
                }
                interactive::TranscriptRole::Assistant => {
                    self.last_reply = Some(entry.text.clone())
                }
                _ => {}
            }
        }
        self.conversation = Some(id);
        self.fork_on_submit = fork;
        if fork {
            self.append_transcript(TranscriptEntry::status(
                "Your next message starts an independent conversation.",
            ));
        }
        self.scroll_offset = 0;
        self.overlay = None;
        Ok(())
    }

    fn session_action(&mut self, command: SessionAction) -> Result<(), CliError> {
        match command {
            SessionAction::Mention => {
                let paths = changes::paths(self.input.mention_query().unwrap_or_default())?;
                if paths.is_empty() {
                    return Err(CliError::Usage("no matching files in this Git workspace"));
                }
                self.overlay = Some(TerminalOverlay {
                    view: CommandOverlay::new(
                        "Mention a file",
                        "Insert a path in the draft. File contents are not attached.",
                        paths.iter().map(|p| OverlayItem::new(p, "")).collect(),
                    )
                    .with_footer("↑/↓ select  ·  Enter insert  ·  Esc cancel"),
                    actions: paths.into_iter().map(OverlayAction::Mention).collect(),
                    parent: None,
                });
            }
            SessionAction::Fork => {
                let id = self
                    .conversation
                    .clone()
                    .ok_or(CliError::Usage("send a message before forking"))?;
                self.open(id, true)?;
            }
            SessionAction::New => {
                self.conversation = None;
                self.fork_on_submit = false;
                self.transcript.clear();
                self.last_reply = None;
                self.scroll_offset = 0;
            }
            SessionAction::Clear => {
                self.transcript.clear();
                self.scroll_offset = 0;
            }
            SessionAction::Transcript => {
                let entries = if let Some(id) = &self.conversation {
                    conversation::transcript(id)?
                } else {
                    self.transcript.clone()
                };
                let text = entries
                    .into_iter()
                    .map(|entry| {
                        let role = match entry.role {
                            interactive::TranscriptRole::User => "›",
                            interactive::TranscriptRole::Assistant => "•",
                            _ => "·",
                        };
                        format!("{role} {}", entry.text)
                    })
                    .collect::<Vec<_>>()
                    .join("\n");
                let mut overlay = TerminalOverlay::report("Transcript", &text);
                overlay.view.title = "Transcript".into();
                overlay.view.selected = overlay.view.items.len().saturating_sub(1);
                self.overlay = Some(overlay);
            }
            SessionAction::Copy => {
                let reply = self
                    .last_reply
                    .as_deref()
                    .ok_or(CliError::Usage("no assistant message to copy"))?;
                interactive::clipboard::copy(reply)?;
                self.append_transcript(TranscriptEntry::status("Copied the last answer."));
            }
            SessionAction::Diff => {
                let diff = changes::working_tree()?;
                self.append_transcript(TranscriptEntry::status(diff));
            }
        }
        Ok(())
    }

    fn exit(&self, chat: interactive::ChatSession) -> Result<ExitCode, CliError> {
        drop(chat);
        if let Some(id) = &self.conversation {
            writeln!(
                io::stderr(),
                "To continue this session, run orchester resume {id}"
            )?;
        }
        Ok(ExitCode::SUCCESS)
    }

    fn view<'a>(&'a self, choices: &'a [AgentChoice], model_status: &'a str) -> ChatHomeView<'a> {
        ChatHomeView::new(
            self.input.text(),
            choices,
            self.command_selected,
            self.show_help,
            model_status,
            &self.transcript,
            self.input.search_label().or(self.busy.as_deref()),
        )
        .with_cursor(self.input.cursor())
        .with_scroll(self.scroll_offset)
        .with_overlay(self.overlay.as_ref().map(|overlay| &overlay.view))
        .with_theme(self.active_theme)
    }

    fn clear_input(&mut self) {
        self.input.remember_submission();
        self.input.clear();
        self.command_selected = 0;
        self.show_help = false;
    }

    fn append_transcript(&mut self, entry: TranscriptEntry) {
        self.transcript.push(entry);
        self.scroll_offset = 0;
    }

    fn begin_assistant_transcript(&mut self) -> usize {
        let index = self.transcript.len();
        self.append_transcript(TranscriptEntry::assistant(String::new()));
        index
    }

    fn replace_assistant_snapshot(&mut self, index: usize, snapshot: &str) {
        let Some(entry) = self.transcript.get_mut(index) else {
            return;
        };
        if entry.role != interactive::TranscriptRole::Assistant {
            return;
        }
        let snapshot = interactive::clean_transcript_text(snapshot);
        let mut end = snapshot.len().min(orchester_modell::MAX_CONTENT_BYTES);
        while end > 0 && !snapshot.is_char_boundary(end) {
            end -= 1;
        }
        entry.text.clear();
        entry.text.push_str(&snapshot[..end]);
        self.scroll_offset = 0;
    }

    fn replace_transcript(&mut self, index: usize, entry: TranscriptEntry) {
        if let Some(current) = self.transcript.get_mut(index) {
            *current = entry;
            self.scroll_offset = 0;
        } else {
            self.append_transcript(entry);
        }
    }

    fn queue_action(&mut self, action: interactive::HomeAction) {
        match action {
            interactive::HomeAction::Submit(prompt) => {
                self.clear_input();
                self.append_transcript(TranscriptEntry::user(&prompt));
                self.pending
                    .push_back(QueuedChatAction::Turn(ModelTurnRequest::Prompt(prompt)));
            }
            interactive::HomeAction::Empty => {}
            interactive::HomeAction::Session(command) => {
                if self.input.is_command_query() {
                    self.clear_input();
                }
                self.pending.push_back(QueuedChatAction::Command(
                    interactive::HomeAction::Session(command),
                ));
            }
            interactive::HomeAction::AgentCenter => {
                self.pending.push_back(QueuedChatAction::Command(
                    interactive::HomeAction::AgentCenter,
                ));
            }
            other => {
                self.clear_input();
                self.append_transcript(TranscriptEntry::status(queued_command_label(&other)));
                self.pending.push_back(QueuedChatAction::Command(other));
            }
        }
    }

    fn queue_resume(&mut self, handle: String) {
        self.overlay = None;
        self.conversation = None;
        self.fork_on_submit = false;
        self.append_transcript(TranscriptEntry::status("Resuming selected run..."));
        self.pending
            .push_back(QueuedChatAction::Turn(ModelTurnRequest::Resume(handle)));
    }
}

enum ModelTurnResult {
    Completed(Box<Result<SelfAgentRunOutcome, SelfAgentHostError>>),
    Interrupted,
    Quit,
}

fn model_turn_redactor(
    result: Result<StreamingRedactor, SelfAgentHostError>,
) -> Result<StreamingRedactor, ModelTurnResult> {
    result.map_err(|error| ModelTurnResult::Completed(Box::new(Err(error))))
}

#[cfg(test)]
type TtyPublishHook = Arc<dyn Fn(&str) + Send + Sync>;

struct TtyEventSink {
    sender: watch::Sender<String>,
    redactor: Mutex<StreamingRedactor>,
    #[cfg(test)]
    publish_hook: Option<TtyPublishHook>,
}

impl TtyEventSink {
    fn publish(&self, snapshot: String) {
        #[cfg(test)]
        if let Some(hook) = self.publish_hook.as_ref() {
            hook(&snapshot);
        }
        let changed = self.sender.borrow().as_str() != snapshot;
        if changed {
            self.sender.send_replace(snapshot);
        }
    }
}

impl ModelEventSink for TtyEventSink {
    fn response_started(&self) {
        let Ok(mut redactor) = self.redactor.lock() else {
            return;
        };
        redactor.begin_response();
        self.publish(String::new());
        drop(redactor);
    }

    fn text_delta(&self, delta: &str) {
        let Ok(mut redactor) = self.redactor.lock() else {
            return;
        };
        let snapshot = redactor.push(delta).to_owned();
        self.publish(snapshot);
        drop(redactor);
    }

    fn response_completed(&self) {
        let Ok(mut redactor) = self.redactor.lock() else {
            return;
        };
        let snapshot = redactor.finish().to_owned();
        self.publish(snapshot);
        drop(redactor);
    }
}

/// Codex spins a braille frame while a turn runs, and the label keeps a
/// constant width so the busy row never jumps as the frames cycle.
fn busy_label(tick: usize) -> String {
    const FRAMES: [&str; 10] = [
        "\u{280b}", "\u{2819}", "\u{2839}", "\u{2838}", "\u{283c}", "\u{2834}", "\u{2826}",
        "\u{2827}", "\u{2807}", "\u{280f}",
    ];
    format!("{} Creating…", FRAMES[tick % FRAMES.len()])
}

fn queued_command_label(action: &interactive::HomeAction) -> String {
    let command = match action {
        interactive::HomeAction::Session(command) => command.name().into(),
        interactive::HomeAction::Workspace(command) => workspace_command_label(command),
        interactive::HomeAction::Plugins(PluginAction::List) => "/plugins".into(),
        interactive::HomeAction::Plugins(PluginAction::Status(name)) => {
            format!("/plugins status {name}")
        }
        interactive::HomeAction::Plugins(PluginAction::Install(name)) => {
            format!("/plugins install {name}")
        }
        interactive::HomeAction::Plugins(PluginAction::Remove(name)) => {
            format!("/plugins remove {name}")
        }
        interactive::HomeAction::AgentCenter => "Agent command center".into(),
        interactive::HomeAction::PickAgent => "/agent".into(),
        interactive::HomeAction::LaunchAgent(name) => format!("/{name}"),
        interactive::HomeAction::Update => "/update".into(),
        interactive::HomeAction::Help => "/help".into(),
        interactive::HomeAction::Quit => "/quit".into(),
        interactive::HomeAction::Submit(_) | interactive::HomeAction::Empty => "command".into(),
    };
    interactive::clean_transcript_text(&format!("Queued: {command}"))
}

fn workspace_command_label(command: &WorkspaceCommand) -> String {
    match command {
        WorkspaceCommand::Status => "/status".into(),
        WorkspaceCommand::Config => "/config".into(),
        WorkspaceCommand::Permissions => "/permissions".into(),
        WorkspaceCommand::Resume => "/resume".into(),
        WorkspaceCommand::Model(ModelCommand::Show) => "/model".into(),
        WorkspaceCommand::Model(ModelCommand::SelectProfile(name)) => format!("/model {name}"),
        WorkspaceCommand::Model(ModelCommand::SelectProvider(provider)) => {
            format!("/model provider {provider}")
        }
        WorkspaceCommand::Model(ModelCommand::UseConfigured) => "/model configured".into(),
        WorkspaceCommand::Model(ModelCommand::EditProvider(provider)) => provider
            .as_deref()
            .map(|provider| format!("/model edit {provider}"))
            .unwrap_or_else(|| "/model add".into()),
        WorkspaceCommand::Theme(_) => "/theme".into(),
        WorkspaceCommand::Credential(CredentialCommand::Login { provider }) => provider
            .as_deref()
            .map(|provider| format!("/login {provider}"))
            .unwrap_or_else(|| "/login".into()),
        WorkspaceCommand::Credential(CredentialCommand::Logout { provider }) => provider
            .as_deref()
            .map(|provider| format!("/logout {provider}"))
            .unwrap_or_else(|| "/logout".into()),
    }
}

async fn await_model_turn(
    chat: &mut interactive::ChatSession,
    self_agent: &mut SelfAgentHost,
    state: &mut TerminalChatState,
    choices: &[AgentChoice],
    model_status: &str,
    turn: ModelTurnRequest,
    assistant_index: usize,
) -> Result<ModelTurnResult, CliError> {
    let cancel = CancellationToken::new();
    let (sender, mut deltas) = watch::channel(String::new());
    let redactor = match model_turn_redactor(self_agent.streaming_redactor()) {
        Ok(redactor) => redactor,
        Err(result) => return Ok(result),
    };
    let history = if let ModelTurnRequest::Prompt(prompt) = &turn {
        let next = match conversation::Turn::begin(
            state.conversation.as_deref(),
            state.fork_on_submit,
            prompt,
            Some(model_status),
            self_agent.streaming_redactor()?,
        ) {
            Ok(next) => next,
            Err(error) => {
                state
                    .replace_transcript(assistant_index, TranscriptEntry::error(error.to_string()));
                return Ok(ModelTurnResult::Interrupted);
            }
        };
        state.conversation = Some(next.conversation);
        state.fork_on_submit = false;
        (next.records, Some(next.runtime_id))
    } else {
        (Vec::new(), None)
    };
    let sink: Arc<dyn ModelEventSink> = Arc::new(TtyEventSink {
        sender,
        redactor: Mutex::new(redactor),
        #[cfg(test)]
        publish_hook: None,
    });
    let request = async {
        match turn {
            ModelTurnRequest::Approve(pending) => self_agent
                .resolve_approval(&pending, true, cancel.clone(), Some(sink))
                .await?
                .ok_or(self_agent::SelfAgentHostError::Initialization),
            ModelTurnRequest::Prompt(prompt) => {
                self_agent
                    .submit_conversation_narrated(
                        prompt,
                        history.0,
                        history.1,
                        cancel.clone(),
                        Some(sink),
                        None,
                    )
                    .await
            }
            ModelTurnRequest::Resume(handle) => {
                self_agent
                    .resume_with_events(&handle, cancel.clone(), Some(sink))
                    .await
            }
        }
    };
    tokio::pin!(request);
    let mut tick = 0usize;
    let mut cancel_requested = false;
    let mut quit = false;
    let mut streaming = true;
    let started = std::time::Instant::now();
    let mut refresh = tokio::time::interval(Duration::from_millis(80));
    refresh.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);

    loop {
        tokio::select! {
            result = &mut request => {
                if quit {
                    return Ok(ModelTurnResult::Quit);
                }
                if cancel_requested {
                    state.replace_transcript(assistant_index, TranscriptEntry::status("Interrupted. Edit your message and try again."));
                    return Ok(ModelTurnResult::Interrupted);
                }
                let delta = deltas.borrow_and_update().clone();
                state.replace_assistant_snapshot(assistant_index, &delta);
                return Ok(ModelTurnResult::Completed(Box::new(result)));
            }
            changed = deltas.changed(), if streaming => {
                if changed.is_ok() {
                    let delta = deltas.borrow_and_update().clone();
                    state.replace_assistant_snapshot(assistant_index, &delta);
                    chat.present_view(state.view(choices, model_status))?;
                } else {
                    streaming = false;
                }
            }
            _ = refresh.tick() => {
                tick = tick.wrapping_add(1);
                state.busy = Some(if cancel_requested {
                    "Interrupting…".into()
                } else {
                    format!("{} ({}s · esc to interrupt · tab to queue)", busy_label(tick), started.elapsed().as_secs())
                });
                if !cancel_requested {
                    while let Some(input_event) = chat.try_read_input()? {
                        if interactive::interrupts_turn(&input_event) {
                            cancel.cancel();
                            cancel_requested = true;
                            break;
                        }
                        if interactive::queues_draft(&input_event, &state.input) {
                            state.queue_action(interactive::HomeAction::Submit(state.input.text().to_owned()));
                            continue;
                        }
                        let Some(action) = interactive::handle_chat_input(
                            input_event,
                            &mut state.input,
                            &mut state.command_selected,
                            &mut state.show_help,
                            &mut state.scroll_offset,
                            choices,
                            chat.viewport().0,
                        ) else {
                            continue;
                        };
                        if matches!(action, interactive::HomeAction::Quit) {
                            cancel.cancel();
                            cancel_requested = true;
                            quit = true;
                            break;
                        } else {
                            state.queue_action(action);
                        }
                    }
                }
                chat.present_view(state.view(choices, model_status))?;
            }
        }
    }
}

fn model_status_label(self_agent: &SelfAgentHost) -> String {
    self_agent
        .model_label()
        .unwrap_or_else(|_| "model unavailable".into())
}

async fn run_terminal_interactive(
    mut registry: Registry,
    settings: exec::Settings,
    startup: Startup,
) -> Result<ExitCode, CliError> {
    let mut self_agent = self_agent_host()?;
    settings.configure_host(&mut self_agent)?;
    let alternate = !startup.no_alt_screen;
    let mut chat = interactive::ChatSession::enter(alternate)?;
    let mut state = TerminalChatState {
        active_theme: theme::load_user_theme(),
        ..TerminalChatState::default()
    };

    // Both of these are expensive enough that recomputing them per keypress is
    // what made typing feel laggy: `build_agent_choices` probes every adapter
    // command against every PATH directory (times every PATHEXT suffix on
    // Windows), and `model_label` re-reads, re-parses and re-validates the user
    // configuration from disk. Cache them and refresh only when the registry or
    // the selected model actually changes.
    let mut choices = interactive::build_agent_choices(&registry);
    let mut model_status = model_status_label(&self_agent);
    let mut agents_stale = false;
    let mut model_stale = false;

    if let Some(id) = startup.conversation {
        state.open(id, startup.fork)?;
    }
    if startup.picker {
        state.overlay = Some(TerminalOverlay::conversations(&self_agent, startup.fork)?);
    }
    if startup.agents {
        state.queue_action(interactive::HomeAction::AgentCenter);
    }
    if let Some(prompt) = startup.prompt {
        state.input.insert(&prompt);
        state.queue_action(interactive::HomeAction::Submit(prompt));
    }

    loop {
        if std::mem::take(&mut agents_stale) {
            choices = interactive::build_agent_choices(&registry);
        }
        if std::mem::take(&mut model_stale) {
            model_status = model_status_label(&self_agent);
        }
        if state.overlay.is_some() {
            state.busy = None;
            chat.present_view(state.view(&choices, &model_status))?;
            let Some(key) = chat.read_key()? else {
                continue;
            };
            let overlay_input = state
                .overlay
                .as_mut()
                .and_then(|overlay| interactive::handle_overlay_key(key, &mut overlay.view));
            let Some(overlay_input) = overlay_input else {
                if let Some(theme) = state.overlay.as_ref().and_then(|overlay| {
                    overlay
                        .actions
                        .get(overlay.view.selected)
                        .and_then(|action| match action {
                            OverlayAction::Theme(theme) => Some(*theme),
                            _ => None,
                        })
                }) {
                    state.active_theme = theme;
                    if let Some(overlay) = state.overlay.as_mut() {
                        for (index, item) in overlay.view.items.iter_mut().enumerate() {
                            item.current = matches!(
                                overlay.actions.get(index),
                                Some(OverlayAction::Theme(candidate)) if *candidate == theme
                            );
                        }
                        overlay.refresh_theme_preview(theme);
                    }
                }
                continue;
            };
            match overlay_input {
                OverlayInput::Cancel => {
                    let pending = state.overlay.as_ref().and_then(|overlay| {
                        overlay.actions.iter().find_map(|action| match action {
                            OverlayAction::DenyPending(pending) => Some(pending.clone()),
                            _ => None,
                        })
                    });
                    if let Some(pending) = pending {
                        state.overlay = match self_agent
                            .resolve_approval(&pending, false, CancellationToken::new(), None)
                            .await
                        {
                            Ok(_) => None,
                            Err(e) => Some(TerminalOverlay::error("Approval", &e)),
                        };
                        continue;
                    }
                    let parent = state
                        .overlay
                        .as_mut()
                        .and_then(|overlay| overlay.parent.take());
                    if let Some(parent) = parent {
                        state.overlay = Some(*parent);
                    } else {
                        if let Some(previous) = state.theme_before_overlay.take() {
                            state.active_theme = previous;
                        }
                        state.overlay = None;
                    }
                }
                OverlayInput::Confirm(index) => {
                    let action = state
                        .overlay
                        .as_ref()
                        .and_then(|overlay| overlay.actions.get(index))
                        .cloned()
                        .unwrap_or(OverlayAction::Close);
                    match action {
                        OverlayAction::Close => state.overlay = None,
                        OverlayAction::Mention(path) => {
                            state.input.insert_mention(&path);
                            state.overlay = None;
                        }
                        OverlayAction::Inspect(_) => {
                            if let Some(overlay) = state.overlay.as_mut() {
                                overlay.inspect(index);
                            }
                        }
                        OverlayAction::Resume(handle) => state.queue_resume(handle),
                        OverlayAction::Conversation(id, fork) => {
                            if let Err(error) = state.open(id, fork) {
                                state.overlay = Some(TerminalOverlay::error("Resume", &error));
                            }
                        }
                        OverlayAction::ModelOptionsModels
                        | OverlayAction::ModelOptionsEffort
                        | OverlayAction::ModelOptionsProviders => {
                            let parent = state.overlay.take();
                            let child = match self_agent.model_catalog() {
                                Ok(catalog) => match action {
                                    OverlayAction::ModelOptionsModels => {
                                        let mut scoped = catalog.clone();
                                        if let Some(active) = catalog.active.choice() {
                                            scoped
                                                .profiles
                                                .retain(|m| m.provider == active.provider);
                                        }
                                        let count = 1 + scoped.profiles.len();
                                        let mut overlay = TerminalOverlay::models(&scoped);
                                        overlay.view.items.truncate(count);
                                        overlay.actions.truncate(count);
                                        if let Some(active) = catalog.active.choice() {
                                            overlay.view.items.push(OverlayItem::new(
                                                "Manage models",
                                                &active.provider_name,
                                            ));
                                            overlay.actions.push(OverlayAction::ManageProvider(
                                                active.provider.clone(),
                                            ));
                                        }
                                        overlay
                                    }
                                    OverlayAction::ModelOptionsProviders => {
                                        TerminalOverlay::providers(&catalog)
                                    }
                                    _ => match (
                                        model_selection_current(&catalog),
                                        catalog.active.choice(),
                                    ) {
                                        (Some(target), Some(choice)) => {
                                            TerminalOverlay::model_efforts(target, choice)
                                        }
                                        _ => TerminalOverlay::error(
                                            "/model",
                                            &"Choose an available model first",
                                        ),
                                    },
                                },
                                Err(error) => TerminalOverlay::error("/model", &error),
                            };
                            state.overlay = Some(match parent {
                                Some(parent) => child.with_parent(parent),
                                None => child,
                            });
                        }
                        OverlayAction::ApprovePending(pending) => {
                            state.overlay = None;
                            state.pending.push_front(QueuedChatAction::Turn(
                                ModelTurnRequest::Approve(Box::new(pending)),
                            ));
                        }
                        OverlayAction::DenyPending(pending) => {
                            state.overlay = Some(
                                match self_agent
                                    .resolve_approval(
                                        &pending,
                                        false,
                                        CancellationToken::new(),
                                        None,
                                    )
                                    .await
                                {
                                    Ok(_) => TerminalOverlay::report(
                                        "Action denied",
                                        "The action was not executed.",
                                    ),
                                    Err(e) => TerminalOverlay::error("Approval", &e),
                                },
                            );
                        }
                        OverlayAction::PermissionMode(mode) => {
                            state.overlay = Some(match self_agent.select_permission_mode(mode) {
                                Ok(snapshot) => TerminalOverlay::permissions(&snapshot),
                                Err(e) => TerminalOverlay::error("Permissions", &e),
                            });
                        }
                        OverlayAction::ManageProviders | OverlayAction::ManageProvider(_) => {
                            let provider = match &action {
                                OverlayAction::ManageProvider(p) => Some(p.as_str()),
                                _ => None,
                            };
                            let parent = state.overlay.take();
                            let child = match self_agent.model_catalog() {
                                Ok(c) => TerminalOverlay::manage_providers(&c, provider),
                                Err(e) => TerminalOverlay::error("/model", &e),
                            };
                            state.overlay = Some(if let Some(parent) = parent {
                                child.with_parent(parent)
                            } else {
                                child
                            });
                        }
                        OverlayAction::ManageModel(provider, name, model) => {
                            state.overlay = Some(TerminalOverlay {
                                view: CommandOverlay::new(
                                    &model,
                                    "Model settings",
                                    vec![
                                        OverlayItem::new("Use model", "Select for future turns"),
                                        OverlayItem::new("Edit model", "Change model ID"),
                                        OverlayItem::new(
                                            "Delete model",
                                            "Remove from this provider",
                                        ),
                                    ],
                                )
                                .with_footer("Enter open  |  Esc back"),
                                actions: vec![
                                    OverlayAction::ModelProfile(name.clone()),
                                    OverlayAction::EditModel(provider.clone(), name.clone(), model),
                                    OverlayAction::DeleteModel(provider, name),
                                ],
                                parent: state.overlay.take().map(Box::new),
                            });
                        }
                        OverlayAction::DeleteModel(provider, name) => {
                            state.overlay = Some(TerminalOverlay {
                                view: CommandOverlay::new(
                                    "Delete model?",
                                    &name,
                                    vec![
                                        OverlayItem::new("Cancel", "Keep this model"),
                                        OverlayItem::new("Delete", "Remove the model profile"),
                                    ],
                                ),
                                actions: vec![
                                    OverlayAction::Close,
                                    OverlayAction::ConfirmDeleteModel(provider, name),
                                ],
                                parent: state.overlay.take().map(Box::new),
                            });
                        }
                        OverlayAction::ConfirmDeleteModel(provider, name) => {
                            state.overlay = Some(
                                match self_agent.edit_model_profile(&provider, &name, None) {
                                    Ok(()) => TerminalOverlay::report("Model deleted", &name),
                                    Err(e) => TerminalOverlay::error("Delete model", &e),
                                },
                            );
                            model_stale = true;
                        }
                        OverlayAction::EditModel(provider, name, model) => {
                            drop(chat);
                            let result = (|| -> Result<String, CliError> {
                                let Some((new_name, model)) =
                                    model_manager::edit_model(&name, &model)?
                                else {
                                    return Ok("Cancelled".into());
                                };
                                let new_name = if name.is_empty() {
                                    format!("{provider}.{new_name}")
                                } else {
                                    new_name
                                };
                                if !name.is_empty() && new_name != name {
                                    return Ok("Profile name cannot be changed while editing; add a new model instead.".into());
                                }
                                if name.is_empty()
                                    && self_agent
                                        .model_catalog()?
                                        .profiles
                                        .iter()
                                        .any(|p| p.profile.as_deref() == Some(new_name.as_str()))
                                {
                                    return Ok("Profile name already exists; choose Edit model to change it.".into());
                                }
                                self_agent.edit_model_profile(
                                    &provider,
                                    &new_name,
                                    Some(&model),
                                )?;
                                Ok(format!("Saved {model} for {provider}"))
                            })();
                            chat = interactive::ChatSession::enter(alternate)?;
                            state.overlay = Some(match result {
                                Ok(text) => TerminalOverlay::report("Model settings", &text),
                                Err(e) => TerminalOverlay::error("Model settings", &e),
                            });
                            model_stale = true;
                        }
                        OverlayAction::EditProvider(provider) => {
                            drop(chat);
                            let mut rendered = Vec::new();
                            let result = render_workspace_command_to(
                                &mut self_agent,
                                WorkspaceCommand::Model(ModelCommand::EditProvider(provider)),
                                &mut rendered,
                            );
                            chat = interactive::ChatSession::enter(alternate)?;
                            state.overlay = Some(match result {
                                Ok(()) => TerminalOverlay::report(
                                    "Provider settings",
                                    &String::from_utf8_lossy(&rendered),
                                ),
                                Err(e) => TerminalOverlay::error("Provider settings", &e),
                            });
                            model_stale = true;
                        }
                        OverlayAction::ModelConfigured
                        | OverlayAction::ModelProfile(_)
                        | OverlayAction::ModelProvider(_)
                        | OverlayAction::ModelEffort { .. } => {
                            let mut rendered = Vec::new();
                            let result: Result<(), CliError> = (|| {
                                let (target, effort) = match action {
                                    OverlayAction::ModelEffort { target, effort } => {
                                        (target, effort)
                                    }
                                    action => {
                                        // Model and reasoning are independent: switching a model
                                        // keeps the session's effort, including an explicit default.
                                        let effort = self_agent
                                            .model_catalog()?
                                            .active
                                            .choice()
                                            .and_then(|choice| choice.reasoning_effort.clone());
                                        let target = match action {
                                            OverlayAction::ModelConfigured => {
                                                ModelSelectionTarget::Configured
                                            }
                                            OverlayAction::ModelProfile(name) => {
                                                ModelSelectionTarget::Profile(name)
                                            }
                                            OverlayAction::ModelProvider(provider) => {
                                                ModelSelectionTarget::Provider(provider)
                                            }
                                            _ => unreachable!(),
                                        };
                                        (target, effort)
                                    }
                                };
                                let choice = match target {
                                    ModelSelectionTarget::Configured => self_agent
                                        .select_configured_model_with_effort(effort.as_deref())?,
                                    ModelSelectionTarget::Profile(name) => self_agent
                                        .select_model_profile_with_effort(
                                            &name,
                                            effort.as_deref(),
                                        )?,
                                    ModelSelectionTarget::Provider(provider) => self_agent
                                        .select_model_provider_with_effort(
                                            &provider,
                                            effort.as_deref(),
                                        )?,
                                };
                                self_agent::render_model_selection(&mut rendered, &choice)?;
                                Ok(())
                            })();
                            model_stale = true;
                            state.overlay = Some(match result {
                                Ok(()) => TerminalOverlay::report(
                                    "/model",
                                    &String::from_utf8_lossy(&rendered),
                                ),
                                Err(error) => TerminalOverlay::error("/model", &error),
                            });
                        }
                        OverlayAction::Update(version) => {
                            // npm takes minutes on a cold cache. Without a frame
                            // drawn first the session simply stops answering,
                            // which reads as a hang rather than as work.
                            let command = update::update_command(&version);
                            state.overlay = Some(TerminalOverlay::report(
                                "/update",
                                &format!("Updating Orchester via `{command}`..."),
                            ));
                            chat.present_view(state.view(&choices, &model_status))?;
                            let mut rendered = Vec::new();
                            update::render_install(
                                &mut rendered,
                                &version,
                                &update::install(&version),
                            )?;
                            state.overlay = Some(TerminalOverlay::report(
                                "/update",
                                &String::from_utf8_lossy(&rendered),
                            ));
                        }
                        OverlayAction::Theme(selected) => match theme::persist_user_theme(selected)
                        {
                            Ok(()) => {
                                state.active_theme = selected;
                                state.theme_before_overlay = None;
                                state.overlay = Some(TerminalOverlay::report(
                                    "/theme",
                                    &format!("Theme saved\n{}", selected.label()),
                                ));
                            }
                            Err(error) => {
                                state.overlay = Some(TerminalOverlay::error("/theme", &error));
                            }
                        },
                    }
                }
            }
            continue;
        }
        if let Some(queued) = state.pending.pop_front() {
            match queued {
                QueuedChatAction::Turn(request) => {
                    let assistant_index = state.begin_assistant_transcript();
                    state.busy = Some(busy_label(0));
                    chat.present_view(state.view(&choices, &model_status))?;
                    match await_model_turn(
                        &mut chat,
                        &mut self_agent,
                        &mut state,
                        &choices,
                        &model_status,
                        request,
                        assistant_index,
                    )
                    .await?
                    {
                        ModelTurnResult::Quit => return state.exit(chat),
                        ModelTurnResult::Interrupted => {}
                        ModelTurnResult::Completed(result) => {
                            match *result {
                                Ok(outcome) => {
                                    if let orchester_laufzeit::harness::service::SelfAgentTurn::Text { text, .. } = outcome.final_turn() {
                                    let mut redactor = self_agent.streaming_redactor()?;
                                    redactor.begin_response();
                                    redactor.push(text);
                                    state.last_reply = Some(redactor.finish().to_owned());
                                }
                                    match self_agent.pending_approval(&outcome) {
                                        Ok(Some(pending)) => {
                                            state.overlay = Some(TerminalOverlay::approval(pending))
                                        }
                                        Ok(None) => {}
                                        Err(error) => {
                                            state.overlay =
                                                Some(TerminalOverlay::error("Approval", &error))
                                        }
                                    }
                                    let rendered = self_agent::render_outcome_transcript(&outcome)?;
                                    if rendered.is_empty() {
                                        state.replace_transcript(
                                            assistant_index,
                                            TranscriptEntry::status("No response returned."),
                                        );
                                    } else {
                                        state.replace_transcript(
                                            assistant_index,
                                            TranscriptEntry::assistant(rendered),
                                        );
                                    }
                                }
                                Err(error) => state.replace_transcript(
                                    assistant_index,
                                    TranscriptEntry::error(error.to_string()),
                                ),
                            }
                        }
                    }
                    state.busy = None;
                }
                QueuedChatAction::Command(action) => match action {
                    interactive::HomeAction::Quit => return state.exit(chat),
                    interactive::HomeAction::Session(command) => {
                        if let Err(error) = state.session_action(command) {
                            state.overlay = Some(TerminalOverlay::error(command.name(), &error));
                        }
                    }
                    interactive::HomeAction::Submit(prompt) => {
                        state.queue_action(interactive::HomeAction::Submit(prompt));
                    }
                    interactive::HomeAction::Workspace(command) => {
                        let label = workspace_command_label(&command);
                        match command {
                            WorkspaceCommand::Status => {
                                state.overlay = Some(match self_agent.status() {
                                    Ok(status) => TerminalOverlay::inspection(
                                        workspace_overlay::status(&status),
                                    ),
                                    Err(error) => TerminalOverlay::error(&label, &error),
                                });
                            }
                            WorkspaceCommand::Config => {
                                state.overlay = Some(match self_agent.config_view() {
                                    Ok(view) => TerminalOverlay::inspection(
                                        workspace_overlay::config(&view),
                                    ),
                                    Err(error) => TerminalOverlay::error(&label, &error),
                                });
                            }
                            WorkspaceCommand::Permissions => {
                                state.overlay = Some(match self_agent.permissions() {
                                    Ok(permissions) => TerminalOverlay::permissions(&permissions),
                                    Err(error) => TerminalOverlay::error(&label, &error),
                                });
                            }
                            WorkspaceCommand::Resume => {
                                state.overlay = Some(
                                    match TerminalOverlay::conversations(&self_agent, false) {
                                        Ok(overlay) => overlay,
                                        Err(error) => TerminalOverlay::error(&label, &error),
                                    },
                                );
                            }
                            WorkspaceCommand::Model(ModelCommand::Show) => {
                                state.overlay = Some(match self_agent.model_catalog() {
                                    Ok(catalog) => TerminalOverlay::model_options(&catalog),
                                    Err(error) => TerminalOverlay::error(&label, &error),
                                });
                            }
                            WorkspaceCommand::Model(ModelCommand::SelectProfile(name)) => {
                                state.overlay = Some(
                                    match load_model_effort_overlay(
                                        &self_agent,
                                        ModelSelectionTarget::Profile(name),
                                    ) {
                                        Ok(overlay) => overlay.unwrap_or_else(|| {
                                            TerminalOverlay::error(
                                                &label,
                                                &"selected model is unavailable",
                                            )
                                        }),
                                        Err(error) => TerminalOverlay::error(&label, &error),
                                    },
                                );
                            }
                            WorkspaceCommand::Model(ModelCommand::UseConfigured) => {
                                state.overlay = Some(
                                    match load_model_effort_overlay(
                                        &self_agent,
                                        ModelSelectionTarget::Configured,
                                    ) {
                                        Ok(overlay) => overlay.unwrap_or_else(|| {
                                            TerminalOverlay::error(
                                                &label,
                                                &"configured model is unavailable",
                                            )
                                        }),
                                        Err(error) => TerminalOverlay::error(&label, &error),
                                    },
                                );
                            }
                            WorkspaceCommand::Model(ModelCommand::SelectProvider(provider)) => {
                                state.overlay = Some(
                                    match load_model_effort_overlay(
                                        &self_agent,
                                        ModelSelectionTarget::Provider(provider),
                                    ) {
                                        Ok(overlay) => overlay.unwrap_or_else(|| {
                                            TerminalOverlay::error(
                                                &label,
                                                &"selected provider is unavailable",
                                            )
                                        }),
                                        Err(error) => TerminalOverlay::error(&label, &error),
                                    },
                                );
                            }
                            WorkspaceCommand::Model(ModelCommand::EditProvider(provider)) => {
                                // The form owns the terminal while it runs, for
                                // the same reason `/login` does: the key is read
                                // through raw mode of its own.
                                drop(chat);
                                let mut rendered = Vec::new();
                                let result = render_workspace_command_to(
                                    &mut self_agent,
                                    WorkspaceCommand::Model(ModelCommand::EditProvider(provider)),
                                    &mut rendered,
                                );
                                chat = interactive::ChatSession::enter(alternate)?;
                                // A written entry can change the active model, and
                                // a cancelled form cannot — but the flag only
                                // costs one reload, and getting it wrong leaves a
                                // stale model on the status line.
                                model_stale = true;
                                state.overlay = Some(match result {
                                    Ok(()) => TerminalOverlay::report(
                                        &label,
                                        &String::from_utf8_lossy(&rendered),
                                    ),
                                    Err(error) => TerminalOverlay::error(&label, &error),
                                });
                            }
                            WorkspaceCommand::Theme(ThemeCommand::Show) => {
                                state.theme_before_overlay = Some(state.active_theme);
                                state.overlay = Some(TerminalOverlay::themes(state.active_theme));
                            }
                            WorkspaceCommand::Theme(ThemeCommand::Select(name)) => {
                                let selected = theme::Theme::from_stored_name(&name);
                                match theme::persist_user_theme(selected) {
                                    Ok(()) => {
                                        state.active_theme = selected;
                                        state.theme_before_overlay = None;
                                        state.overlay = Some(TerminalOverlay::report(
                                            "/theme",
                                            &format!("Theme saved\n{}", selected.label()),
                                        ));
                                    }
                                    Err(error) => {
                                        state.overlay =
                                            Some(TerminalOverlay::error("/theme", &error));
                                    }
                                }
                            }
                            WorkspaceCommand::Credential(command) => {
                                drop(chat);
                                let mut rendered = Vec::new();
                                let result = render_workspace_command_to(
                                    &mut self_agent,
                                    WorkspaceCommand::Credential(command),
                                    &mut rendered,
                                );
                                chat = interactive::ChatSession::enter(alternate)?;
                                state.overlay = Some(match result {
                                    Ok(()) => TerminalOverlay::report(
                                        &label,
                                        &String::from_utf8_lossy(&rendered),
                                    ),
                                    Err(error) => TerminalOverlay::error(&label, &error),
                                });
                            }
                        }
                    }
                    interactive::HomeAction::Empty => {}
                    interactive::HomeAction::AgentCenter => match command_center::run(&mut chat)? {
                        command_center::Action::Back => {}
                        command_center::Action::Compose => {
                            state.clear_input();
                        }
                        command_center::Action::Resume(handle) => state.queue_resume(handle),
                    },
                    interactive::HomeAction::PickAgent => {
                        drop(chat);
                        let selected = interactive::select_agent_tui(&choices, None, alternate)?;
                        chat = interactive::ChatSession::enter(alternate)?;
                        if let Some(agent) = selected {
                            if agent.native_command.is_some() {
                                drop(chat);
                                let status = launch_native_agent(&agent)?;
                                chat = interactive::ChatSession::enter(alternate)?;
                                if status == NativeLaunchStatus::Cancelled {
                                    return Ok(ExitCode::from(130));
                                }
                            } else {
                                drop(chat);
                                let result = run_adapter_prompt_shell(&registry, agent).await;
                                chat = interactive::ChatSession::enter(alternate)?;
                                match result {
                                    Ok(()) => {
                                        registry = discover_registry()?;
                                        agents_stale = true;
                                    }
                                    Err(error) => state.append_transcript(TranscriptEntry::error(
                                        error.to_string(),
                                    )),
                                }
                            }
                        }
                    }
                    interactive::HomeAction::LaunchAgent(name) => {
                        let Some(agent) = choices.iter().find(|choice| choice.name == name) else {
                            state.append_transcript(TranscriptEntry::error(format!(
                                "unknown or unavailable agent `{name}`"
                            )));
                            continue;
                        };
                        if agent.native_command.is_some() {
                            drop(chat);
                            let status = launch_native_agent(agent)?;
                            chat = interactive::ChatSession::enter(alternate)?;
                            if status == NativeLaunchStatus::Cancelled {
                                return Ok(ExitCode::from(130));
                            }
                        } else {
                            drop(chat);
                            let result = run_adapter_prompt_shell(&registry, agent.clone()).await;
                            chat = interactive::ChatSession::enter(alternate)?;
                            match result {
                                Ok(()) => {
                                    registry = discover_registry()?;
                                    agents_stale = true;
                                }
                                Err(error) => state
                                    .append_transcript(TranscriptEntry::error(error.to_string())),
                            }
                        }
                    }
                    interactive::HomeAction::Plugins(action) => {
                        if matches!(&action, PluginAction::List) {
                            state.overlay = Some(TerminalOverlay::inspection(
                                workspace_overlay::plugins(&registry.plugins()),
                            ));
                            continue;
                        }
                        let result = run_plugin_command_to_transcript(
                            &registry,
                            plugin_command(action),
                            &orchester_home(),
                        );
                        match result {
                            Ok((outcome, _, error)) if outcome.failed() => {
                                let error = if error.is_empty() {
                                    "plugin command failed".into()
                                } else {
                                    error
                                };
                                state.overlay = Some(TerminalOverlay::report(
                                    "/plugins",
                                    &format!("Error\n{error}"),
                                ));
                            }
                            Ok((_, output, _)) => {
                                state.overlay = Some(TerminalOverlay::report("/plugins", &output));
                                registry = discover_registry()?;
                                agents_stale = true;
                            }
                            Err(error) => {
                                state.overlay = Some(TerminalOverlay::error("/plugins", &error));
                            }
                        }
                    }
                    interactive::HomeAction::Update => {
                        let outcome = update::check().await;
                        state.overlay = Some(update_overlay(&outcome)?);
                    }
                    interactive::HomeAction::Help => state.show_help = true,
                },
            }
            continue;
        }

        state.busy = None;
        chat.present_view(state.view(&choices, &model_status))?;
        let input_event = chat.read_input()?;
        if let Some(action) = interactive::handle_chat_input(
            input_event,
            &mut state.input,
            &mut state.command_selected,
            &mut state.show_help,
            &mut state.scroll_offset,
            &choices,
            chat.viewport().0,
        ) {
            if matches!(action, interactive::HomeAction::Quit) {
                return state.exit(chat);
            }
            state.queue_action(action);
        }
    }
}

async fn run_line_interactive_with_host(
    mut registry: Registry,
    mut self_agent: SelfAgentHost,
    render_startup: bool,
) -> Result<ExitCode, CliError> {
    let mut choices = interactive::build_agent_choices(&registry);
    let stdin = io::stdin();
    let mut input = stdin.lock();

    if render_startup {
        let mut out = io::stdout().lock();
        let model_status = self_agent
            .model_label()
            .unwrap_or_else(|_| "model unavailable".into());
        interactive::render_line_startup_home(&mut out, &model_status)?;
    } else {
        let mut out = io::stdout().lock();
        interactive::render_line_continue_prompt(&mut out)?;
    }

    let mut received_input = false;
    let mut had_error = false;
    let mut conversation = None;
    let mut fork = false;
    let mut initial_agent = loop {
        let Some(line) = interactive::read_startup_line(&mut input)? else {
            return Ok(if had_error {
                ExitCode::FAILURE
            } else if received_input {
                ExitCode::SUCCESS
            } else {
                ExitCode::from(2)
            });
        };
        received_input = true;
        match interactive::parse_home_action(&line, &choices) {
            interactive::HomeAction::Session(command) => match command {
                SessionAction::New => {
                    fork = false;
                    conversation = None;
                }
                SessionAction::Fork => {
                    if conversation.is_some() {
                        fork = true;
                        writeln!(
                            io::stdout(),
                            "Your next message starts an independent conversation."
                        )?;
                    } else {
                        writeln!(io::stdout(), "Send a message before forking.")?;
                    }
                }
                SessionAction::Mention => {
                    writeln!(io::stdout(), "/mention requires an interactive terminal.")?
                }
                SessionAction::Clear => {}
                SessionAction::Diff => writeln!(
                    io::stdout(),
                    "{}",
                    interactive::clean_transcript_text(&changes::working_tree()?)
                )?,
                SessionAction::Transcript => {
                    if let Some(id) = conversation.as_deref() {
                        for entry in conversation::transcript(id)? {
                            writeln!(
                                io::stdout(),
                                "{}",
                                interactive::clean_transcript_text(&entry.text)
                            )?;
                        }
                    }
                }
                SessionAction::Copy => {
                    writeln!(io::stdout(), "/copy requires an interactive terminal.")?
                }
            },
            interactive::HomeAction::AgentCenter => {
                writeln!(
                    io::stdout(),
                    "Agent command center requires an interactive terminal."
                )?;
            }
            interactive::HomeAction::PickAgent => {
                let mut out = io::stdout().lock();
                break interactive::select_agent_line(&mut input, &mut out, &choices, None)?;
            }
            interactive::HomeAction::LaunchAgent(name) => {
                break choices
                    .iter()
                    .find(|choice| choice.name == name && choice.is_available())
                    .cloned();
            }
            interactive::HomeAction::Quit => return Ok(ExitCode::SUCCESS),
            interactive::HomeAction::Help => {
                let mut out = io::stdout().lock();
                interactive::render_help(&mut out)?;
                interactive::render_line_continue_prompt(&mut out)?;
            }
            interactive::HomeAction::Plugins(action) => {
                let outcome =
                    plugin::run(&registry, plugin_command(action), false, &orchester_home())?;
                // A mutation that was rejected must still reach the caller as a
                // failing exit status, so only a successful command returns to
                // the prompt.
                if outcome.failed() {
                    return Ok(ExitCode::from(outcome));
                }
                // Install and remove change what is on disk, so the home must
                // re-read it rather than keep serving the startup snapshot.
                registry = discover_registry()?;
                choices = interactive::build_agent_choices(&registry);
                let mut out = io::stdout().lock();
                interactive::render_line_continue_prompt(&mut out)?;
            }
            interactive::HomeAction::Update => {
                let outcome = update::check().await;
                let mut out = io::stdout().lock();
                offer_update_on_terminal(&mut input, &mut out, &outcome)?;
                interactive::render_line_continue_prompt(&mut out)?;
            }
            interactive::HomeAction::Workspace(command) => {
                render_workspace_command(&mut self_agent, command)?;
                let mut out = io::stdout().lock();
                interactive::render_line_continue_prompt(&mut out)?;
            }
            interactive::HomeAction::Submit(prompt) => {
                let run = async {
                    let turn = conversation::Turn::begin(
                        conversation.as_deref(),
                        fork,
                        &prompt,
                        self_agent.model_label().ok().as_deref(),
                        self_agent.streaming_redactor()?,
                    )?;
                    conversation = Some(turn.conversation);
                    fork = false;
                    self_agent
                        .submit_conversation_narrated(
                            prompt,
                            turn.records,
                            Some(turn.runtime_id),
                            CancellationToken::new(),
                            None,
                            None,
                        )
                        .await
                        .map_err(CliError::from)
                };
                match run.await {
                    Ok(outcome) => {
                        let mut out = io::stdout().lock();
                        self_agent::render_outcome(&mut out, &outcome)?;
                        interactive::render_line_continue_prompt(&mut out)?;
                    }
                    Err(error) => {
                        had_error = true;
                        let mut err = io::stderr().lock();
                        writeln!(err, "orchester: {error}")?;
                        drop(err);
                        let mut out = io::stdout().lock();
                        interactive::render_line_continue_prompt(&mut out)?;
                    }
                }
            }
            interactive::HomeAction::Empty => return Ok(ExitCode::from(2)),
        }
    };

    let Some(mut agent) = initial_agent.take() else {
        return Ok(ExitCode::SUCCESS);
    };

    let mut conductor = Conductor::new(registry);
    let mut sessions: HashMap<String, String> = HashMap::new();

    loop {
        let resume = agent
            .supports_resume
            .then(|| sessions.get(&agent.name).map(String::as_str))
            .flatten();

        let action = {
            let mut out = io::stdout().lock();
            interactive::read_prompt_action(&mut input, &mut out, &agent, resume, &choices)?
        };

        match action {
            PromptAction::Run(prompt) => {
                let resume = resume.map(str::to_owned);
                {
                    let mut out = io::stdout().lock();
                    interactive::render_run_header(&mut out, &agent, resume.as_deref())?;
                }

                let (record_task, result) =
                    match drive_agent_run(&conductor, &agent.name, prompt, resume, None, false)
                        .await
                    {
                        Ok(run) => run,
                        Err(e) => {
                            eprintln!("orchester: {e}");
                            continue;
                        }
                    };

                if let Err(e) = record_session(&agent.name, &record_task, &result) {
                    eprintln!("orchester: failed to record session metadata: {e}");
                }
                if agent.supports_resume {
                    if let Some(session_id) = result.session_id.clone() {
                        sessions.insert(agent.name.clone(), session_id);
                    }
                }

                let mut out = io::stdout().lock();
                interactive::render_run_footer(
                    &mut out,
                    result.outcome,
                    result.usage.input_tokens,
                    result.usage.output_tokens,
                )?;
            }
            PromptAction::PickAgent => {
                choices = interactive::build_agent_choices(conductor.registry());
                let maybe_agent = {
                    let mut out = io::stdout().lock();
                    interactive::select_agent_line(&mut input, &mut out, &choices, None)?
                };
                if let Some(next_agent) = maybe_agent {
                    agent = next_agent;
                }
            }
            PromptAction::LaunchAgent(name) => {
                choices = interactive::build_agent_choices(conductor.registry());
                if let Some(next_agent) = choices.iter().find(|choice| choice.name == name) {
                    agent = next_agent.clone();
                    if agent.native_command.is_some()
                        && io::stdin().is_terminal()
                        && io::stdout().is_terminal()
                        && launch_native_agent(&agent)? == NativeLaunchStatus::Cancelled
                    {
                        return Ok(ExitCode::from(130));
                    }
                } else {
                    eprintln!("orchester: unknown agent `{name}`");
                }
            }
            PromptAction::ListAgents => {
                choices = interactive::build_agent_choices(conductor.registry());
                let mut out = io::stdout().lock();
                interactive::render_agent_table(&mut out, &choices, Some(agent.name.as_str()))?;
            }
            PromptAction::Workspace(command) => {
                render_workspace_command(&mut self_agent, command)?;
            }
            PromptAction::Plugins(action) => {
                let _ = plugin::run(
                    conductor.registry(),
                    plugin_command(action),
                    false,
                    &orchester_home(),
                )?;
                conductor = Conductor::new(discover_registry()?);
                choices = interactive::build_agent_choices(conductor.registry());
            }
            PromptAction::Update => {
                let outcome = update::check().await;
                let mut out = io::stdout().lock();
                offer_update_on_terminal(&mut input, &mut out, &outcome)?;
            }
            PromptAction::Help => {
                let mut out = io::stdout().lock();
                interactive::render_help(&mut out)?;
            }
            PromptAction::Quit => return Ok(ExitCode::SUCCESS),
            PromptAction::Empty => {}
        }
    }
}

async fn run_adapter_prompt_shell(
    registry: &Registry,
    mut agent: AgentChoice,
) -> Result<(), CliError> {
    let mut choices = interactive::build_agent_choices(registry);
    let stdin = io::stdin();
    let mut input = stdin.lock();
    let mut conductor = Conductor::new(registry.clone());
    let mut sessions: HashMap<String, String> = HashMap::new();
    let mut self_agent = self_agent_host()?;

    loop {
        let resume = agent
            .supports_resume
            .then(|| sessions.get(&agent.name).map(String::as_str))
            .flatten();
        let action = {
            let mut out = io::stdout().lock();
            interactive::read_prompt_action(&mut input, &mut out, &agent, resume, &choices)?
        };

        match action {
            PromptAction::Run(prompt) => {
                let resume = resume.map(str::to_owned);
                {
                    let mut out = io::stdout().lock();
                    interactive::render_run_header(&mut out, &agent, resume.as_deref())?;
                }
                let (record_task, result) =
                    match drive_agent_run(&conductor, &agent.name, prompt, resume, None, false)
                        .await
                    {
                        Ok(run) => run,
                        Err(e) => {
                            eprintln!("orchester: {e}");
                            continue;
                        }
                    };
                if let Err(e) = record_session(&agent.name, &record_task, &result) {
                    eprintln!("orchester: failed to record session metadata: {e}");
                }
                if let Some(session_id) = result.session_id.clone() {
                    sessions.insert(agent.name.clone(), session_id);
                }
                let mut out = io::stdout().lock();
                interactive::render_run_footer(
                    &mut out,
                    result.outcome,
                    result.usage.input_tokens,
                    result.usage.output_tokens,
                )?;
            }
            PromptAction::PickAgent => return Ok(()),
            PromptAction::LaunchAgent(name) => {
                choices = interactive::build_agent_choices(conductor.registry());
                if let Some(next_agent) = choices.iter().find(|choice| choice.name == name) {
                    agent = next_agent.clone();
                    if agent.native_command.is_some() {
                        return Ok(());
                    }
                }
            }
            PromptAction::ListAgents => {
                choices = interactive::build_agent_choices(conductor.registry());
                let mut out = io::stdout().lock();
                interactive::render_agent_table(&mut out, &choices, Some(agent.name.as_str()))?;
            }
            PromptAction::Workspace(command) => {
                render_workspace_command(&mut self_agent, command)?;
            }
            PromptAction::Plugins(action) => {
                let _ = plugin::run(
                    conductor.registry(),
                    plugin_command(action),
                    false,
                    &orchester_home(),
                )?;
                conductor = Conductor::new(discover_registry()?);
                choices = interactive::build_agent_choices(conductor.registry());
            }
            PromptAction::Update => {
                let outcome = update::check().await;
                let mut out = io::stdout().lock();
                offer_update_on_terminal(&mut input, &mut out, &outcome)?;
            }
            PromptAction::Help => {
                let mut out = io::stdout().lock();
                interactive::render_help(&mut out)?;
            }
            PromptAction::Quit => return Ok(()),
            PromptAction::Empty => {}
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum NativeLaunchStatus {
    Completed,
    Cancelled,
}

fn launch_native_agent(agent: &AgentChoice) -> Result<NativeLaunchStatus, CliError> {
    let Some(command) = agent.native_command.as_deref() else {
        return Err(CliError::NativeAgentUnavailable(agent.name.clone()));
    };
    if !agent.is_available() {
        return Err(CliError::NativeAgentUnavailable(agent.name.clone()));
    }

    let executable = resolve_command(command)
        .ok_or_else(|| CliError::NativeAgentUnavailable(agent.name.clone()))?;
    let invocation = command_invocation(&executable, Vec::new());

    println!(
        "\x1b[2mLaunching {} ({})...\x1b[0m",
        agent.name,
        invocation.program.display()
    );
    let mut process = ProcessCommand::new(&invocation.program);
    process.args(&invocation.args);
    for (key, value) in &invocation.envs {
        process.env(key, value);
    }
    let status = process
        .current_dir(std::env::current_dir()?)
        .stdin(Stdio::inherit())
        .stdout(Stdio::inherit())
        .stderr(Stdio::inherit())
        .status()?;

    if is_cancelled_status(&status) {
        return Ok(NativeLaunchStatus::Cancelled);
    }
    if !status.success() {
        eprintln!("orchester: {} exited with {}", agent.name, status);
    }
    Ok(NativeLaunchStatus::Completed)
}

async fn drive_agent_run(
    conductor: &Conductor,
    agent: &str,
    prompt: String,
    resume: Option<String>,
    model: Option<String>,
    json_mode: bool,
) -> Result<(Task, RunResult), CliError> {
    let mut task = Task::new(prompt, std::env::current_dir()?);
    if let Some(id) = resume {
        task = task.with_resume(id);
    }
    if let Some(model) = model {
        task = task.with_model(model);
    }
    let record_task = task.clone();

    // Render live while folding into a RunResult.
    let result = conductor
        .run_to_result(agent, task, |event| {
            let mut out = io::stdout().lock();
            let r = if json_mode {
                render::render_event_json(&mut out, event)
            } else {
                render::render_event(&mut out, event)
            };
            // A broken pipe (e.g. `| head`) shouldn't panic the run.
            let _ = r.and_then(|_| out.flush());
        })
        .await?;

    Ok((record_task, result))
}

fn record_session(agent: &str, task: &Task, result: &RunResult) -> io::Result<()> {
    session_store().append(&SessionRecord::new(agent, task, result))
}

fn session_store() -> SessionStore {
    SessionStore::new(orchester_home().join("sessions.jsonl"))
}

fn discover_registry() -> Result<Registry, CliError> {
    let project_directory = std::env::current_dir()?;
    let plugin_roots = standard_plugin_roots(orchester_home(), &project_directory)?;
    Ok(Registry::discover_with_plugin_roots(
        project_directory.join(MANIFEST_DIR),
        plugin_roots,
    ))
}

fn discover_inventory_registry() -> Result<Registry, CliError> {
    let project_directory = std::env::current_dir()?;
    let plugin_roots = match orchester_laufzeit::harness::orchester_home() {
        Some(home) => standard_plugin_roots(home, &project_directory)?
            .into_iter()
            .collect(),
        None => vec![PluginRoot::project(
            project_directory.join("node_modules").join("@orchester"),
        )],
    };
    Ok(Registry::discover_with_plugin_roots(
        project_directory.join(MANIFEST_DIR),
        plugin_roots,
    ))
}

fn plugin_command(action: PluginAction) -> PluginCommand {
    match action {
        PluginAction::List => PluginCommand::List,
        PluginAction::Status(name) => PluginCommand::Status(PluginStatusArgs { name }),
        PluginAction::Install(name) => PluginCommand::Install(PluginInstallArgs { name }),
        PluginAction::Remove(name) => PluginCommand::Remove(PluginRemoveArgs { name }),
    }
}

fn run_plugin_command_to_transcript(
    registry: &Registry,
    command: PluginCommand,
    orchester_home: &std::path::Path,
) -> io::Result<(plugin::PluginOutcome, String, String)> {
    let mut out = Vec::new();
    let mut err = Vec::new();
    let outcome = plugin::run_to(registry, command, false, orchester_home, &mut out, &mut err)?;
    let output = interactive::clean_transcript_text(&String::from_utf8_lossy(&out));
    let error = interactive::clean_transcript_text(&String::from_utf8_lossy(&err));
    Ok((outcome, output, error))
}

/// The Orchester home, resolved by the runtime so the CLI and the config
/// loader can never disagree about where Orchester keeps its files.
///
/// A home that cannot be resolved stays relative on purpose: the plugin layer
/// rejects it with a message that does not echo the offending value.
fn orchester_home() -> PathBuf {
    orchester_laufzeit::harness::orchester_home()
        .unwrap_or_else(|| PathBuf::from(orchester_laufzeit::harness::ORCHESTER_DIR))
}

fn self_agent_host() -> Result<SelfAgentHost, io::Error> {
    Ok(SelfAgentHost::for_paths(&OrchesterPaths::discover()?))
}

fn render_workspace_command(
    self_agent: &mut SelfAgentHost,
    command: WorkspaceCommand,
) -> Result<(), CliError> {
    let mut out = io::stdout().lock();
    render_workspace_command_to(self_agent, command, &mut out)
}

/// Print the outcome of a release check.
///
/// A failed check is a line, not an error: a machine that is offline has nothing
/// to fix, and `/update` must not end the session over it.
///
/// Kept separate from the check itself so the rendering stays synchronous — it
/// is called from four loops, two of which write into a buffer that becomes an
/// overlay rather than to a terminal.
fn render_release_check<W: Write>(
    out: &mut W,
    outcome: &Result<update::ReleaseStatus, update::UpdateCheckError>,
) -> Result<(), CliError> {
    match outcome {
        Ok(status) => update::render_status(out, status)?,
        Err(error) => writeln!(out, "Update check failed: {error}")?,
    }
    Ok(())
}

/// Report a release check and, when it found a newer release, offer to install
/// it on the terminal the question was asked from.
///
/// Shared by every line-based loop, and kept synchronous so no terminal lock is
/// held across an await: the caller does the network call, then hands the answer
/// here with stdin and stdout in hand.
fn offer_update_on_terminal(
    input: &mut impl BufRead,
    out: &mut impl Write,
    outcome: &Result<update::ReleaseStatus, update::UpdateCheckError>,
) -> Result<(), CliError> {
    let Ok(status) = outcome else {
        return render_release_check(out, outcome);
    };
    if !status.is_behind() {
        return render_release_check(out, outcome);
    }
    if update::prompt_update_choice(input, out, status)? == update::UpdateChoice::Skip {
        return Ok(());
    }
    update::render_install(out, &status.latest, &update::install(&status.latest))?;
    Ok(())
}

/// Turn a release check into the overlay the full-screen chat shows for it.
///
/// A check that came back current, or failed, still produces an overlay: the
/// human asked a question, and silence would read as a broken command.
fn update_overlay(
    outcome: &Result<update::ReleaseStatus, update::UpdateCheckError>,
) -> Result<TerminalOverlay, CliError> {
    if let Ok(status) = outcome {
        if status.is_behind() {
            return Ok(TerminalOverlay::update_offer(status));
        }
    }
    let mut rendered = Vec::new();
    render_release_check(&mut rendered, outcome)?;
    Ok(TerminalOverlay::report(
        "/update",
        &String::from_utf8_lossy(&rendered),
    ))
}

fn render_workspace_command_to<W: Write>(
    self_agent: &mut SelfAgentHost,
    command: WorkspaceCommand,
    out: &mut W,
) -> Result<(), CliError> {
    match command {
        WorkspaceCommand::Status => {
            let status = self_agent.status()?;
            self_agent::render_status(out, &status)?;
        }
        WorkspaceCommand::Config => {
            let view = self_agent.config_view()?;
            self_agent::render_config(out, &view)?;
        }
        WorkspaceCommand::Permissions => {
            let permissions = self_agent.permissions()?;
            self_agent::render_permissions(out, &permissions)?;
        }
        WorkspaceCommand::Resume => {
            let catalog = self_agent.resume_catalog()?;
            self_agent::render_resume(out, &catalog)?;
        }
        WorkspaceCommand::Model(ModelCommand::Show) => {
            let models = self_agent.model_catalog()?;
            self_agent::render_models(out, &models)?;
        }
        WorkspaceCommand::Model(ModelCommand::SelectProfile(name)) => {
            let selected = self_agent.select_model_profile(&name)?;
            self_agent::render_model_selection(out, &selected)?;
        }
        WorkspaceCommand::Model(ModelCommand::SelectProvider(provider)) => {
            let selected = self_agent.select_model_provider(&provider)?;
            self_agent::render_model_selection(out, &selected)?;
        }
        WorkspaceCommand::Model(ModelCommand::UseConfigured) => {
            let selected = self_agent.select_configured_model()?;
            self_agent::render_model_selection(out, &selected)?;
        }
        WorkspaceCommand::Model(ModelCommand::EditProvider(provider)) => {
            // A key that names nothing is not an error: the form opens blank
            // under it and adds the entry. Refusing would throw away the key the
            // human typed to answer a question they have already been asked.
            let defaults = match provider {
                Some(provider) => self_agent
                    .provider_draft(&provider)?
                    .unwrap_or(ProviderDraft {
                        provider,
                        ..ProviderDraft::default()
                    }),
                None => ProviderDraft::default(),
            };
            let Some(form) = interactive::prompt_provider_form(&defaults)? else {
                // The form printed this too, but on the terminal it is drawn on;
                // the caller may be about to replace that with a frame, so the
                // outcome has to reach the transcript as well.
                writeln!(out, "cancelled; nothing was written")?;
                return Ok(());
            };
            let edit = self_agent.write_provider(&form.draft, form.secret)?;
            self_agent::render_provider_written(out, &edit)?;
        }
        WorkspaceCommand::Theme(command) => render_theme_command_to(out, command)?,
        WorkspaceCommand::Credential(CredentialCommand::Login { provider }) => {
            let target = self_agent.credential_target(provider.as_deref())?;
            self_agent::render_credential_target(out, &target)?;
            // The prompt writes to the same terminal, so the stdout lock is
            // released before asking and retaken to confirm.
            let Some(secret) = interactive::prompt_secret("API key")? else {
                writeln!(out, "cancelled; nothing was stored")?;
                return Ok(());
            };
            let (update, wiring, config_path) = self_agent.store_credential(&target, secret)?;
            self_agent::render_credential_stored(out, &update, &wiring, &config_path)?;
        }
        WorkspaceCommand::Credential(CredentialCommand::Logout { provider }) => {
            let target = self_agent.credential_target(provider.as_deref())?;
            let removed = self_agent.clear_credential(&target.provider)?;
            self_agent::render_credential_cleared(out, &target.provider, removed)?;
        }
    }
    Ok(())
}

fn render_theme_command_to<W: Write>(out: &mut W, command: ThemeCommand) -> Result<(), CliError> {
    match command {
        ThemeCommand::Show => {
            writeln!(out, "Terminal themes")?;
            let current = theme::load_user_theme();
            for candidate in theme::Theme::all() {
                writeln!(
                    out,
                    "{} {} ({})",
                    if candidate == current { ">" } else { " " },
                    candidate.label(),
                    candidate.name()
                )?;
            }
            writeln!(out, "Use /theme <name> to save a theme.")?;
        }
        ThemeCommand::Select(name) => {
            let selected = theme::Theme::from_stored_name(&name);
            theme::persist_user_theme(selected)?;
            writeln!(
                out,
                "Theme saved: {} ({})",
                selected.label(),
                selected.name()
            )?;
        }
    }
    Ok(())
}

/// Resolve the prompt argument: `-` (or absent with piped stdin) reads stdin.
fn read_prompt(arg: Option<String>) -> Result<String, CliError> {
    match arg.as_deref() {
        Some("-") | None => {
            let mut buf = String::new();
            io::stdin().read_to_string(&mut buf).map_err(CliError::Io)?;
            let trimmed = buf.trim().to_string();
            if trimmed.is_empty() {
                Err(CliError::MissingPrompt)
            } else {
                Ok(trimmed)
            }
        }
        Some(p) => Ok(p.to_string()),
    }
}

#[derive(Debug, thiserror::Error)]
enum CliError {
    #[error("{0}")]
    Usage(&'static str),
    #[error(transparent)]
    History(#[from] orchester_anwendung::SessionHistoryError),
    #[error("could not resolve Orchester home; set HOME or ORCHESTER_HOME")]
    MissingOrchesterHome,
    #[error("no agent given; pass --agent <name> (or run `orchester list`)")]
    MissingAgent,
    #[error("no prompt given; pass a prompt argument or `-` to read stdin")]
    MissingPrompt,
    #[error("agent `{0}` is not available as a native interactive CLI")]
    NativeAgentUnavailable(String),
    #[error(transparent)]
    Conductor(#[from] ConductorError),
    #[error(transparent)]
    PluginRoot(#[from] PluginRootError),
    #[error(transparent)]
    SelfAgent(#[from] SelfAgentHostError),
    #[error(transparent)]
    Io(#[from] io::Error),
}

#[cfg(test)]
mod tests {
    use super::*;
    use orchester_laufzeit::harness::service::{
        SelfAgentProviderChoice, SelfAgentResumeAvailability, SelfAgentResumeCatalog,
        SelfAgentResumeEntry, SelfAgentResumeStep,
    };
    use secrecy::SecretString;
    use std::path::Path;
    use std::sync::{Condvar, Mutex as StdMutex};

    fn model_catalog(
        active: SelfAgentActiveModel,
        profiles: Vec<SelfAgentModelChoice>,
    ) -> SelfAgentModelCatalog {
        SelfAgentModelCatalog {
            active,
            profiles,
            providers: Vec::new(),
            selected_provider: None,
        }
    }

    fn provider_choice(provider: &str, state: SelfAgentProviderState) -> SelfAgentProviderChoice {
        SelfAgentProviderChoice {
            provider: provider.into(),
            provider_name: format!("{provider} API"),
            state,
        }
    }

    #[test]
    fn queued_prompt_is_recorded_before_a_busy_turn_starts() {
        let mut state = TerminalChatState {
            input: "next question".into(),
            ..TerminalChatState::default()
        };

        state.queue_action(interactive::HomeAction::Submit("next question".into()));

        assert!(state.input.is_empty());
        assert_eq!(state.transcript.len(), 1);
        assert_eq!(state.transcript[0].text, "next question");
        assert!(matches!(
            state.pending.front(),
            Some(QueuedChatAction::Turn(ModelTurnRequest::Prompt(prompt)))
                if prompt == "next question"
        ));
    }

    #[test]
    fn busy_animation_cycles_without_growing_the_label() {
        assert_eq!(busy_label(0), "⠋ Creating…");
        assert_eq!(busy_label(1), "⠙ Creating…");
        assert_eq!(busy_label(2), "⠹ Creating…");
        assert_eq!(busy_label(10), busy_label(0));
        assert!(busy_label(99).len() <= busy_label(0).len());
    }

    #[test]
    fn command_report_overlay_is_bounded_to_selectable_sanitized_rows() {
        let mut overlay = TerminalOverlay::report(
            "/status",
            "\x1b[1mSelf-agent status\x1b[0m\nmodel: gpt-test\nstate: ready",
        );

        assert_eq!(overlay.view.title, "/status result");
        assert_eq!(overlay.view.items.len(), 3);
        assert_eq!(overlay.view.items[0].label, "Self-agent status");
        assert_eq!(overlay.view.items[1].label, "model");
        assert_eq!(overlay.view.items[1].detail, "gpt-test");
        assert!(!overlay.view.items[0].label.contains('\x1b'));
        assert_eq!(overlay.actions.len(), overlay.view.items.len());
        assert!(overlay
            .actions
            .iter()
            .all(|action| matches!(action, OverlayAction::Inspect(_))));
        assert!(overlay.view.footer.contains("Enter inspect"));
        assert!(overlay.inspect(1));
        assert_eq!(overlay.view.details, vec!["model: gpt-test"]);
    }

    fn release_status(running: &str, latest: &str) -> update::ReleaseStatus {
        update::ReleaseStatus {
            running: update::Version::parse(running).expect("parses"),
            latest: update::Version::parse(latest).expect("parses"),
        }
    }

    /// Installing replaces the binary the human is running, so the offer has to
    /// appear only when there is something newer — and never as a side effect of
    /// a check that could not reach the registry.
    #[test]
    fn only_a_behind_release_offers_an_install() {
        let offer = update_overlay(&Ok(release_status("0.1.2", "0.2.0"))).expect("overlay");

        assert!(
            offer
                .view
                .title
                .contains("Update available! 0.1.2 -> 0.2.0"),
            "{}",
            offer.view.title
        );
        assert!(offer.view.items[0].detail.contains("@orchester/cli@0.2.0"));
        assert!(
            matches!(offer.actions.first(), Some(OverlayAction::Update(version)) if version.to_string() == "0.2.0")
        );
        assert!(matches!(offer.actions.get(1), Some(OverlayAction::Close)));

        for outcome in [
            Ok(release_status("0.2.0", "0.2.0")),
            Ok(release_status("0.3.0", "0.2.0")),
            Err(update::UpdateCheckError::Unreachable),
        ] {
            let overlay = update_overlay(&outcome).expect("overlay");
            assert!(
                overlay
                    .actions
                    .iter()
                    .all(|action| matches!(action, OverlayAction::Inspect(_))),
                "{outcome:?} must not offer an install"
            );
        }
    }

    #[test]
    fn resume_overlay_assigns_resume_actions_only_to_ready_rows() {
        let catalog = SelfAgentResumeCatalog {
            database_present: true,
            truncated: false,
            entries: vec![
                SelfAgentResumeEntry {
                    handle: "r-ready".into(),
                    availability: SelfAgentResumeAvailability::Ready,
                    step: SelfAgentResumeStep::StartNextStep,
                    latest: true,
                },
                SelfAgentResumeEntry {
                    handle: "r-unsupported".into(),
                    availability: SelfAgentResumeAvailability::Unsupported,
                    step: SelfAgentResumeStep::StartStep,
                    latest: false,
                },
                SelfAgentResumeEntry {
                    handle: "r-approval".into(),
                    availability: SelfAgentResumeAvailability::ApprovalRequired,
                    step: SelfAgentResumeStep::AwaitApproval,
                    latest: false,
                },
                SelfAgentResumeEntry {
                    handle: "r-reconcile".into(),
                    availability: SelfAgentResumeAvailability::ReconciliationRequired,
                    step: SelfAgentResumeStep::ReconcileToolOutcome,
                    latest: false,
                },
            ],
        };

        let overlay = TerminalOverlay::resume(&catalog);

        assert_eq!(overlay.actions.len(), overlay.view.items.len());
        assert!(matches!(
            overlay.actions.first(),
            Some(OverlayAction::Resume(handle)) if handle == "r-ready"
        ));
        assert!(overlay
            .actions
            .iter()
            .skip(1)
            .all(|action| matches!(action, OverlayAction::Inspect(_))));
    }

    #[test]
    fn queued_resume_closes_the_overlay_without_adding_a_user_prompt() {
        let catalog = SelfAgentResumeCatalog {
            database_present: true,
            truncated: false,
            entries: vec![SelfAgentResumeEntry {
                handle: "r-ready".into(),
                availability: SelfAgentResumeAvailability::Ready,
                step: SelfAgentResumeStep::StartNextStep,
                latest: true,
            }],
        };
        let mut state = TerminalChatState {
            overlay: Some(TerminalOverlay::resume(&catalog)),
            ..TerminalChatState::default()
        };

        state.queue_resume("r-ready".into());

        assert!(state.overlay.is_none());
        assert_eq!(state.transcript.len(), 1);
        assert_eq!(
            state.transcript[0].role,
            interactive::TranscriptRole::Status
        );
        assert_eq!(state.transcript[0].text, "Resuming selected run...");
        assert!(matches!(
            state.pending.front(),
            Some(QueuedChatAction::Turn(ModelTurnRequest::Resume(handle)))
                if handle == "r-ready"
        ));
    }

    #[test]
    fn theme_overlay_marks_exactly_the_persisted_theme_as_current() {
        let overlay = TerminalOverlay::themes(theme::Theme::LightColorblind);

        assert_eq!(
            overlay
                .view
                .items
                .iter()
                .filter(|item| item.current)
                .map(|item| item.detail.as_str())
                .collect::<Vec<_>>(),
            vec!["light-colorblind"]
        );
        assert!(matches!(
            overlay.actions.get(4),
            Some(OverlayAction::Theme(theme::Theme::LightColorblind))
        ));
        assert_eq!(overlay.view.selected, 4);
    }

    #[test]
    fn theme_overlay_contains_a_preview_for_the_selected_palette() {
        let overlay = TerminalOverlay::themes(theme::Theme::DarkColorblind);

        assert!(overlay
            .view
            .details
            .iter()
            .any(|line| line.contains("Preview: Dark mode (colorblind-friendly)")));
        assert!(overlay
            .view
            .details
            .iter()
            .any(|line| line.contains("assistant output")));
    }

    #[test]
    fn theme_preview_refreshes_without_rebuilding_the_option_list() {
        let mut overlay = TerminalOverlay::themes(theme::Theme::Default);
        let item_count = overlay.view.items.len();

        overlay.refresh_theme_preview(theme::Theme::Light);

        assert_eq!(overlay.view.items.len(), item_count);
        assert!(overlay
            .view
            .details
            .first()
            .is_some_and(|line| line.contains("Preview: Light")));
    }

    #[test]
    fn permission_picker_offers_four_real_modes_and_marks_only_effective_mode() {
        use orchester_laufzeit::harness::config::{PermissionMode, UserConfig};
        let mut snapshot = orchester_laufzeit::harness::service::load_self_agent_permissions(
            &UserConfig::default(),
        );
        snapshot.mode = None;
        let picker = TerminalOverlay::permissions(&snapshot);
        assert_eq!(picker.view.items.len(), 4);
        assert!(picker.view.items.iter().all(|i| !i.current));
        snapshot.mode = Some(PermissionMode::ReadOnly);
        let picker = TerminalOverlay::permissions(&snapshot);
        assert!(picker.view.items[3].current);
        assert!(matches!(
            picker.actions[3],
            OverlayAction::PermissionMode(PermissionMode::ReadOnly)
        ));
    }

    #[test]
    fn model_options_separates_model_and_reasoning_and_preserves_unknown_efforts() {
        let choice = SelfAgentModelChoice {
            metadata: None,
            profile: Some("review".into()),
            provider: "relay".into(),
            provider_name: "Relay".into(),
            model: "review-model".into(),
            reasoning_effort: Some("custom-budget".into()),
            plan_reasoning_effort: None,
            service_tier: None,
        };
        let catalog = model_catalog(
            SelfAgentActiveModel::Configured(choice.clone()),
            vec![choice.clone()],
        );
        let root = TerminalOverlay::model_options(&catalog);
        assert_eq!(root.view.items.len(), 4);
        assert_eq!(root.view.items[2].label, "Provider");
        assert!(matches!(
            root.actions[2],
            OverlayAction::ModelOptionsProviders
        ));
        assert_eq!(root.view.items[0].label, "Model");
        assert!(root.view.items[0].detail.contains("review-model"));
        assert_eq!(root.view.items[1].detail, "custom-budget");
        assert!(matches!(root.actions[1], OverlayAction::ModelOptionsEffort));
        let target = model_selection_current(&catalog).unwrap();
        let efforts = TerminalOverlay::model_efforts(target, &choice).with_parent(root);
        assert_eq!(
            efforts.view.items[efforts.view.selected].label,
            "custom-budget"
        );
        assert!(efforts.view.items.iter().any(|item| item.label == "max"));
        assert!(efforts
            .view
            .items
            .iter()
            .any(|item| item.label == "minimal"));
        assert!(
            matches!(efforts.actions.last(), Some(OverlayAction::ModelEffort {
            target: ModelSelectionTarget::Profile(profile), effort: Some(effort)
        }) if profile == "review" && effort == "custom-budget")
        );
        assert_eq!(efforts.parent.unwrap().view.title, "Model options");
    }

    #[test]
    fn model_overlay_applies_a_model_independently_of_effort() {
        let catalog = model_catalog(
            SelfAgentActiveModel::Configured(
                orchester_laufzeit::harness::service::SelfAgentModelChoice {
                    metadata: None,
                    profile: None,
                    provider: "openai".into(),
                    provider_name: "OpenAI".into(),
                    model: "gpt-test".into(),
                    reasoning_effort: Some("high".into()),
                    plan_reasoning_effort: None,
                    service_tier: None,
                },
            ),
            Vec::new(),
        );

        let overlay = TerminalOverlay::models(&catalog);

        assert!(overlay.view.footer.contains("Enter apply"));
    }

    #[test]
    fn model_overlay_lists_providers_and_marks_the_selected_one() {
        let mut catalog = model_catalog(
            SelfAgentActiveModel::Configured(SelfAgentModelChoice {
                metadata: None,
                profile: None,
                provider: "relay".into(),
                provider_name: "relay API".into(),
                model: "gpt-test".into(),
                reasoning_effort: None,
                plan_reasoning_effort: None,
                service_tier: None,
            }),
            Vec::new(),
        );
        catalog.providers = vec![
            provider_choice(
                "openai",
                SelfAgentProviderState::Selectable {
                    model: "gpt-test".into(),
                    wire_api: "responses".into(),
                },
            ),
            provider_choice(
                "relay",
                SelfAgentProviderState::Selectable {
                    model: "gpt-test".into(),
                    wire_api: "anthropic".into(),
                },
            ),
        ];
        catalog.selected_provider = Some("relay".into());

        let overlay = TerminalOverlay::models(&catalog);

        assert_eq!(
            overlay
                .view
                .items
                .iter()
                .filter(|item| item.current)
                .map(|item| item.label.as_str())
                .collect::<Vec<_>>(),
            vec!["provider relay"]
        );
        let providers = TerminalOverlay::providers(&catalog);
        assert_eq!(providers.view.items.len(), 2);
        assert_eq!(
            providers.view.items[providers.view.selected].label,
            "provider relay"
        );
        assert!(
            matches!(&providers.actions[0], OverlayAction::ModelProvider(id) if id == "openai")
        );
        // A provider switch keeps the configured model, so the configured row
        // must not also read as current.
        assert!(!overlay.view.items[0].current);
        assert!(overlay.view.items[1].detail.contains("responses"));
        assert!(matches!(
            overlay.actions.last(),
            Some(OverlayAction::ModelProvider(provider)) if provider == "relay"
        ));
    }

    #[test]
    fn provider_menu_has_empty_guidance_and_returns_to_options() {
        let catalog = model_catalog(SelfAgentActiveModel::NotConfigured, Vec::new());
        let overlay = TerminalOverlay::providers(&catalog)
            .with_parent(TerminalOverlay::model_options(&catalog));
        assert_eq!(overlay.view.title, "Select provider");
        assert!(overlay.view.items[0].detail.contains("/model add"));
        assert!(matches!(overlay.actions[0], OverlayAction::Inspect(_)));
        assert_eq!(overlay.parent.unwrap().view.title, "Model options");
    }

    #[test]
    fn an_unavailable_provider_explains_itself_instead_of_being_selected() {
        let mut catalog = model_catalog(SelfAgentActiveModel::NotConfigured, Vec::new());
        catalog.providers = vec![provider_choice(
            "broken",
            SelfAgentProviderState::Unavailable {
                path: "model_providers.broken.base_url".into(),
                message: "provider base URL is not configured".into(),
            },
        )];

        let overlay = TerminalOverlay::models(&catalog);

        assert!(overlay.view.items[1].detail.contains("unavailable"));
        assert!(overlay.view.items[1]
            .detail
            .contains("model_providers.broken.base_url"));
        assert!(matches!(
            overlay.actions.last(),
            Some(OverlayAction::Inspect(details))
                if details[0].contains("provider base URL is not configured")
        ));
    }

    #[test]
    fn a_provider_row_is_not_matched_by_a_profile_of_the_same_name() {
        let named = SelfAgentModelChoice {
            metadata: None,
            profile: Some("relay".into()),
            provider: "openai".into(),
            provider_name: "OpenAI".into(),
            model: "gpt-fast".into(),
            reasoning_effort: None,
            plan_reasoning_effort: None,
            service_tier: None,
        };
        let mut catalog =
            model_catalog(SelfAgentActiveModel::Configured(named.clone()), vec![named]);
        catalog.providers = vec![provider_choice(
            "relay",
            SelfAgentProviderState::Selectable {
                model: "gpt-fast".into(),
                wire_api: "responses".into(),
            },
        )];

        let overlay = TerminalOverlay::models(&catalog);

        assert!(overlay.view.items[1].current, "the profile row is current");
        assert!(
            !overlay.view.items[2].current,
            "a provider key must not inherit a profile's selection"
        );
    }

    #[test]
    fn model_effort_overlay_marks_the_catalogued_effort_and_keeps_target() {
        let choice = SelfAgentModelChoice {
            metadata: None,
            profile: Some("balanced".into()),
            provider: "openai".into(),
            provider_name: "OpenAI".into(),
            model: "gpt-test".into(),
            reasoning_effort: Some("high".into()),
            plan_reasoning_effort: None,
            service_tier: None,
        };

        let overlay = TerminalOverlay::model_efforts(
            ModelSelectionTarget::Profile("balanced".into()),
            &choice,
        );

        assert_eq!(
            overlay
                .view
                .items
                .iter()
                .filter(|item| item.current)
                .map(|item| item.label.as_str())
                .collect::<Vec<_>>(),
            vec!["high"]
        );
        assert_eq!(overlay.view.items.len(), 8);
        assert!(matches!(
            overlay.actions.get(4),
            Some(OverlayAction::ModelEffort {
                target: ModelSelectionTarget::Profile(name),
                effort: Some(effort),
            }) if name == "balanced" && effort == "high"
        ));
        assert!(overlay.view.footer.contains("Esc back"));
    }

    #[test]
    fn model_effort_overlay_uses_provider_default_when_no_effort_is_configured() {
        let choice = SelfAgentModelChoice {
            metadata: None,
            profile: None,
            provider: "openai".into(),
            provider_name: "OpenAI".into(),
            model: "gpt-test".into(),
            reasoning_effort: None,
            plan_reasoning_effort: None,
            service_tier: None,
        };

        let overlay = TerminalOverlay::model_efforts(ModelSelectionTarget::Configured, &choice);

        assert!(overlay.view.items[0].current);
        assert!(matches!(
            overlay.actions.first(),
            Some(OverlayAction::ModelEffort {
                target: ModelSelectionTarget::Configured,
                effort: None,
            })
        ));
    }

    #[test]
    fn configured_effort_picker_does_not_reuse_the_active_named_profile() {
        let configured = SelfAgentModelChoice {
            metadata: None,
            profile: None,
            provider: "openai".into(),
            provider_name: "OpenAI".into(),
            model: "gpt-default".into(),
            reasoning_effort: Some("medium".into()),
            plan_reasoning_effort: None,
            service_tier: None,
        };
        let active_profile = SelfAgentModelChoice {
            metadata: None,
            profile: Some("fast".into()),
            model: "gpt-fast".into(),
            reasoning_effort: Some("low".into()),
            ..configured.clone()
        };
        let catalog = model_catalog(
            SelfAgentActiveModel::Configured(active_profile.clone()),
            vec![active_profile],
        );

        let overlay = model_effort_overlay_for_target(
            &catalog,
            Some(&configured),
            ModelSelectionTarget::Configured,
        )
        .expect("configured picker");

        assert!(overlay.view.description.contains("gpt-default"));
        assert!(!overlay.view.description.contains("gpt-fast"));
        assert!(overlay.view.items[3].current, "medium must be current");
    }

    #[test]
    fn active_profile_effort_picker_uses_the_session_override() {
        let stored = SelfAgentModelChoice {
            metadata: None,
            profile: Some("fast".into()),
            provider: "openai".into(),
            provider_name: "OpenAI".into(),
            model: "gpt-fast".into(),
            reasoning_effort: Some("low".into()),
            plan_reasoning_effort: None,
            service_tier: None,
        };
        let mut active = stored.clone();
        active.reasoning_effort = Some("ultra".into());
        let catalog = model_catalog(SelfAgentActiveModel::Configured(active), vec![stored]);

        let overlay = model_effort_overlay_for_target(
            &catalog,
            None,
            ModelSelectionTarget::Profile("fast".into()),
        )
        .expect("profile picker");

        assert!(overlay.view.items[7].current, "ultra must be current");
        assert!(!overlay.view.items[2].current, "stored low must not win");
    }

    #[test]
    fn provider_effort_picker_uses_the_resolved_switch_not_the_catalog() {
        let active = SelfAgentModelChoice {
            metadata: None,
            profile: None,
            provider: "openai".into(),
            provider_name: "OpenAI".into(),
            model: "gpt-default".into(),
            reasoning_effort: Some("low".into()),
            plan_reasoning_effort: None,
            service_tier: None,
        };
        let switched = SelfAgentModelChoice {
            metadata: None,
            provider: "relay".into(),
            provider_name: "relay API".into(),
            reasoning_effort: Some("high".into()),
            ..active.clone()
        };
        let catalog = model_catalog(SelfAgentActiveModel::Configured(active), Vec::new());

        let overlay = model_effort_overlay_for_target(
            &catalog,
            Some(&switched),
            ModelSelectionTarget::Provider("relay".into()),
        )
        .expect("provider picker");

        // The catalog has no row for a provider switch, so the picker has to
        // describe the resolved choice the caller handed it.
        assert!(overlay.view.description.contains("relay API"));
        assert!(overlay.view.items[4].current, "high must be current");
        assert!(matches!(
            overlay.actions.first(),
            Some(OverlayAction::ModelEffort {
                target: ModelSelectionTarget::Provider(provider),
                effort: None,
            }) if provider == "relay"
        ));
    }

    #[test]
    fn model_effort_overlay_keeps_a_parent_for_escape_back_navigation() {
        let choice = SelfAgentModelChoice {
            metadata: None,
            profile: Some("balanced".into()),
            provider: "openai".into(),
            provider_name: "OpenAI".into(),
            model: "gpt-test".into(),
            reasoning_effort: Some("medium".into()),
            plan_reasoning_effort: None,
            service_tier: None,
        };
        let parent = TerminalOverlay::models(&model_catalog(
            SelfAgentActiveModel::Configured(choice.clone()),
            vec![choice.clone()],
        ));
        let child = TerminalOverlay::model_efforts(
            ModelSelectionTarget::Profile("balanced".into()),
            &choice,
        )
        .with_parent(parent);

        assert_eq!(
            child
                .parent
                .as_ref()
                .map(|parent| parent.view.title.as_str()),
            Some("Select model")
        );
    }

    #[test]
    fn command_center_navigation_does_not_pollute_conversation() {
        let mut state = TerminalChatState::default();
        state.queue_action(interactive::HomeAction::AgentCenter);
        assert!(state.transcript.is_empty());
        assert!(matches!(
            state.pending.front(),
            Some(QueuedChatAction::Command(
                interactive::HomeAction::AgentCenter
            ))
        ));
    }

    #[test]
    fn queued_workspace_command_is_recorded_with_a_sanitized_marker() {
        let mut state = TerminalChatState {
            input: "/status\x1b[31m".into(),
            ..TerminalChatState::default()
        };

        state.queue_action(interactive::HomeAction::Workspace(WorkspaceCommand::Status));

        assert_eq!(state.transcript.len(), 1);
        assert_eq!(state.transcript[0].text, "Queued: /status");
        assert!(matches!(
            state.pending.front(),
            Some(QueuedChatAction::Command(
                interactive::HomeAction::Workspace(WorkspaceCommand::Status)
            ))
        ));
    }

    #[test]
    fn streamed_snapshots_replace_one_assistant_transcript_entry() {
        let mut state = TerminalChatState::default();

        let assistant = state.begin_assistant_transcript();
        state.replace_assistant_snapshot(assistant, "hello ");
        state.replace_assistant_snapshot(assistant, "hello world");

        assert_eq!(state.transcript.len(), 1);
        assert_eq!(
            state.transcript[assistant].role,
            interactive::TranscriptRole::Assistant
        );
        assert_eq!(state.transcript[assistant].text, "hello world");
    }

    #[test]
    fn tty_event_sink_redacts_a_secret_split_across_provider_deltas() {
        let (sender, mut snapshots) = watch::channel(String::new());
        let sink = TtyEventSink {
            sender,
            redactor: Mutex::new(StreamingRedactor::new(vec![SecretString::new(
                "stream-secret-canary".to_owned().into_boxed_str(),
            )])),
            publish_hook: None,
        };

        sink.text_delta(&format!("safe {} stream-secret-", "x".repeat(80)));
        sink.text_delta("canary done");
        sink.response_completed();

        let latest = snapshots.borrow_and_update().clone();
        assert!(!latest.contains("stream-secret-canary"));
        assert!(latest.contains("[REDACTED]"));
    }

    #[test]
    fn tty_event_sink_starts_each_model_response_with_fresh_state() {
        let (sender, mut snapshots) = watch::channel(String::new());
        let sink = TtyEventSink {
            sender,
            redactor: Mutex::new(StreamingRedactor::new(Vec::new())),
            publish_hook: None,
        };

        sink.response_started();
        sink.text_delta(&format!("first response {}", "a".repeat(300)));
        sink.response_completed();
        sink.response_started();
        sink.text_delta(&format!("second response {}", "b".repeat(300)));
        sink.response_completed();

        let latest = snapshots.borrow_and_update().clone();
        assert!(latest.contains("second response"));
        assert!(!latest.contains("first response"));
    }

    #[test]
    fn tty_event_sink_keeps_only_the_latest_stream_snapshot() {
        let (sender, mut snapshots) = watch::channel(String::new());
        let sink = TtyEventSink {
            sender,
            redactor: Mutex::new(StreamingRedactor::new(Vec::new())),
            publish_hook: None,
        };

        sink.response_started();
        for index in 0..64 {
            sink.text_delta(&format!("chunk-{index:04} {}", "x".repeat(256)));
        }
        sink.response_completed();

        assert!(snapshots.has_changed().expect("open snapshot channel"));
        let latest = snapshots.borrow_and_update().clone();
        assert!(latest.contains("chunk-0000"));
        assert!(!snapshots.has_changed().expect("open snapshot channel"));
    }

    #[test]
    fn tty_event_sink_never_publishes_an_older_concurrent_snapshot_last() {
        #[derive(Default)]
        struct PublishOrder {
            first_waiting: bool,
            second_published: bool,
        }

        let (sender, snapshots) = watch::channel(String::new());
        let order = Arc::new((StdMutex::new(PublishOrder::default()), Condvar::new()));
        let hook_order = Arc::clone(&order);
        let sink = Arc::new(TtyEventSink {
            sender,
            redactor: Mutex::new(StreamingRedactor::new(Vec::new())),
            publish_hook: Some(Arc::new(move |snapshot| {
                let (state, changed) = &*hook_order;
                let mut state = state.lock().expect("publish order lock");
                if snapshot.starts_with("first") && !snapshot.contains("second") {
                    state.first_waiting = true;
                    changed.notify_all();
                    while !state.second_published {
                        let (next, timeout) = changed
                            .wait_timeout(state, Duration::from_secs(1))
                            .expect("publish order wait");
                        state = next;
                        if timeout.timed_out() {
                            break;
                        }
                    }
                } else if snapshot.contains("second") {
                    state.second_published = true;
                    changed.notify_all();
                }
            })),
        });

        let first_sink = Arc::clone(&sink);
        let first =
            std::thread::spawn(move || first_sink.text_delta(&format!("first{}", "a".repeat(128))));
        {
            let (state, changed) = &*order;
            let state = state.lock().expect("publish order lock");
            let (state, _) = changed
                .wait_timeout_while(state, Duration::from_secs(2), |state| !state.first_waiting)
                .expect("first publish wait");
            assert!(state.first_waiting, "first snapshot never reached publish");
        }

        let second_sink = Arc::clone(&sink);
        let second = std::thread::spawn(move || {
            second_sink.text_delta(&format!("second{}", "b".repeat(512)))
        });
        first.join().expect("first delta thread");
        second.join().expect("second delta thread");

        assert!(
            order.0.lock().expect("publish order lock").second_published,
            "newer snapshot never reached publish"
        );
        assert!(snapshots.borrow().contains("second"));
    }

    #[test]
    fn streaming_redactor_initialization_error_stays_inside_the_chat_turn() {
        let result = model_turn_redactor(Err(SelfAgentHostError::Initialization));

        let Err(ModelTurnResult::Completed(error)) = result else {
            panic!("initialization error escaped the chat turn");
        };
        assert!(matches!(*error, Err(SelfAgentHostError::Initialization)));
    }

    #[test]
    fn plugin_command_output_is_captured_for_the_chat_transcript() {
        let (outcome, output, error) = run_plugin_command_to_transcript(
            &Registry::new(),
            PluginCommand::List,
            Path::new("unused"),
        )
        .expect("capture plugin output");

        assert_eq!(outcome, plugin::PluginOutcome::Succeeded);
        assert_eq!(output, "no agent plugins installed");
        assert!(error.is_empty());
    }
}
