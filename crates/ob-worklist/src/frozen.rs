//! The frozen view of the Tickets tab (`src/frozen.ts` and the key handling of `src/frozen-run.ts`): every iceboxed workspace,
//! ticketed or not, with `z` to thaw the selected one.

use std::cmp::Ordering;
use std::str::FromStr as _;

use ob_proto::state::{Blocked, IceboxReason, Iceboxed, State};
use ob_termtext::{Color, bold, box_bottom, box_row, box_top, cell, colorize, dim, fit, inverse};

use crate::table::locale_cmp;

/// One iceboxed workspace.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FrozenRow {
    pub ws: String,
    /// When it was iceboxed (ISO).
    pub since: String,
    /// `repo:branch` per claim, with its PR number when it has one.
    pub claims: Vec<String>,
    /// Whether `icebox --drop-worktree` gave back its worktrees.
    pub dropped: bool,
    /// Why it is frozen: `frozen`, `paused`, or what it waits on.
    pub why: String,
}

/// `a.localeCompare(b, undefined, { numeric: true })`: runs of digits compare as numbers.
fn natural_cmp(first: &str, second: &str) -> Ordering {
    let mut left = first.chars().peekable();
    let mut right = second.chars().peekable();

    loop {
        match (left.peek().copied(), right.peek().copied()) {
            (None, None) => return Ordering::Equal,
            (None, Some(_)) => return Ordering::Less,
            (Some(_), None) => return Ordering::Greater,
            (Some(one), Some(two)) if one.is_ascii_digit() && two.is_ascii_digit() => {
                let one_run = digits(&mut left);
                let two_run = digits(&mut right);
                let order = one_run
                    .len()
                    .cmp(&two_run.len())
                    .then_with(|| one_run.cmp(&two_run));

                if order != Ordering::Equal {
                    return order;
                }
            }
            (Some(one), Some(two)) => {
                let order = locale_cmp(&one.to_string(), &two.to_string());

                if order != Ordering::Equal {
                    return order;
                }
                left.next();
                right.next();
            }
        }
    }
}

fn digits(letters: &mut std::iter::Peekable<std::str::Chars<'_>>) -> String {
    let mut run = String::new();

    while let Some(letter) = letters.next_if(char::is_ascii_digit) {
        run.push(letter);
    }

    run.trim_start_matches('0').to_owned()
}

fn describe_pr(slug: &str, number: u64) -> String {
    format!("{slug}#{number}")
}

/// What a blocked workspace waits on, or that its blocker went without merging; `None` for a record that names neither.
fn blocked_label(blocked: &Blocked) -> Option<String> {
    if let Some(pr) = &blocked.on_pr {
        let named = describe_pr(&pr.slug, pr.pr);

        return Some(if blocked.gone.is_some() {
            format!("blocker {named} closed, not merged")
        } else {
            format!("blocked on {named}")
        });
    }
    let on = blocked.on.as_ref()?;

    if blocked.gone.is_some() {
        return Some(format!("blocker {} removed, not merged", on.ws));
    }
    let detail = on.branch.as_ref().map_or_else(String::new, |branch| {
        let repo = on
            .repo
            .as_ref()
            .map_or_else(String::new, |name| format!("{name}:"));
        let pr = on
            .pr
            .map_or_else(String::new, |number| format!(" #{number}"));

        format!(" ({repo}{branch}{pr})")
    });

    Some(format!("blocked on {}{detail}", on.ws))
}

fn icebox_label(iceboxed: &Iceboxed) -> Option<String> {
    match (iceboxed.reason(), &iceboxed.blocked) {
        (IceboxReason::Blocked, Some(blocked)) => blocked_label(blocked),
        (reason, _) => Some(reason.as_str().to_owned()),
    }
}

