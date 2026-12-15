//! Command-line surface for Orchester.
//! Bare prompts open the interactive composer on a terminal. Keep the legacy
//! adapter grammar separate so scripts using `run --json` retain their wire format.

use std::path::PathBuf;

use clap::{Args, Parser, Subcommand, ValueEnum};

/// Orchester CLI
#[derive(Debug, Parser)]
#[command(
    name = "orchester",
    version,
    about,
    long_about = "Orchester CLI\n\nStart an interactive session with an optional prompt. Use exec for scripts.",
    override_usage = "orchester [OPTIONS] [PROMPT]\n       orchester [OPTIONS] <COMMAND> [ARGS]"
)]
pub struct Cli {
    #[command(subcommand)]
    pub command: Option<Command>,

    /// Agent to run (e.g. `claude`, `codex`, `opencode`).
    #[arg(long, short = 'a', global = true)]
    pub agent: Option<String>,

    /// Resume a prior session by id.
    #[arg(long, global = true)]
    pub resume: Option<String>,

    /// Model to use for this session.
    #[arg(long, short = 'm', global = true)]
    pub model: Option<String>,

    /// Print events as JSONL (run retains the original Orchester event format).
    #[arg(long, global = true)]
    pub json: bool,

    /// Use this directory as the working root.
    #[arg(long, short = 'C', value_name = "DIR", global = true)]
    pub cd: Option<PathBuf>,

    /// Choose a named Orchester model profile for this invocation.
    #[arg(long, short = 'p', global = true)]
    pub profile: Option<String>,

    /// Override model, model_provider or model_reasoning_effort for this session.
    #[arg(long, short = 'c', value_name = "key=value", global = true)]
    pub config: Vec<String>,

    /// Keep the session on the main terminal screen to preserve scrollback.
    #[arg(long, global = true)]
    pub no_alt_screen: bool,

    // Preserve compatibility with early callers but don't advertise stubs.
    /// [v0.5] Run several agents at once (comma-separated).
    #[arg(long, global = true)]
    #[arg(hide = true)]
    pub agents: Option<String>,
    /// [v0.5] Run the selected agents in parallel.
    #[arg(long, global = true)]
    #[arg(hide = true)]
    pub parallel: bool,
    /// [v1.0] Let the planner choose the agent automatically.
    #[arg(long, global = true)]
    #[arg(hide = true)]
    pub auto: bool,

    /// Optional initial prompt. Use `-` to read from stdin.
    pub prompt: Option<String>,
}

#[derive(Debug, Subcommand)]
pub enum Command {
    /// Open the agent command center.
    Agents,

    /// Run Orchester non-interactively.
    #[command(visible_alias = "e")]
    Exec(ExecArgs),

    /// Review a Git patch with the native agent in read-only mode.
    Review(ReviewArgs),

    /// Generate a shell completion script.
    Completion {
        /// Shell to generate completions for.
        #[arg(value_enum, default_value = "bash")]
        shell: clap_complete::Shell,
    },

    /// Check releases and offer to update the installed CLI.
    Update {
        /// Only show the available release.
        #[arg(long)]
        check: bool,
    },

    /// Resume a conversation by id or title, show the picker, or use --last.
    Resume(ResumeArgs),

    /// Start an independent conversation from a previous native session.
    Fork(ResumeArgs),

    /// Run one adapter with a prompt.
    Run(RunArgs),

    /// List discovered adapters and their capabilities.
    List,

    /// Check local adapter availability.
    Doctor(DoctorArgs),

    /// List locally recorded session metadata.
    Sessions,

    /// Inspect and manage agent plugin packages.
    Plugin(PluginArgs),

    /// Show the resolved self-agent configuration with secrets redacted.
    Config,

    /// Store a provider API key in the OS keyring.
    Login(CredentialArgs),

    /// Forget a provider API key held in the OS keyring.
    Logout(CredentialArgs),

    /// Serve computer projects and agents for paired phones and computers.
    Remote(RemoteArgs),
}

#[derive(Debug, Args, Default)]
pub struct ExecArgs {
    #[command(subcommand)]
    pub command: Option<ExecCommand>,

    /// Read instructions from stdin when omitted or '-'. Piped text after an
    /// explicit prompt is appended in a <stdin> block.
    pub prompt: Option<String>,

    /// Save only the final assistant message to this file.
    #[arg(long, short = 'o', global = true, value_name = "FILE")]
    pub output_last_message: Option<PathBuf>,

    /// Use temporary run state and leave no Orchester conversation to resume.
    #[arg(long, global = true)]
    pub ephemeral: bool,

    /// Allow execution outside a Git repository.
    #[arg(long, global = true)]
    pub skip_git_repo_check: bool,

    /// Use the native agent's read-only or workspace-write permission policy.
    #[arg(long, short = 's', global = true, value_enum)]
    pub sandbox: Option<Sandbox>,

    /// Colorize progress on stderr.
    #[arg(long, global = true, value_enum, default_value_t)]
    pub color: Color,
}

#[derive(Debug, Clone, Copy, ValueEnum, PartialEq, Eq)]
pub enum Sandbox {
    ReadOnly,
    WorkspaceWrite,
}

#[derive(Debug, Clone, Copy, ValueEnum, Default, PartialEq, Eq)]
pub enum Color {
    Always,
    Never,
    #[default]
    Auto,
}

