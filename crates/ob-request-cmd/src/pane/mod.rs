//! The `requests` pane: the user's inbox of what agents asked to run (`src/requests-view.ts` and `src/requests-run.ts`).
//!
//! The model, its keys and its screen are pure; `run` puts them on the terminal through `ob-pane`. A decision is a separate, read step: a decision
//! key only arms a confirmation, and the `y` after it carries out the action the row showed, bound to the digest of the request as it was drawn.
//! A decision goes to the daemon through the `Forward` the caller gives, so the daemon runs an approved request and closing the pane does not stop
//! it. Only when no daemon answers does the pane decide here, in the user's own terminal and never the agent's.

use ob_pane::{
    Flow, Input, Pane, Size, box_bottom, box_divider, box_row, box_top, run as run_terminal,
};
use ob_termtext::{Color, bold, cell, colorize, dim, fit, inverse, text_width};

use crate::Io;
use crate::decide::deny_shown;
use crate::outcome::EXIT_REFUSED;
use crate::reply::Facts;
use crate::run::{self, Decision};
use crate::store::{Record, Status, list_requests, read_request};
use crate::view::{age_text, describe_request, escape_arg, short_id};

/// What a person decided about the request they were shown.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Verdict {
    Once,
    Workspace,
    Deny,
}

/// What the daemon did with a decision the pane forwarded.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Forwarded {
    /// No daemon to ask, or one without the action route: the pane decides here. A daemon that has the route but not this action refuses, and that is final.
    Unreachable,
    /// The daemon answered; a refusal or an answer that never came is final and never retried here.
    Answered(Result<(), String>),
}

/// Forwards `(id, digest, verdict)` to the daemon as the person who holds its human token.
pub type Forward<'forward> = &'forward dyn Fn(&str, &str, Verdict) -> Forwarded;

/// How often the pane reads the store again.
const REFRESH_MS: i64 = 1_000;

/// Rows of frame and chrome around the list and the detail: top border, header, divider, divider, footer, bottom border.
const CHROME_ROWS: usize = 6;

/// The legend under the detail: the keys of the pane, then the one the keyset cannot hold.
const LEGEND: &str =
    "j/k move   g/G ends   A approve once   d deny   q quit  w approve for workspace";

/// What a decision applies to: this run only, or this exact argv in this folder for the workspace while no outside text is in play.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Scope {
    Once,
    Workspace,
}

/// What a key asks the pane to do, once the user has confirmed it after reading the request.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Action {
    Approve {
        scope: Scope,
        id: String,
        digest: String,
    },
    Deny {
        id: String,
        digest: String,
    },
}

impl Action {
    fn id(&self) -> &str {
        match self {
            Self::Approve { id, .. } | Self::Deny { id, .. } => id,
        }
    }

    fn digest(&self) -> &str {
        match self {
            Self::Approve { digest, .. } | Self::Deny { digest, .. } => digest,
        }
    }

    const fn verdict(&self) -> Verdict {
        match self {
            Self::Deny { .. } => Verdict::Deny,
            Self::Approve {
                scope: Scope::Once, ..
            } => Verdict::Once,
            Self::Approve {
                scope: Scope::Workspace,
                ..
            } => Verdict::Workspace,
        }
    }
}

/// A decision waiting for a `y`, and the prompt that names it.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Pending {
    action: Action,
    prompt: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Model {
    rows: Vec<Record>,
    selected: usize,
    pending: Option<Pending>,
    /// False when the selected request does not fit on screen whole: approving is refused until the terminal is larger.
    fits: Option<bool>,
    /// The last outcome or refusal, shown in place of the legend.
    notice: String,
}

/// The requests that wait on the user, oldest first: pending ones, and sudo commands shown to be run by hand.
fn waiting_rows(records: &[Record], now: i64) -> Vec<Record> {
    let mut rows: Vec<Record> = records
        .iter()
        .filter(|record| matches!(record.status_at(now), Status::Pending | Status::Manual))
        .cloned()
        .collect();

    rows.sort_by_key(|record| record.created_at);

    rows
}