/// The iceboxed workspaces of `state`, oldest first; a record that cannot be read shows as `unreadable record`.
#[must_use]
pub fn frozen_rows(state: &State) -> Vec<FrozenRow> {
    let mut rows: Vec<FrozenRow> = state
        .workspaces
        .iter()
        .filter_map(|(ws, workspace)| {
            let iceboxed = workspace.iceboxed.as_ref()?;

            Some(icebox_label(iceboxed).map_or_else(
                || FrozenRow {
                    ws: ws.clone(),
                    since: String::new(),
                    claims: vec!["unreadable record".to_owned()],
                    dropped: false,
                    why: "frozen".to_owned(),
                },
                |why| {
                    FrozenRow {
                        ws: ws.clone(),
                        since: iceboxed.since.clone(),
                        claims: workspace
                            .repos
                            .iter()
                            .map(|(repo, claim)| {
                                let pr = claim
                                    .pr
                                    .map_or_else(String::new, |number| format!(" #{number}"));

                                format!("{repo}:{}{pr}", claim.branch.as_deref().unwrap_or("?"))
                            })
                            .collect(),
                        dropped: iceboxed
                            .dropped
                            .as_ref()
                            .is_some_and(|gone| !gone.is_empty()),
                        why,
                    }
                },
            ))
        })
        .collect();

    rows.sort_by(|first, second| {
        locale_cmp(&first.since, &second.since).then_with(|| natural_cmp(&first.ws, &second.ws))
    });

    rows
}

/// How long ago `iso` was at `now_ms`: `5m`, `3h`, `2d`; "" when it cannot be read or lies ahead.
#[must_use]
pub fn age(iso: &str, now_ms: i64) -> String {
    let Some(then) = jiff::Timestamp::from_str(iso)
        .ok()
        .map(jiff::Timestamp::as_millisecond)
    else {
        return String::new();
    };
    let ms = now_ms.saturating_sub(then);

    if ms < 0 {
        return String::new();
    }
    let minutes = ms.div_euclid(60_000);

    if minutes < 60 {
        format!("{minutes}m")
    } else if minutes < 60 * 24 {
        format!("{}h", minutes.div_euclid(60))
    } else {
        format!("{}d", minutes.div_euclid(60 * 24))
    }
}

const EMPTY: &str = "nothing frozen; press z in a workspace's sidebar to freeze it";
const LEGEND: &str = "j/k move   g/G ends   z thaw   v tickets   r refresh   q quit";

/// Rows the frame takes beyond the list: top border, header, footer, bottom border.
pub const FROZEN_CHROME: usize = 4;

const WS_COLUMNS: usize = 28;
const AGE_COLUMNS: usize = 4;

/// What `render_frozen` draws beside the rows.
#[derive(Debug, Clone, Copy)]
pub struct FrozenView<'a> {
    pub selected: usize,
    pub offset: usize,
    pub height: usize,
    pub width: usize,
    pub message: &'a str,
    pub now_ms: i64,
}

/// The frozen view as screen rows.
#[must_use]
pub fn render_frozen(rows: &[FrozenRow], view: FrozenView<'_>) -> Vec<String> {
    let inner = view.width.saturating_sub(4);
    let body = view.height.saturating_sub(FROZEN_CHROME).max(1);
    let head = format!(
        "{} {} claims",
        cell("workspace", WS_COLUMNS),
        cell("age", AGE_COLUMNS)
    );
    let shown: Vec<&FrozenRow> = rows.iter().skip(view.offset).take(body).collect();
    let mut out = vec![
        box_top("Frozen", view.width),
        box_row(&dim(&fit(&head, inner))),
    ];

    for (at, row) in shown.iter().enumerate() {
        let dropped = if row.dropped { "  · dropped" } else { "" };
        let text = fit(
            &format!(
                "{} {} {}{dropped}  · {}",
                cell(
                    &row.ws.chars().take(WS_COLUMNS).collect::<String>(),
                    WS_COLUMNS
                ),
                cell(&age(&row.since, view.now_ms), AGE_COLUMNS),
                row.claims.join("  "),
                row.why
            ),
            inner,
        );

        out.push(box_row(
            &if view.offset.saturating_add(at) == view.selected {
                inverse(&text)
            } else {
                text
            },
        ));
    }

    for at in shown.len()..body {
        out.push(box_row(&if rows.is_empty() && at == 0 {
            dim(&fit(EMPTY, inner))
        } else {
            fit("", inner)
        }));
    }
    let footer = if view.message.starts_with("error: ") {
        colorize(&fit(view.message, inner), Color::Red)
    } else if view.message.is_empty() {
        dim(&fit(LEGEND, inner))
    } else {
        bold(&fit(view.message, inner))
    };
    out.push(box_row(&footer));
    out.push(box_bottom(
        view.width,
        &format!("{} frozen", rows.len()),
        Color::Blue,
    ));

    out
}
