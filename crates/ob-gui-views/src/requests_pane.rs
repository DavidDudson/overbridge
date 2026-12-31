//! What waits on the user, with the two-step approval.
//!
//! A confirmed decision is an [`ActionCall`] (`take_call`) the shell posts to obd with the human token. The shell says whether an
//! agent runs this process and what time it is, so the pane reads no clock.

use std::collections::BTreeSet;

use ob_gui_api::control_ids::{
    ANSWER_APPROVE, ANSWER_APPROVE_ALL, ANSWER_APPROVE_WORKSPACE, ANSWER_CANCEL, ANSWER_CONFIRM,
    ANSWER_DENY, ANSWER_DENY_WITH_NOTE, ANSWER_EDIT, ANSWER_NOTE, ANSWER_OTHER,
    ANSWER_REQUEST_CHANGE, ANSWER_SEND, ControlId,
};
use ob_gui_api::{Key, KeyOutcome, Pane, Token, key_name};
use ob_proto::gui::{
    DecidedRow, RequestOutcome, RequestRow, RequestScript, RequestShown, RequestStatus, Requests,
    RuleRow,
};

use crate::call::ActionCall;
use crate::fetch::Fetch;
use crate::key::ViewKey;
use crate::lines::{Span, ViewLine, error_line, step};
use crate::requests::{Choice, Inbox, Refusal, Seen, is_permission, waits};
use crate::slot::Slot;

const DENY_NOTE_MAX_CHARS: usize = 1000;
const DENY_NOTE_ROW_CHARS: usize = 60;
const FACT_LABEL: usize = 11;
const EFFECT_LABEL: usize = 18;

