use std::collections::{BTreeMap, HashMap};
use std::io::{self, BufRead, Write};
use std::sync::OnceLock;
use std::time::{SystemTime, UNIX_EPOCH};

mod brand;
pub(crate) mod clipboard;
mod commands;
mod composer;
mod input;
mod provider_form;
mod screen;
mod secret;

use crate::theme::{Theme, ThemePalette};
use commands::{
    command_action, matching_commands, matching_delegate_commands, parse_home_action_selected,
};
pub use commands::{
    parse_home_action, parse_prompt_action, CredentialCommand, HomeAction, ModelCommand,
    PluginAction, PromptAction, SessionAction, ThemeCommand, WorkspaceCommand,
};
pub(crate) use composer::Composer;
use composer::{prompt_prefix, ComposerFrame};
use crossterm::event::{
    self, Event as TerminalEvent, KeyCode, KeyEvent, KeyEventKind, KeyModifiers,
};
use crossterm::terminal;
use orchester_protokoll::{Capability, TaskKind};
use orchester_vertrag::{AdapterAvailability, AvailabilityStatus};
use orchester_verzeichnis::Registry;
pub use provider_form::prompt_provider_form;
use screen::{FramePresenter, TerminalSession};
pub use secret::prompt_secret;
use unicode_segmentation::UnicodeSegmentation;
use unicode_width::UnicodeWidthStr;

const DIM: &str = "\x1b[2m";
const BOLD: &str = "\x1b[1m";
const RED: &str = "\x1b[31m";
const GREEN: &str = "\x1b[32m";
const YELLOW: &str = "\x1b[33m";
const CYAN: &str = "\x1b[36m";
const RESET: &str = "\x1b[0m";
const COMPACT_PALETTE_ROWS: usize = 6;
const PALETTE_ROWS: usize = 8;
const SCROLL_PAGE_ROWS: usize = 8;
const PICKER_PANEL_ROWS: usize = 7;
const MINIMUM_CHAT_CONTENT_ROWS: usize = 6;

const PROMPT_SUGGESTIONS: [&str; 6] = [
    "Summarize recent commits",
    "Find and fix a bug in @filename",
    "Explain how <filepath> works",
    "Add tests for the current change",
    "Review my working tree",
    "Trace the cause of a failing command",
];

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AgentChoice {
    pub name: String,
    pub kinds: String,
    pub supports_resume: bool,
    pub status: AvailabilityStatus,
    pub detail: String,
    pub native_command: Option<String>,
}

impl AgentChoice {
    pub fn is_available(&self) -> bool {
        self.status != AvailabilityStatus::Missing
    }
}

#[derive(Clone, Copy)]
struct PickerView<'a> {
    width: usize,
    height: usize,
    choices: &'a [AgentChoice],
    selected: usize,
    command: &'a str,
    command_selected: usize,
    message: &'a str,
}

#[derive(Clone, Copy)]
pub(crate) struct ChatHomeView<'a> {
    pub(crate) width: usize,
    pub(crate) height: usize,
    pub(crate) input: &'a str,
    pub(crate) input_cursor: Option<usize>,
    pub(crate) choices: &'a [AgentChoice],
    pub(crate) command_selected: usize,
    pub(crate) show_help: bool,
    pub(crate) model_status: &'a str,
    pub(crate) transcript: &'a [TranscriptEntry],
    pub(crate) busy: Option<&'a str>,
    pub(crate) scroll_offset: usize,
    pub(crate) overlay: Option<&'a CommandOverlay>,
    pub(crate) theme: Theme,
}

impl<'a> ChatHomeView<'a> {
    pub(crate) fn new(
        input: &'a str,
        choices: &'a [AgentChoice],
        command_selected: usize,
        show_help: bool,
        model_status: &'a str,
        transcript: &'a [TranscriptEntry],
        busy: Option<&'a str>,
    ) -> Self {
        Self {
            width: 0,
            height: 0,
            input,
            input_cursor: None,
            choices,
            command_selected,
            show_help,
            model_status,
            transcript,
            busy,
            scroll_offset: 0,
            overlay: None,
            theme: Theme::default(),
        }
    }

    pub(crate) fn with_scroll(mut self, scroll_offset: usize) -> Self {
        self.scroll_offset = scroll_offset;
        self
    }

    pub(crate) fn with_overlay(mut self, overlay: Option<&'a CommandOverlay>) -> Self {
        self.overlay = overlay;
        self
    }

    pub(crate) fn with_theme(mut self, theme: Theme) -> Self {
        self.theme = theme;
        self
    }