/// The model over fresh records, keeping the cursor on the same request and dropping a decision whose request is gone or changed.
fn reload(model: Model, records: &[Record], now: i64) -> Model {
    let rows = waiting_rows(records, now);
    let id = model
        .rows
        .get(model.selected)
        .map(|record| record.id.as_str());
    let moved = rows
        .iter()
        .position(|record| Some(record.id.as_str()) == id);
    let stale = model.pending.as_ref().is_some_and(|pending| {
        !rows.iter().any(|record| {
            record.id == pending.action.id() && record.digest == pending.action.digest()
        })
    });
    let selected = moved.unwrap_or_else(|| model.selected.min(rows.len().saturating_sub(1)));

    Model {
        rows,
        selected,
        pending: if stale { None } else { model.pending },
        fits: model.fits,
        notice: model.notice,
    }
}

fn confirm_prompt(record: &Record, scope: Option<Scope>) -> String {
    let what = match (record.permission, scope) {
        (true, None) => "Decline this permission prompt",
        (true, Some(_)) => "Allow this tool call once",
        (false, None) => "Deny",
        (false, Some(Scope::Once)) => "Run exactly as shown",
        (false, Some(Scope::Workspace)) => {
            "Run exactly as shown, and again for this workspace while no outside text is in play"
        }
    };

    format!(
        "{what}? {}  y = yes, any other key = cancel",
        short_id(&record.id)
    )
}

/// A decision key: the confirmation it arms, or why it cannot be asked. `scope` is None for a denial.
fn arm(model: &mut Model, scope: Option<Scope>) {
    let Some(selected) = model.rows.get(model.selected) else {
        "nothing selected".clone_into(&mut model.notice);

        return;
    };
    let approving = scope.is_some();
    let refusal = if approving && selected.status == Status::Manual {
        Some("a sudo command is never run here. Run it yourself, then press d to clear it")
    } else if approving && model.fits == Some(false) {
        Some("the whole request does not fit. Enlarge the pane to approve (deny still works)")
    } else if scope == Some(Scope::Workspace) && selected.permission {
        Some("a permission prompt can only be allowed once")
    } else if scope == Some(Scope::Workspace) && selected.tainted {
        Some("a request from a turn with outside text can only be approved once")
    } else {
        None
    };

    if let Some(reason) = refusal {
        reason.clone_into(&mut model.notice);

        return;
    }

    let id = selected.id.clone();
    let digest = selected.digest.clone();
    let action = match scope {
        Some(scope) => Action::Approve { scope, id, digest },
        None => Action::Deny { id, digest },
    };
    let prompt = confirm_prompt(selected, scope);

    model.notice.clear();
    model.pending = Some(Pending { action, prompt });
}

/// One key. A decision key only arms a confirmation; the `y` that follows returns the action.
fn step(model: &mut Model, key: &str) -> Option<Action> {
    if let Some(pending) = model.pending.take() {
        if key == "y" {
            model.notice.clear();

            return Some(pending.action);
        }

        "cancelled: nothing changed".clone_into(&mut model.notice);

        return None;
    }

    let last = model.rows.len().saturating_sub(1);

    match key {
        "w" => arm(model, Some(Scope::Workspace)),
        "A" => arm(model, Some(Scope::Once)),
        "d" => arm(model, None),
        "j" | "down" => {
            model.selected = model.selected.saturating_add(1).min(last);
            model.notice.clear();
        }
        "k" | "up" => {
            model.selected = model.selected.saturating_sub(1);
            model.notice.clear();
        }
        "g" => {
            model.selected = 0;
            model.notice.clear();
        }
        "G" => {
            model.selected = last;
            model.notice.clear();
        }
        _ => {}
    }

    None
}

struct Layout {
    inner: usize,
    list_rows: usize,
    detail_rows: usize,
}

fn layout_of(model: &Model, height: usize, width: usize) -> Layout {
    let body = height.saturating_sub(CHROME_ROWS).max(2);
    let list_rows = model.rows.len().max(1).min((body / 3).max(1));

    Layout {
        inner: width.saturating_sub(4),
        list_rows,
        detail_rows: body.saturating_sub(list_rows).max(1),
    }
}

/// Whether the selected request is drawn whole: every line of it in the rows left, none cut at the width. Approving needs it.
fn detail_fits(model: &Model, now: i64, height: usize, width: usize) -> bool {
    let Some(selected) = model.rows.get(model.selected) else {
        return true;
    };
    let layout = layout_of(model, height, width);
    let lines = describe_request(selected, now);

    lines.len() <= layout.detail_rows && lines.iter().all(|line| text_width(line) <= layout.inner)
}