fn note_rows(text: &str) -> Vec<ViewLine> {
    let typed: Vec<char> = text.chars().chain(['█']).collect();
    let mut rows: Vec<ViewLine> = typed
        .chunks(DENY_NOTE_ROW_CHARS)
        .enumerate()
        .map(|(row, chars)| {
            let lead = if row == 0 { "deny> " } else { "      " };
            let part: String = chars.iter().collect();

            ViewLine::plain(format!("{lead}{part}"), Token::InkBright)
        })
        .collect();

    rows.push(ViewLine::plain("Deny with this note", Token::InkMuted));
    rows
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PaneButton {
    pub label: &'static str,
    pub key: &'static str,
}

impl PaneButton {
    /// By the key it presses, as the labels differ between the panels.
    #[must_use]
    pub fn control(self) -> ControlId {
        match self.key {
            "a" => ANSWER_APPROVE,
            "w" => ANSWER_APPROVE_WORKSPACE,
            "Y" => ANSWER_APPROVE_ALL,
            "d" => ANSWER_DENY,
            "N" => ANSWER_DENY_WITH_NOTE,
            "y" => ANSWER_CONFIRM,
            "escape" => ANSWER_CANCEL,
            "enter" => ANSWER_SEND,
            "c" => ANSWER_REQUEST_CHANGE,
            "n" => ANSWER_NOTE,
            "e" => ANSWER_EDIT,
            _ => ANSWER_OTHER,
        }
    }
}
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RequestSections {
    pub card: Vec<ViewLine>,
    pub buttons: Vec<PaneButton>,
    pub prompt: Vec<ViewLine>,
    pub reason: Vec<ViewLine>,
    pub script: Vec<ViewLine>,
    pub queue: Vec<ViewLine>,
    pub decided: Vec<ViewLine>,
}

fn age_clock(at_ms: u64, now_ms: u64) -> String {
    format!(
        "{} ago",
        ob_time::age::SHORT.unsigned_ms(now_ms.saturating_sub(at_ms))
    )
}

fn decided_line(row: &DecidedRow, when: &str) -> ViewLine {
    let (mark, token, word) = match row.outcome {
        RequestOutcome::Approved => ("✓", Token::StatusDone, "Approved"),
        RequestOutcome::Denied => ("✕", Token::StatusFailed, "Denied"),
        RequestOutcome::Refused => ("✕", Token::StatusFailed, "Refused"),
        RequestOutcome::Unknown => ("·", Token::InkMuted, "Decided"),
    };

    ViewLine {
        spans: vec![
            Span::new(mark.to_owned(), token),
            Span::new(row.program.clone(), Token::Ink),
            Span::new(format!("{word} {when}"), Token::InkMuted),
        ],
        selected: false,
    }
}

const fn button(label: &'static str, key: &'static str) -> PaneButton {
    PaneButton { label, key }
}

fn offered(row: &RequestRow, pending: Option<Choice>) -> Vec<PaneButton> {
    if let Some(choice) = pending {
        let verb = match choice {
            Choice::Approve { .. } => "Approve",
            Choice::Deny => "Deny",
        };
        return vec![button(verb, "y"), button("Cancel", "escape")];
    }
    let deny_note = button("Deny with a note", "N");

    if row.status == RequestStatus::Manual {
        vec![button("Deny", "d"), deny_note]
    } else if is_permission(row) || row.tainted {
        vec![button("Approve once", "a"), button("Deny", "d"), deny_note]
    } else {
        vec![
            button("Approve once", "a"),
            button("Approve for workspace", "w"),
            button("Deny", "d"),
            deny_note,
        ]
    }
}

fn confirm_text(row: &RequestRow, choice: Choice) -> String {
    let what = match (is_permission(row), choice) {
        (true, Choice::Deny) => "Deny this permission prompt",
        (true, Choice::Approve { .. }) => "Approve this tool call once",
        (false, Choice::Deny) => "Deny",
        (false, Choice::Approve { workspace: false }) => "Run exactly as shown",
        (false, Choice::Approve { workspace: true }) => {
            "Run exactly as shown, and again for this workspace while no outside text is in play"
        }
    };

    format!("{what}?")
}

fn status_text(row: &RequestRow, now_ms: u64) -> String {
    if row.status == RequestStatus::Manual {
        return "manual".to_owned();
    }
    let left = row.expires_at.saturating_sub(now_ms);
    let mut text = if now_ms >= row.expires_at {
        "expired".to_owned()
    } else {
        format!(
            "pending, expires in {}",
            ob_time::age::SHORT.unsigned_ms(left)
        )
    };

    if let Some(timeout) = row.timeout_ms.filter(|_| !is_permission(row)) {
        let seconds = timeout.saturating_add(500) / 1000;
        text = format!("{text}, timeout {seconds}s");
    }

    text
}

fn fact(label: &str, text: String, token: Token) -> ViewLine {
    padded(format!("{label:<FACT_LABEL$}"), text, token)
}

fn padded(label: String, text: String, token: Token) -> ViewLine {
    ViewLine {
        spans: vec![Span::new(label, Token::InkMuted), Span::new(text, token)],
        selected: false,
    }
}

fn card(row: &RequestRow, shown: &RequestShown, now_ms: u64) -> Vec<ViewLine> {
    let mut out = vec![ViewLine::plain(shown.heading.clone(), Token::InkMuted)];
    out.extend(
        shown
            .argv
            .iter()
            .map(|arg| ViewLine::plain(arg.clone(), Token::InkBright)),
    );
    if let Some(why) = &shown.why {
        out.push(ViewLine::plain(
            "reason (written by the agent, not verified):",
            Token::InkMuted,
        ));
        out.push(ViewLine::plain(why.clone(), Token::Ink));
    }
    let effects = [
        ("Reach", &shown.reaches),
        ("Undo", &shown.undo),
        ("While pending", &shown.waiting),
    ];
    out.extend(effects.into_iter().filter_map(|(label, text)| {
        text.as_ref()
            .map(|text| padded(format!("{label:<EFFECT_LABEL$}"), text.clone(), Token::Ink))
    }));
    if let Some(script) = &shown.script {
        out.push(fact("script", script.path.clone(), Token::Ink));
        out.push(ViewLine::plain(
            script.warning.clone(),
            Token::StatusAttention,
        ));
    }
    out.push(fact("folder", shown.cwd.clone(), Token::Ink));
    out.push(fact("workspace", shown.ws.clone(), Token::Ink));
    let origin = if row.tainted {
        Token::StatusAttention
    } else {
        Token::Ink
    };
    out.extend(shown.origin.iter().enumerate().map(|(at, text)| {
        let label = if at == 0 { "origin" } else { "" };

        fact(label, text.clone(), origin)
    }));
    out.push(fact("status", status_text(row, now_ms), Token::Ink));
    out.push(fact("request", row.id.clone(), Token::InkMuted));
    if row.status == RequestStatus::Manual {
        out.push(ViewLine::plain(
            "A sudo command is never run here. Run it yourself, then deny to clear it",
            Token::StatusAttention,
        ));
    }

    out
}

fn diff_token(line: &str) -> Token {
    match line.chars().next() {
        Some('+') => Token::StatusDone,
        Some('-') => Token::StatusFailed,
        _ => Token::Ink,
    }
}

fn rule_card(rule: &RuleRow) -> Vec<ViewLine> {
    let mut out = vec![ViewLine::plain("config.yml change", Token::InkMuted)];
    if !rule.diff.is_empty() {
        out.push(ViewLine::plain(
            "diff of the root config.yml this makes:",
            Token::InkMuted,
        ));
        out.extend(
            rule.diff
                .lines()
                .map(|line| ViewLine::plain(line, diff_token(line))),
        );
    }
    out.push(fact("workspace", rule.ws.clone(), Token::Ink));
    out.push(fact("proposal", rule.id.clone(), Token::InkMuted));
    out.extend(
        rule.blocked
            .iter()
            .map(|why| ViewLine::plain(why.clone(), Token::StatusAttention)),
    );

    out
}

fn rule_reason(rule: &RuleRow) -> Vec<ViewLine> {
    let heading = ViewLine::plain(
        "reason (written by the agent, not verified):",
        Token::InkMuted,
    );
    let body = rule
        .why
        .lines()
        .map(|line| ViewLine::plain(format!("  {line}"), Token::InkMuted));

    std::iter::once(heading).chain(body).collect()
}

fn rule_offered(rule: &RuleRow, pending: Option<Choice>) -> Vec<PaneButton> {
    match pending {
        Some(Choice::Approve { .. }) => vec![button("Apply", "y"), button("Cancel", "escape")],
        Some(Choice::Deny) => vec![button("Reject", "y"), button("Cancel", "escape")],
        None if rule.blocked.is_some() => vec![button("Reject", "d")],
        None => vec![button("Apply", "a"), button("Reject", "d")],
    }
}

const fn rule_confirm_text(choice: Choice) -> &'static str {
    match choice {
        Choice::Approve { .. } => "Write this change to the root config.yml?",
        Choice::Deny => "Reject this proposal?",
    }
}