    pub(crate) fn with_cursor(mut self, cursor: usize) -> Self {
        self.input_cursor = Some(cursor);
        self
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct OverlayItem {
    pub(crate) label: String,
    pub(crate) detail: String,
    pub(crate) current: bool,
}

impl OverlayItem {
    pub(crate) fn new(label: impl Into<String>, detail: impl Into<String>) -> Self {
        Self {
            label: label.into(),
            detail: detail.into(),
            current: false,
        }
    }

    pub(crate) fn current(mut self, current: bool) -> Self {
        self.current = current;
        self
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct CommandOverlay {
    pub(crate) title: String,
    pub(crate) description: String,
    pub(crate) items: Vec<OverlayItem>,
    pub(crate) selected: usize,
    pub(crate) details: Vec<String>,
    pub(crate) footer: String,
}

impl CommandOverlay {
    pub(crate) fn new(
        title: impl Into<String>,
        description: impl Into<String>,
        items: Vec<OverlayItem>,
    ) -> Self {
        Self {
            title: title.into(),
            description: description.into(),
            items,
            selected: 0,
            details: Vec::new(),
            footer: "Enter confirm  |  Esc close".into(),
        }
    }

    pub(crate) fn focus_current(mut self) -> Self {
        self.selected = self.items.iter().position(|item| item.current).unwrap_or(0);
        self
    }

    pub(crate) fn with_footer(mut self, footer: impl Into<String>) -> Self {
        self.footer = footer.into();
        self
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum TranscriptRole {
    User,
    Assistant,
    Status,
    Error,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct TranscriptEntry {
    pub(crate) role: TranscriptRole,
    pub(crate) text: String,
}

impl TranscriptEntry {
    pub(crate) fn new(role: TranscriptRole, text: impl Into<String>) -> Self {
        Self {
            role,
            text: text.into(),
        }
    }

    pub(crate) fn user(text: impl Into<String>) -> Self {
        Self::new(TranscriptRole::User, text)
    }

    pub(crate) fn assistant(text: impl Into<String>) -> Self {
        Self::new(TranscriptRole::Assistant, text)
    }

    pub(crate) fn status(text: impl Into<String>) -> Self {
        Self::new(TranscriptRole::Status, text)
    }

    pub(crate) fn error(text: impl Into<String>) -> Self {
        Self::new(TranscriptRole::Error, text)
    }
}

pub(crate) struct ChatSession {
    _terminal: TerminalSession,
    presenter: FramePresenter,
    input_reader: input::InputReader,
    physical_viewport: (u16, u16),
}

impl ChatSession {
    pub(crate) fn enter(alternate: bool) -> io::Result<Self> {
        Ok(Self {
            _terminal: TerminalSession::enter(alternate)?,
            presenter: FramePresenter::default(),
            input_reader: input::InputReader::default(),
            physical_viewport: terminal::size().unwrap_or((100, 30)),
        })
    }

    pub(crate) fn present(&mut self, view: ChatHomeView<'_>) -> io::Result<()> {
        let mut out = io::stdout();
        present_chat_home_in_viewport(&mut self.presenter, &mut out, view)
    }

    pub(crate) fn present_raw(&mut self, frame: &[u8]) -> io::Result<()> {
        self.observe_viewport(terminal::size().unwrap_or((100, 30)));
        let (width, height) = self.viewport();
        self.presenter.set_viewport(width, height);
        let mut out = io::stdout();
        self.presenter.present(&mut out, frame)?;
        self.presenter.place_caret(&mut out, None)
    }

    pub(crate) fn present_view(&mut self, view: ChatHomeView<'_>) -> io::Result<()> {
        self.observe_viewport(terminal::size().unwrap_or((100, 30)));
        let (width, height) = self.viewport();
        self.present(ChatHomeView {
            width,
            height,
            ..view
        })
    }

    pub(crate) fn read_key(&mut self) -> io::Result<Option<KeyEvent>> {
        match self.read_input()? {
            TerminalEvent::Key(key) => Ok(Some(key)),
            _ => Ok(None),
        }
    }

    pub(crate) fn read_input(&mut self) -> io::Result<TerminalEvent> {
        loop {
            if let Some(event) = self.input_reader.pop_pending() {
                return self.coalesce_text(event);
            }
            if event::poll(std::time::Duration::ZERO)? {
                if let Some(event) = self.input_reader.feed(event::read()?) {
                    return self.coalesce_text(event);
                }
                continue;
            }
            self.input_reader.flush_escape();
            if let Some(event) = self.input_reader.pop_pending() {
                return self.coalesce_text(event);
            }
            if let Some(timeout) = self.input_reader.escape_timeout() {
                if !event::poll(timeout)? {
                    continue;
                }
            }
            if let Some(event) = self.input_reader.feed(event::read()?) {
                return self.coalesce_text(event);
            }
        }
    }

    pub(crate) fn try_read_input(&mut self) -> io::Result<Option<TerminalEvent>> {
        loop {
            if let Some(event) = self.input_reader.pop_pending() {
                return self.coalesce_text(event).map(Some);
            }
            if !event::poll(std::time::Duration::ZERO)? {
                self.input_reader.flush_escape();
                if let Some(event) = self.input_reader.pop_pending() {
                    return self.coalesce_text(event).map(Some);
                }
                return Ok(None);
            }
            if let Some(event) = self.input_reader.feed(event::read()?) {
                return self.coalesce_text(event).map(Some);
            }
        }
    }

    pub(crate) fn viewport(&self) -> (usize, usize) {
        let (cols, rows) = terminal::size().unwrap_or((100, 30));
        (viewport_content_width(cols), usize::from(rows).max(1))
    }

    fn coalesce_text(&mut self, event: TerminalEvent) -> io::Result<TerminalEvent> {
        if let TerminalEvent::Resize(columns, rows) = event {
            self.observe_viewport((columns, rows));
        }
        let Some(first) = printable_key_text(&event) else {
            return Ok(event);
        };
        let mut text = first.to_string();
        loop {
            let next = if let Some(event) = self.input_reader.pop_pending() {
                Some(event)
            } else if event::poll(std::time::Duration::ZERO)? {
                self.input_reader.feed(event::read()?)
            } else {
                break;
            };
            let Some(next) = next else {
                continue;
            };
            if let Some(ch) = printable_key_text(&next) {
                text.push(ch);
            } else {
                self.input_reader.put_back(next);
                break;
            }
        }
        // A single keyboard event is still a key: turning it into Paste loses
        // shortcut semantics. Real bracketed paste bypasses this path above.
        Ok(finish_text_burst(event, text))
    }

    fn observe_viewport(&mut self, dimensions: (u16, u16)) {
        if dimensions != self.physical_viewport {
            self.presenter.invalidate();
            self.physical_viewport = dimensions;
        }
    }
}

pub(crate) fn interrupts_turn(event: &TerminalEvent) -> bool {
    matches!(event, TerminalEvent::Key(key) if is_press(key) &&
        (key.code == KeyCode::Esc
            || (matches!(key.code, KeyCode::Char('c' | 'C'))
                && key.modifiers == KeyModifiers::CONTROL)))
}

pub(crate) fn queues_draft(event: &TerminalEvent, input: &Composer) -> bool {
    !input.is_command_query()
        && input.mention_query().is_none()
        && !input.text().trim().is_empty()
        && matches!(event, TerminalEvent::Key(key) if is_press(key) && key.code == KeyCode::Tab && key.modifiers.is_empty())
}

fn printable_key_text(event: &TerminalEvent) -> Option<char> {
    match event {
        TerminalEvent::Key(key) if is_press(key) => match key.code {
            KeyCode::Char(ch)
                if !key
                    .modifiers
                    .intersects(KeyModifiers::CONTROL | KeyModifiers::ALT)
                    || key
                        .modifiers
                        .contains(KeyModifiers::CONTROL | KeyModifiers::ALT) =>
            {
                Some(ch)
            }
            _ => None,
        },
        _ => None,
    }
}

#[cfg(test)]
pub(crate) fn handle_chat_key(
    key: KeyEvent,
    input: &mut String,
    command_selected: &mut usize,
    show_help: &mut bool,
    choices: &[AgentChoice],
) -> Option<HomeAction> {
    let mut scroll_offset = 0;
    handle_chat_key_with_scroll(
        key,
        input,
        command_selected,
        show_help,
        &mut scroll_offset,
        choices,
    )
}

#[cfg(test)]
fn handle_chat_key_with_scroll(
    key: KeyEvent,
    input: &mut String,
    command_selected: &mut usize,
    show_help: &mut bool,
    scroll_offset: &mut usize,
    choices: &[AgentChoice],
) -> Option<HomeAction> {
    let mut composer = Composer::from(input.clone());
    let action = handle_chat_input(
        TerminalEvent::Key(key),
        &mut composer,
        command_selected,
        show_help,
        scroll_offset,
        choices,
        100,
    );
    *input = composer.text().to_owned();
    action
}

pub(crate) fn handle_chat_input(
    event: TerminalEvent,
    input: &mut Composer,
    command_selected: &mut usize,
    show_help: &mut bool,
    scroll_offset: &mut usize,
    choices: &[AgentChoice],
    width: usize,
) -> Option<HomeAction> {
    let key = match event {
        TerminalEvent::Paste(text) => {
            input.insert(&text);
            *command_selected = 0;
            *show_help = false;
            return None;
        }
        TerminalEvent::Key(key) if is_press(&key) => key,
        _ => return None,
    };
    let control =
        key.modifiers.contains(KeyModifiers::CONTROL) && !key.modifiers.contains(KeyModifiers::ALT);
    if input.search_history(key) {
        *show_help = false;
        *command_selected = 0;
        return None;
    }
    if control && matches!(key.code, KeyCode::Char('c' | 'C')) {
        if !input.is_empty() || *show_help {
            input.clear();
            *show_help = false;
            *command_selected = 0;
            return None;
        }
        return Some(HomeAction::Quit);
    }
    match key.code {
        KeyCode::Char('d' | 'D') if control && input.is_empty() => return Some(HomeAction::Quit),
        KeyCode::Char('l' | 'L') if control => {
            return Some(HomeAction::Session(SessionAction::Clear))
        }
        KeyCode::Char('t' | 'T') if control => {
            return Some(HomeAction::Session(SessionAction::Transcript))
        }
        KeyCode::Left if input.is_empty() && !*show_help => return Some(HomeAction::AgentCenter),
        KeyCode::Char('?') if input.is_empty() => {
            *show_help = !*show_help;
        }
        KeyCode::PageUp => *scroll_offset = scroll_offset.saturating_add(SCROLL_PAGE_ROWS),
        KeyCode::PageDown => {
            *scroll_offset = if *scroll_offset == usize::MAX {
                0
            } else {
                scroll_offset.saturating_sub(SCROLL_PAGE_ROWS)
            }
        }
        KeyCode::Home if control => *scroll_offset = usize::MAX,
        KeyCode::End if control => *scroll_offset = 0,
        KeyCode::Enter
            if !key
                .modifiers
                .intersects(KeyModifiers::ALT | KeyModifiers::SHIFT) =>
        {
            let action = if input.text().contains('\n') {
                if input.text().trim().is_empty() {
                    HomeAction::Empty
                } else {
                    HomeAction::Submit(input.text().trim().to_owned())
                }
            } else {
                parse_home_action_selected(input.text(), choices, *command_selected)
            };
            if matches!(action, HomeAction::Help) {
                input.remember_submission();
                input.clear();
                *command_selected = 0;
                *show_help = true;
            } else if !matches!(action, HomeAction::Empty) {
                return Some(action);
            }
        }
        KeyCode::Esc => {
            if *show_help {
                *show_help = false;
            } else if input.is_empty() {
                input.escape();
            } else {
                input.clear();
                *command_selected = 0;
            }
        }
        KeyCode::Up | KeyCode::Down if input.is_command_query() => {
            let matches = matching_commands(input.text(), choices);
            *command_selected = wrapped_selection(
                *command_selected,
                matches.len(),
                if key.code == KeyCode::Up {
                    SelectionDirection::Previous
                } else {
                    SelectionDirection::Next
                },
            );
        }
        KeyCode::Tab if input.is_command_query() => {
            if let Some(item) = matching_commands(input.text(), choices).get(*command_selected) {
                input.clear();
                input.insert(&item.name);
                *command_selected = 0;
            }
        }
        KeyCode::Tab if input.mention_query().is_some() => {
            return Some(HomeAction::Session(SessionAction::Mention))
        }
        _ => {
            if input.edit_key(key, width) {
                *command_selected = 0;
                *show_help = false;
            }
        }
    }
    None
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum OverlayInput {
    Confirm(usize),
    Cancel,
}

pub(crate) fn handle_overlay_key(
    key: KeyEvent,
    overlay: &mut CommandOverlay,
) -> Option<OverlayInput> {
    if !is_press(&key) {
        return None;
    }
    if key.modifiers.contains(KeyModifiers::CONTROL) && matches!(key.code, KeyCode::Char('c' | 'C'))
    {
        return Some(OverlayInput::Cancel);
    }

    match key.code {
        KeyCode::Esc => Some(OverlayInput::Cancel),
        KeyCode::Enter => Some(OverlayInput::Confirm(
            overlay.selected.min(overlay.items.len().saturating_sub(1)),
        )),
        KeyCode::Up => {
            overlay.selected = wrapped_selection(
                overlay.selected,
                overlay.items.len(),
                SelectionDirection::Previous,
            );
            None
        }
        KeyCode::Down => {
            overlay.selected = wrapped_selection(
                overlay.selected,
                overlay.items.len(),
                SelectionDirection::Next,
            );
            None
        }
        KeyCode::Home => {
            overlay.selected = 0;
            None
        }
        KeyCode::End => {
            overlay.selected = overlay.items.len().saturating_sub(1);
            None
        }
        KeyCode::PageUp => {
            overlay.selected = overlay.selected.saturating_sub(SCROLL_PAGE_ROWS);
            None
        }
        KeyCode::PageDown => {
            overlay.selected =
                (overlay.selected + SCROLL_PAGE_ROWS).min(overlay.items.len().saturating_sub(1));
            None
        }
        _ => None,
    }
}

fn finish_text_burst(first: TerminalEvent, text: String) -> TerminalEvent {
    if text.chars().count() == 1 {
        first
    } else {
        TerminalEvent::Paste(text)
    }
}

fn is_press(key: &KeyEvent) -> bool {
    key.kind == KeyEventKind::Press
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SelectionDirection {
    Previous,
    Next,
}

fn wrapped_selection(selected: usize, item_count: usize, direction: SelectionDirection) -> usize {
    if item_count == 0 {
        return 0;
    }

    let selected = selected.min(item_count - 1);
    match direction {
        SelectionDirection::Previous if selected == 0 => item_count - 1,
        SelectionDirection::Previous => selected - 1,
        SelectionDirection::Next => (selected + 1) % item_count,
    }
}

fn selection_window_start(selected: usize, item_count: usize, visible_rows: usize) -> usize {
    if item_count <= visible_rows || visible_rows == 0 {
        return 0;
    }
    selected
        .min(item_count - 1)
        .saturating_add(1)
        .saturating_sub(visible_rows)
}

pub fn build_agent_choices(registry: &Registry) -> Vec<AgentChoice> {
    let caps: BTreeMap<_, _> = registry
        .list()
        .into_iter()
        .map(|cap| (cap.name.clone(), cap))
        .collect();
    let availability: HashMap<_, _> = registry
        .availability()
        .into_iter()
        .map(|check| (check.name.clone(), check))
        .collect();

    let mut choices = caps
        .values()
        .map(|cap| {
            let check = availability
                .get(&cap.name)
                .cloned()
                .unwrap_or_else(|| AdapterAvailability::unknown(&cap.name, "not checked"));
            AgentChoice {
                name: cap.name.clone(),
                kinds: render_kinds(cap),
                supports_resume: cap.supports_resume,
                status: check.status,
                detail: check.detail,
                native_command: registry.native_command(&cap.name),
            }
        })
        .collect::<Vec<_>>();

    choices.sort_by(|a, b| {
        status_rank(a.status)
            .cmp(&status_rank(b.status))
            .then_with(|| native_rank(a).cmp(&native_rank(b)))
            .then_with(|| agent_rank(&a.name).cmp(&agent_rank(&b.name)))
            .then_with(|| a.name.cmp(&b.name))
    });
    choices
}

pub fn select_agent_tui(
    choices: &[AgentChoice],
    default_agent: Option<&str>,
    alternate: bool,
) -> io::Result<Option<AgentChoice>> {
    let selectable = selectable_agents(choices);
    if selectable.is_empty() {
        let mut out = io::stdout().lock();
        render_no_runnable_agents(&mut out)?;
        return Ok(None);
    }

    let _session = TerminalSession::enter(alternate)?;
    let mut out = io::stdout();
    let mut presenter = FramePresenter::default();
    let mut selected = default_index(&selectable, default_agent);
    let mut command = String::new();
    let mut command_selected = 0usize;
    let mut message = String::new();

    loop {
        let (cols, rows) = terminal::size().unwrap_or((100, 30));
        present_home(
            &mut presenter,
            &mut out,
            PickerView {
                width: viewport_content_width(cols),
                height: usize::from(rows).max(1),
                choices,
                selected,
                command: &command,
                command_selected,
                message: &message,
            },
        )?;

        let TerminalEvent::Key(key) = event::read()? else {
            continue;
        };
        if !is_press(&key) {
            continue;
        }
        if key.modifiers.contains(KeyModifiers::CONTROL)
            && matches!(key.code, KeyCode::Char('c' | 'C'))
        {
            return Ok(None);
        }

        if command.starts_with('/') {
            let matches = matching_delegate_commands(&command, choices);
            match key.code {
                KeyCode::Esc => {
                    command.clear();
                    command_selected = 0;
                    message.clear();
                }
                KeyCode::Backspace => {
                    command.pop();
                    command_selected = 0;
                    message.clear();
                }
                KeyCode::Up => {
                    command_selected = wrapped_selection(
                        command_selected,
                        matches.len(),
                        SelectionDirection::Previous,
                    );
                }
                KeyCode::Down => {
                    command_selected = wrapped_selection(
                        command_selected,
                        matches.len(),
                        SelectionDirection::Next,
                    );
                }
                KeyCode::Enter => {
                    let action = command_action(&command, matches.get(command_selected));
                    match action {
                        PromptAction::Quit => {
                            return Ok(None);
                        }
                        PromptAction::LaunchAgent(name) => {
                            if let Some(agent) = choices.iter().find(|choice| choice.name == name) {
                                return Ok(Some(agent.clone()));
                            }
                            message = format!("Agent not available: {name}");
                        }
                        PromptAction::PickAgent
                        | PromptAction::ListAgents
                        | PromptAction::Empty => {
                            command.clear();
                            command_selected = 0;
                            message.clear();
                        }
                        PromptAction::Help => {
                            message = "Use Up/Down to choose an agent, Enter to launch it, or type / to search commands.".into();
                            command.clear();
                            command_selected = 0;
                        }
                        PromptAction::Plugins(_) => {
                            message = "Return to the Orchester home to manage plugins.".into();
                            command.clear();
                            command_selected = 0;
                        }
                        // The check is a network call, and this picker is a
                        // synchronous key loop with no runtime to await on.
                        PromptAction::Update => {
                            message = "Return to the Orchester home to check for an update.".into();
                            command.clear();
                            command_selected = 0;
                        }
                        PromptAction::Workspace(_) => {
                            message =
                                "Return to the Orchester home to inspect workspace status.".into();
                            command.clear();
                            command_selected = 0;
                        }
                        PromptAction::Run(_) => {}
                    }
                }
                KeyCode::Char(c) => {
                    command.push(c);
                    command_selected = 0;
                    message.clear();
                }
                _ => {}
            }
            continue;
        }

        match key.code {
            KeyCode::Esc => {
                return Ok(None);
            }
            KeyCode::Char('/') => {
                command.push('/');
                command_selected = 0;
                message.clear();
            }
            KeyCode::Char('q') | KeyCode::Char('Q') => {
                return Ok(None);
            }
            KeyCode::Up => {
                selected =
                    wrapped_selection(selected, selectable.len(), SelectionDirection::Previous);
                message.clear();
            }
            KeyCode::Down => {
                selected = wrapped_selection(selected, selectable.len(), SelectionDirection::Next);
                message.clear();
            }
            KeyCode::Enter => {
                return Ok(Some(selectable[selected].clone()));
            }
            _ => {}
        }
    }
}

pub fn select_agent_line<R: BufRead, W: Write>(
    input: &mut R,
    out: &mut W,
    choices: &[AgentChoice],
    default_agent: Option<&str>,
) -> io::Result<Option<AgentChoice>> {
    let selectable = selectable_agents(choices);
    if selectable.is_empty() {
        render_no_runnable_agents(out)?;
        return Ok(None);
    }

    render_line_home(out, choices, default_agent)?;
    render_agent_table(out, choices, default_agent)?;

    loop {
        write!(out, "{CYAN}Select agent{RESET} ")?;
        if let Some(default) = default_agent {
            write!(out, "{DIM}[{default}]{RESET} ")?;
        }
        write!(out, "> ")?;
        out.flush()?;

        let Some(line) = read_line(input)? else {
            return Ok(None);
        };
        let trimmed = line.trim();
        if trimmed.is_empty() {
            if let Some(default) = default_agent {
                if let Some(choice) = selectable.iter().find(|choice| choice.name == default) {
                    writeln!(out)?;
                    return Ok(Some((*choice).clone()));
                }
            }
            writeln!(out)?;
            return Ok(Some(selectable[0].clone()));
        }
        if is_quit(trimmed) {
            writeln!(out)?;
            return Ok(None);
        }

        if let Ok(n) = trimmed.parse::<usize>() {
            if (1..=selectable.len()).contains(&n) {
                writeln!(out)?;
                return Ok(Some(selectable[n - 1].clone()));
            }
            writeln!(
                out,
                "{YELLOW}Choose a number from 1 to {}.{RESET}",
                selectable.len()
            )?;
            continue;
        }

        if let Some(choice) = selectable
            .iter()
            .find(|choice| choice.name.eq_ignore_ascii_case(trimmed))
        {
            writeln!(out)?;
            return Ok(Some((*choice).clone()));
        }

        writeln!(
            out,
            "{YELLOW}Unknown or unavailable agent: {trimmed}. Type a listed name, number, or /quit.{RESET}"
        )?;
    }
}

pub fn read_prompt_action<R: BufRead, W: Write>(
    input: &mut R,
    out: &mut W,
    agent: &AgentChoice,
    resume: Option<&str>,
    choices: &[AgentChoice],
) -> io::Result<PromptAction> {
    write!(out, "{CYAN}{}>{RESET} ", agent.name)?;
    if resume.is_some() {
        write!(out, "{DIM}resume{RESET} ")?;
    }
    out.flush()?;

    let Some(line) = read_line(input)? else {
        return Ok(PromptAction::Quit);
    };
    Ok(parse_prompt_action(line.trim(), choices))
}

pub fn render_agent_table<W: Write>(
    out: &mut W,
    choices: &[AgentChoice],
    default_agent: Option<&str>,
) -> io::Result<()> {
    let selectable = selectable_agents(choices);

    writeln!(out, "{BOLD}Available agents{RESET}")?;
    for (i, choice) in selectable.iter().enumerate() {
        let default = if Some(choice.name.as_str()) == default_agent {
            " *"
        } else {
            ""
        };
        writeln!(
            out,
            "  {CYAN}{:>2}{RESET}. {BOLD}{:<10}{RESET} {:<8} {:<18} {}{}",
            i + 1,
            choice.name,
            status_label(choice.status),
            choice.kinds,
            launch_label(choice),
            default
        )?;
        writeln!(out, "      {DIM}{}{RESET}", choice.detail)?;
    }

    let unavailable = choices
        .iter()
        .filter(|choice| !choice.is_available())
        .collect::<Vec<_>>();
    if !unavailable.is_empty() {
        writeln!(out)?;
        writeln!(out, "{BOLD}Not available on this PATH{RESET}")?;
        for choice in unavailable {
            writeln!(
                out,
                "  {DIM}{:<10} {:<18} {}{RESET}",
                choice.name, choice.kinds, choice.detail
            )?;
        }
    }
    writeln!(out)?;
    writeln!(
        out,
        "{}",
        crate::theme::color_commands("Commands: /agent switch, /model choose, /theme colors, /config inspect, /resume list, /permissions inspect, /status inspect, /login key, /plugins manage, /help help, /quit exit.", crate::theme::load_user_theme().palette())
    )
}

pub fn render_help<W: Write>(out: &mut W) -> io::Result<()> {
    let mut plain = Vec::new();
    render_help_plain(&mut plain)?;
    write!(
        out,
        "{}",
        crate::theme::color_commands(
            &String::from_utf8_lossy(&plain),
            crate::theme::load_user_theme().palette()
        )
    )
}

fn render_help_plain<W: Write>(out: &mut W) -> io::Result<()> {
    writeln!(out)?;
    writeln!(out, "{BOLD}Interactive commands{RESET}")?;
    writeln!(out, "  /agent   choose another installed agent")?;
    writeln!(out, "  /list    show detected agent status")?;
    writeln!(out, "  /model   choose a self-agent model or provider")?;
    writeln!(out, "  /theme   preview and choose the terminal theme")?;
    writeln!(out, "  /config  show resolved self-agent configuration")?;
    writeln!(out, "  /permissions choose a permission mode")?;
    writeln!(out, "  /resume  show resumable self-agent runs")?;
    writeln!(out, "  /status  show self-agent workspace status")?;
    writeln!(out, "  /login   store a provider API key in the OS keyring")?;
    writeln!(out, "  /logout  forget a stored provider API key")?;
    writeln!(out, "  /plugins list, inspect, install, or remove plugins")?;
    writeln!(out, "  /update  check for a newer Orchester release")?;
    writeln!(out, "  /help    show this help")?;
    writeln!(out, "  /quit    exit Orchester")?;
    writeln!(out, "  /codex   launch Codex CLI when installed")?;
    writeln!(
        out,
        "  text     send a task through Orchester's headless adapter"
    )?;
    writeln!(out)
}

pub fn render_run_header<W: Write>(
    out: &mut W,
    agent: &AgentChoice,
    resume: Option<&str>,
) -> io::Result<()> {
    writeln!(out)?;
    match resume {
        Some(session) => writeln!(
            out,
            "{DIM}Running {} with resumed session {}...{RESET}",
            agent.name, session
        ),
        None => writeln!(out, "{DIM}Running {}...{RESET}", agent.name),
    }
}

pub fn render_run_footer<W: Write>(
    out: &mut W,
    outcome: orchester_protokoll::Outcome,
    input_tokens: u64,
    output_tokens: u64,
) -> io::Result<()> {
    writeln!(
        out,
        "{DIM}-> {:?} | tokens in {} / out {}{RESET}",
        outcome, input_tokens, output_tokens
    )?;
    writeln!(out)
}

#[cfg(test)]
fn render_home<W: Write>(
    out: &mut W,
    choices: &[AgentChoice],
    selected: usize,
    command: &str,
    command_selected: usize,
    message: &str,
) -> io::Result<()> {
    render_home_frame(
        out,
        PickerView {
            width: 100,
            height: usize::MAX,
            choices,
            selected,
            command,
            command_selected,
            message,
        },
    )
}

fn present_home<W: Write>(
    presenter: &mut FramePresenter,
    out: &mut W,
    view: PickerView<'_>,
) -> io::Result<()> {
    presenter.set_viewport(view.width, view.height);
    let mut frame = Vec::new();
    render_home_frame(&mut frame, view)?;
    presenter.present(out, &frame)
}

fn render_home_frame<W: Write>(out: &mut W, view: PickerView<'_>) -> io::Result<()> {
    let PickerView {
        width,
        height,
        choices,
        selected,
        command,
        command_selected,
        message,
    } = view;
    if height == 0 {
        return Ok(());
    }
    let selectable = selectable_agents(choices);
    let selected = selected.min(selectable.len().saturating_sub(1));
    let selected_agent = selectable.get(selected);
    let width = width.max(1);

    if command.starts_with('/') {
        return render_picker_command_frame(out, width, height, command, choices, command_selected);
    }

    let full_header = width >= 30 && height >= PICKER_PANEL_ROWS + 4;
    let header_rows = if full_header {
        render_delegate_panel(out, width, selected_agent)?;
        writeln!(out)?;
        writeln!(out, "{BOLD}Choose agent{RESET}")?;
        PICKER_PANEL_ROWS + 2
    } else {
        let rows = if height >= 4 {
            2
        } else if height >= 2 {
            1
        } else {
            0
        };
        render_compact_picker_header(out, width, rows, selected_agent)?;
        rows
    };

    let footer_rows = usize::from(height > header_rows.saturating_add(1));
    let list_rows = height
        .saturating_sub(header_rows)
        .saturating_sub(footer_rows);
    let start = selection_window_start(selected, selectable.len(), list_rows);
    for (index, choice) in selectable.iter().enumerate().skip(start).take(list_rows) {
        render_picker_agent_row(out, width, index == selected, choice)?;
    }
    let rendered_rows = selectable.len().saturating_sub(start).min(list_rows);
    if height <= 10_000 {
        for _ in rendered_rows..list_rows {
            writeln!(out)?;
        }
    }
    if footer_rows > 0 {
        render_picker_footer(out, width, selected_agent, choices, message)?;
    }
    Ok(())
}

fn render_picker_command_frame<W: Write>(
    out: &mut W,
    width: usize,
    height: usize,
    command: &str,
    choices: &[AgentChoice],
    command_selected: usize,
) -> io::Result<()> {
    let header_rows = usize::from(height >= 5);
    let status_rows = usize::from(height >= 3);
    if header_rows > 0 {
        writeln!(out, "{BOLD}Agent commands{RESET}")?;
    }
    let prompt = truncate(&sanitize_terminal_text(&format!("> {command}")), width);
    writeln!(out, "{BOLD}{prompt}{RESET}")?;
    let palette_rows = height
        .saturating_sub(header_rows)
        .saturating_sub(1)
        .saturating_sub(status_rows)
        .min(PALETTE_ROWS);
    render_delegate_command_palette(out, command, choices, command_selected, palette_rows, width)?;
    if status_rows > 0 {
        write!(
            out,
            "{}",
            crate::theme::color_commands(
                &truncate("Up/Down selects; Enter opens; Esc returns", width),
                crate::theme::load_user_theme().palette()
            )
        )?;
    }
    Ok(())
}

fn render_compact_picker_header<W: Write>(
    out: &mut W,
    width: usize,
    rows: usize,
    selected_agent: Option<&AgentChoice>,
) -> io::Result<()> {
    if rows > 0 {
        writeln!(out, "{BOLD}{}{RESET}", truncate("Choose agent", width))?;
    }
    if rows > 1 {
        let selected = selected_agent
            .map(|choice| format!("Selected: {} ({})", choice.name, launch_label(choice)))
            .unwrap_or_else(|| "Selected: none".to_string());
        writeln!(
            out,
            "{DIM}{}{RESET}",
            truncate(&sanitize_terminal_text(&selected), width)
        )?;
    }
    Ok(())
}

fn render_picker_agent_row<W: Write>(
    out: &mut W,
    width: usize,
    selected: bool,
    choice: &AgentChoice,
) -> io::Result<()> {
    let marker = if selected { ">" } else { " " };
    let color = if selected { CYAN } else { "" };
    let reset = if selected { RESET } else { "" };
    let name = truncate(&sanitize_terminal_text(&choice.name), 12);
    let name_pad = " ".repeat(12usize.saturating_sub(display_width(&name)));
    let kinds = sanitize_terminal_text(&choice.kinds);
    let line = format!(
        "{marker} {name}{name_pad} {:<7} {kinds} {}",
        plain_status(choice.status),
        launch_label(choice)
    );
    writeln!(out, "{color}{}{reset}", truncate(&line, width))
}

fn render_picker_footer<W: Write>(
    out: &mut W,
    width: usize,
    selected_agent: Option<&AgentChoice>,
    choices: &[AgentChoice],
    message: &str,
) -> io::Result<()> {
    let (style, footer) = if message.is_empty() {
        let detail = selected_agent
            .map(|choice| sanitize_terminal_text(&choice.detail))
            .unwrap_or_else(|| "No runnable agent".to_string());
        let unavailable = choices
            .iter()
            .filter(|choice| !choice.is_available())
            .count();
        (
            DIM,
            format!(
                "{detail} | {unavailable} unavailable | Enter launches; / commands; Esc returns"
            ),
        )
    } else {
        (YELLOW, sanitize_terminal_text(message))
    };
    write!(
        out,
        "{style}{}{RESET}",
        crate::theme::color_commands(
            &truncate(&footer, width),
            crate::theme::load_user_theme().palette()
        )
    )
}

#[cfg(test)]
fn render_chat_home<W: Write>(
    out: &mut W,
    width: usize,
    input: &str,
    choices: &[AgentChoice],
    command_selected: usize,
    show_help: bool,
) -> io::Result<()> {
    render_chat_home_in_viewport(
        out,
        ChatHomeView {
            width,
            height: usize::MAX,
            input,
            input_cursor: None,
            choices,
            command_selected,
            show_help,
            model_status: "model not configured",
            transcript: &[],
            busy: None,
            scroll_offset: 0,
            overlay: None,
            theme: Theme::default(),
        },
    )
}

#[cfg(test)]
fn render_chat_home_in_viewport<W: Write>(out: &mut W, view: ChatHomeView<'_>) -> io::Result<()> {
    render_chat_home_frame(out, view).map(|_| ())
}

fn present_chat_home_in_viewport<W: Write>(
    presenter: &mut FramePresenter,
    out: &mut W,
    view: ChatHomeView<'_>,
) -> io::Result<()> {
    let mut frame = Vec::new();
    let caret = render_chat_home_frame(&mut frame, view)?;
    presenter.present(out, &frame)?;
    presenter.place_caret(out, caret)
}

/// Where the terminal cursor belongs so the operator can see an insertion point
/// while typing. Coordinates are frame cells; the presenter writes the frame
/// from row 0, so a frame row is a terminal row.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct CaretPosition {
    pub(crate) column: u16,
    pub(crate) row: u16,
}

fn caret_position(composer_row: usize, column: u16, hidden: bool) -> Option<CaretPosition> {
    (!hidden).then_some(CaretPosition {
        column,
        row: composer_row as u16,
    })
}

fn render_chat_home_frame<W: Write>(
    out: &mut W,
    view: ChatHomeView<'_>,
) -> io::Result<Option<CaretPosition>> {
    let ChatHomeView {
        width,
        height,
        input,
        input_cursor,
        choices,
        command_selected,
        show_help,
        model_status,
        transcript,
        busy,
        scroll_offset,
        overlay,
        theme,
    } = view;
    if height == 0 {
        return Ok(None);
    }

    if !transcript.is_empty() || busy.is_some() || overlay.is_some() {
        return render_transcript_chat_frame(
            out,
            ChatHomeView {
                width,
                height,
                input,
                input_cursor,
                choices,
                command_selected,
                show_help,
                model_status,
                transcript,
                busy,
                scroll_offset,
                overlay,
                theme,
            },
        );
    }

    let composer = composer_frame(width, height, input, input_cursor);
    let layout = chat_frame_layout_with_composer(width, height, composer.rows.len());
    let palette = theme.palette();
    render_chat_header(out, width, model_status, layout.header, palette)?;
    if layout.separator_rows > 0 {
        writeln!(out)?;
    }

    let content_rows = layout.content_rows;
    // Reserve the space immediately above the composer for the slash menu.
    let command_palette = if !show_help && input.starts_with('/') && !input.contains('\n') {
        command_palette_lines(
            input,
            choices,
            command_selected,
            width,
            content_rows,
            palette,
        )?
    } else {
        Vec::new()
    };
    let body_rows = content_rows.saturating_sub(command_palette.len());
    let mut body = Vec::new();
    if show_help {
        render_home_help(&mut body, width, content_rows, palette)?;
    } else if command_palette.is_empty() {
        if height >= 30 {
            brand::render(&mut body, width, body_rows)?;
        } else if body_rows >= 3 {
            let tip = if model_status.contains("not configured") {
                "  Tip: Use /model to choose a model or /model add to set up a provider."
            } else {
                "  Tip: Type @ and press Tab to mention a file, or / to see commands."
            };
            writeln!(&mut body, "{}{}{RESET}", palette.dim, truncate(tip, width))?;
        }
    }
    let body_height = render_fixed_body(out, &body, body_rows)?;
    render_command_palette_lines(out, &command_palette)?;
    render_composer_frame(out, width, input, &composer, palette)?;
    let caret = caret_position(
        layout.header.rows(width)
            + layout.separator_rows
            + body_height
            + command_palette.len()
            + composer.caret.row,
        composer.caret.column as u16,
        show_help,
    );
    if layout.status_rows > 0 {
        render_status_line(out, width, model_status, busy, palette)?;
        if layout.status_rows > 1 {
            writeln!(out)?;
            write!(
                out,
                "{}{}{RESET}",
                palette.accent,
                truncate(
                    if show_help {
                        "? / Esc close shortcuts"
                    } else {
                        "← for agents · ? for shortcuts"
                    },
                    width
                )
            )?;
        }
    }
    Ok(caret)
}

fn render_transcript_chat_frame<W: Write>(
    out: &mut W,
    view: ChatHomeView<'_>,
) -> io::Result<Option<CaretPosition>> {
    let ChatHomeView {
        width,
        height,
        input,
        input_cursor,
        choices,
        command_selected,
        show_help,
        model_status,
        transcript,
        busy,
        scroll_offset,
        overlay,
        theme,
    } = view;
    let palette = theme.palette();
    let composer = composer_frame(width, height, input, input_cursor);
    let layout = chat_frame_layout_with_composer(width, height, composer.rows.len());
    let content_rows = layout.content_rows;

    render_chat_header(out, width, model_status, layout.header, palette)?;
    if layout.separator_rows > 0 {
        writeln!(out)?;
    }

    let mut body = Vec::new();
    let mut command_palette = Vec::new();
    if let Some(overlay) = overlay {
        render_command_overlay(&mut body, overlay, width, content_rows, palette)?;
    } else if show_help {
        let busy_rows = usize::from(busy.is_some() && content_rows > 0);
        render_home_help(
            &mut body,
            width,
            content_rows.saturating_sub(busy_rows),
            palette,
        )?;
        if let Some(busy) = busy {
            writeln!(
                &mut body,
                "{}* {RESET}{}",
                palette.accent,
                truncate(&sanitize_terminal_text(busy), width.saturating_sub(2))
            )?;
        }
    } else {
        let reserve_history_row = usize::from(!transcript.is_empty() && content_rows > 0);
        let busy_rows = usize::from(busy.is_some() && content_rows > 0);
        let palette_rows = content_rows
            .saturating_sub(reserve_history_row)
            .saturating_sub(busy_rows);
        command_palette = if input.starts_with('/') && !input.contains('\n') {
            command_palette_lines(
                input,
                choices,
                command_selected,
                width,
                palette_rows,
                palette,
            )?
        } else {
            Vec::new()
        };
        let history_rows = content_rows
            .saturating_sub(busy_rows)
            .saturating_sub(command_palette.len());
        render_scrolled_transcript(
            &mut body,
            &transcript_lines(width, transcript, palette),
            history_rows,
            scroll_offset,
        )?;
        if let Some(busy) = busy {
            writeln!(
                &mut body,
                "{}* {RESET}{}",
                palette.accent,
                truncate(&sanitize_terminal_text(busy), width.saturating_sub(2))
            )?;
        }
    }
    let body_height = render_fixed_body(
        out,
        &body,
        content_rows.saturating_sub(command_palette.len()),
    )?;
    render_command_palette_lines(out, &command_palette)?;
    render_composer_frame(out, width, input, &composer, palette)?;
    let caret = caret_position(
        layout.header.rows(width)
            + layout.separator_rows
            + body_height
            + command_palette.len()
            + composer.caret.row,
        composer.caret.column as u16,
        show_help || overlay.is_some(),
    );

    if layout.status_rows > 0 {
        render_status_line(out, width, model_status, busy, palette)?;
        if layout.status_rows > 1 {
            writeln!(out)?;
            write!(
                out,
                "{}{}{RESET}",
                palette.accent,
                truncate(
                    if show_help {
                        "? / Esc close shortcuts"
                    } else {
                        "← for agents · ? for shortcuts"
                    },
                    width
                )
            )?;
        }
    }
    Ok(caret)
}

fn render_command_palette_lines<W: Write>(out: &mut W, lines: &[String]) -> io::Result<()> {
    for line in lines {
        writeln!(out, "{line}")?;
    }
    Ok(())
}

fn render_fixed_body<W: Write>(out: &mut W, body: &[u8], rows: usize) -> io::Result<usize> {
    // `render_chat_home` uses a very large height as an unbounded rendering
    // sentinel in unit tests and line-mode helpers. Never allocate or loop a
    // terminal-sized buffer for that synthetic value.
    if rows > 10_000 {
        out.write_all(body)?;
        let body = body.strip_suffix(b"\n").unwrap_or(body);
        return Ok(if body.is_empty() {
            0
        } else {
            body.split(|byte| *byte == b'\n').count()
        });
    }
    let body = body.strip_suffix(b"\n").unwrap_or(body);
    let body_rows = if body.is_empty() {
        Vec::new()
    } else {
        body.split(|byte| *byte == b'\n').collect::<Vec<_>>()
    };
    // Reserve the full body so the composer stays at the terminal bottom.
    let mut written = 0;
    for content in body_rows.iter().take(rows) {
        out.write_all(content)?;
        writeln!(out)?;
        written += 1;
    }
    if rows > 10_000 {
        return Ok(written);
    }
    for _ in written..rows {
        writeln!(out)?;
    }
    Ok(rows)
}

/// Writes the input row and reports where the insertion point sits, so the
/// presenter can park the terminal cursor there. Codex keeps a real caret in
/// the composer instead of a hand-drawn glyph, which is also what makes it
/// blink at the terminal's own rate.
fn composer_frame(
    width: usize,
    height: usize,
    input: &str,
    cursor: Option<usize>,
) -> ComposerFrame {
    ComposerFrame::new(input, cursor.unwrap_or(input.len()), width)
        .visible(height.saturating_sub(4).clamp(1, 4))
}

#[cfg(test)]
fn render_composer<W: Write>(
    out: &mut W,
    width: usize,
    input: &str,
    palette: ThemePalette,
) -> io::Result<u16> {
    let composer = composer_frame(width, 24, input, None);
    render_composer_frame(out, width, input, &composer, palette)?;
    Ok(composer.caret.column as u16)
}

fn render_composer_frame<W: Write>(
    out: &mut W,
    width: usize,
    input: &str,
    composer: &ComposerFrame,
    palette: ThemePalette,
) -> io::Result<()> {
    let prefix = prompt_prefix(width);
    let prefix_cells = display_width(prefix);
    for (index, row) in composer.rows.iter().enumerate() {
        let marker = if prefix_cells == 2 && index == 0 && composer.clipped_above {
            "↑ "
        } else if prefix_cells == 2 && index + 1 == composer.rows.len() && composer.clipped_below {
            "↓ "
        } else if index == 0 {
            prefix
        } else {
            &"  "[..prefix_cells]
        };
        let placeholder;
        let row = if input.is_empty() {
            placeholder = truncate(prompt_suggestion(), width.saturating_sub(prefix_cells));
            &placeholder
        } else {
            row
        };
        let style = if input.is_empty() { palette.dim } else { "" };
        let pad = " ".repeat(width.saturating_sub(prefix_cells + display_width(row)));
        writeln!(
            out,
            "{}{accent}{marker}{RESET}{}{style}{row}{pad}{RESET}",
            palette.composer_background,
            palette.composer_background,
            accent = palette.accent
        )?;
    }
    Ok(())
}

fn render_command_overlay<W: Write>(
    out: &mut W,
    overlay: &CommandOverlay,
    width: usize,
    max_rows: usize,
    palette: ThemePalette,
) -> io::Result<()> {
    if max_rows == 0 {
        return Ok(());
    }

    // A short viewport must still expose the current choice. The title and
    // description are useful in roomy terminals, but hiding the only option
    // makes an overlay look inert and leaves Enter with no visible effect.
    if max_rows <= 2 && !overlay.items.is_empty() {
        let index = overlay.selected.min(overlay.items.len().saturating_sub(1));
        let item = &overlay.items[index];
        let current = if item.current { " [current]" } else { "" };
        let detail = if item.detail.is_empty() {
            String::new()
        } else {
            format!("  {}", sanitize_terminal_text(&item.detail))
        };
        let line = truncate(
            &format!("> {}{current}{detail}", sanitize_terminal_text(&item.label)),
            width,
        );
        writeln!(
            out,
            "{}{}{}{RESET}",
            palette.selection,
            line,
            " ".repeat(width.saturating_sub(display_width(&line)))
        )?;
        if max_rows == 2 && !overlay.footer.is_empty() {
            writeln!(
                out,
                "{}{}{RESET}",
                palette.accent,
                truncate(&sanitize_terminal_text(&overlay.footer), width)
            )?;
        }
        return Ok(());
    }

    let mut rows = Vec::new();
    rows.push(format!(
        "{BOLD}{}{}{RESET}",
        palette.accent,
        truncate(&sanitize_terminal_text(&overlay.title), width)
    ));
    if !overlay.description.is_empty() {
        rows.push(format!(
            "{}{}{RESET}",
            palette.dim,
            truncate(&sanitize_terminal_text(&overlay.description), width)
        ));
    }

    let footer_rows = usize::from(!overlay.footer.is_empty() && max_rows > rows.len());
    let body_rows = max_rows
        .saturating_sub(rows.len())
        .saturating_sub(footer_rows);
    let item_rows = if overlay.details.is_empty() {
        body_rows
    } else if overlay.items.is_empty() {
        0
    } else {
        body_rows.div_ceil(2).min(overlay.items.len())
    };
    let start = selection_window_start(overlay.selected, overlay.items.len(), item_rows);
    let label_width = overlay
        .items
        .iter()
        .map(|item| {
            display_width(&sanitize_terminal_text(&item.label))
                + if item.current { " [current]".len() } else { 0 }
        })
        .max()
        .unwrap_or(0)
        .min(width.saturating_sub(4) / 2);
    for (index, item) in overlay.items.iter().enumerate().skip(start).take(item_rows) {
        let marker = if index == overlay.selected { ">" } else { " " };
        let current = if item.current { " [current]" } else { "" };
        let label = format!("{}{current}", sanitize_terminal_text(&item.label));
        let label = if width >= 40 && !item.detail.is_empty() {
            let label = truncate(&label, label_width);
            format!(
                "{label}{}",
                " ".repeat(label_width.saturating_sub(display_width(&label)))
            )
        } else {
            label
        };
        let detail = if item.detail.is_empty() {
            String::new()
        } else {
            format!("  {}", sanitize_terminal_text(&item.detail))
        };
        let line = truncate(&format!("{marker} {label}{detail}"), width);
        if index == overlay.selected {
            rows.push(format!(
                "{}{}{}{RESET}",
                palette.selection,
                line,
                " ".repeat(width.saturating_sub(display_width(&line)))
            ));
        } else {
            rows.push(line);
        }
    }

    let detail_rows = max_rows
        .saturating_sub(rows.len())
        .saturating_sub(footer_rows);
    for detail in overlay.details.iter().take(detail_rows) {
        rows.push(truncate(&sanitize_terminal_text(detail), width));
    }
    if footer_rows > 0 {
        rows.push(format!(
            "{}{}{RESET}",
            palette.accent,
            truncate(&sanitize_terminal_text(&overlay.footer), width)
        ));
    }

    for row in rows.into_iter().take(max_rows) {
        writeln!(out, "{row}")?;
    }
    Ok(())
}

fn transcript_lines(
    width: usize,
    transcript: &[TranscriptEntry],
    palette: ThemePalette,
) -> Vec<String> {
    let mut rows = Vec::new();
    for (index, entry) in transcript.iter().enumerate() {
        if index > 0
            && matches!(entry.role, TranscriptRole::User | TranscriptRole::Assistant)
            && transcript[index - 1].role != entry.role
        {
            rows.push(String::new());
        }
        let (prefix, style) = match entry.role {
            TranscriptRole::User => ("› ", palette.accent),
            TranscriptRole::Assistant => ("• ", ""),
            TranscriptRole::Status => ("", palette.dim),
            TranscriptRole::Error => ("error: ", palette.warning),
        };
        let prefix = truncate(prefix, width.saturating_sub(1));
        let continuation = " ".repeat(display_width(&prefix));
        let text_width = width.saturating_sub(display_width(&prefix)).max(1);
        for (line_index, line) in entry.text.split('\n').enumerate() {
            let line = sanitize_terminal_text(&line.trim_end_matches('\r').replace('\t', "    "));
            for (wrapped_index, line) in crate::text::wrap_line(&line, text_width)
                .into_iter()
                .enumerate()
            {
                let marker = if line_index == 0 && wrapped_index == 0 {
                    &prefix
                } else {
                    &continuation
                };
                rows.push(format!("{style}{marker}{line}{RESET}"));
            }
        }
    }
    rows
}

fn render_scrolled_transcript<W: Write>(
    out: &mut W,
    lines: &[String],
    visible_rows: usize,
    scroll_offset: usize,
) -> io::Result<()> {
    let max_offset = lines.len().saturating_sub(visible_rows);
    let offset = scroll_offset.min(max_offset);
    let end = lines.len().saturating_sub(offset);
    let start = end.saturating_sub(visible_rows);
    for line in &lines[start..end] {
        writeln!(out, "{line}")?;
    }
    Ok(())
}

fn command_palette_lines(
    command: &str,
    choices: &[AgentChoice],
    selected: usize,
    width: usize,
    max_rows: usize,
    palette: ThemePalette,
) -> io::Result<Vec<String>> {
    let mut out = Vec::new();
    if width < 50 {
        render_compact_command_palette(
            &mut out,
            command,
            choices,
            selected,
            width,
            max_rows.min(COMPACT_PALETTE_ROWS),
            palette,
        )?;
    } else {
        render_command_palette(
            &mut out,
            command,
            choices,
            selected,
            max_rows.min(PALETTE_ROWS),
            width,
            palette,
        )?;
    }
    Ok(String::from_utf8_lossy(&out)
        .lines()
        .map(str::to_owned)
        .collect())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ChatHeaderLayout {
    Compact { rows: usize },
}

impl ChatHeaderLayout {
    fn rows(self, _width: usize) -> usize {
        match self {
            Self::Compact { rows } => rows,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct ChatFrameLayout {
    header: ChatHeaderLayout,
    separator_rows: usize,
    content_rows: usize,
    status_rows: usize,
}

#[cfg(test)]
fn chat_frame_layout(width: usize, height: usize) -> ChatFrameLayout {
    chat_frame_layout_with_composer(width, height, usize::from(height > 0))
}

fn chat_frame_layout_with_composer(
    width: usize,
    height: usize,
    composer_rows: usize,
) -> ChatFrameLayout {
    let status_rows = if height >= 12 {
        2
    } else {
        usize::from(height >= 2)
    };
    let available_content_rows = height
        .saturating_sub(composer_rows)
        .saturating_sub(status_rows);
    let minimum_content_rows = if available_content_rows == 0 {
        0
    } else {
        MINIMUM_CHAT_CONTENT_ROWS.min(available_content_rows.saturating_sub(1).max(1))
    };
    let maximum_header_rows = height
        .saturating_sub(composer_rows)
        .saturating_sub(status_rows)
        .saturating_sub(minimum_content_rows);

    let header = ChatHeaderLayout::Compact {
        rows: maximum_header_rows.min(if width >= 50 { 3 } else { 2 }),
    };
    let header_rows = header.rows(width);
    let separator_rows = usize::from(
        height
            > header_rows
                .saturating_add(composer_rows)
                .saturating_add(status_rows)
                .saturating_add(minimum_content_rows),
    );
    let content_rows = height
        .saturating_sub(header_rows)
        .saturating_sub(separator_rows)
        .saturating_sub(composer_rows)
        .saturating_sub(status_rows);

    ChatFrameLayout {
        header,
        separator_rows,
        content_rows,
        status_rows,
    }
}

fn render_chat_header<W: Write>(
    out: &mut W,
    width: usize,
    model_status: &str,
    header: ChatHeaderLayout,
    palette: ThemePalette,
) -> io::Result<()> {
    match header {
        ChatHeaderLayout::Compact { rows } => {
            render_workspace_header(out, width, rows, model_status, palette)
        }
    }
}

fn render_workspace_header<W: Write>(
    out: &mut W,
    width: usize,
    rows: usize,
    model_status: &str,
    palette: ThemePalette,
) -> io::Result<()> {
    if rows > 0 {
        writeln!(
            out,
            "{}{BOLD}{}{RESET}",
            palette.accent,
            truncate(
                &format!("  >_ Orchester (v{})", env!("CARGO_PKG_VERSION")),
                width
            )
        )?;
    }
    if rows > 1 {
        writeln!(
            out,
            "{}{}{RESET}",
            palette.dim,
            truncate(
                &format!("     directory: {}", current_directory_text()),
                width
            )
        )?;
    }
    if rows > 2 {
        writeln!(
            out,
            "{}{}{RESET}",
            palette.dim,
            truncate(
                &format!("     model: {}", sanitize_terminal_text(model_status)),
                width
            )
        )?;
    }
    Ok(())
}

fn render_home_help<W: Write>(
    out: &mut W,
    width: usize,
    max_rows: usize,
    palette: ThemePalette,
) -> io::Result<()> {
    let commands = [
        "/agent      choose a delegate",
        "/model      choose a model or provider",
        "/theme      preview terminal colors",
        "/config     inspect resolved configuration",
        "/permissions choose a permission mode",
        "/resume     inspect resumable runs",
        "/status     inspect self-agent state",
        "/login      store a provider API key",
        "/logout     forget a provider API key",
        "/plugins    manage agent plugins",
        "/codex      launch Codex",
        "/claude     launch Claude",
        "/opencode   launch OpenCode",
        "/quit       exit Orchester",
        "Esc         close help",
    ];
    let shortcuts = [
        "Keyboard shortcuts",
        "",
        "Compose                         Session                         Transcript",
        "/        Commands               ←       Agents (empty prompt)  PgUp/PgDn  Scroll",
        "Ctrl+J   New line               ?       Toggle shortcuts       Ctrl+Home  Oldest",
        "Tab      Complete or queue      Enter   Send message           Ctrl+End   Latest",
        "↑ / ↓    Input history          Ctrl+C  Interrupt / quit       Ctrl+T     Transcript",
        "Ctrl+R   Search history         Esc Esc Edit last message      Ctrl+L     Clear screen",
        "@ + Tab  Mention a file         /new    New conversation       /diff      Git changes",
        "Ctrl+U/K Cut to start/end       Ctrl+Y  Paste cut text         Esc        Close",
        "",
        "Model: /model   Providers: /model add   Themes: /theme   History: /resume",
    ];
    let compact_keys = [
        "Keyboard shortcuts",
        "/           Commands    ·   @ + Tab   Mention files",
        "Ctrl+J      New line    ·   Tab       Queue while busy",
        "Ctrl+R      History     ·   Esc Esc   Edit last message",
        "Ctrl+T      Transcript  ·   Ctrl+L    Clear screen",
        "Ctrl+U/K    Cut text    ·   Ctrl+Y    Paste cut text",
        "Ctrl+C      Interrupt   ·   Ctrl+D    Quit on empty input",
        "/agent      choose a delegate",
        "/model      choose a model or provider",
        "/resume     resume a conversation",
        "Esc         close help",
    ];
    let lines = if width >= 100 {
        &shortcuts[..]
    } else if (10..=10000).contains(&max_rows) && width >= 55 {
        &compact_keys[..]
    } else {
        &commands[..]
    };
    let count = lines.len().min(max_rows);
    if max_rows <= 10_000 {
        for _ in count..max_rows {
            writeln!(out)?;
        }
    }
    for line in lines.iter().take(max_rows) {
        writeln!(
            out,
            "{}",
            crate::theme::color_commands(&truncate(line, width), palette)
        )?;
    }
    Ok(())
}

fn render_compact_command_palette<W: Write>(
    out: &mut W,
    command: &str,
    choices: &[AgentChoice],
    selected: usize,
    width: usize,
    max_rows: usize,
    palette: ThemePalette,
) -> io::Result<()> {
    let matches = matching_commands(command, choices);
    let start = selection_window_start(selected, matches.len(), max_rows);
    for (index, item) in matches.iter().enumerate().skip(start).take(max_rows) {
        let marker = if index == selected { "›" } else { " " };
        let name = sanitize_terminal_text(&item.name);
        let description = sanitize_terminal_text(&item.description);
        let style = if index == selected {
            palette.selection
        } else {
            palette.accent
        };
        let line = truncate(&format!("{marker} {name}"), width);
        let remaining = width.saturating_sub(display_width(&line));
        let description = truncate(&format!(" {description}"), remaining);
        if index == selected {
            writeln!(
                out,
                "{style}{line}{description}{}{RESET}",
                " ".repeat(remaining.saturating_sub(display_width(&description)))
            )?;
        } else {
            writeln!(
                out,
                "{style}{line}{RESET}{}{description}{RESET}",
                palette.dim
            )?;
        }
    }
    Ok(())
}

fn render_line_home<W: Write>(
    out: &mut W,
    choices: &[AgentChoice],
    default_agent: Option<&str>,
) -> io::Result<()> {
    let selectable = selectable_agents(choices);
    let selected = default_index(&selectable, default_agent);
    let selected_agent = selectable.get(selected);
    let (cols, _) = terminal::size().unwrap_or((100, 30));
    let width = (cols as usize).clamp(50, 132);

    writeln!(out)?;
    render_delegate_panel(out, width, selected_agent)?;
    writeln!(out)
}

pub fn render_line_startup_home<W: Write>(out: &mut W, model_status: &str) -> io::Result<()> {
    let (cols, _) = terminal::size().unwrap_or((100, 30));
    let width = (cols as usize).clamp(50, 132);

    render_workspace_header(out, width, 3, model_status, Theme::default().palette())?;
    writeln!(out)?;
    writeln!(
        out,
        "{}",
        crate::theme::color_commands("Type a task for Orchester, or /model, /theme, /resume, /permissions, /status, /agent, /codex, /claude, /opencode.", crate::theme::load_user_theme().palette())
    )?;
    writeln!(
        out,
        "{DIM}Use `orchester run --agent <name> <prompt>` for scripts.{RESET}"
    )?;
    write!(out, "{CYAN}orchester>{RESET} ")?;
    out.flush()
}

pub fn render_line_continue_prompt<W: Write>(out: &mut W) -> io::Result<()> {
    write!(out, "{CYAN}orchester>{RESET} ")?;
    out.flush()
}

fn render_delegate_panel<W: Write>(
    out: &mut W,
    width: usize,
    selected_agent: Option<&AgentChoice>,
) -> io::Result<()> {
    let selected = selected_agent
        .map(|agent| format!("{} ({})", agent.name, launch_label(agent)))
        .unwrap_or_else(|| "none".to_string());
    let rows = vec![
        "Delegated agent".to_string(),
        String::new(),
        format!("Selected: {selected}"),
        format!("directory: {}", current_directory_text()),
        "Enter launches; Esc returns to Orchester".to_string(),
    ];
    render_info_box(out, width, &rows, Theme::default().palette())
}

fn render_info_box<W: Write>(
    out: &mut W,
    width: usize,
    rows: &[String],
    palette: ThemePalette,
) -> io::Result<()> {
    let panel_width = width.clamp(20, 84);
    let content_width = panel_width.saturating_sub(4);
    writeln!(
        out,
        "{}+{}+{RESET}",
        palette.dim,
        "-".repeat(panel_width - 2)
    )?;
    for row in rows {
        let row = truncate(&sanitize_terminal_text(row), content_width);
        let pad = " ".repeat(content_width.saturating_sub(display_width(&row)));
        writeln!(
            out,
            "{}|{RESET} {row}{pad} {}|{RESET}",
            palette.dim, palette.dim
        )?;
    }
    writeln!(
        out,
        "{}+{}+{RESET}",
        palette.dim,
        "-".repeat(panel_width - 2)
    )
}

/// The Codex-style bottom bar: directory, model (with its reasoning effort),
/// the effective access policy, and the live turn state as its own trailing
/// segment. An idle session keeps the three standing segments only, so the row
/// does not flicker while the operator types.
fn status_segments(model_status: &str, progress: Option<&str>) -> Vec<String> {
    let mut segments = vec![
        current_directory_text(),
        sanitize_terminal_text(model_status),
        "governed workspace".to_string(),
    ];
    if let Some(progress) = progress.map(sanitize_terminal_text) {
        if !progress.trim().is_empty() {
            segments.push(progress);
        }
    }
    segments
}

const STATUS_SEPARATOR: &str = " · ";

fn joined_status_width(segments: &[String]) -> usize {
    let text = segments
        .iter()
        .map(|segment| display_width(segment))
        .sum::<usize>();
    text + display_width(STATUS_SEPARATOR) * segments.len().saturating_sub(1)
}

/// Lays the Codex-style status segments into the available width. A deep
/// checkout path must not crowd the row: the directory gives up its width
/// first, and only its own segment is truncated, so the model, the access
/// policy, and the live turn state stay readable. When the trailing segments
/// alone exceed the row, the line falls back to a plain truncation.
fn fit_status_segments(segments: &[String], width: usize) -> String {
    if segments.is_empty() {
        return String::new();
    }
    if joined_status_width(segments) <= width {
        return segments.join(STATUS_SEPARATOR);
    }
    if segments.len() == 1 {
        return truncate(&segments[0], width);
    }

    let tail = &segments[1..];
    let directory_budget = width
        .saturating_sub(joined_status_width(tail) + display_width(STATUS_SEPARATOR))
        .max(1);
    let mut laid_out = vec![truncate(&segments[0], directory_budget)];
    laid_out.extend(tail.iter().cloned());

    truncate(&laid_out.join(STATUS_SEPARATOR), width)
}

fn render_status_line<W: Write>(
    out: &mut W,
    width: usize,
    model_status: &str,
    progress: Option<&str>,
    palette: ThemePalette,
) -> io::Result<()> {
    let status = fit_status_segments(&status_segments(model_status, progress), width);
    write!(out, "{}{}{RESET}", palette.dim, truncate(&status, width))
}

fn viewport_content_width(cols: u16) -> usize {
    usize::from(cols).saturating_sub(1).max(1)
}

fn current_directory_text() -> String {
    let Ok(cwd) = std::env::current_dir() else {
        return ".".into();
    };
    let home = std::env::var_os(if cfg!(windows) { "USERPROFILE" } else { "HOME" });
    let shown = home
        .filter(|dir| !dir.is_empty())
        .and_then(|dir| cwd.strip_prefix(dir).ok())
        .map(|path| std::path::Path::new("~").join(path))
        .unwrap_or(cwd);
    sanitize_terminal_text(&shown.display().to_string())
}

fn prompt_suggestion() -> &'static str {
    static SUGGESTION: OnceLock<&'static str> = OnceLock::new();

    SUGGESTION.get_or_init(|| {
        let timestamp = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|duration| duration.as_nanos())
            .unwrap_or_default();
        let entropy = timestamp ^ u128::from(std::process::id());
        let index = (entropy % PROMPT_SUGGESTIONS.len() as u128) as usize;
        PROMPT_SUGGESTIONS[index]
    })
}

fn render_command_palette<W: Write>(
    out: &mut W,
    command: &str,
    choices: &[AgentChoice],
    selected: usize,
    max_rows: usize,
    width: usize,
    palette: ThemePalette,
) -> io::Result<()> {
    if max_rows == 0 {
        return Ok(());
    }
    let matches = matching_commands(command, choices);
    render_command_items(out, &matches, selected, max_rows, width, palette)
}

fn render_delegate_command_palette<W: Write>(
    out: &mut W,
    command: &str,
    choices: &[AgentChoice],
    selected: usize,
    max_rows: usize,
    width: usize,
) -> io::Result<()> {
    if max_rows == 0 {
        return Ok(());
    }
    let matches = matching_delegate_commands(command, choices);
    render_command_items(
        out,
        &matches,
        selected,
        max_rows,
        width,
        Theme::default().palette(),
    )
}

fn render_command_items<W: Write>(
    out: &mut W,
    matches: &[commands::CommandItem],
    selected: usize,
    max_rows: usize,
    width: usize,
    palette: ThemePalette,
) -> io::Result<()> {
    if matches.is_empty() {
        writeln!(out, "  {}No matching commands{RESET}", palette.dim)?;
        return Ok(());
    }
    let start = selection_window_start(selected, matches.len(), max_rows);
    for (i, item) in matches.iter().enumerate().skip(start).take(max_rows) {
        let marker = if i == selected { "›" } else { " " };
        let color = if i == selected {
            palette.selection
        } else {
            palette.accent
        };
        let reset = RESET;
        let name = truncate(&sanitize_terminal_text(&item.name), 16);
        let name_pad = " ".repeat(16usize.saturating_sub(display_width(&name)));
        let description = sanitize_terminal_text(&item.description);
        let line = truncate(&format!("{marker} {name}{name_pad}"), width);
        let remaining = width.saturating_sub(display_width(&line));
        let description = truncate(&format!(" {description}"), remaining);
        if i == selected {
            writeln!(
                out,
                "{color}{line}{description}{}{reset}",
                " ".repeat(remaining.saturating_sub(display_width(&description)))
            )?;
        } else {
            writeln!(
                out,
                "{color}{line}{reset}{}{description}{reset}",
                palette.dim
            )?;
        }
    }
    Ok(())
}

fn render_no_runnable_agents<W: Write>(out: &mut W) -> io::Result<()> {
    writeln!(out, "{RED}No runnable agents were found.{RESET}")
}

fn read_line<R: BufRead>(input: &mut R) -> io::Result<Option<String>> {
    let mut line = String::new();
    let read = input.read_line(&mut line)?;
    if read == 0 {
        Ok(None)
    } else {
        Ok(Some(line))
    }
}

pub fn read_startup_line<R: BufRead>(input: &mut R) -> io::Result<Option<String>> {
    read_line(input)
}

fn selectable_agents(choices: &[AgentChoice]) -> Vec<AgentChoice> {
    choices
        .iter()
        .filter(|choice| choice.is_available())
        .cloned()
        .collect()
}

fn default_index(choices: &[AgentChoice], default_agent: Option<&str>) -> usize {
    default_agent
        .and_then(|default| choices.iter().position(|choice| choice.name == default))
        .unwrap_or(0)
}

fn render_kinds(cap: &Capability) -> String {
    if cap.kinds.is_empty() {
        return "-".into();
    }
    cap.kinds
        .iter()
        .map(kind_word)
        .collect::<Vec<_>>()
        .join(",")
}

fn kind_word(kind: &TaskKind) -> String {
    match kind {
        TaskKind::Code => "code".into(),
        TaskKind::Review => "review".into(),
        TaskKind::Chat => "chat".into(),
        TaskKind::Browser => "browser".into(),
        TaskKind::Custom(s) => s.clone(),
    }
}

fn status_label(status: AvailabilityStatus) -> String {
    match status {
        AvailabilityStatus::Available => format!("{GREEN}ready{RESET}"),
        AvailabilityStatus::Unknown => format!("{YELLOW}unknown{RESET}"),
        AvailabilityStatus::Missing => format!("{RED}missing{RESET}"),
    }
}

fn plain_status(status: AvailabilityStatus) -> &'static str {
    match status {
        AvailabilityStatus::Available => "ready",
        AvailabilityStatus::Unknown => "unknown",
        AvailabilityStatus::Missing => "missing",
    }
}

fn launch_label(choice: &AgentChoice) -> &'static str {
    if choice.native_command.is_some() {
        "native"
    } else if choice.supports_resume {
        "adapter resume"
    } else {
        "adapter"
    }
}

fn status_rank(status: AvailabilityStatus) -> u8 {
    match status {
        AvailabilityStatus::Available => 0,
        AvailabilityStatus::Unknown => 1,
        AvailabilityStatus::Missing => 2,
    }
}

fn native_rank(choice: &AgentChoice) -> u8 {
    if choice.native_command.is_some() {
        0
    } else {
        1
    }
}

fn agent_rank(name: &str) -> u8 {
    match name {
        "codex" => 0,
        "claude" => 1,
        "opencode" => 2,
        _ => 100,
    }
}

fn truncate(s: &str, max: usize) -> String {
    if display_width(s) <= max {
        return s.to_string();
    }

    let suffix = if max >= 3 { "..." } else { "" };
    let budget = max.saturating_sub(display_width(suffix));
    let mut width = 0;
    let mut out = String::new();
    for grapheme in s.graphemes(true) {
        let ch_width = display_width(grapheme);
        if width + ch_width > budget {
            break;
        }
        out.push_str(grapheme);
        width += ch_width;
    }
    out.push_str(suffix);
    out
}

fn display_width(s: &str) -> usize {
    UnicodeWidthStr::width(s)
}

fn sanitize_terminal_text(s: &str) -> String {
    s.chars()
        .flat_map(|ch| {
            if ch.is_control() {
                ch.escape_default().collect::<Vec<_>>()
            } else {
                vec![ch]
            }
        })
        .collect()
}

pub(crate) fn clean_transcript_text(s: &str) -> String {
    clean_transcript_delta(s).trim().to_owned()
}

pub(crate) fn clean_transcript_delta(s: &str) -> String {
    let mut cleaned = String::new();
    let mut chars = s.chars().peekable();
    while let Some(character) = chars.next() {
        if character == '\x1b' {
            if matches!(chars.peek(), Some('[')) {
                chars.next();
                for terminator in chars.by_ref() {
                    if ('@'..='~').contains(&terminator) {
                        break;
                    }
                }
            } else {
                let _ = chars.next();
            }
            continue;
        }
        if character == '\r' {
            continue;
        }
        if character.is_control() && character != '\n' && character != '\t' {
            cleaned.extend(character.escape_default());
        } else {
            cleaned.push(character);
        }
    }
    cleaned
}

fn is_quit(input: &str) -> bool {
    matches!(input, "/quit" | "/exit" | "/q" | "quit" | "exit" | "q")
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

    fn press_key(
        input: &mut Composer,
        selected: &mut usize,
        show_help: &mut bool,
        scroll_offset: &mut usize,
        code: KeyCode,
        modifiers: KeyModifiers,
    ) -> Option<HomeAction> {
        handle_chat_input(
            TerminalEvent::Key(KeyEvent::new(code, modifiers)),
            input,
            selected,
            show_help,
            scroll_offset,
            &[],
            120,
        )
    }

    #[test]
    fn interrupts_turn_recognises_capitalised_control_c_and_escape_presses() {
        for letter in ['c', 'C'] {
            let event =
                TerminalEvent::Key(KeyEvent::new(KeyCode::Char(letter), KeyModifiers::CONTROL));
            assert!(interrupts_turn(&event), "{letter}");
        }
        assert!(interrupts_turn(&TerminalEvent::Key(KeyEvent::new(
            KeyCode::Esc,
            KeyModifiers::NONE
        ))));
        assert!(!interrupts_turn(&TerminalEvent::Key(KeyEvent::new(
            KeyCode::Char('C'),
            KeyModifiers::NONE
        ))));
        assert!(!interrupts_turn(&TerminalEvent::Key(KeyEvent::new(
            KeyCode::Char('C'),
            KeyModifiers::CONTROL | KeyModifiers::ALT
        ))));
        assert!(!interrupts_turn(&TerminalEvent::Key(
            KeyEvent::new_with_kind(
                KeyCode::Char('C'),
                KeyModifiers::CONTROL,
                KeyEventKind::Release
            )
        )));
        assert!(!interrupts_turn(&TerminalEvent::Paste("C".into())));
    }

    #[test]
    fn capitalised_control_shortcuts_drive_chat_actions_like_lowercase_ones() {
        let mut selected = 0;
        let mut help = false;
        let mut scroll = 0;

        let mut draft = Composer::from("draft");
        assert_eq!(
            press_key(
                &mut draft,
                &mut selected,
                &mut help,
                &mut scroll,
                KeyCode::Char('C'),
                KeyModifiers::CONTROL
            ),
            None
        );
        assert!(draft.is_empty());
        assert_eq!(
            press_key(
                &mut draft,
                &mut selected,
                &mut help,
                &mut scroll,
                KeyCode::Char('C'),
                KeyModifiers::CONTROL
            ),
            Some(HomeAction::Quit)
        );

        help = true;
        draft.insert("question");
        assert_eq!(
            press_key(
                &mut draft,
                &mut selected,
                &mut help,
                &mut scroll,
                KeyCode::Char('C'),
                KeyModifiers::CONTROL
            ),
            None
        );
        assert!(draft.is_empty());
        assert!(!help);

        assert_eq!(
            press_key(
                &mut draft,
                &mut selected,
                &mut help,
                &mut scroll,
                KeyCode::Char('D'),
                KeyModifiers::CONTROL
            ),
            Some(HomeAction::Quit)
        );
        let mut nonempty = Composer::from("abc");
        assert_eq!(
            press_key(
                &mut nonempty,
                &mut selected,
                &mut help,
                &mut scroll,
                KeyCode::Char('A'),
                KeyModifiers::CONTROL
            ),
            None
        );
        assert_eq!(
            press_key(
                &mut nonempty,
                &mut selected,
                &mut help,
                &mut scroll,
                KeyCode::Char('D'),
                KeyModifiers::CONTROL
            ),
            None
        );
        assert_eq!(nonempty.text(), "bc");

        let mut draft = Composer::from("draft");
        for letter in ['l', 'L'] {
            assert_eq!(
                press_key(
                    &mut draft,
                    &mut selected,
                    &mut help,
                    &mut scroll,
                    KeyCode::Char(letter),
                    KeyModifiers::CONTROL
                ),
                Some(HomeAction::Session(SessionAction::Clear))
            );
        }
        for letter in ['t', 'T'] {
            assert_eq!(
                press_key(
                    &mut draft,
                    &mut selected,
                    &mut help,
                    &mut scroll,
                    KeyCode::Char(letter),
                    KeyModifiers::CONTROL
                ),
                Some(HomeAction::Session(SessionAction::Transcript))
            );
        }
        assert_eq!(draft.text(), "draft");
    }

    #[test]
    fn overlay_capitalised_control_c_cancels_without_confirming() {
        let mut overlay = CommandOverlay::new("Title", "hint", vec![OverlayItem::new("one", "")]);
        for letter in ['c', 'C'] {
            assert_eq!(
                handle_overlay_key(
                    KeyEvent::new(KeyCode::Char(letter), KeyModifiers::CONTROL),
                    &mut overlay
                ),
                Some(OverlayInput::Cancel)
            );
        }
        assert_eq!(
            handle_overlay_key(
                KeyEvent::new(KeyCode::Char('C'), KeyModifiers::NONE),
                &mut overlay
            ),
            None
        );
        assert_eq!(overlay.selected, 0);
    }

    #[test]
    fn reference_shortcuts_work_with_empty_input_and_preserve_drafts() {
        let mut input = Composer::default();
        let mut selected = 0;
        let mut help = false;
        let mut scroll = 0;
        handle_chat_input(
            TerminalEvent::Key(KeyEvent::new(KeyCode::Char('?'), KeyModifiers::NONE)),
            &mut input,
            &mut selected,
            &mut help,
            &mut scroll,
            &[],
            120,
        );
        assert!(help);
        assert!(input.is_empty());
        handle_chat_input(
            TerminalEvent::Key(KeyEvent::new(KeyCode::Char('?'), KeyModifiers::NONE)),
            &mut input,
            &mut selected,
            &mut help,
            &mut scroll,
            &[],
            120,
        );
        assert!(!help);
        assert_eq!(
            handle_chat_input(
                TerminalEvent::Key(KeyEvent::new(KeyCode::Left, KeyModifiers::NONE)),
                &mut input,
                &mut selected,
                &mut help,
                &mut scroll,
                &[],
                120
            ),
            Some(HomeAction::AgentCenter)
        );
        input.insert("why");
        handle_chat_input(
            TerminalEvent::Paste("?".into()),
            &mut input,
            &mut selected,
            &mut help,
            &mut scroll,
            &[],
            120,
        );
        assert_eq!(input.text(), "why?");
        assert!(!help);
    }

    #[test]
    fn keyboard_burst_preserves_single_key_and_batches_text() {
        let question = TerminalEvent::Key(KeyEvent::new(KeyCode::Char('?'), KeyModifiers::NONE));
        assert_eq!(finish_text_burst(question.clone(), "?".into()), question);
        assert_eq!(
            finish_text_burst(question, "?why".into()),
            TerminalEvent::Paste("?why".into())
        );
        assert_eq!(printable_key_text(&TerminalEvent::Paste("?".into())), None);
    }

    #[test]
    fn pasted_question_mark_remains_literal_in_empty_prompt() {
        let mut input = Composer::default();
        let mut selected = 0;
        let mut help = false;
        let mut scroll = 0;
        handle_chat_input(
            TerminalEvent::Paste("?".into()),
            &mut input,
            &mut selected,
            &mut help,
            &mut scroll,
            &[],
            120,
        );
        assert_eq!(input.text(), "?");
        assert!(!help);
    }

    #[test]
    fn portrait_is_centered_and_bounded_at_terminal_sizes() {
        for (width, height) in [(80, 17), (199, 48), (39, 12)] {
            let mut out = Vec::new();
            brand::render(&mut out, width, height).unwrap();
            let plain = strip_ansi(&String::from_utf8(out).unwrap());
            let first = plain
                .lines()
                .find(|line| line.contains(['▀', '▄']))
                .unwrap();
            let portrait = 128.min(width * 2 / 3).min((height - 2) * 2).max(8) & !1;
            let left = (width - portrait) / 2;
            assert!(first.starts_with(&" ".repeat(left)));
            assert_eq!(first.chars().count(), left + portrait);
            assert!((width - portrait).abs_diff(left * 2) <= 1);
            assert!(portrait <= 128);
            assert!(portrait / 2 <= height.saturating_sub(2));
            assert!(portrait / 2 >= height / 3);
            assert!(plain.lines().count() <= height);
            assert!(plain.lines().all(|line| display_width(line) <= width));
        }
    }

    #[test]
    fn fixed_body_reserves_terminal_height_for_bottom_composer() {
        let mut out = Vec::new();
        assert_eq!(render_fixed_body(&mut out, b"answer\n", 18).unwrap(), 18);
        assert_eq!(String::from_utf8(out).unwrap().lines().count(), 18);
    }

    #[test]
    fn chat_key_reducer_submits_and_reserves_escape_for_editing() {
        let choices = vec![choice("mock", AvailabilityStatus::Available, None)];
        let mut input = String::from("hello");
        let mut selected = 0;
        let mut show_help = false;

        let submit = handle_chat_key(
            KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE),
            &mut input,
            &mut selected,
            &mut show_help,
            &choices,
        );
        assert_eq!(submit, Some(HomeAction::Submit("hello".into())));
        assert_eq!(input, "hello");

        input.clear();
        assert_eq!(
            handle_chat_key(
                KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE),
                &mut input,
                &mut selected,
                &mut show_help,
                &choices,
            ),
            None
        );
        assert_eq!(
            handle_chat_key(
                KeyEvent::new(KeyCode::Char('c'), KeyModifiers::CONTROL),
                &mut input,
                &mut selected,
                &mut show_help,
                &choices,
            ),
            Some(HomeAction::Quit)
        );
    }

    #[test]
    fn chat_key_reducer_toggles_help_without_submitting() {
        let choices = vec![choice("mock", AvailabilityStatus::Available, None)];
        let mut input = String::from("/help");
        let mut selected = 0;
        let mut show_help = false;

        assert_eq!(
            handle_chat_key(
                KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE),
                &mut input,
                &mut selected,
                &mut show_help,
                &choices,
            ),
            None
        );
        assert!(input.is_empty());
        assert!(show_help);

        assert_eq!(
            handle_chat_key(
                KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE),
                &mut input,
                &mut selected,
                &mut show_help,
                &choices,
            ),
            None
        );
        assert!(!show_help);
    }

    #[test]
    fn chat_key_reducer_scrolls_without_displacing_slash_palette_selection() {
        let choices = vec![choice("mock", AvailabilityStatus::Available, None)];
        let mut input = String::from("/status");
        let mut selected = 0;
        let mut show_help = false;
        let mut scroll_offset = 0;

        assert_eq!(
            handle_chat_key_with_scroll(
                KeyEvent::new(KeyCode::PageUp, KeyModifiers::NONE),
                &mut input,
                &mut selected,
                &mut show_help,
                &mut scroll_offset,
                &choices,
            ),
            None
        );
        assert!(scroll_offset > 0);

        handle_chat_key_with_scroll(
            KeyEvent::new(KeyCode::Home, KeyModifiers::CONTROL),
            &mut input,
            &mut selected,
            &mut show_help,
            &mut scroll_offset,
            &choices,
        );
        assert_eq!(scroll_offset, usize::MAX);

        handle_chat_key_with_scroll(
            KeyEvent::new(KeyCode::PageDown, KeyModifiers::NONE),
            &mut input,
            &mut selected,
            &mut show_help,
            &mut scroll_offset,
            &choices,
        );
        assert_eq!(scroll_offset, 0);

        handle_chat_key_with_scroll(
            KeyEvent::new(KeyCode::End, KeyModifiers::CONTROL),
            &mut input,
            &mut selected,
            &mut show_help,
            &mut scroll_offset,
            &choices,
        );
        assert_eq!(scroll_offset, 0);

        scroll_offset = 3;
        handle_chat_key_with_scroll(
            KeyEvent::new(KeyCode::Up, KeyModifiers::NONE),
            &mut input,
            &mut selected,
            &mut show_help,
            &mut scroll_offset,
            &choices,
        );
        assert_eq!(scroll_offset, 3);
    }

    #[test]
    fn clean_transcript_text_removes_styles_without_losing_lines() {
        let text = format!("{BOLD}status{RESET}\nsecond\x1b[31m line{RESET}");
        assert_eq!(clean_transcript_text(&text), "status\nsecond line");
    }

    #[test]
    fn clean_transcript_delta_preserves_stream_spacing() {
        let text = format!("hello {BOLD}world{RESET}\n");
        assert_eq!(clean_transcript_delta(&text), "hello world\n");
    }

    #[test]
    fn select_agent_accepts_name() {
        let choices = vec![
            choice("codex", AvailabilityStatus::Missing, Some("codex")),
            choice("mock", AvailabilityStatus::Available, None),
        ];
        let mut input = Cursor::new(b"mock\n");
        let mut out = Vec::new();

        let selected = select_agent_line(&mut input, &mut out, &choices, None)
            .unwrap()
            .unwrap();

        assert_eq!(selected.name, "mock");
    }

    #[test]
    fn select_agent_skips_missing_numbering() {
        let choices = vec![
            choice("codex", AvailabilityStatus::Missing, Some("codex")),
            choice("mock", AvailabilityStatus::Available, None),
        ];
        let mut input = Cursor::new(b"1\n");
        let mut out = Vec::new();

        let selected = select_agent_line(&mut input, &mut out, &choices, None)
            .unwrap()
            .unwrap();

        assert_eq!(selected.name, "mock");
    }

    #[test]
    fn prompt_action_parses_agent_switch_with_argument() {
        let choices = vec![choice("mock", AvailabilityStatus::Available, None)];

        assert_eq!(
            parse_prompt_action("/agent switch", &choices),
            PromptAction::PickAgent
        );
    }

    #[test]
    fn prompt_action_parses_command_aliases() {
        let choices = vec![choice("mock", AvailabilityStatus::Available, None)];

        assert_eq!(parse_prompt_action("/q", &choices), PromptAction::Quit);
        assert_eq!(parse_prompt_action("/exit", &choices), PromptAction::Quit);
        assert_eq!(
            parse_prompt_action("/agents", &choices),
            PromptAction::ListAgents
        );
        assert_eq!(
            parse_prompt_action("/doctor", &choices),
            PromptAction::ListAgents
        );
        assert_eq!(parse_prompt_action("?", &choices), PromptAction::Help);
    }

    #[test]
    fn status_command_is_typed_in_home_and_delegate_prompts() {
        let choices = vec![choice("mock", AvailabilityStatus::Available, None)];

        assert_eq!(
            parse_home_action("/status", &choices),
            HomeAction::Workspace(WorkspaceCommand::Status)
        );
        assert_eq!(
            parse_prompt_action("/status", &choices),
            PromptAction::Workspace(WorkspaceCommand::Status)
        );
        assert_eq!(parse_home_action("/status now", &choices), HomeAction::Help);
    }

    #[test]
    fn permissions_command_is_typed_in_home_and_delegate_prompts() {
        let choices = vec![choice("mock", AvailabilityStatus::Available, None)];

        assert_eq!(
            parse_home_action("/permissions", &choices),
            HomeAction::Workspace(WorkspaceCommand::Permissions)
        );
        assert_eq!(
            parse_prompt_action("/permissions", &choices),
            PromptAction::Workspace(WorkspaceCommand::Permissions)
        );
        assert_eq!(
            parse_home_action("/permissions now", &choices),
            HomeAction::Help
        );
    }

    /// `/config` is the one command that must work when configuration does not,
    /// so it is routed like any other workspace command rather than being
    /// reachable only through the palette.
    #[test]
    fn config_command_is_typed_in_home_and_delegate_prompts() {
        let choices = vec![choice("mock", AvailabilityStatus::Available, None)];

        assert_eq!(
            parse_home_action("/config", &choices),
            HomeAction::Workspace(WorkspaceCommand::Config)
        );
        assert_eq!(
            parse_prompt_action("/config", &choices),
            PromptAction::Workspace(WorkspaceCommand::Config)
        );
        assert_eq!(parse_home_action("/config now", &choices), HomeAction::Help);
    }

    #[test]
    fn resume_command_is_typed_in_home_and_delegate_prompts() {
        let choices = vec![choice("mock", AvailabilityStatus::Available, None)];

        assert_eq!(
            parse_home_action("/resume", &choices),
            HomeAction::Workspace(WorkspaceCommand::Resume)
        );
        assert_eq!(
            parse_prompt_action("/resume", &choices),
            PromptAction::Workspace(WorkspaceCommand::Resume)
        );
        assert_eq!(
            parse_home_action("/resume latest", &choices),
            HomeAction::Help
        );
    }

    #[test]
    fn login_and_logout_are_typed_in_home_and_delegate_prompts() {
        let choices = vec![choice("mock", AvailabilityStatus::Available, None)];

        assert_eq!(
            parse_home_action("/login", &choices),
            HomeAction::Workspace(WorkspaceCommand::Credential(CredentialCommand::Login {
                provider: None
            }))
        );
        assert_eq!(
            parse_prompt_action("/login OpenAI", &choices),
            PromptAction::Workspace(WorkspaceCommand::Credential(CredentialCommand::Login {
                provider: Some("OpenAI".into())
            }))
        );
        assert_eq!(
            parse_home_action("/logout", &choices),
            HomeAction::Workspace(WorkspaceCommand::Credential(CredentialCommand::Logout {
                provider: None
            }))
        );
        assert_eq!(
            parse_prompt_action("/logout OpenAI", &choices),
            PromptAction::Workspace(WorkspaceCommand::Credential(CredentialCommand::Logout {
                provider: Some("OpenAI".into())
            }))
        );
        assert_eq!(
            parse_prompt_action("/login OpenAI spare", &choices),
            PromptAction::Help
        );
    }

    #[test]
    fn model_query_is_typed_in_home_and_delegate_prompts() {
        let choices = vec![choice("mock", AvailabilityStatus::Available, None)];

        assert_eq!(
            parse_home_action("/model", &choices),
            HomeAction::Workspace(WorkspaceCommand::Model(ModelCommand::Show))
        );
        assert_eq!(
            parse_prompt_action("/model", &choices),
            PromptAction::Workspace(WorkspaceCommand::Model(ModelCommand::Show))
        );
        assert_eq!(
            parse_home_action("/model fast", &choices),
            HomeAction::Workspace(WorkspaceCommand::Model(ModelCommand::SelectProfile(
                "fast".into()
            )))
        );
        assert_eq!(
            parse_prompt_action("/model --configured", &choices),
            PromptAction::Workspace(WorkspaceCommand::Model(ModelCommand::UseConfigured))
        );
        assert_eq!(
            parse_home_action("/model fast extra", &choices),
            HomeAction::Help
        );
    }

    #[test]
    fn plugin_commands_preserve_typed_subcommands() {
        let choices = vec![choice("mock", AvailabilityStatus::Available, None)];

        assert_eq!(
            parse_prompt_action("/plugins", &choices),
            PromptAction::Plugins(PluginAction::List)
        );
        assert_eq!(
            parse_prompt_action("/plugins status claude", &choices),
            PromptAction::Plugins(PluginAction::Status("claude".into()))
        );
        assert_eq!(
            parse_prompt_action("/plugins install claude", &choices),
            PromptAction::Plugins(PluginAction::Install("claude".into()))
        );
        assert_eq!(
            parse_prompt_action("/plugins remove claude", &choices),
            PromptAction::Plugins(PluginAction::Remove("claude".into()))
        );
        assert_eq!(
            parse_home_action("/plugins", &choices),
            HomeAction::Plugins(PluginAction::List)
        );
    }

    #[test]
    fn prompt_action_parses_dynamic_agent_command() {
        let choices = vec![choice(
            "codex",
            AvailabilityStatus::Available,
            Some("codex"),
        )];

        assert_eq!(
            parse_prompt_action("/codex", &choices),
            PromptAction::LaunchAgent("codex".into())
        );
    }

    #[test]
    fn prompt_action_runs_plain_text() {
        let choices = vec![choice("mock", AvailabilityStatus::Available, None)];
        let agent = choices[0].clone();
        let mut input = Cursor::new(b"write tests\n");
        let mut out = Vec::new();

        let action =
            read_prompt_action(&mut input, &mut out, &agent, Some("sid"), &choices).unwrap();

        assert_eq!(action, PromptAction::Run("write tests".into()));
    }

    #[test]
    fn delegate_home_renders_explicit_selection_without_brand_art() {
        let choices = vec![choice(
            "codex",
            AvailabilityStatus::Available,
            Some("codex"),
        )];
        let mut out = Vec::new();

        render_home(&mut out, &choices, 0, "", 0, "").unwrap();

        let rendered = String::from_utf8_lossy(&out);
        let plain = strip_ansi(&rendered);
        assert!(
            plain.contains("Delegated agent"),
            "home output:\n{rendered}"
        );
        assert!(
            plain.contains("Selected: codex"),
            "home output:\n{rendered}"
        );
        assert!(!plain.contains("/#\\"), "home output:\n{rendered}");
    }

    #[test]
    fn delegate_picker_respects_the_viewport_and_keeps_selection_visible() {
        let choices = (0..20)
            .map(|index| {
                choice(
                    &format!("worker{index}"),
                    AvailabilityStatus::Available,
                    Some("worker"),
                )
            })
            .collect::<Vec<_>>();
        let mut out = Vec::new();

        render_home_frame(
            &mut out,
            PickerView {
                width: 40,
                height: 8,
                choices: &choices,
                selected: 19,
                command: "",
                command_selected: 0,
                message: "",
            },
        )
        .unwrap();

        let plain = strip_ansi(&String::from_utf8(out).unwrap());
        assert!(
            plain.lines().count() <= 8,
            "picker exceeded its row budget:\n{plain}"
        );
        assert!(
            plain.lines().all(|line| display_width(line) <= 40),
            "picker exceeded its column budget:\n{plain}"
        );
        assert!(
            plain.lines().any(|line| line.contains("> worker19")),
            "selected agent is not visible:\n{plain}"
        );
    }

    #[test]
    fn delegate_picker_command_palette_stays_bounded_and_visible() {
        let choices = (0..20)
            .map(|index| {
                choice(
                    &format!("worker{index}"),
                    AvailabilityStatus::Available,
                    Some("worker"),
                )
            })
            .collect::<Vec<_>>();
        let selected = matching_delegate_commands("/", &choices).len() - 1;
        let mut out = Vec::new();

        render_home_frame(
            &mut out,
            PickerView {
                width: 40,
                height: 8,
                choices: &choices,
                selected: 19,
                command: "/",
                command_selected: selected,
                message: "",
            },
        )
        .unwrap();

        let plain = strip_ansi(&String::from_utf8(out).unwrap());
        assert!(
            plain.lines().count() <= 8,
            "picker palette exceeded its row budget:\n{plain}"
        );
        assert!(
            plain.lines().all(|line| display_width(line) <= 40),
            "picker palette exceeded its column budget:\n{plain}"
        );
        assert!(
            plain.lines().any(|line| line.contains("› /worker19")),
            "selected command is not visible:\n{plain}"
        );
    }

    #[test]
    fn leaving_delegate_commands_replaces_the_palette_without_global_clear() {
        let choices = (0..8)
            .map(|index| {
                choice(
                    &format!("worker{index}"),
                    AvailabilityStatus::Available,
                    Some("worker"),
                )
            })
            .collect::<Vec<_>>();
        let selected_command = matching_delegate_commands("/", &choices).len() - 1;
        let mut presenter = FramePresenter::default();
        let mut out = Vec::new();
        present_home(
            &mut presenter,
            &mut out,
            PickerView {
                width: 40,
                height: 8,
                choices: &choices,
                selected: 7,
                command: "/",
                command_selected: selected_command,
                message: "",
            },
        )
        .unwrap();
        out.clear();

        present_home(
            &mut presenter,
            &mut out,
            PickerView {
                width: 40,
                height: 8,
                choices: &choices,
                selected: 7,
                command: "",
                command_selected: 0,
                message: "",
            },
        )
        .unwrap();

        let update = String::from_utf8(out).unwrap();
        assert!(!update.contains("/worker7"));
        assert!(!update.contains("\x1b[J"));
        assert!(!update.contains("\x1b[2J"));
        assert!(update.contains("worker7"));
    }

    #[test]
    fn startup_home_is_distinct_from_the_delegate_picker() {
        let mut out = Vec::new();
        render_chat_home(&mut out, 100, "", &[], 0, false).unwrap();
        let plain = strip_ansi(&String::from_utf8(out).unwrap());
        assert!(plain.contains(">_ Orchester"));
        assert!(plain.contains("model:") && plain.contains("directory:"));
        assert!(plain.contains("← for agents · ? for shortcuts"));
        assert!(!plain.contains("Selected: codex") && !plain.contains("Choose agent"));
        assert!(
            plain.lines().count() <= 8,
            "the home must leave room for the task: {plain}"
        );
    }

    #[test]
    fn startup_home_offers_a_prompt_and_workspace_context() {
        let mut out = Vec::new();
        render_chat_home(&mut out, 100, "", &[], 0, false).unwrap();
        let plain = strip_ansi(&String::from_utf8(out).unwrap());
        let prompt = plain.lines().find(|line| line.starts_with("› ")).unwrap();
        assert_ne!(prompt.trim(), ">");
        assert!(plain.contains(&current_directory_text()));
        assert!(plain.contains("model not configured"));
        assert!(
            !plain.contains("No recent activity"),
            "history must not be invented"
        );
    }

    #[test]
    fn command_palette_does_not_repeat_the_input_line() {
        let mut out = Vec::new();

        render_chat_home(&mut out, 100, "/", &[], 0, false).unwrap();

        let rendered = String::from_utf8(out).unwrap();
        let plain = strip_ansi(&rendered);
        let prompt_lines = plain.lines().filter(|line| line.trim() == "› /").count();
        assert_eq!(prompt_lines, 1, "command palette output:\n{rendered}");
    }

    #[test]
    fn command_palette_slashes_align_with_the_input() {
        let mut out = Vec::new();

        render_chat_home(&mut out, 100, "/", &[], 0, false).unwrap();

        let rendered = String::from_utf8(out).unwrap();
        let plain = strip_ansi(&rendered);
        let prompt = plain
            .lines()
            .find(|line| line.trim_end() == "› /")
            .expect("startup should render the slash input");
        let candidate = plain
            .lines()
            .find(|line| line.trim_start().starts_with("› /agent"))
            .expect("palette should render the first slash command");
        assert_eq!(
            prompt.find('/'),
            candidate.find('/'),
            "input and command columns must align:\n{plain}"
        );
    }

    /// Suggestions stay directly above the composer and never obscure it.
    #[test]
    fn command_palette_opens_above_the_input_line_like_codex() {
        let mut out = Vec::new();

        render_chat_home_in_viewport(
            &mut out,
            ChatHomeView {
                width: 100,
                height: 24,
                input: "/",
                input_cursor: None,
                choices: &[],
                command_selected: 0,
                show_help: false,
                model_status: "gpt-test",
                transcript: &[],
                busy: None,
                scroll_offset: 0,
                overlay: None,
                theme: Theme::default(),
            },
        )
        .unwrap();

        let plain = strip_ansi(&String::from_utf8(out).unwrap());
        let lines = plain.lines().collect::<Vec<_>>();
        let composer = composer_row(&lines, 100);
        let first_command = lines
            .iter()
            .position(|line| line.trim_start().starts_with("› /agent"))
            .expect("the palette must render its selected command");
        let status = lines
            .iter()
            .rposition(|line| line.contains("gpt-test"))
            .expect("the status row must stay visible");

        assert!(
            first_command < composer,
            "the palette must open above the input line:\n{plain}"
        );
        assert_eq!(
            status,
            lines.len() - 2,
            "the status row must remain above shortcuts:\n{plain}"
        );
        assert!(
            first_command < status,
            "the palette must stay above the status row:\n{plain}"
        );
        assert!(lines.len() <= 24, "24-row frame overflowed:\n{plain}");
        assert_eq!(
            lines.iter().filter(|line| line.trim_end() == "› /").count(),
            1,
            "the input line must render exactly once:\n{plain}"
        );
    }

    #[test]
    fn transcript_command_palette_opens_above_the_input_line() {
        let transcript = [TranscriptEntry::assistant("previous answer")];
        let mut out = Vec::new();

        render_chat_home_in_viewport(
            &mut out,
            ChatHomeView {
                width: 80,
                height: 24,
                input: "/st",
                input_cursor: None,
                choices: &[],
                command_selected: 0,
                show_help: false,
                model_status: "gpt-test",
                transcript: &transcript,
                busy: None,
                scroll_offset: 0,
                overlay: None,
                theme: Theme::default(),
            },
        )
        .unwrap();

        let plain = strip_ansi(&String::from_utf8(out).unwrap());
        let lines = plain.lines().collect::<Vec<_>>();
        let composer = composer_row(&lines, 80);
        let palette = lines
            .iter()
            .position(|line| line.trim_start().starts_with("› /status"))
            .unwrap_or_else(|| panic!("the palette must render the matching command:\n{plain}"));

        assert!(
            palette < composer,
            "the palette must open above the input line:\n{plain}"
        );
        let history = lines
            .iter()
            .position(|line| line.contains("previous answer"))
            .unwrap_or_else(|| panic!("the transcript must stay visible:\n{plain}"));
        assert!(
            history < composer,
            "the transcript must stay above the composer:\n{plain}"
        );
        assert!(lines.len() <= 24, "24-row frame overflowed:\n{plain}");
    }

    #[test]
    fn the_frame_reports_the_insertion_point_after_the_typed_text() {
        let transcript = [TranscriptEntry::assistant("partial answer")];
        let render = |input: &str,
                      transcript: &[TranscriptEntry],
                      show_help: bool,
                      overlay: Option<&CommandOverlay>| {
            let mut out = Vec::new();
            let caret = render_chat_home_frame(
                &mut out,
                ChatHomeView {
                    width: 80,
                    height: 24,
                    input,
                    input_cursor: None,
                    choices: &[],
                    command_selected: 0,
                    show_help,
                    model_status: "gpt-test",
                    transcript,
                    busy: None,
                    scroll_offset: 0,
                    overlay,
                    theme: Theme::default(),
                },
            )
            .unwrap();
            (caret, strip_ansi(&String::from_utf8(out).unwrap()))
        };

        for (label, input, transcript) in [
            ("home", "hello", &[][..]),
            ("transcript", "hi", &transcript[..]),
            ("palette", "/", &[][..]),
        ] {
            let (caret, plain) = render(input, transcript, false, None);
            let caret = caret.unwrap_or_else(|| panic!("{label} lost the caret:\n{plain}"));
            let composer = plain
                .lines()
                .position(|line| line.trim_end() == format!("› {input}"))
                .unwrap_or_else(|| panic!("{label} has no composer row:\n{plain}"));
            assert_eq!(
                usize::from(caret.row),
                composer,
                "{label} caret row:\n{plain}"
            );
            assert_eq!(
                usize::from(caret.column),
                input.len() + 2,
                "{label} caret column:\n{plain}"
            );
        }

        let overlay =
            CommandOverlay::new("Status", "", vec![OverlayItem::new("Model", "configured")]);
        let (caret, plain) = render("", &[], false, Some(&overlay));
        assert!(caret.is_none(), "an overlay owns the input:\n{plain}");
        let (caret, plain) = render("", &[], true, None);
        assert!(caret.is_none(), "the help view owns the input:\n{plain}");
    }

    #[test]
    fn command_palette_scrolls_to_keep_the_selection_visible() {
        let choices = (0..6)
            .map(|index| {
                choice(
                    &format!("worker{index}"),
                    AvailabilityStatus::Available,
                    Some("worker"),
                )
            })
            .collect::<Vec<_>>();
        let selected = matching_commands("/", &choices)
            .iter()
            .position(|item| item.name == "/worker5")
            .expect("test command must be present");

        let mut wide = Vec::new();
        render_chat_home(&mut wide, 100, "/", &choices, selected, false).unwrap();
        let wide = strip_ansi(&String::from_utf8(wide).unwrap());
        assert!(
            wide.lines().any(|line| line.contains("› /worker5")),
            "wide palette must keep the selected command visible:\n{wide}"
        );

        let mut compact = Vec::new();
        render_chat_home(&mut compact, 40, "/", &choices, selected, false).unwrap();
        let compact = strip_ansi(&String::from_utf8(compact).unwrap());
        assert!(
            compact.lines().any(|line| line.contains("› /worker5")),
            "compact palette must keep the selected command visible:\n{compact}"
        );
    }

    #[test]
    fn command_palette_sanitizes_untrusted_agent_labels() {
        let choices = vec![choice(
            "bad\n\x1b[31magent",
            AvailabilityStatus::Available,
            Some("native\n\x1b[2J"),
        )];
        let selected = matching_commands("/", &choices)
            .iter()
            .position(|item| item.name.starts_with("/bad"))
            .unwrap();
        let mut out = Vec::new();

        render_chat_home(&mut out, 100, "/", &choices, selected, false).unwrap();

        let rendered = String::from_utf8(out).unwrap();
        let plain = strip_ansi(&rendered);
        assert!(plain.contains("bad\\n\\u{1b}"));
        assert!(plain.contains("native\\n\\u{1b}[2J"));
        assert!(plain.lines().all(|line| display_width(line) <= 100));
    }

    #[test]
    fn selection_wraps_across_both_edges() {
        assert_eq!(wrapped_selection(0, 3, SelectionDirection::Previous), 2);
        assert_eq!(wrapped_selection(2, 3, SelectionDirection::Next), 0);
        assert_eq!(wrapped_selection(9, 3, SelectionDirection::Next), 0);
        assert_eq!(wrapped_selection(0, 0, SelectionDirection::Previous), 0);
    }

    #[test]
    fn interactive_layout_reserves_the_terminal_last_column() {
        assert_eq!(viewport_content_width(80), 79);
        assert_eq!(viewport_content_width(133), 132);
        assert_eq!(viewport_content_width(200), 199);
    }

    #[test]
    fn interactive_frames_use_synchronized_partial_redraw() {
        let mut out = Vec::new();
        let mut presenter = FramePresenter::default();

        present_chat_home_in_viewport(
            &mut presenter,
            &mut out,
            ChatHomeView {
                width: 80,
                height: usize::MAX,
                input: "/",
                input_cursor: None,
                choices: &[],
                command_selected: 0,
                show_help: false,
                model_status: "model not configured",
                transcript: &[],
                busy: None,
                scroll_offset: 0,
                overlay: None,
                theme: Theme::default(),
            },
        )
        .unwrap();

        let rendered = String::from_utf8(out).unwrap();
        assert!(
            rendered.contains("\x1b[?2026h") && rendered.contains("\x1b[?2026l"),
            "frame must be presented as one synchronized terminal update:\n{rendered}"
        );
        assert!(
            !rendered.contains("\x1b[2J"),
            "interactive redraw must not clear the whole terminal:\n{rendered}"
        );
        assert!(
            !rendered.contains("\x1b[J") && !rendered.contains("\x1b[0J"),
            "interactive redraw must not clear the remaining viewport:\n{rendered}"
        );
        assert!(
            !rendered.contains("\n\x1b[?2026l"),
            "a trailing newline can scroll a frame that exactly fills the viewport:\n{rendered}"
        );

        let mut one_row = Vec::new();
        let mut presenter = FramePresenter::default();
        present_chat_home_in_viewport(
            &mut presenter,
            &mut one_row,
            ChatHomeView {
                width: 80,
                height: 1,
                input: "/",
                input_cursor: None,
                choices: &[],
                command_selected: 0,
                show_help: false,
                model_status: "model not configured",
                transcript: &[],
                busy: None,
                scroll_offset: 0,
                overlay: None,
                theme: Theme::default(),
            },
        )
        .unwrap();
        assert!(
            !String::from_utf8(one_row)
                .unwrap()
                .contains("\n\x1b[?2026l"),
            "one-row frames must not end with a newline"
        );
    }

    #[test]
    fn chat_home_renders_transcript_busy_state_and_fixed_composer() {
        let transcript = vec![
            TranscriptEntry::new(TranscriptRole::User, "old task"),
            TranscriptEntry::new(TranscriptRole::Assistant, "newest answer"),
        ];
        let mut out = Vec::new();
        render_chat_home_in_viewport(
            &mut out,
            ChatHomeView {
                width: 80,
                height: 12,
                input: "next task",
                input_cursor: None,
                choices: &[],
                command_selected: 0,
                show_help: false,
                model_status: "gpt-test",
                transcript: &transcript,
                busy: Some("Creating..."),
                scroll_offset: 0,
                overlay: None,
                theme: Theme::default(),
            },
        )
        .unwrap();

        let plain = strip_ansi(&String::from_utf8(out).unwrap());
        assert!(plain.contains("newest answer"), "transcript:\n{plain}");
        assert!(plain.contains("Creating..."), "busy state:\n{plain}");
        assert!(plain.contains("› next task"), "composer:\n{plain}");
        assert!(
            plain.lines().count() <= 12,
            "transcript frame overflowed:\n{plain}"
        );
    }

    #[test]
    fn wide_chat_keeps_the_startup_panel_after_transcript_activity() {
        let transcript = vec![TranscriptEntry::assistant(
            "The answer stays in this session.",
        )];
        let mut out = Vec::new();

        render_chat_home_in_viewport(
            &mut out,
            ChatHomeView {
                width: 100,
                height: 44,
                input: "follow-up",
                input_cursor: None,
                choices: &[],
                command_selected: 0,
                show_help: false,
                model_status: "gpt-test",
                transcript: &transcript,
                busy: None,
                scroll_offset: 0,
                overlay: None,
                theme: Theme::default(),
            },
        )
        .unwrap();

        let plain = strip_ansi(&String::from_utf8(out).unwrap());
        assert!(
            plain.contains(">_ Orchester"),
            "the initial workspace panel must remain the stable top region:\n{plain}"
        );
        assert_eq!(
            plain.lines().filter(|line| line.starts_with('+')).count(),
            0,
            "the workspace header must stay light:\n{plain}"
        );
        assert!(plain.contains("The answer stays in this session."));
        assert!(plain.contains("› follow-up"));
        assert!(plain.lines().count() <= 44, "frame overflowed:\n{plain}");
    }

    #[test]
    fn command_palette_and_open_overlay_keep_the_same_top_geometry() {
        let mut before = Vec::new();
        render_chat_home_in_viewport(
            &mut before,
            ChatHomeView {
                width: 100,
                height: 44,
                input: "/",
                input_cursor: None,
                choices: &[],
                command_selected: 0,
                show_help: false,
                model_status: "gpt-test",
                transcript: &[],
                busy: None,
                scroll_offset: 0,
                overlay: None,
                theme: Theme::default(),
            },
        )
        .unwrap();

        let overlay = CommandOverlay::new(
            "Status",
            "Select a section to inspect.",
            vec![OverlayItem::new("Model", "configured")],
        );
        let mut after = Vec::new();
        render_chat_home_in_viewport(
            &mut after,
            ChatHomeView {
                width: 100,
                height: 44,
                input: "",
                input_cursor: None,
                choices: &[],
                command_selected: 0,
                show_help: false,
                model_status: "gpt-test",
                transcript: &[],
                busy: None,
                scroll_offset: 0,
                overlay: Some(&overlay),
                theme: Theme::default(),
            },
        )
        .unwrap();

        let before = strip_ansi(&String::from_utf8(before).unwrap());
        let after = strip_ansi(&String::from_utf8(after).unwrap());
        let before_header = before.lines().take(3).collect::<Vec<_>>();
        let after_header = after.lines().take(3).collect::<Vec<_>>();
        assert_eq!(
            before_header, after_header,
            "top panel changed:\n{before}\n---\n{after}"
        );
        assert!(after.contains("Status"));
    }

    #[test]
    fn startup_panel_does_not_collapse_when_command_palette_opens_at_boundary() {
        let render = |input: &str, overlay: Option<&CommandOverlay>| {
            let mut out = Vec::new();
            render_chat_home_in_viewport(
                &mut out,
                ChatHomeView {
                    width: 100,
                    height: 24,
                    input,
                    input_cursor: None,
                    choices: &[],
                    command_selected: 0,
                    show_help: false,
                    model_status: "gpt-test",
                    transcript: &[],
                    busy: None,
                    scroll_offset: 0,
                    overlay,
                    theme: Theme::default(),
                },
            )
            .unwrap();
            strip_ansi(&String::from_utf8(out).unwrap())
        };

        let overlay = CommandOverlay::new(
            "Status",
            "Select a section to inspect.",
            vec![OverlayItem::new("Model", "configured")],
        );
        for (label, frame) in [
            ("initial", render("", None)),
            ("palette", render("/", None)),
            ("overlay", render("", Some(&overlay))),
        ] {
            assert!(
                frame.contains(">_ Orchester"),
                "{label} frame lost the stable startup panel:\n{frame}"
            );
        }
    }

    #[test]
    fn constrained_chat_states_keep_the_same_compact_workspace_header() {
        let transcript = [TranscriptEntry::assistant("partial answer")];
        let overlay = CommandOverlay::new(
            "Status",
            "Select a section to inspect.",
            vec![OverlayItem::new("Model", "configured")],
        );

        for width in [79, 80, 99, 100] {
            let layout = chat_frame_layout(width, 24);
            assert_eq!(layout.header.rows(width), 3, "{width}x24 header rows");
            assert_eq!(layout.separator_rows, 1, "{width}x24 separator rows");
            assert_eq!(layout.content_rows, 17, "{width}x24 body rows");
            assert_eq!(layout.status_rows, 2, "{width}x24 status rows");

            let render = |input: &str,
                          transcript: &[TranscriptEntry],
                          busy: Option<&str>,
                          overlay: Option<&CommandOverlay>| {
                let mut out = Vec::new();
                render_chat_home_in_viewport(
                    &mut out,
                    ChatHomeView {
                        width,
                        height: 24,
                        input,
                        input_cursor: None,
                        choices: &[],
                        command_selected: 0,
                        show_help: false,
                        model_status: "gpt-test",
                        transcript,
                        busy,
                        scroll_offset: 0,
                        overlay,
                        theme: Theme::default(),
                    },
                )
                .unwrap();
                strip_ansi(&String::from_utf8(out).unwrap())
            };
            let frames = [
                ("initial", render("", &[], None, None)),
                ("palette", render("/", &[], None, None)),
                (
                    "streaming",
                    render("next task", &transcript, Some("Creating..."), None),
                ),
                ("overlay", render("", &[], None, Some(&overlay))),
            ];
            let expected_header = frames[0]
                .1
                .lines()
                .take(3)
                .map(str::to_owned)
                .collect::<Vec<_>>();

            assert_eq!(expected_header.len(), 3);
            assert!(expected_header[0].starts_with("  >_ Orchester"));
            assert!(expected_header
                .iter()
                .any(|line| line.contains(">_ Orchester")));
            assert!(expected_header
                .iter()
                .any(|line| line.contains("directory:")));
            assert!(expected_header
                .iter()
                .any(|line| line.contains("model: gpt-test")));

            for (label, frame) in &frames[1..] {
                let header = frame.lines().take(3).collect::<Vec<_>>();
                assert_eq!(
                    header,
                    expected_header
                        .iter()
                        .map(String::as_str)
                        .collect::<Vec<_>>(),
                    "{label} changed the {width}x24 workspace header:\n{frame}"
                );
            }

            for (label, frame) in &frames {
                let lines = frame.lines().collect::<Vec<_>>();
                assert!(
                    lines.len() <= 24,
                    "{label} overflowed the {width}x24 viewport:\n{frame}"
                );
                // All states fill the same terminal, with shortcuts below status.
                let status = lines[lines.len() - 2];
                assert!(
                    status.contains("gpt-test"),
                    "{label} status row lost the active model at {width}x24:\n{frame}"
                );
                let composer = composer_row(&lines, width);
                assert_eq!(lines.len(), 24, "{label} must fill the viewport");
                if *label == "palette" {
                    assert!(
                        lines[..composer]
                            .iter()
                            .any(|line| line.trim_start().starts_with("› /agent")),
                        "{label} palette must open above the composer at {width}x24:\n{frame}"
                    );
                    assert!(
                        composer + 1 < lines.len() - 1,
                        "{label} status row must stay under the palette at {width}x24:\n{frame}"
                    );
                } else {
                    assert_eq!(
                        composer,
                        lines.len() - 3,
                        "{label} composer is not the row above the status line at {width}x24:\n{frame}"
                    );
                }
            }
        }
    }

    #[test]
    fn eighty_by_twenty_four_streaming_shows_partial_answer_and_busy_marker() {
        let transcript = [TranscriptEntry::assistant(
            "first response line\npartial answer",
        )];
        let mut out = Vec::new();

        render_chat_home_in_viewport(
            &mut out,
            ChatHomeView {
                width: 80,
                height: 24,
                input: "next task",
                input_cursor: None,
                choices: &[],
                command_selected: 0,
                show_help: false,
                model_status: "gpt-test",
                transcript: &transcript,
                busy: Some("Creating..."),
                scroll_offset: 0,
                overlay: None,
                theme: Theme::default(),
            },
        )
        .unwrap();

        let plain = strip_ansi(&String::from_utf8(out).unwrap());
        assert!(
            plain.contains("partial answer"),
            "streamed answer:\n{plain}"
        );
        assert!(plain.contains("Creating..."), "busy marker:\n{plain}");
        assert!(plain.contains("› next task"), "composer:\n{plain}");
        assert!(plain.lines().count() <= 24, "frame overflowed:\n{plain}");
    }

    #[test]
    fn eighty_by_twenty_four_overlay_shows_selection_and_inspection_detail() {
        let mut overlay = CommandOverlay::new(
            "Select model",
            "Choose the model used for future turns.",
            vec![
                OverlayItem::new("configured", "Use the configured model").current(true),
                OverlayItem::new("fast", "gpt-fast | low latency"),
            ],
        );
        overlay.details = vec!["Preview".into(), "provider: OpenAI".into()];
        let mut out = Vec::new();

        render_chat_home_in_viewport(
            &mut out,
            ChatHomeView {
                width: 80,
                height: 24,
                input: "",
                input_cursor: None,
                choices: &[],
                command_selected: 0,
                show_help: false,
                model_status: "gpt-test",
                transcript: &[],
                busy: None,
                scroll_offset: 0,
                overlay: Some(&overlay),
                theme: Theme::default(),
            },
        )
        .unwrap();

        let plain = strip_ansi(&String::from_utf8(out).unwrap());
        assert!(plain.contains("> configured"), "selected row:\n{plain}");
        assert!(
            plain.contains("provider: OpenAI"),
            "inspection detail:\n{plain}"
        );
        assert!(plain.lines().count() <= 24, "frame overflowed:\n{plain}");
    }

    /// All surfaces reserve the viewport before drawing bottom controls.
    #[test]
    fn composer_stays_at_the_terminal_bottom_in_every_state() {
        let overlay = CommandOverlay::new(
            "Status",
            "Select a section to inspect.",
            vec![OverlayItem::new("Model", "configured")],
        );
        let transcript = [TranscriptEntry::assistant("partial answer")];
        let render = |input: &str,
                      transcript: &[TranscriptEntry],
                      busy: Option<&str>,
                      overlay: Option<&CommandOverlay>| {
            let mut out = Vec::new();
            render_chat_home_in_viewport(
                &mut out,
                ChatHomeView {
                    width: 100,
                    height: 44,
                    input,
                    input_cursor: None,
                    choices: &[],
                    command_selected: 0,
                    show_help: false,
                    model_status: "gpt-test",
                    transcript,
                    busy,
                    scroll_offset: 0,
                    overlay,
                    theme: Theme::default(),
                },
            )
            .unwrap();
            strip_ansi(&String::from_utf8(out).unwrap())
        };
        for (label, frame) in [
            ("home", render("", &[], None, None)),
            ("palette", render("/", &[], None, None)),
            ("overlay", render("", &[], None, Some(&overlay))),
            (
                "streaming",
                render("next task", &transcript, Some("Creating..."), None),
            ),
        ] {
            let lines = frame.lines().collect::<Vec<_>>();
            let composer = composer_row(&lines, 100);
            assert_eq!(lines.len(), 44, "{label} must fill terminal height");
            if label == "palette" {
                assert!(
                    lines[..composer]
                        .iter()
                        .any(|line| line.trim_start().starts_with("› /agent")),
                    "{label} palette must open above the composer:\n{frame}"
                );
                assert!(
                    lines[lines.len() - 2].contains("gpt-test"),
                    "{label} status row must stay under the palette:\n{frame}"
                );
            } else {
                assert_eq!(
                    composer,
                    lines.len() - 3,
                    "{label} composer is not directly above the status row:\n{frame}"
                );
            }
        }
    }

    #[test]
    fn boundary_overlay_keeps_the_selected_row_visible() {
        let overlay = CommandOverlay::new(
            "Status",
            "Select a section to inspect.",
            vec![OverlayItem::new("Model", "configured").current(true)],
        );
        let mut out = Vec::new();
        render_chat_home_in_viewport(
            &mut out,
            ChatHomeView {
                width: 100,
                height: 24,
                input: "",
                input_cursor: None,
                choices: &[],
                command_selected: 0,
                show_help: false,
                model_status: "gpt-test",
                transcript: &[],
                busy: None,
                scroll_offset: 0,
                overlay: Some(&overlay),
                theme: Theme::default(),
            },
        )
        .unwrap();
        let plain = strip_ansi(&String::from_utf8(out).unwrap());
        assert!(
            plain.contains("> Model"),
            "selected row is hidden:\n{plain}"
        );
    }

    #[test]
    fn command_overlay_is_visible_below_the_stable_workspace_panel() {
        let mut overlay = CommandOverlay::new(
            "Select model",
            "Choose the model used for future turns.",
            vec![
                OverlayItem::new("configured", "Use the model from configuration").current(true),
                OverlayItem::new("fast", "gpt-fast | low latency"),
            ],
        );
        overlay.details = vec!["Preview".into(), "provider: OpenAI".into()];
        let mut out = Vec::new();

        render_chat_home_in_viewport(
            &mut out,
            ChatHomeView {
                width: 100,
                height: 44,
                input: "",
                input_cursor: None,
                choices: &[],
                command_selected: 0,
                show_help: false,
                model_status: "gpt-test",
                transcript: &[],
                busy: None,
                scroll_offset: 0,
                overlay: Some(&overlay),
                theme: Theme::default(),
            },
        )
        .unwrap();

        let plain = strip_ansi(&String::from_utf8(out).unwrap());
        assert!(plain.contains(">_ Orchester"), "stable top:\n{plain}");
        assert!(plain.contains("Select model"), "overlay title:\n{plain}");
        assert!(plain.contains("> configured"), "selected row:\n{plain}");
        assert!(plain.contains("current"), "current marker:\n{plain}");
        assert!(plain.contains("provider: OpenAI"), "preview:\n{plain}");
        assert!(plain.contains("Enter confirm"), "footer:\n{plain}");
        assert!(plain.lines().count() <= 44, "frame overflowed:\n{plain}");
    }

    #[test]
    fn command_overlay_navigation_wraps_and_confirms_the_visible_selection() {
        let mut overlay = CommandOverlay::new(
            "Select model",
            "",
            vec![
                OverlayItem::new("configured", ""),
                OverlayItem::new("fast", ""),
            ],
        );

        assert_eq!(
            handle_overlay_key(KeyEvent::new(KeyCode::Up, KeyModifiers::NONE), &mut overlay,),
            None
        );
        assert_eq!(overlay.selected, 1);
        assert_eq!(
            handle_overlay_key(
                KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE),
                &mut overlay,
            ),
            Some(OverlayInput::Confirm(1))
        );
        assert_eq!(
            handle_overlay_key(
                KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE),
                &mut overlay,
            ),
            Some(OverlayInput::Cancel)
        );
    }

    #[test]
    fn command_overlay_uses_the_active_theme_palette() {
        let overlay = CommandOverlay::new(
            "Select theme",
            "Preview",
            vec![OverlayItem::new("Light mode", "light")],
        );
        let mut out = Vec::new();

        render_chat_home_in_viewport(
            &mut out,
            ChatHomeView {
                width: 80,
                height: 18,
                input: "",
                input_cursor: None,
                choices: &[],
                command_selected: 0,
                show_help: false,
                model_status: "gpt-test",
                transcript: &[],
                busy: None,
                scroll_offset: 0,
                overlay: Some(&overlay),
                theme: Theme::Light,
            },
        )
        .unwrap();

        let rendered = String::from_utf8(out).unwrap();
        let palette = Theme::Light.palette();
        assert!(rendered.contains(palette.accent));
        assert!(rendered.contains(palette.selection));
    }

    #[test]
    fn full_chat_surface_uses_the_active_theme_palette() {
        let theme = Theme::Light;
        let palette = theme.palette();
        let mut out = Vec::new();
        render_chat_home_in_viewport(
            &mut out,
            ChatHomeView {
                width: 100,
                height: 44,
                input: "/",
                input_cursor: None,
                choices: &[],
                command_selected: 0,
                show_help: false,
                model_status: "gpt-test",
                transcript: &[],
                busy: None,
                scroll_offset: 0,
                overlay: None,
                theme,
            },
        )
        .unwrap();

        let rendered = String::from_utf8(out).unwrap();
        let first = rendered.lines().next().expect("workspace title");
        let status = rendered.lines().last().expect("status row");
        assert!(
            first.contains(palette.accent),
            "panel ignored theme:\n{rendered}"
        );
        assert!(
            rendered.contains(palette.selection),
            "command selection ignored theme:\n{rendered}"
        );
        assert!(
            rendered.contains(palette.composer_background),
            "composer ignored theme:\n{rendered}"
        );
        assert!(
            status.contains(palette.accent),
            "status ignored theme:\n{rendered}"
        );
    }

    #[test]
    fn busy_palette_and_transcript_are_visible_together() {
        let transcript = vec![TranscriptEntry::status("previous output")];
        let mut out = Vec::new();
        render_chat_home_in_viewport(
            &mut out,
            ChatHomeView {
                width: 80,
                height: 12,
                input: "/status",
                input_cursor: None,
                choices: &[],
                command_selected: 0,
                show_help: false,
                model_status: "gpt-test",
                transcript: &transcript,
                busy: Some("Creating .."),
                scroll_offset: 0,
                overlay: None,
                theme: Theme::default(),
            },
        )
        .unwrap();

        let plain = strip_ansi(&String::from_utf8(out).unwrap());
        assert!(plain.contains("previous output"), "transcript:\n{plain}");
        assert!(plain.contains("/status"), "command palette:\n{plain}");
        assert!(plain.contains("Creating .."), "busy marker:\n{plain}");
    }

    #[test]
    fn status_bar_segments_follow_the_codex_bar_order() {
        let directory = current_directory_text();

        assert_eq!(
            status_segments("gpt-test high", None),
            vec![
                directory.clone(),
                "gpt-test high".to_string(),
                "governed workspace".to_string(),
            ],
            "an idle session keeps directory, model, and access"
        );
        assert_eq!(
            status_segments("gpt-test high", Some("Creating...")),
            vec![
                directory,
                "gpt-test high".to_string(),
                "governed workspace".to_string(),
                "Creating...".to_string(),
            ],
            "the live turn state trails the standing segments"
        );
        assert_eq!(
            status_segments("gpt-test", Some("   ")).len(),
            3,
            "a blank turn state must not open an empty segment"
        );
    }

    /// A deep checkout path must not crowd the Codex-style status row: the
    /// model, the access policy, and the live turn state stay readable even
    /// when the directory segment is long enough to fill the whole width.
    /// The helper ships with its test because this assertion is what pins the
    /// per-segment budget the renderer now relies on.
    #[test]
    fn status_bar_keeps_the_trailing_segments_when_the_directory_is_long() {
        let mut out = Vec::new();
        render_status_line(
            &mut out,
            100,
            "gpt-test high",
            Some("Creating..."),
            Theme::default().palette(),
        )
        .unwrap();
        let row = strip_ansi(&String::from_utf8(out).unwrap());
        let segments = vec![
            "x".repeat(400),
            "gpt-test high".to_string(),
            "governed workspace".to_string(),
            "Creating...".to_string(),
        ];

        assert!(
            display_width(&row) <= 100,
            "status row exceeded its width:\n{row}"
        );
        let trimmed = fit_status_segments(&segments, 100);
        assert!(
            trimmed.contains("gpt-test high"),
            "model segment survives a long directory:\n{trimmed}"
        );
        assert!(
            trimmed.contains("governed workspace"),
            "access segment survives a long directory:\n{trimmed}"
        );
        assert!(
            trimmed.contains("Creating..."),
            "turn state survives a long directory:\n{trimmed}"
        );
        assert!(
            display_width(&trimmed) <= 100,
            "trimmed segments exceeded their width:\n{trimmed}"
        );
    }

    #[test]
    fn status_bar_shows_the_live_turn_state_under_the_composer() {
        let transcript = [TranscriptEntry::assistant("partial answer")];
        let status_row = |busy: Option<&str>| {
            let mut out = Vec::new();
            render_chat_home_in_viewport(
                &mut out,
                ChatHomeView {
                    width: 100,
                    height: 24,
                    input: "next task",
                    input_cursor: None,
                    choices: &[],
                    command_selected: 0,
                    show_help: false,
                    model_status: "gpt-test high",
                    transcript: &transcript,
                    busy,
                    scroll_offset: 0,
                    overlay: None,
                    theme: Theme::default(),
                },
            )
            .unwrap();
            let plain = strip_ansi(&String::from_utf8(out).unwrap());
            plain.lines().rev().nth(1).unwrap_or_default().to_string()
        };

        let working = status_row(Some("Creating..."));
        assert!(
            working.contains("gpt-test high"),
            "model segment with its effort:\n{working}"
        );
        assert!(
            working.contains("governed workspace"),
            "access segment:\n{working}"
        );
        assert!(
            working.contains("Creating..."),
            "progress segment:\n{working}"
        );

        let idle = status_row(None);
        assert!(
            idle.contains("governed workspace"),
            "idle status bar:\n{idle}"
        );
        assert!(
            !idle.contains("Creating..."),
            "an idle bar must not claim progress:\n{idle}"
        );
    }

    #[test]
    fn help_view_preserves_busy_marker_while_transcript_exists() {
        let transcript = vec![TranscriptEntry::status("previous output")];
        let mut out = Vec::new();
        render_chat_home_in_viewport(
            &mut out,
            ChatHomeView {
                width: 80,
                height: 12,
                input: "",
                input_cursor: None,
                choices: &[],
                command_selected: 0,
                show_help: true,
                model_status: "gpt-test",
                transcript: &transcript,
                busy: Some("Creating .."),
                scroll_offset: 0,
                overlay: None,
                theme: Theme::default(),
            },
        )
        .unwrap();

        let plain = strip_ansi(&String::from_utf8(out).unwrap());
        assert!(
            plain.contains("/agent      choose a delegate"),
            "help:\n{plain}"
        );
        assert!(plain.contains("Creating .."), "busy marker:\n{plain}");
    }

    #[test]
    fn busy_marker_remains_visible_while_help_is_open() {
        let transcript = vec![TranscriptEntry::status("previous output")];
        let mut out = Vec::new();
        render_chat_home_in_viewport(
            &mut out,
            ChatHomeView {
                width: 80,
                height: 12,
                input: "",
                input_cursor: None,
                choices: &[],
                command_selected: 0,
                show_help: true,
                model_status: "gpt-test",
                transcript: &transcript,
                busy: Some("Creating ..."),
                scroll_offset: 0,
                overlay: None,
                theme: Theme::default(),
            },
        )
        .unwrap();

        let plain = strip_ansi(&String::from_utf8(out).unwrap());
        assert!(plain.contains("/agent"), "help:\n{plain}");
        assert!(plain.contains("Creating ..."), "busy marker:\n{plain}");
    }

    #[test]
    fn transcript_lines_render_each_logical_line_as_a_visible_row() {
        let transcript = [TranscriptEntry::assistant(
            "first response\nsecond response\nthird response",
        )];

        let rows = transcript_lines(80, &transcript, Theme::default().palette())
            .into_iter()
            .map(|line| strip_ansi(&line))
            .collect::<Vec<_>>();

        assert_eq!(
            rows,
            vec!["• first response", "  second response", "  third response"]
        );
    }

    #[test]
    fn long_multilingual_responses_remain_readable_when_scrolled() {
        let answer = "检查工作区中的所有修改 👩‍💻 e\u{301} and preserve the entire final sentence.";
        let transcript = [TranscriptEntry::assistant(answer)];
        let rows = transcript_lines(19, &transcript, Theme::default().palette());
        let plain = rows.iter().map(|row| strip_ansi(row)).collect::<Vec<_>>();
        assert!(plain[0].starts_with("• "));
        assert!(plain.iter().skip(1).all(|row| row.starts_with("  ")));
        assert_eq!(
            plain
                .iter()
                .map(|row| row.chars().skip(2).collect::<String>())
                .collect::<String>(),
            answer
        );
        assert!(plain.iter().all(|row| display_width(row) <= 19));
        let mut newest = Vec::new();
        render_scrolled_transcript(&mut newest, &rows, 2, 0).unwrap();
        assert!(strip_ansi(&String::from_utf8(newest).unwrap()).contains("sentence."));
        let mut oldest = Vec::new();
        render_scrolled_transcript(&mut oldest, &rows, 2, usize::MAX).unwrap();
        assert!(strip_ansi(&String::from_utf8(oldest).unwrap()).contains("检查工作区"));
    }

    #[test]
    fn empty_composer_caret_starts_before_the_suggestion() {
        let mut out = Vec::new();
        assert_eq!(
            render_composer(&mut out, 80, "", Theme::default().palette()).unwrap(),
            2
        );
        assert!(strip_ansi(&String::from_utf8(out).unwrap()).starts_with("› "));
    }

    #[test]
    fn shortcut_keys_do_not_accidentally_submit_a_draft() {
        let mut input = Composer::from("review 👩‍💻");
        let mut selected = 0;
        let mut help = false;
        let mut scroll = 0;
        let ctrl_c = TerminalEvent::Key(KeyEvent::new(KeyCode::Char('c'), KeyModifiers::CONTROL));
        let tab = TerminalEvent::Key(KeyEvent::new(KeyCode::Tab, KeyModifiers::NONE));
        assert!(interrupts_turn(&ctrl_c));
        assert!(queues_draft(&tab, &input));
        assert!(!queues_draft(&tab, &Composer::from("/mod")));
        assert!(!interrupts_turn(&TerminalEvent::Paste("\x03".into())));
        assert_eq!(
            handle_chat_input(
                ctrl_c,
                &mut input,
                &mut selected,
                &mut help,
                &mut scroll,
                &[],
                80
            ),
            None
        );
        assert!(input.is_empty());
        input.insert("检查👩‍💻");
        input.remember_submission();
        input.clear();
        for _ in 0..2 {
            let escape = TerminalEvent::Key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE));
            assert_eq!(
                handle_chat_input(
                    escape,
                    &mut input,
                    &mut selected,
                    &mut help,
                    &mut scroll,
                    &[],
                    80
                ),
                None
            );
        }
        assert_eq!(input.text(), "检查👩‍💻");
        assert_eq!(truncate("A👩‍💻工作区", 6), "A👩‍💻...");
    }