fn row(record: &Record, now: i64, inner: usize) -> String {
    let flag = if record.status == Status::Manual {
        "sudo "
    } else if record.permission {
        "PERM "
    } else if record.tainted {
        "TAINT"
    } else {
        "     "
    };
    let command: Vec<String> = record
        .argv
        .iter()
        .take(6)
        .map(|arg| escape_arg(arg))
        .collect();

    fit(
        &format!(
            "{} {} {} {flag} {}",
            cell(short_id(&record.id), 8),
            cell(&record.ws, 24),
            cell(&age_text(now.saturating_sub(record.created_at)), 4),
            command.join(" ")
        ),
        inner,
    )
}

/// The inbox as screen rows: the list on top, the whole selected request below it exactly as the approval will run it.
fn render(model: &Model, now: i64, height: usize, width: usize) -> Vec<String> {
    let Layout {
        inner,
        list_rows,
        detail_rows,
    } = layout_of(model, height, width);
    let offset = model
        .selected
        .saturating_add(1)
        .saturating_sub(list_rows)
        .min(model.rows.len().saturating_sub(list_rows));
    let visible: Vec<&Record> = model.rows.iter().skip(offset).take(list_rows).collect();
    let mut rows = vec![
        box_top("Requests", width),
        box_row(&dim(&fit(
            &format!(
                "{} {} {} {} command",
                cell("id", 8),
                cell("workspace", 24),
                cell("age", 4),
                cell("", 5)
            ),
            inner,
        ))),
    ];

    for (at, record) in visible.iter().enumerate() {
        let text = row(record, now, inner);
        let line = if offset.saturating_add(at) == model.selected {
            inverse(&text)
        } else {
            text
        };

        rows.push(box_row(&if record.tainted {
            colorize(&line, Color::Yellow)
        } else {
            line
        }));
    }

    for at in 0..list_rows.saturating_sub(visible.len()) {
        rows.push(box_row(&if model.rows.is_empty() && at == 0 {
            dim(&fit("no requests are waiting", inner))
        } else {
            fit("", inner)
        }));
    }

    rows.push(box_divider(width));

    let detail: Vec<String> = model
        .rows
        .get(model.selected)
        .map_or_else(Vec::new, |selected| describe_request(selected, now))
        .into_iter()
        .take(detail_rows)
        .collect();

    rows.extend(detail.iter().map(|line| box_row(&fit(line, inner))));
    rows.extend((detail.len()..detail_rows).map(|_| box_row(&fit("", inner))));

    let footer = match (&model.pending, model.notice.is_empty()) {
        (Some(pending), _) => bold(&colorize(&fit(&pending.prompt, inner), Color::Yellow)),
        (None, true) => dim(&fit(LEGEND, inner)),
        (None, false) => bold(&fit(&model.notice, inner)),
    };

    rows.push(box_row(&footer));
    rows.push(box_bottom(
        width,
        &format!("{} waiting", model.rows.len()),
        if model.rows.is_empty() {
            Color::Blue
        } else {
            Color::Yellow
        },
    ));

    rows
}

/// How a finished run reads in the footer.
fn outcome_words(result: &crate::store::Finished) -> String {
    if result.timed_out {
        "timed out".to_owned()
    } else {
        format!(
            "exit {}",
            result
                .exit
                .map_or_else(|| "none".to_owned(), |code| code.to_string())
        )
    }
}

/// Carry out a confirmed decision and say how it went in one line.
fn decide(action: &Action, facts: &Facts<'_>, forward: Forward<'_>) -> String {
    let permission = read_request(facts.meta, action.id()).is_some_and(|record| record.permission);
    let verdict = action.verdict();

    if let Forwarded::Answered(outcome) = forward(action.id(), action.digest(), verdict) {
        return answered(
            verdict,
            permission,
            outcome.as_ref().map_err(String::as_str),
        );
    }

    match action {
        Action::Deny { id, digest } => match deny_shown(id, digest, facts, (facts.now)()) {
            Ok(()) if permission => "declined. The agent is told to continue with other work".to_owned(),
            Ok(()) => "denied. The agent is told, and the same command is blocked for an hour (a sudo request is only cleared)".to_owned(),
            Err(reason) if permission => format!("not declined: {reason}"),
            Err(reason) => format!("not denied: {reason}"),
        },
        Action::Approve { scope, id, digest } => {
            let decision = match scope {
                Scope::Once => Decision::Once,
                Scope::Workspace => Decision::Workspace,
            };

            match run::approve(id, decision, digest, facts.runner, facts.now) {
                Err(reason) if permission => format!("not allowed: {reason}"),
                Err(reason) => format!("not run: {reason}"),
                Ok(_) if permission => "allowed once: the agent's tool call goes ahead".to_owned(),
                Ok(record) => {
                    let how = record
                        .result
                        .as_ref()
                        .map_or_else(|| "exit none".to_owned(), outcome_words);

                    format!("ran: {how}. The output went to the agent")
                }
            }
        }
    }
}