/// Whose requests and rule changes the pane lists.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub enum RequestScope {
    #[default]
    Every,
    Workspace(String),
    /// What none of these workspaces owns.
    Outside(BTreeSet<String>),
}

impl RequestScope {
    fn lists(&self, ws: &str) -> bool {
        match self {
            Self::Every => true,
            Self::Workspace(own) => own == ws,
            Self::Outside(listed) => !listed.contains(ws),
        }
    }
}

/// What the cursor picks from: every listed request, then every listed rule change.
#[derive(Debug, Clone, Copy)]
enum Entry<'model> {
    Request(&'model RequestRow),
    Rule(&'model RuleRow),
}

impl<'model> Entry<'model> {
    const fn id(self) -> &'model str {
        match self {
            Self::Request(row) => row.id.as_str(),
            Self::Rule(rule) => rule.id.as_str(),
        }
    }

    const fn ws(self) -> &'model str {
        match self {
            Self::Request(row) => row.ws.as_str(),
            Self::Rule(rule) => rule.ws.as_str(),
        }
    }

    const fn waits(self) -> bool {
        match self {
            Self::Request(row) => waits(row),
            Self::Rule(_) => true,
        }
    }

    fn queued(self) -> Option<ViewLine> {
        let (ws, line) = match self {
            Self::Request(row) => {
                let shown = row.shown.as_ref()?;

                (shown.ws.clone(), shown.line.clone())
            }
            Self::Rule(rule) => (
                rule.ws.clone(),
                format!(
                    "config.yml change: {}",
                    rule.why.lines().next().unwrap_or_default()
                ),
            ),
        };

        Some(ViewLine {
            spans: vec![Span::new(ws, Token::InkMuted), Span::new(line, Token::Ink)],
            selected: false,
        })
    }
}

fn entries<'model>(
    model: &'model Requests,
    scope: &'model RequestScope,
) -> impl Iterator<Item = Entry<'model>> + Clone {
    model
        .rows
        .iter()
        .map(Entry::Request)
        .chain(model.rules.iter().map(Entry::Rule))
        .filter(move |entry| scope.lists(entry.ws()))
}

fn script_rows(script: &RequestScript) -> Vec<ViewLine> {
    let width = script.lines.len().to_string().len();
    let mut out = vec![ViewLine::plain("Script contents", Token::InkBright)];
    out.extend(script.lines.iter().enumerate().map(|(at, line)| {
        let (mark, token) = if line.outside {
            ('!', Token::StatusAttention)
        } else {
            (' ', Token::Ink)
        };

        ViewLine {
            spans: vec![
                Span::new(
                    format!("{:>width$} {mark}", at.saturating_add(1)),
                    Token::InkMuted,
                ),
                Span::new(line.text.clone(), token),
            ],
            selected: false,
        }
    }));

    out
}

#[derive(Debug)]
pub struct RequestsPane {
    slot: Slot<Requests>,
    cursor: usize,
    inbox: Inbox,
    noting: Option<String>,
    under_agent: bool,
    now_ms: u64,
    whole: bool,
    call: Option<ActionCall>,
    note: Option<&'static str>,
    /// The cursor still has to go to the first entry that waits.
    unlanded: bool,
    scope: RequestScope,
    clock: fn(u64, u64) -> String,
}

const fn refusal_text(refusal: Refusal) -> &'static str {
    match refusal {
        Refusal::UnderAgent => "An agent runs this window: requests are for the user",
        Refusal::NotAsked => "Pick a choice first",
        Refusal::Stale => "The request changed or is gone: read it again",
        Refusal::Expired => "The request expired",
        Refusal::Sudo => "A sudo command is never run here. Run it yourself, then deny to clear it",
        Refusal::NoText => {
            "The server sent no text for this request: restart the server to approve"
        }
        Refusal::NotWhole => {
            "The whole request is not in view. Scroll or enlarge the window to approve (deny still works)"
        }
        Refusal::PermissionOnce => "A permission prompt can only be approved once",
        Refusal::TaintedOnce => "A request from a turn with outside text can only be approved once",
        Refusal::Blocked => "This change cannot be applied: reject it",
    }
}

impl RequestsPane {
    /// `under_agent`: an agent runs this process.
    #[must_use]
    pub fn new(under_agent: bool) -> Self {
        Self {
            slot: Slot::new(),
            cursor: 0,
            inbox: Inbox::default(),
            noting: None,
            under_agent,
            now_ms: 0,
            whole: false,
            call: None,
            note: None,
            unlanded: false,
            scope: RequestScope::Every,
            clock: age_clock,
        }
    }

    #[must_use]
    pub const fn view_key() -> ViewKey {
        ViewKey::Requests
    }

    /// Returns whether to redraw.
    pub fn refresh(&mut self, fetch: &dyn Fetch) -> bool {
        let before = self.shown_id();
        let changed = self.slot.refresh(fetch, &Self::view_key());
        let followed = before.as_deref().and_then(|id| self.position_of(id));
        if let Some(index) = followed {
            self.cursor = index;
        } else {
            let len = self.len();
            self.cursor = step(self.cursor, 0, len);
            self.inbox.cancel();
            self.noting = None;
        }
        self.land();

        changed
    }