    #[test]
    fn pasted_commands_are_literal_until_an_explicit_submit_and_tab_only_completes() {
        let mut input = Composer::from("/mod");
        let mut selected = 0;
        let mut help = false;
        let mut scroll = 0;
        assert_eq!(
            handle_chat_input(
                TerminalEvent::Key(KeyEvent::new(KeyCode::Tab, KeyModifiers::NONE)),
                &mut input,
                &mut selected,
                &mut help,
                &mut scroll,
                &[],
                80
            ),
            None
        );
        assert_eq!(input.text(), "/model");
        input.clear();
        assert_eq!(
            handle_chat_input(
                TerminalEvent::Paste("/quit\n第二行".into()),
                &mut input,
                &mut selected,
                &mut help,
                &mut scroll,
                &[],
                80
            ),
            None
        );
        assert_eq!(
            handle_chat_input(
                TerminalEvent::Key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE)),
                &mut input,
                &mut selected,
                &mut help,
                &mut scroll,
                &[],
                80
            ),
            Some(HomeAction::Submit("/quit\n第二行".into()))
        );
    }

    #[test]
    fn multiline_frames_keep_text_cursor_and_live_state_inside_the_viewport() {
        let input =
            "检查工作区 👩‍💻\n第二行说明 e\u{301}\nfinal draft line which wraps at small widths";
        let transcript = [TranscriptEntry::assistant("previous answer")];
        for width in [2, 9, 40, 80, 132] {
            for height in [1, 2, 5, 12, 24] {
                for cursor in [0, input.len()] {
                    let mut view = ChatHomeView::new(
                        input,
                        &[],
                        0,
                        false,
                        "gpt-test",
                        &transcript,
                        Some("Creating..."),
                    )
                    .with_cursor(cursor);
                    view.width = width;
                    view.height = height;
                    let mut out = Vec::new();
                    let caret = render_chat_home_frame(&mut out, view).unwrap().unwrap();
                    let plain = strip_ansi(&String::from_utf8(out).unwrap());
                    assert!(plain.lines().count() <= height, "{width}x{height}: {plain}");
                    assert!(
                        plain.lines().all(|line| display_width(line) <= width),
                        "{width}x{height}: {plain}"
                    );
                    assert!(usize::from(caret.row) < height && usize::from(caret.column) < width);
                }
            }
        }
    }

    #[test]
    fn transcript_scroll_offsets_reach_both_ends_and_keep_composer() {
        let transcript = (0..20)
            .map(|index| TranscriptEntry::status(format!("line {index:02}")))
            .collect::<Vec<_>>();

        let render = |scroll_offset| {
            let mut out = Vec::new();
            render_chat_home_in_viewport(
                &mut out,
                ChatHomeView {
                    width: 80,
                    height: 8,
                    input: "draft",
                    input_cursor: None,
                    choices: &[],
                    command_selected: 0,
                    show_help: false,
                    model_status: "gpt-test",
                    transcript: &transcript,
                    busy: None,
                    scroll_offset,
                    overlay: None,
                    theme: Theme::default(),
                },
            )
            .unwrap();
            strip_ansi(&String::from_utf8(out).unwrap())
        };

        let newest = render(0);
        let oldest = render(usize::MAX);
        assert!(newest.contains("line 19"), "newest transcript:\n{newest}");
        assert!(oldest.contains("line 00"), "oldest transcript:\n{oldest}");
        assert!(
            oldest.contains("› draft"),
            "composer disappeared:\n{oldest}"
        );
    }

    #[test]
    fn key_events_require_a_press_kind() {
        assert!(is_press(&KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE)));
        assert!(!is_press(&KeyEvent::new_with_kind(
            KeyCode::Enter,
            KeyModifiers::NONE,
            KeyEventKind::Release,
        )));
        assert!(!is_press(&KeyEvent::new_with_kind(
            KeyCode::Enter,
            KeyModifiers::NONE,
            KeyEventKind::Repeat,
        )));
    }

    #[test]
    fn terminal_text_escapes_controls_and_counts_cjk_columns() {
        assert_eq!(sanitize_terminal_text("a\n\x1b[31m"), "a\\n\\u{1b}[31m");
        assert_eq!(display_width("数理"), 4);
        assert_eq!(display_width(&truncate("数理逻辑", 5)), 5);
    }

    #[test]
    fn home_input_prefers_self_prompt_and_slash_commands() {
        let choices = vec![choice(
            "codex",
            AvailabilityStatus::Available,
            Some("codex"),
        )];

        assert_eq!(
            parse_home_action("summarize recent commits", &choices),
            HomeAction::Submit("summarize recent commits".into())
        );
        assert_eq!(parse_home_action("/agent", &choices), HomeAction::PickAgent);
        assert_eq!(
            parse_home_action("/codex", &choices),
            HomeAction::LaunchAgent("codex".into())
        );
        assert_eq!(parse_home_action("/quit", &choices), HomeAction::Quit);
        let codex_index = matching_commands("/", &choices)
            .iter()
            .position(|item| item.name == "/codex")
            .expect("codex command");
        assert_eq!(
            parse_home_action_selected("/", &choices, codex_index),
            HomeAction::LaunchAgent("codex".into())
        );
        assert_eq!(
            parse_home_action_selected("/cod", &choices, 0),
            HomeAction::LaunchAgent("codex".into())
        );
    }

    #[test]
    fn compact_home_and_help_fit_their_modes() {
        let mut compact = Vec::new();
        render_chat_home(&mut compact, 30, "", &[], 0, false).unwrap();
        let compact = strip_ansi(&String::from_utf8(compact).unwrap());
        assert!(compact.contains("Orchester"));
        assert!(!compact.contains("+----------------"));
        assert!(compact.lines().all(|line| display_width(line) <= 30));

        let mut help = Vec::new();
        render_chat_home(&mut help, 80, "", &[], 0, true).unwrap();
        let help = strip_ansi(&String::from_utf8(help).unwrap());
        assert!(help.contains("/agent      choose a delegate"));
        assert!(help.contains("/status     inspect self-agent state"));
        assert!(help.contains("Esc         close help"));
    }

    #[test]
    fn every_help_surface_documents_credential_entry() {
        // A command that exists but is undocumented is a command nobody finds,
        // and both panels are hand-maintained lists that drift independently.
        let mut home = Vec::new();
        render_chat_home(&mut home, 80, "", &[], 0, true).unwrap();
        let home = strip_ansi(&String::from_utf8(home).unwrap());
        assert!(home.contains("/login"));
        assert!(home.contains("/logout"));

        let mut prompt = Vec::new();
        render_help(&mut prompt).unwrap();
        let prompt = strip_ansi(&String::from_utf8(prompt).unwrap());
        assert!(prompt.contains("/login"));
        assert!(prompt.contains("/logout"));
        assert!(prompt.contains("keyring"));
    }

    #[test]
    fn every_help_surface_documents_theme_selection() {
        let mut home = Vec::new();
        render_chat_home(&mut home, 80, "", &[], 0, true).unwrap();

        let mut prompt = Vec::new();
        render_help(&mut prompt).unwrap();

        let mut startup = Vec::new();
        render_line_startup_home(&mut startup, "gpt-test").unwrap();

        let mut agents = Vec::new();
        render_agent_table(&mut agents, &[], None).unwrap();

        for (surface, rendered) in [
            ("home", home),
            ("prompt help", prompt),
            ("line startup", startup),
            ("agent table", agents),
        ] {
            let plain = strip_ansi(&String::from_utf8(rendered).unwrap());
            assert!(
                plain.contains("/theme"),
                "{surface} omitted the theme command:\n{plain}"
            );
        }
    }

    #[test]
    fn compact_home_leaves_room_in_wide_and_medium_terminals() {
        for width in [55, 80, 100] {
            let mut out = Vec::new();
            render_chat_home(&mut out, width, "", &[], 0, false).unwrap();
            let plain = strip_ansi(&String::from_utf8(out).unwrap());
            assert!(plain.lines().all(|line| display_width(line) <= width));
            assert!(plain.lines().count() <= 8);
        }
    }

    #[test]
    fn empty_eighty_by_twenty_four_home_keeps_workspace_prompt_and_status() {
        let mut out = Vec::new();
        render_chat_home_in_viewport(
            &mut out,
            ChatHomeView {
                width: 80,
                height: 24,
                input: "",
                input_cursor: None,
                choices: &[],
                command_selected: 0,
                show_help: false,
                model_status: "model not configured",
                transcript: &[],
                busy: None,
                scroll_offset: 0,
                overlay: None,
                theme: Theme::default(),
            },
        )
        .unwrap();

        let plain = strip_ansi(&String::from_utf8(out).unwrap());
        let borders = plain
            .lines()
            .enumerate()
            .filter_map(|(row, line)| line.starts_with('+').then_some(row))
            .collect::<Vec<_>>();
        assert_eq!(
            borders,
            Vec::<usize>::new(),
            "80x24 startup should use an unboxed workspace header:\n{plain}"
        );
        assert!(plain.contains(">_ Orchester"), "80x24 brand:\n{plain}");
        assert!(plain.contains("directory:"), "80x24 workspace:\n{plain}");
        assert!(
            plain
                .lines()
                .any(|line| line.trim_start().starts_with("› ")),
            "80x24 startup should keep the prompt:\n{plain}"
        );
        assert!(
            plain.contains("model not configured"),
            "80x24 startup should keep the status:\n{plain}"
        );
        assert!(
            plain.lines().count() <= 24,
            "80x24 startup overflowed:\n{plain}"
        );
    }

    #[test]
    fn compact_header_preserves_the_input_in_tiny_viewports() {
        for height in 1..=12 {
            let layout = chat_frame_layout(40, height);
            assert!(
                layout.header.rows(40)
                    + layout.separator_rows
                    + layout.content_rows
                    + layout.status_rows
                    < height
            );
        }
    }

    #[test]
    fn chat_home_respects_terminal_height_without_hiding_the_selection() {
        let choices = (0..6)
            .map(|index| {
                choice(
                    &format!("worker{index}"),
                    AvailabilityStatus::Available,
                    Some("worker"),
                )
            })
            .collect::<Vec<_>>();
        let selected = matching_commands("/", &choices)
            .iter()
            .position(|item| item.name == "/worker5")
            .unwrap();

        for (label, input, show_help) in [
            ("empty", "", false),
            ("slash", "/", false),
            ("help", "", true),
            (
                "long task",
                "explain the failing integration test and propose a minimal fix",
                false,
            ),
        ] {
            for height in [12, 24, 30] {
                let mut out = Vec::new();
                render_chat_home_in_viewport(
                    &mut out,
                    ChatHomeView {
                        width: 100,
                        height,
                        input,
                        input_cursor: None,
                        choices: &choices,
                        command_selected: selected,
                        show_help,
                        model_status: "model not configured",
                        transcript: &[],
                        busy: None,
                        scroll_offset: 0,
                        overlay: None,
                        theme: Theme::default(),
                    },
                )
                .unwrap();
                let raw = String::from_utf8(out).unwrap();
                assert!(
                    !raw.contains("\n\x1b[?2026l"),
                    "{label} at {height} rows ended with a scrolling newline"
                );
                let plain = strip_ansi(&raw);
                assert!(
                    plain.lines().count() <= height,
                    "{label} at {height} rows overflowed:\n{plain}"
                );
                assert!(
                    plain.lines().all(|line| display_width(line) <= 100),
                    "{label} at {height} rows exceeded its column budget:\n{plain}"
                );
                assert!(
                    plain
                        .lines()
                        .any(|line| line.trim_start().starts_with("› ")),
                    "{label} input row disappeared at height {height}:\n{plain}"
                );
                assert!(
                    plain.contains("model not configured"),
                    "{label} status row disappeared at height {height}:\n{plain}"
                );
                if label == "slash" {
                    assert!(
                        plain.lines().any(|line| line.contains("› /worker5")),
                        "selected command disappeared at height {height}:\n{plain}"
                    );
                }
                if label == "help" {
                    assert!(
                        plain.contains("Keyboard shortcuts"),
                        "help content disappeared at height {height}:\n{plain}"
                    );
                }
                if height < 24 {
                    assert!(
                        !plain.lines().any(|line| line.starts_with('+')),
                        "short viewport must use the compact header:\n{plain}"
                    );
                } else {
                    assert!(
                        plain.contains(">_ Orchester"),
                        "roomy viewport must preserve the full startup panel:\n{plain}"
                    );
                }
            }
        }

        let mut empty = Vec::new();
        render_chat_home_in_viewport(
            &mut empty,
            ChatHomeView {
                width: 100,
                height: 30,
                input: "",
                input_cursor: None,
                choices: &[],
                command_selected: 0,
                show_help: false,
                model_status: "model not configured",
                transcript: &[],
                busy: None,
                scroll_offset: 0,
                overlay: None,
                theme: Theme::default(),
            },
        )
        .unwrap();
        let empty = strip_ansi(&String::from_utf8(empty).unwrap());
        assert!(empty.lines().count() <= 30);
        assert_eq!(
            empty.lines().filter(|line| line.starts_with('+')).count(),
            0,
            "30-row empty home should keep its unboxed header:\n{empty}"
        );
        assert_eq!(
            empty.lines().filter(|line| line.starts_with('|')).count(),
            0,
            "30-row empty home should leave room for conversation:\n{empty}"
        );
        assert!(
            empty.contains('\u{2580}'),
            "30-row empty home should show the supplied portrait"
        );
    }

    /// The composer is the only row the renderer pads out to the full frame
    /// width, so this finds the input line without assuming how many palette
    /// rows follow it.
    fn composer_row(lines: &[&str], width: usize) -> usize {
        lines
            .iter()
            .rposition(|line| line.starts_with("› ") && display_width(line) == width)
            .unwrap_or_else(|| panic!("no composer row in:\n{}", lines.join("\n")))
    }

    fn strip_ansi(input: &str) -> String {
        let mut plain = String::new();
        let mut chars = input.chars();
        while let Some(ch) = chars.next() {
            if ch == '\x1b' {
                if matches!(chars.next(), Some('[')) {
                    for end in chars.by_ref() {
                        if ('@'..='~').contains(&end) {
                            break;
                        }
                    }
                }
            } else {
                plain.push(ch);
            }
        }
        plain
    }

    fn choice(name: &str, status: AvailabilityStatus, command: Option<&str>) -> AgentChoice {
        AgentChoice {
            name: name.into(),
            kinds: "code,chat".into(),
            supports_resume: true,
            status,
            detail: "test".into(),
            native_command: command.map(str::to_string),
        }
    }
}
