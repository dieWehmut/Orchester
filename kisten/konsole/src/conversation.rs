//! The CLI and desktop share a workspace-scoped history. A conversation can
//! contain many runs. Only the public conversation id belongs in JSONL/commands.

use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use orchester_anwendung::{OrchesterPaths, SessionHistory, SessionHistorySummary};
use orchester_laufzeit::harness::transcript::TranscriptRecord;
use orchester_laufzeit::harness::StreamingRedactor;
use orchester_protokoll::RunId;

use crate::args::ResumeArgs;
use crate::{CliError, TranscriptEntry};

pub(crate) fn history() -> Result<SessionHistory, CliError> {
    Ok(SessionHistory::for_paths(&OrchesterPaths::discover()?))
}

pub(crate) fn new_id() -> RunId {
    static SEQUENCE: AtomicU64 = AtomicU64::new(0);
    let timestamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default();
    RunId::from(format!(
        "cli-{:x}-{:x}-{:x}",
        timestamp.as_nanos(),
        std::process::id(),
        SEQUENCE.fetch_add(1, Ordering::Relaxed)
    ))
}

pub(crate) struct Turn {
    pub conversation: String,
    pub runtime_id: RunId,
    pub records: Vec<TranscriptRecord>,
}

impl Turn {
    pub fn begin(
        previous: Option<&str>,
        prompt: &str,
        model: Option<&str>,
        mut redactor: StreamingRedactor,
    ) -> Result<Self, CliError> {
        let history = history()?;
        let records = previous
            .map(|id| history.conversation_context(id))
            .transpose()?
            .unwrap_or_default();
        let id = new_id();
        redactor.begin_response();
        redactor.push(prompt);
        let conversation = history.begin_conversation_turn(
            &id,
            previous,
            redactor.finish(),
            model,
            records.len(),
        )?;
        Ok(Self {
            conversation,
            runtime_id: SessionHistory::planned_runtime_run_id(&id),
            records,
        })
    }
}

pub(crate) fn recent(limit: usize) -> Result<Vec<SessionHistorySummary>, CliError> {
    let history = history()?;
    let mut cursor = None;
    let mut items = Vec::new();
    loop {
        let page = history.page(cursor.as_deref(), 100)?;
        items.extend(
            page.items
                .into_iter()
                .filter(|item| item.source == "self" && item.resumable),
        );
        cursor = page.next_cursor;
        if cursor.is_none() || items.len() >= limit {
            items.truncate(limit);
            return Ok(items);
        }
    }
}

pub(crate) fn select(args: ResumeArgs) -> Result<(Option<String>, Option<String>), CliError> {
    if args.last {
        if args.session_id.is_some() && args.prompt.is_some() {
            return Err(CliError::Usage("--last takes at most one follow-up prompt"));
        }
        let id = recent(1)?
            .pop()
            .ok_or(CliError::Usage("no conversations in this workspace"))?
            .id;
        return Ok((Some(id), args.session_id.or(args.prompt)));
    }
    let Some(target) = args.session_id else {
        return Ok((None, args.prompt));
    };
    if target.starts_with("s-") {
        if let Ok(detail) = history()?.detail(&target) {
            if detail.conversation_id.is_some() {
                return Ok((Some(target), args.prompt));
            }
        }
    }
    let mut matches = recent(usize::MAX)?
        .into_iter()
        .filter(|item| item.title == target);
    let id = matches
        .next()
        .ok_or(CliError::Usage(
            "conversation not found in this workspace (use orchester resume to browse)",
        ))?
        .id;
    if matches.next().is_some() {
        return Err(CliError::Usage(
            "several conversations share that title, use the session id",
        ));
    }
    Ok((Some(id), args.prompt))
}

pub(crate) fn transcript(id: &str) -> Result<Vec<TranscriptEntry>, CliError> {
    Ok(history()?
        .conversation_context(id)?
        .into_iter()
        .filter_map(|record| match record {
            TranscriptRecord::User(text) => Some(TranscriptEntry::user(text)),
            TranscriptRecord::Assistant(text) => Some(TranscriptEntry::assistant(text)),
            _ => None,
        })
        .collect())
}