    /// Lists only what `scope` holds. A choice or note on an entry that leaves the list is dropped. True when the
    /// scope changed.
    pub fn show(&mut self, scope: RequestScope) -> bool {
        if self.scope == scope {
            return false;
        }
        let held = self.shown_id();
        self.scope = scope;
        if let Some(index) = held.as_deref().and_then(|id| self.position_of(id)) {
            self.cursor = index;
        } else {
            self.cursor = 0;
            self.inbox.cancel();
            self.noting = None;
            self.note = None;
            self.unlanded = true;
            self.land();
        }

        true
    }

    /// Picks the first entry that waits, unless a choice or note is in progress.
    pub fn reland(&mut self) {
        if self.noting.is_none() && self.inbox.pending().is_none() {
            self.unlanded = true;
            self.land();
        }
    }

    fn land(&mut self) {
        let Some(model) = self.slot.model() else {
            return;
        };
        if !std::mem::take(&mut self.unlanded) {
            return;
        }
        let found = entries(model, &self.scope).position(Entry::waits);
        if let Some(index) = found.filter(|index| *index != self.cursor) {
            self.cursor = index;
            self.inbox.cancel();
        }
    }

    fn position_of(&self, id: &str) -> Option<usize> {
        entries(self.slot.model()?, &self.scope).position(|entry| entry.id() == id)
    }

    fn len(&self) -> usize {
        self.slot
            .model()
            .map_or(0, |model| entries(model, &self.scope).count())
    }

    /// What waits in `scope`, whatever the pane lists.
    #[must_use]
    pub fn waiting(&self, scope: &RequestScope) -> usize {
        self.slot.model().map_or(0, |model| {
            entries(model, scope).filter(|entry| entry.waits()).count()
        })
    }

    #[must_use]
    pub const fn wants_escape(&self) -> bool {
        self.inbox.pending().is_some() || self.noting.is_some()
    }

    #[must_use]
    pub const fn cursor(&self) -> usize {
        self.cursor
    }

    /// Milliseconds since the epoch, for request expiry.
    pub const fn set_now(&mut self, now_ms: u64) {
        self.now_ms = now_ms;
    }

    pub const fn set_clock(&mut self, clock: fn(u64, u64) -> String) {
        self.clock = clock;
    }

    fn decided(&self, model: &Requests) -> Vec<ViewLine> {
        let mut lines: Vec<ViewLine> = model
            .decided
            .iter()
            .filter(|row| self.scope != RequestScope::Every && self.scope.lists(&row.ws))
            .map(|row| decided_line(row, &(self.clock)(row.at, self.now_ms)))
            .collect();

        if !lines.is_empty() {
            lines.insert(
                0,
                ViewLine::plain("Decided in this workspace", Token::InkBright),
            );
        }

        lines
    }

    pub const fn set_whole(&mut self, whole: bool) {
        self.whole = whole;
    }

    /// The confirmed decision, returned once.
    pub const fn take_call(&mut self) -> Option<ActionCall> {
        self.call.take()
    }

    #[must_use]
    pub const fn writing(&self) -> bool {
        self.noting.is_some()
    }

    pub fn insert(&mut self, text: &str) {
        if let Some(note) = &mut self.noting {
            let room = DENY_NOTE_MAX_CHARS.saturating_sub(note.chars().count());

            note.extend(text.chars().filter(|ch| !ch.is_control()).take(room));
        }
    }

    fn start_note(&mut self) {
        let on_request = matches!(self.picked(), Some(Entry::Request(_)));
        if on_request && self.inbox.pending().is_none() && self.choose(Choice::Deny) {
            self.noting = Some(String::new());
        }
    }

    fn finish_note(&mut self) {
        let Some(text) = self.noting.take() else {
            return;
        };
        if text.trim().is_empty() {
            self.note = Some("Write why you deny it first");
            self.noting = Some(text);
            return;
        }
        self.confirm();
        if let Some(call) = &mut self.call {
            call.args.insert("note".to_owned(), text.into());
        }
    }
    fn shown_id(&self) -> Option<String> {
        self.picked().map(|entry| entry.id().to_owned())
    }

    fn move_cursor(&mut self, delta: isize) {
        let len = self.len();
        self.cursor = step(self.cursor, delta, len);
        self.inbox.cancel();
    }

