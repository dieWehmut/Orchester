//! Translate the native, already-redacted event stream for exec consumers.
//! Keep renderer diagnostics on stderr. Never mix them into the JSON lines.
use std::io::{self, IsTerminal, Write};

use orchester_protokoll::{Event, StopReason, ToolStatus, Usage};
use serde_json::{json, Value};

use crate::args::{Color, ExecArgs};
use crate::interactive::clean_transcript_text;

pub(super) struct Output {
    json: bool,
    color: bool,
    index: usize,
    active_tool: Option<String>,
    pub(super) last: Option<String>,
    failure: Option<String>,
    started: bool,
}

impl Output {
    pub(super) fn new(json: bool, args: &ExecArgs) -> Self {
        Self {
            json,
            color: match args.color {
                Color::Always => true,
                Color::Never => false,
                Color::Auto => io::stderr().is_terminal() && std::env::var_os("NO_COLOR").is_none(),
            },
            index: 0,
            active_tool: None,
            last: None,
            failure: None,
            started: false,
        }
    }

    fn progress(&self, status: &str) -> io::Result<()> {
        if self.json {
            return Ok(());
        }
        let mut out = io::stderr().lock();
        let text = clean_transcript_text(status);
        if self.color {
            writeln!(out, "\x1b[2m{text}\x1b[0m")
        } else {
            writeln!(out, "{text}")
        }
    }

    fn line(&self, value: Value) -> io::Result<()> {
        if self.json {
            let mut out = io::stdout().lock();
            writeln!(out, "{value}")?;
            out.flush()?;
        }
        Ok(())
    }

    fn item_id(&mut self) -> String {
        let id = format!("item_{}", self.index);
        self.index += 1;
        id
    }

    pub(super) fn started(&self) -> bool {
        self.started
    }

    pub(super) fn start(&mut self, id: &str) -> io::Result<()> {
        if !self.started {
            self.started = true;
            self.line(json!({"type": "thread.started", "thread_id": id}))?;
            self.line(json!({"type": "turn.started"}))?;
            self.progress(&format!("session id: {id}"))?;
        }
        Ok(())
    }

    pub(super) fn event(&mut self, event: &Event) -> io::Result<()> {
        match event {
            Event::SessionStarted { session_id } => self.start(session_id)?,
            Event::Message { text } | Event::Result { text } => self.last = Some(text.clone()),
            Event::ToolCall {
                name,
                status,
                detail,
            } => {
                let in_progress = *status == ToolStatus::InProgress;
                let id = self.active_tool.take().unwrap_or_else(|| self.item_id());
                if in_progress {
                    self.active_tool = Some(id.clone());
                }
                let kind = if in_progress {
                    "item.started"
                } else {
                    "item.completed"
                };
                self.line(json!({
                    "type": kind,
                    "item": {"id": id, "type": "tool_call", "name": name,
                             "status": status, "detail": detail},
                }))?;
                self.progress(&format!(
                    "• {name}  {}",
                    detail.as_deref().unwrap_or_default()
                ))?;
            }
            Event::FileChange { path, kind } => {
                let id = self.item_id();
                self.line(
                    json!({"type":"item.completed","item":{"id":id,"type":"file_change",
                    "changes":[{"path":path,"kind":kind}],"status":"completed"}}),
                )?;
                self.progress(&format!("• {kind:?} {path}"))?;
            }
            Event::TodoList { items } => {
                let id = self.item_id();
                self.line(json!({"type":"item.completed","item":{"id":id,"type":"todo_list","items":items}}))?;
            }
            Event::Stopped { reason } if *reason != StopReason::Succeeded => {
                self.failure.get_or_insert_with(|| match reason {
                    StopReason::AwaitingApproval => {
                        "human approval required, open /resume in the interactive CLI".to_owned()
                    }
                    _ => format!("turn stopped: {reason:?}"),
                });
            }
            Event::ApprovalRequired { .. } => self.failure = Some("human approval required".into()),
            Event::Error { message } => self.failure = Some(message.clone()),
            Event::TurnStarted
            | Event::Usage(_)
            | Event::TurnCompleted
            | Event::Stopped { .. }
            | Event::Reasoning { .. } => {}
        }
        Ok(())
    }

    pub(super) fn failed(&self, error: &str) -> io::Result<()> {
        let message = self.failure.as_deref().unwrap_or(error);
        self.line(json!({"type":"error","message":message}))?;
        self.line(json!({"type":"turn.failed","error":{"message":message}}))?;
        self.progress(&format!("error: {message}"))
    }

    pub(super) fn finish(&mut self, args: &ExecArgs, usage: Usage) -> io::Result<bool> {
        if self.failure.is_some() || self.last.is_none() {
            self.failed("no assistant message returned")?;
            return Ok(false);
        }
        let id = self.item_id();
        let text = self.last.as_deref().unwrap_or_default();
        if let Some(path) = &args.output_last_message {
            std::fs::write(path, text)?;
        }
        if self.json {
            self.line(json!({"type":"item.completed", "item":{"id":id,"type":"agent_message","text":text}}))?;
            self.line(json!({"type":"turn.completed","usage":usage}))?;
        } else {
            let mut out = io::stdout().lock();
            if out.is_terminal() {
                writeln!(out, "{}", clean_transcript_text(text))?;
            } else {
                writeln!(out, "{text}")?;
            }
            self.progress(&format!(
                "tokens used: {}",
                usage.input_tokens.saturating_add(usage.output_tokens)
            ))?;
        }
        Ok(true)
    }
}
