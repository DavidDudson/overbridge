//! The post checklist of a review request (`src/review-checklist.ts`): the held findings, each toggled on or off, then a confirm
//! step before anything is sent. Pure: `step_checklist` turns a key into the next state and at most one effect for the pane.

use ob_termtext::{
    Color, bold, box_bottom, box_row, box_top, colorize, dim, fit, inverse, strip_control,
};
use serde::{Deserialize, Serialize};

/// How serious a held finding is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Severity {
    ChangeRequested,
    Nit,
    Future,
}

/// One held finding.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HeldFinding {
    /// Stable within one hold: its position when held.
    pub id: u64,
    pub severity: Severity,
    pub persona: String,
    pub file: String,
    pub line: u64,
    pub summary: String,
    pub detail: String,
    pub suggestion: String,
    /// Whether the post sends it. The user toggles this.
    pub keep: bool,
}

/// Review feedback prepared for someone else's PR and held until the user posts it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Held {
    pub slug: String,
    pub pr: u64,
    /// The PR head commit the findings were prepared for.
    pub head: String,
    /// When the findings were held (ISO).
    pub at: String,
    /// The panel's overall take, as the review's top-level comment.
    pub summary: String,
    pub findings: Vec<HeldFinding>,
}

impl Held {
    /// The findings the post sends.
    #[must_use]
    pub fn kept(&self) -> usize {
        self.findings.iter().filter(|found| found.keep).count()
    }

    /// The held findings with the ones in `ids` flipped.
    fn toggled(&self, ids: &[u64]) -> Self {
        let mut next = self.clone();

        for found in &mut next.findings {
            if ids.contains(&found.id) {
                found.keep = !found.keep;
            }
        }

        next
    }

    /// Every finding kept, or every one dropped when all were kept.
    fn toggled_all(&self) -> Self {
        let target = !self.findings.iter().all(|found| found.keep);
        let mut next = self.clone();

        for found in &mut next.findings {
            found.keep = target;
        }

        next
    }
}

/// What the review is posted as.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReviewEvent {
    Comment,
    RequestChanges,
    Approve,
}

impl ReviewEvent {
    /// GitHub's name for the event.
    #[must_use]
    pub const fn wire(self) -> &'static str {
        match self {
            Self::Comment => "COMMENT",
            Self::RequestChanges => "REQUEST_CHANGES",
            Self::Approve => "APPROVE",
        }
    }

    const fn word(self) -> &'static str {
        match self {
            Self::Comment => "comment",
            Self::RequestChanges => "request changes",
            Self::Approve => "approve",
        }
    }
}

/// Which step of the checklist is open.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ChecklistStage {
    List,
    Confirm,
}

/// The open checklist of a review environment.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Checklist {
    pub ws: String,
    pub held: Held,
    pub selected: usize,
    pub stage: ChecklistStage,
    pub event: ReviewEvent,
}

/// What the pane has to do for a key.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Effect {
    /// Write the held file with the toggles.
    Save(Held),
    Send {
        event: ReviewEvent,
        with_comments: bool,
    },
    Close,
}

/// The next state and, at most, one effect.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Step {
    pub state: Checklist,
    pub effect: Option<Effect>,
}

impl Step {
    const fn stay(state: Checklist) -> Self {
        Self {
            state,
            effect: None,
        }
    }

    const fn with(state: Checklist, effect: Effect) -> Self {
        Self {
            state,
            effect: Some(effect),
        }
    }
}

/// A checklist for `held`. `approve` opens straight at the confirm step: an approval sends the summary only.
#[must_use]
pub fn open_checklist(ws: &str, held: Held, approve: bool) -> Checklist {
    Checklist {
        ws: ws.to_owned(),
        held,
        selected: 0,
        stage: if approve {
            ChecklistStage::Confirm
        } else {
            ChecklistStage::List
        },
        event: if approve {
            ReviewEvent::Approve
        } else {
            ReviewEvent::Comment
        },
    }
}

const fn last_of(list: &Checklist) -> usize {
    list.held.findings.len().saturating_sub(1)
}

/// The confirm step: `y` sends, a cancel key goes back to the list, or closes for an approval that opened here.
fn step_confirm(list: Checklist, key: &str) -> Step {
    if key == "y" {
        let event = list.event;

        return Step::with(
            list,
            Effect::Send {
                event,
                with_comments: event != ReviewEvent::Approve,
            },
        );
    }

    if !matches!(key, "escape" | "n" | "q") {
        return Step::stay(list);
    }

    if list.event == ReviewEvent::Approve {
        return Step::with(list, Effect::Close);
    }

    Step::stay(Checklist {
        stage: ChecklistStage::List,
        ..list
    })
}

fn toggle_step(list: Checklist, held: Held) -> Step {
    let state = Checklist {
        held: held.clone(),
        ..list
    };

    Step::with(state, Effect::Save(held))
}