    fn picked(&self) -> Option<Entry<'_>> {
        entries(self.slot.model()?, &self.scope).nth(self.cursor)
    }

    /// Whether the choice is now held for confirmation.
    fn choose(&mut self, choice: Choice) -> bool {
        let Some(entry) = self
            .slot
            .model()
            .and_then(|model| entries(model, &self.scope).nth(self.cursor))
        else {
            return false;
        };
        let refusal = match entry {
            Entry::Request(row) => self.inbox.choose(row, choice, self.whole),
            Entry::Rule(rule) => self.inbox.choose_rule(rule, choice, self.whole),
        };
        self.note = refusal.map(refusal_text);

        self.note.is_none()
    }

    fn confirm(&mut self) {
        let Some(model) = self.slot.model() else {
            return;
        };
        match self.inbox.confirm(
            model,
            self.now_ms,
            Seen {
                under_agent: self.under_agent,
                whole: self.whole,
            },
        ) {
            Ok(call) => {
                self.call = Some(call);
                self.note = None;
            }
            Err(refusal) => self.note = Some(refusal_text(refusal)),
        }
    }

    fn request_sections(&self, row: &RequestRow, out: &mut RequestSections) {
        if let Some(shown) = &row.shown {
            out.card.extend(card(row, shown, self.now_ms));
            out.script = shown.script.as_ref().map_or_else(Vec::new, script_rows);
        } else {
            out.card.push(ViewLine::plain(
                refusal_text(Refusal::NoText),
                Token::StatusFailed,
            ));
        }
        if let Some(text) = &self.noting {
            out.prompt.extend(note_rows(text));
        } else if waits(row) {
            out.buttons = offered(row, self.inbox.pending());
            out.prompt.extend(
                self.inbox
                    .pending()
                    .map(|choice| ViewLine::plain(confirm_text(row, choice), Token::InkBright)),
            );
        }
    }

    #[must_use]
    pub fn sections(&self) -> RequestSections {
        let mut out = RequestSections::default();
        out.card.extend(self.slot.error().map(error_line));
        let Some(model) = self.slot.model() else {
            if out.card.is_empty() {
                out.card
                    .push(ViewLine::plain("Loading requests…", Token::InkMuted));
            }
            return out;
        };
        out.decided = self.decided(model);
        let Some(entry) = self.picked() else {
            out.card
                .push(ViewLine::plain("No pending requests", Token::InkMuted));
            return out;
        };
        match entry {
            Entry::Request(row) => self.request_sections(row, &mut out),
            Entry::Rule(rule) => {
                out.card.extend(rule_card(rule));
                out.reason = rule_reason(rule);
                out.buttons = rule_offered(rule, self.inbox.pending());
                out.prompt.extend(
                    self.inbox
                        .pending()
                        .map(|choice| ViewLine::plain(rule_confirm_text(choice), Token::InkBright)),
                );
            }
        }
        out.prompt.extend(
            self.note
                .map(|note| ViewLine::plain(format!("! {note}"), Token::StatusFailed)),
        );
        let others = entries(model, &self.scope)
            .cycle()
            .skip(self.cursor.saturating_add(1))
            .take(self.len().saturating_sub(1))
            .filter_map(Entry::queued);
        out.queue.extend(others);
        if !out.queue.is_empty() {
            out.queue
                .insert(0, ViewLine::plain("Queue", Token::InkBright));
        }

        out
    }

    #[must_use]
    pub fn lines(&self) -> Vec<ViewLine> {
        let RequestSections {
            card,
            prompt,
            reason,
            script,
            queue,
            decided,
            ..
        } = self.sections();

        [card, prompt, reason, script, queue, decided].concat()
    }
}

impl Pane<Vec<ViewLine>> for RequestsPane {
    fn title(&self) -> String {
        "Requests".to_owned()
    }

    fn key(&mut self, key: &Key) -> KeyOutcome {
        let name = key_name(key);
        if let Some(note) = &mut self.noting {
            match name.as_str() {
                "enter" => self.finish_note(),
                "escape" => self.noting = None,
                "backspace" => {
                    note.pop();
                }
                _other => {}
            }
            return KeyOutcome::Consumed;
        }
        match name.as_str() {
            "j" | "down" => self.move_cursor(1),
            "k" | "up" => self.move_cursor(-1),
            "g" => self.move_cursor(isize::MIN),
            "G" => self.move_cursor(isize::MAX),
            "a" => {
                self.choose(Choice::Approve { workspace: false });
            }
            "w" => {
                self.choose(Choice::Approve { workspace: true });
            }
            "d" => {
                self.choose(Choice::Deny);
            }
            "N" => self.start_note(),
            "y" => self.confirm(),
            "escape" => {
                self.note = None;
                self.inbox.cancel();
            }
            _other => return KeyOutcome::Ignored,
        }

        KeyOutcome::Consumed
    }

    fn view(&mut self) -> Vec<ViewLine> {
        self.lines()
    }
}

#[cfg(test)]
mod tests {
    use ob_gui_api::Modifiers;
    use pretty_assertions::assert_eq;

    use ob_proto::gui::ScriptLine;

    use super::*;
    use crate::call::{proposal_call, request_approve_call, request_deny_call};
    use crate::fetch::FetchError;
    use ob_action::Action;

    struct Served(String);

    impl Fetch for Served {
        fn get(&self, _path: &str) -> Result<String, FetchError> {
            Ok(self.0.clone())
        }
    }

    fn row(id: &str, digest: &str) -> RequestRow {
        RequestRow {
            id: id.to_owned(),
            ws: "ws1".to_owned(),
            argv: vec!["rm".to_owned(), "x".to_owned()],
            cwd: "/work".to_owned(),
            why: "clean".to_owned(),
            tainted: false,
            taint: Vec::new(),
            created_at: 0,
            expires_at: 1000,
            timeout_ms: None,
            status: RequestStatus::Pending,
            digest: digest.to_owned(),
            kind: None,
            shown: Some(RequestShown {
                heading: "command".to_owned(),
                argv: vec!["[0] rm".to_owned(), "[1] x".to_owned()],
                line: "rm x".to_owned(),
                cwd: "/work".to_owned(),
                ws: "ws1".to_owned(),
                origin: vec!["clean turn".to_owned()],
                why: Some("clean".to_owned()),
                reaches: None,
                undo: None,
                waiting: None,
                script: None,
            }),
        }
    }