#[derive(Debug, Subcommand)]
pub enum ExecCommand {
    /// Continue a conversation by id, title or --last.
    Resume(ResumeArgs),
    /// Branch off a native conversation by id, title or --last.
    Fork(ResumeArgs),
    /// Review a Git patch in read-only mode.
    Review(ReviewArgs),
}

#[derive(Debug, Args)]
#[group(multiple = false)]
pub struct ReviewTarget {
    /// Review staged and unstaged changes, listing untracked paths (default).
    #[arg(long)]
    pub uncommitted: bool,
    /// Review changes from the merge base with this branch.
    #[arg(long, value_name = "BRANCH")]
    pub base: Option<String>,
    /// Review the patch from one commit.
    #[arg(long, value_name = "SHA")]
    pub commit: Option<String>,
}

#[derive(Debug, Args)]
pub struct ReviewArgs {
    #[command(flatten)]
    pub target: ReviewTarget,
    /// Optional title for the review.
    #[arg(long)]
    pub title: Option<String>,
    /// Additional review instructions. '-' reads them from stdin.
    pub prompt: Option<String>,
}

#[derive(Debug, Args)]
pub struct ResumeArgs {
    /// Id or exact conversation title. With --last this positional is a prompt.
    pub session_id: Option<String>,

    /// Optional follow-up. Use '-' to read from stdin.
    pub prompt: Option<String>,

    /// Continue the most recent conversation in this directory.
    #[arg(long)]
    pub last: bool,
}

#[derive(Debug, Args)]
pub struct RemoteArgs {
    /// Interface to listen on. Use the computer's LAN IP or 0.0.0.0 for phones.
    #[arg(long, default_value = "127.0.0.1")]
    pub bind: std::net::IpAddr,
    #[arg(long, default_value_t = 7337)]
    pub port: u16,
    /// Default project for remote agents.
    #[arg(long)]
    pub workspace: std::path::PathBuf,
    /// Additional absolute directory trees phones may browse and select projects from.
    #[arg(long)]
    pub allow_root: Vec<std::path::PathBuf>,
    /// Optional built mobile web UI directory (apps/mobile/dist).
    #[arg(long)]
    pub assets: Option<std::path::PathBuf>,
    /// Exact browser development origin to permit. Native apps do not need CORS.
    #[arg(long)]
    pub allow_origin: Vec<String>,
    /// Start with pairing closed (existing device credentials still work).
    #[arg(long)]
    pub no_pairing: bool,
}

#[derive(Debug, Args)]
pub struct CredentialArgs {
    /// Provider name. Defaults to the one the effective config marks active.
    pub provider: Option<String>,
}

#[derive(Debug, Args)]
pub struct RunArgs {
    /// The prompt. Use `-` to read the prompt from stdin.
    pub prompt: Option<String>,
}

#[derive(Debug, Args)]
pub struct DoctorArgs {
    /// Exit non-zero if any adapter command is missing.
    #[arg(long)]
    pub strict: bool,
}

#[derive(Debug, Args)]
pub struct PluginArgs {
    #[command(subcommand)]
    pub command: PluginCommand,
}

#[derive(Debug, Subcommand)]
pub enum PluginCommand {
    /// List validated plugin packages discovered at startup.
    List,
    /// Show one validated plugin package.
    Status(PluginStatusArgs),
    /// Install a validated agent plugin into Orchester's managed store.
    Install(PluginInstallArgs),
    /// Remove a receipted plugin from Orchester's managed store.
    Remove(PluginRemoveArgs),
}

#[derive(Debug, Args)]
pub struct PluginStatusArgs {
    /// Plugin name without the `@orchester/` scope.
    pub name: String,
}

#[derive(Debug, Args)]
pub struct PluginInstallArgs {
    /// Plugin name without the `@orchester/` scope.
    pub name: String,
}

#[derive(Debug, Args)]
pub struct PluginRemoveArgs {
    /// Plugin name without the `@orchester/` scope.
    pub name: String,
}

#[cfg(test)]
mod tests {
    use super::*;
    use clap::CommandFactory;

    fn provider_of(argv: &[&str]) -> Option<String> {
        match Cli::try_parse_from(argv).expect("parse").command {
            Some(Command::Login(args) | Command::Logout(args)) => args.provider,
            other => panic!("expected a credential command, got {other:?}"),
        }
    }

    #[test]
    fn credential_commands_default_to_the_active_provider() {
        assert_eq!(provider_of(&["orchester", "login"]), None);
        assert_eq!(provider_of(&["orchester", "logout"]), None);
    }

    #[test]
    fn a_named_provider_is_carried_through() {
        assert_eq!(
            provider_of(&["orchester", "login", "OpenAI"]),
            Some("OpenAI".into())
        );
    }

    #[test]
    fn a_second_positional_is_rejected_rather_than_silently_dropped() {
        // `login OpenAI sk-live-…` is a plausible typo, and accepting it would
        // leave the key in the shell history while storing nothing.
        assert!(Cli::try_parse_from(["orchester", "login", "OpenAI", "extra"]).is_err());
    }

    #[test]
    fn the_command_surface_stays_valid() {
        Cli::command().debug_assert();
    }
}