/// One line for what the daemon answered.
fn answered(verdict: Verdict, permission: bool, outcome: Result<&(), &str>) -> String {
    let (denied, allowed) = (verdict == Verdict::Deny, !permission);

    match (verdict, outcome) {
        (Verdict::Deny, Ok(())) if permission => "declined. The agent is told to continue with other work".to_owned(),
        (Verdict::Deny, Ok(())) => "denied. The agent is told, and the same command is blocked for an hour (a sudo request is only cleared)".to_owned(),
        (Verdict::Once | Verdict::Workspace, Ok(())) if permission => "allowed once: the agent's tool call goes ahead".to_owned(),
        (Verdict::Workspace, Ok(())) => "running in the daemon, and again for this workspace. The output goes to the agent".to_owned(),
        (Verdict::Once, Ok(())) => "running in the daemon. The output goes to the agent".to_owned(),
        (_, Err(text)) => {
            let first = text.lines().next().unwrap_or_default();
            let what = match (denied, allowed) {
                (true, true) => "not denied",
                (true, false) => "not declined",
                (false, true) => "failed",
                (false, false) => "not allowed",
            };

            format!("{what}: {first}")
        }
    }
}

struct Inbox<'facts> {
    facts: &'facts Facts<'facts>,
    forward: Forward<'facts>,
    model: Model,
    asked: Option<Action>,
}

impl Pane for Inbox<'_> {
    fn render(&self, size: Size) -> Vec<String> {
        render(&self.model, (self.facts.now)(), size.height, size.width)
    }

    fn on_input(&mut self, input: &Input, size: Size) -> Flow {
        let Input::Key(key) = input else {
            return Flow::Stay;
        };

        if key == "q" || key == "ctrl-c" {
            return Flow::Quit;
        }

        let armed = self.model.pending.is_some();

        self.model.fits = Some(detail_fits(
            &self.model,
            (self.facts.now)(),
            size.height,
            size.width,
        ));

        let asked = step(&mut self.model, key);

        // a confirmation is a separate, read step: keys pasted after the one that armed it are dropped, so "Ay" cannot approve
        if !armed && self.model.pending.is_some() {
            return Flow::DropRest;
        }

        match asked {
            Some(action) => {
                "working…".clone_into(&mut self.model.notice);
                self.asked = Some(action);

                Flow::Work
            }
            None => Flow::Stay,
        }
    }

    fn work(&mut self) {
        if let Some(action) = self.asked.take() {
            self.model.notice = decide(&action, self.facts, self.forward);
        }

        self.tick();
    }

    fn tick(&mut self) {
        let model = std::mem::take(&mut self.model);

        self.model = reload(model, &list_requests(self.facts.meta), (self.facts.now)());
    }
}

/// Run the inbox on the terminal until the user quits. The user's alone: an agent, or an admin workspace, never decides a request.
pub(crate) fn run(facts: &Facts<'_>, forward: Forward<'_>, io: &mut Io<'_>) -> i32 {
    if facts.under_agent || facts.admin {
        writeln!(
            io.err,
            "overbridge requests: only the user can approve or deny requests. Run this from a terminal outside Claude, not in an admin workspace."
        )
        .unwrap_or_default();

        return EXIT_REFUSED;
    }

    let mut inbox = Inbox {
        facts,
        forward,
        model: Model::default(),
        asked: None,
    };

    if run_terminal(&mut inbox, REFRESH_MS).is_ok() {
        return 0;
    }
    writeln!(io.err, "overbridge requests: needs a terminal").unwrap_or_default();

    1
}

#[cfg(test)]
mod tests;