    fn rule(blocked: Option<&str>) -> RuleRow {
        RuleRow {
            id: "0123456789abcdef".to_owned(),
            ws: "ws9".to_owned(),
            why: "allow docs reads".to_owned(),
            created_at: 0,
            diff: " read-paths:\n+  - /srv/more".to_owned(),
            digest: "r1".to_owned(),
            blocked: blocked.map(str::to_owned),
        }
    }

    fn with_rule(rows: Vec<RequestRow>, blocked: Option<&str>) -> RequestsPane {
        let mut pane = RequestsPane::new(false);
        let body = serde_json::to_string(&Requests {
            rows,
            decided: Vec::new(),
            rules: vec![rule(blocked)],
        })
        .unwrap_or_default();
        pane.refresh(&Served(body));
        pane.set_whole(true);
        pane
    }

    #[rstest::rstest]
    #[case::apply(&["a", "y"], Action::ProposalApply)]
    #[case::reject(&["d", "y"], Action::ProposalReject)]
    fn a_rule_change_after_the_requests_is_decided_with_its_digest(
        #[case] keys: &[&str],
        #[case] action: Action,
    ) {
        let mut pane = with_rule(vec![row("aaaa", "d1")], None);

        press(&mut pane, &["j"]);
        let shown = texts(&pane);
        press(&mut pane, keys);

        assert!(
            shown.iter().any(|line| line == "  allow docs reads"),
            "{shown:?}"
        );
        assert!(
            shown.iter().any(|line| line == "+  - /srv/more"),
            "{shown:?}"
        );
        assert_eq!(
            pane.take_call(),
            Some(proposal_call(action, "0123456789abcdef", "r1"))
        );
    }

    #[test]
    fn the_agents_reason_is_indented_outside_the_card_that_is_approved() {
        let pane = with_rule(Vec::new(), None);

        let sections = pane.sections();

        let card: Vec<String> = sections.card.iter().map(ViewLine::text).collect();
        let reason: Vec<String> = sections.reason.iter().map(ViewLine::text).collect();
        assert!(!card.iter().any(|line| line.contains("allow docs reads")));
        assert_eq!(
            reason.last().map(String::as_str),
            Some("  allow docs reads")
        );
    }

    #[test]
    fn a_change_that_cannot_be_written_is_only_rejected() {
        let mut pane = with_rule(Vec::new(), Some("read-only"));

        press(&mut pane, &["a", "y"]);

        assert_eq!(pane.take_call(), None);
        assert_eq!(pane.sections().buttons, vec![button("Reject", "d")]);
    }

    #[test]
    fn a_rule_change_is_applied_only_when_it_is_whole_in_view() {
        let mut pane = with_rule(Vec::new(), None);
        pane.set_whole(false);

        press(&mut pane, &["a", "y"]);

        assert_eq!(pane.take_call(), None);
    }

    fn own(ws: &str) -> RequestScope {
        RequestScope::Workspace(ws.to_owned())
    }

    fn pane_with(rows: Vec<RequestRow>, under_agent: bool) -> RequestsPane {
        let mut pane = RequestsPane::new(under_agent);
        let body = serde_json::to_string(&Requests {
            rows,
            decided: Vec::new(),
            rules: Vec::new(),
        })
        .unwrap_or_default();
        pane.refresh(&Served(body));
        pane.set_whole(true);
        pane
    }

    fn press(pane: &mut RequestsPane, names: &[&str]) {
        for name in names {
            pane.key(&Key {
                name: (*name).to_owned(),
                modifiers: Modifiers::NONE,
            });
        }
    }

    fn texts(pane: &RequestsPane) -> Vec<String> {
        pane.lines().iter().map(ViewLine::text).collect()
    }

    #[test]
    fn a_decision_is_a_call_only_after_pick_choice_and_confirm() {
        let mut pane = pane_with(vec![row("abcdef123456", "d1")], false);

        press(&mut pane, &["y"]);
        assert_eq!(pane.take_call(), None);
        press(&mut pane, &["w", "y"]);

        assert_eq!(
            pane.take_call(),
            Some(request_approve_call("abcdef123456", "d1", true))
        );
        assert_eq!(pane.take_call(), None);
    }

    #[test]
    fn g_and_shift_g_take_the_first_and_last_request() {
        let rows = vec![row("aaaa", "d1"), row("bbbb", "d2"), row("cccc", "d3")];
        let mut pane = pane_with(rows, false);

        press(&mut pane, &["G"]);
        let last = pane.cursor();
        press(&mut pane, &["g"]);

        assert_eq!((last, pane.cursor()), (2, 0));
    }

    #[test]
    fn selecting_a_workspace_moves_to_its_first_request_once_and_counts_it() {
        let mut other = row("aaaa", "d1");
        other.ws = "ws2".to_owned();
        let rows = vec![other, row("bbbb", "d2"), row("cccc", "d3")];
        let mut pane = RequestsPane::new(false);
        pane.show(own("ws1"));
        pane.refresh(&Served(
            serde_json::to_string(&Requests {
                rows,
                decided: Vec::new(),
                rules: Vec::new(),
            })
            .unwrap_or_default(),
        ));

        assert_eq!(
            ["ws1", "ws2", "ws3"].map(|ws| pane.waiting(&own(ws))),
            [2, 1, 0]
        );
        press(&mut pane, &["j", "a"]);
        assert_eq!(pane.cursor(), 1);
        assert!(pane.show(own("ws2")));
        press(&mut pane, &["y"]);

        assert_eq!(pane.cursor(), 0);
        assert_eq!(pane.take_call(), None);
    }