/// The next state for `key`. Toggling saves the held file; `y` at the confirm step sends.
#[must_use]
pub fn step_checklist(list: Checklist, key: &str) -> Step {
    if list.stage == ChecklistStage::Confirm {
        return step_confirm(list, key);
    }

    let bottom = last_of(&list);
    let at_row = |selected: usize| {
        Step::stay(Checklist {
            selected,
            ..list.clone()
        })
    };

    match key {
        "j" | "down" => at_row(bottom.min(list.selected.saturating_add(1))),
        "k" | "up" => at_row(list.selected.saturating_sub(1)),
        "g" => at_row(0),
        "G" => at_row(bottom),
        " " => match list.held.findings.get(list.selected) {
            Some(found) => {
                let held = list.held.toggled(&[found.id]);

                toggle_step(list, held)
            }
            None => Step::stay(list),
        },
        "a" => {
            let held = list.held.toggled_all();

            toggle_step(list, held)
        }
        "c" => {
            let event = if list.event == ReviewEvent::Comment {
                ReviewEvent::RequestChanges
            } else {
                ReviewEvent::Comment
            };

            Step::stay(Checklist { event, ..list })
        }
        "enter" => Step::stay(Checklist {
            stage: ChecklistStage::Confirm,
            ..list
        }),
        "escape" | "q" => Step::with(list, Effect::Close),
        _ => Step::stay(list),
    }
}

/// Held text comes from an untrusted PR: no escape sequence may reach the terminal through it.
fn clean(text: &str, width: usize) -> String {
    fit(&strip_control(text), width)
}

const fn tier(severity: Severity) -> (&'static str, Color) {
    match severity {
        Severity::ChangeRequested => ("change", Color::Red),
        Severity::Nit => ("nit   ", Color::Yellow),
        Severity::Future => ("later ", Color::Grey),
    }
}

fn summary_or_none(held: &Held) -> &str {
    if held.summary.is_empty() {
        "(no summary)"
    } else {
        &held.summary
    }
}

/// The confirm step as `height` rows.
fn render_confirm(list: &Checklist, width: usize, height: usize, title: &str) -> Vec<String> {
    let inner = width.saturating_sub(4);
    let approve = list.event == ReviewEvent::Approve;
    let what = if approve {
        "the summary only (no line comments)".to_owned()
    } else {
        format!("{} line comment(s) and the summary", list.held.kept())
    };
    let mut out = vec![
        box_top(title, width),
        box_row(&bold(&clean(
            &format!("{} {}#{}", list.event.word(), list.held.slug, list.held.pr),
            inner,
        ))),
        box_row(&clean(&format!("sends {what}"), inner)),
        box_row(&dim(&clean(summary_or_none(&list.held), inner))),
    ];

    while out.len() < height.saturating_sub(2) {
        out.push(box_row(&clean("", inner)));
    }

    out.push(box_row(&bold(&clean("y send   esc cancel", inner))));
    out.push(box_bottom(width, "confirm", Color::Yellow));

    out
}

/// One finding of the list step as a row.
fn finding_row(found: &HeldFinding, selected: bool, inner: usize) -> String {
    let (label, color) = tier(found.severity);
    let mark = if found.keep { "x" } else { " " };
    let rest = format!(" {}:{} {}", found.file, found.line, found.summary);
    let row = if selected {
        inverse(&clean(
            &format!(
                "[{mark}] {label} {}:{} {}",
                found.file, found.line, found.summary
            ),
            inner,
        ))
    } else {
        format!(
            "{}{}{}",
            clean(&format!("[{mark}] "), 4),
            colorize(label, color),
            clean(&rest, inner.saturating_sub(4).saturating_sub(label.len()))
        )
    };

    box_row(&if found.keep || selected {
        row
    } else {
        dim(&row)
    })
}

/// The overlay as `height` rows of `width` columns.
#[must_use]
pub fn render_checklist(list: &Checklist, width: usize, height: usize) -> Vec<String> {
    let inner = width.saturating_sub(4);
    let total = list.held.findings.len();
    let title = format!(
        "{}#{} · {}/{} will be sent",
        list.held.slug,
        list.held.pr,
        list.held.kept(),
        total
    );

    if list.stage == ChecklistStage::Confirm {
        return render_confirm(list, width, height, &title);
    }

    let room = height.saturating_sub(6).max(1);
    let start = if total <= room {
        0
    } else {
        total
            .saturating_sub(room)
            .min(list.selected.saturating_sub(room / 2))
    };
    let mut out = vec![
        box_top(&title, width),
        box_row(&dim(&clean(summary_or_none(&list.held), inner))),
    ];

    for at in 0..room {
        let shown = start.saturating_add(at);

        out.push(match list.held.findings.get(shown) {
            Some(found) => finding_row(found, shown == list.selected, inner),
            None if total == 0 && at == 0 => box_row(&dim(&clean(
                "no findings. The panel found nothing to hold",
                inner,
            ))),
            None => box_row(&clean("", inner)),
        });
    }

    let label = if total > room {
        format!(
            "{}-{} of {}",
            start.saturating_add(1),
            total.min(start.saturating_add(room)),
            total
        )
    } else {
        "held".to_owned()
    };

    out.push(box_row(&dim(&clean(
        &format!("event: {}", list.event.word()),
        inner,
    ))));
    out.push(box_row(&bold(&clean(
        "␣ toggle   a all   c event   ⏎ review   esc close",
        inner,
    ))));
    out.push(box_bottom(width, &label, Color::Cyan));

    while out.len() < height {
        out.insert(out.len().saturating_sub(1), box_row(&clean("", inner)));
    }

    out
}