    #[test]
    fn landing_again_picks_what_waits_but_keeps_a_choice_in_progress() {
        let mut pane = pane_with(vec![row("aaaa", "d1"), row("bbbb", "d2")], false);

        press(&mut pane, &["j", "a"]);
        pane.reland();
        let kept = pane.cursor();
        press(&mut pane, &["escape"]);
        pane.reland();

        assert_eq!((kept, pane.cursor()), (1, 0));
    }

    #[rstest::rstest]
    #[case::its_own(own("ws1"), &["ws1"])]
    #[case::what_no_listed_one_owns(RequestScope::Outside(["ws1".to_owned()].into()), &["@root"])]
    fn a_scope_lists_nothing_of_another_workspace(
        #[case] scope: RequestScope,
        #[case] want: &[&str],
    ) {
        let mut orchestrator = row("bbbb", "d2");
        orchestrator.ws = "@root".to_owned();
        let mut pane = pane_with(vec![row("aaaa", "d1"), orchestrator], false);
        pane.show(scope);

        let mut listed = Vec::new();
        for _ in 0..2 {
            press(&mut pane, &["a", "y"]);
            listed.extend(pane.take_call().map(|call| call.args["id"].clone()));
            press(&mut pane, &["j"]);
        }

        let id = |ws: &&str| if *ws == "ws1" { "aaaa" } else { "bbbb" };
        assert!(
            listed
                .iter()
                .all(|sent| want.iter().any(|ws| sent == id(ws))),
            "{listed:?}"
        );
        assert_ne!(listed.len(), 0);
    }

    #[test]
    fn the_selected_workspace_lists_its_own_decisions_even_with_nothing_waiting() {
        let decided = |ws: &str, program: &str, outcome| DecidedRow {
            ws: ws.to_owned(),
            program: program.to_owned(),
            outcome,
            at: 60_000,
        };
        let model = Requests {
            rows: Vec::new(),
            decided: vec![
                decided("ws1", "vault", RequestOutcome::Approved),
                decided("ws2", "rm", RequestOutcome::Approved),
                decided("ws1", "curl", RequestOutcome::Denied),
            ],
            rules: Vec::new(),
        };
        let mut pane = RequestsPane::new(false);
        pane.show(own("ws1"));
        pane.set_now(180_000);

        pane.refresh(&Served(serde_json::to_string(&model).unwrap_or_default()));

        assert_eq!(
            texts(&pane),
            [
                "No pending requests",
                "Decided in this workspace",
                "✓vaultApproved 2m ago",
                "✕curlDenied 2m ago",
            ]
        );
    }

    #[test]
    fn deny_and_cancel() {
        let mut pane = pane_with(vec![row("abc", "d1")], false);

        press(&mut pane, &["d", "escape", "y"]);
        assert_eq!(pane.take_call(), None);
        press(&mut pane, &["d", "y"]);

        assert_eq!(pane.take_call(), Some(request_deny_call("abc", "d1")));
    }

    #[test]
    fn shift_n_denies_with_the_typed_note() {
        let mut pane = pane_with(vec![row("abc", "d1")], false);

        press(&mut pane, &["N", "enter"]);
        assert_eq!(pane.take_call(), None);
        pane.insert("use rgx");
        press(&mut pane, &["backspace", "enter"]);

        let mut expected = request_deny_call("abc", "d1");
        expected.args.insert("note".to_owned(), "use rg".into());
        assert_eq!(pane.take_call(), Some(expected));
        assert!(!pane.writing());
    }

    #[test]
    fn a_script_is_warned_of_on_the_card_and_its_outside_lines_are_marked() {
        let mut next = row("a", "d1");
        if let Some(shown) = &mut next.shown {
            shown.script = Some(RequestScript {
                path: "/opt/x".to_owned(),
                warning: "can change".to_owned(),
                lines: vec![
                    ScriptLine {
                        text: "ls".to_owned(),
                        outside: false,
                    },
                    ScriptLine {
                        text: "rm /etc/x".to_owned(),
                        outside: true,
                    },
                ],
            });
        }

        let sections = pane_with(vec![next], false).sections();
        let script: Vec<(String, Token)> = sections
            .script
            .iter()
            .filter_map(|line| line.spans.last())
            .map(|span| (span.text.clone(), span.token))
            .collect();

        assert!(sections.card.iter().any(|line| line.text() == "can change"));
        assert_eq!(
            script,
            [
                ("Script contents".to_owned(), Token::InkBright),
                ("ls".to_owned(), Token::Ink),
                ("rm /etc/x".to_owned(), Token::StatusAttention),
            ]
        );
    }

    #[test]
    fn a_long_note_wraps_so_its_end_stays_on_screen() {
        let mut pane = pane_with(vec![row("abc", "d1")], false);

        press(&mut pane, &["N"]);
        pane.insert(&"a".repeat(60));
        pane.insert("end");

        let shown = texts(&pane);
        assert_eq!(
            shown[shown.len() - 3..],
            [
                format!("deny> {}", "a".repeat(60)),
                "      end█".to_owned(),
                "Deny with this note".to_owned(),
            ]
        );
    }

    #[test]
    fn escape_drops_the_note_and_the_choice() {
        let mut pane = pane_with(vec![row("abc", "d1")], false);

        press(&mut pane, &["N"]);
        pane.insert("no");
        press(&mut pane, &["escape", "d", "y"]);

        assert_eq!(pane.take_call(), Some(request_deny_call("abc", "d1")));
    }

    #[test]
    fn an_agent_never_confirms_and_the_user_is_told_why() {
        let mut pane = pane_with(vec![row("abc", "d1")], true);

        press(&mut pane, &["a", "y"]);

        assert_eq!(pane.take_call(), None);
        assert_eq!(
            texts(&pane).last().map(String::as_str),
            Some("! An agent runs this window: requests are for the user")
        );
    }

    #[test]
    fn a_request_that_changed_under_the_cursor_is_refused() {
        let mut pane = pane_with(vec![row("abc", "d1")], false);
        press(&mut pane, &["a"]);
        let body = serde_json::to_string(&Requests {
            rows: vec![row("abc", "d2")],
            decided: Vec::new(),
            rules: Vec::new(),
        })
        .unwrap_or_default();
        pane.refresh(&Served(body));

        press(&mut pane, &["y"]);

        assert_eq!(pane.take_call(), None);
        assert_eq!(
            texts(&pane).last().map(String::as_str),
            Some("! The request changed or is gone: read it again")
        );
    }

    #[test]
    fn a_row_that_leaves_above_the_cursor_neither_moves_the_request_nor_keeps_a_stale_choice() {
        let mut pane = pane_with(
            vec![row("pppp", "d0"), row("aaaa", "d1"), row("bbbb", "d2")],
            false,
        );
        press(&mut pane, &["j", "a"]);
        let gone = serde_json::to_string(&Requests {
            rows: vec![row("aaaa", "d1"), row("bbbb", "d2")],
            decided: Vec::new(),
            rules: Vec::new(),
        })
        .unwrap_or_default();
        pane.refresh(&Served(gone));
        press(&mut pane, &["y"]);

        assert_eq!(
            pane.take_call(),
            Some(request_approve_call("aaaa", "d1", false))
        );

        press(&mut pane, &["a"]);
        let removed = serde_json::to_string(&Requests {
            rows: vec![row("bbbb", "d2")],
            decided: Vec::new(),
            rules: Vec::new(),
        })
        .unwrap_or_default();
        pane.refresh(&Served(removed));
        press(&mut pane, &["y"]);

        assert_eq!(pane.take_call(), None);
    }

    #[test]
    fn the_card_the_prompt_and_the_queue_show_what_the_user_decides() {
        let mut next = row("zzzz", "d2");
        if let Some(shown) = &mut next.shown {
            shown.line = "ls".to_owned();
        }
        let mut picked = row("abcd", "d1");
        picked.timeout_ms = Some(60_000);
        if let Some(shown) = &mut picked.shown {
            shown.reaches = Some("agent, unverified: \"staging\"".to_owned());
            shown.undo = Some("not stated".to_owned());
            shown.waiting = Some("nothing runs until you decide".to_owned());
        }
        let mut pane = pane_with(vec![picked, next], false);
        press(&mut pane, &["a"]);

        assert_eq!(
            texts(&pane),
            [
                "command",
                "[0] rm",
                "[1] x",
                "reason (written by the agent, not verified):",
                "clean",
                "Reach             agent, unverified: \"staging\"",
                "Undo              not stated",
                "While pending     nothing runs until you decide",
                "folder     /work",
                "workspace  ws1",
                "origin     clean turn",
                "status     pending, expires in 1s, timeout 60s",
                "request    abcd",
                "Run exactly as shown?",
                "Queue",
                "ws1ls",
            ]
        );
    }

    #[test]
    fn each_kind_of_request_offers_only_what_it_can_take() {
        let mut sudo = row("abc", "d1");
        sudo.status = RequestStatus::Manual;
        let mut prompt = row("abc", "d1");
        prompt.kind = Some("permission".to_owned());
        let mut tainted = row("abc", "d1");
        tainted.tainted = true;
        let cases = [
            (row("abc", "d1"), "a w d N"),
            (sudo, "d N"),
            (prompt, "a d N"),
            (tainted, "a d N"),
        ];

        for (subject, want) in cases {
            let keys: Vec<&str> = pane_with(vec![subject], false)
                .sections()
                .buttons
                .iter()
                .map(|button| button.key)
                .collect();

            assert_eq!(keys.join(" "), want);
        }
    }

    #[test]
    fn a_request_not_wholly_in_view_is_not_armed_and_says_why() {
        let mut pane = pane_with(vec![row("abc", "d1")], false);
        pane.set_whole(false);

        press(&mut pane, &["a"]);

        assert_eq!(pane.take_call(), None);
        assert_eq!(
            texts(&pane).last().map(String::as_str),
            Some(
                "! The whole request is not in view. Scroll or enlarge the window to approve (deny still works)"
            )
        );
    }
}
