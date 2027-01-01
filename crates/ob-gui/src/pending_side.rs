//! What waits on the user takes the diff's place while it waits. The sides themselves never change, so the diff is back
//! as it was once nothing waits.

use std::collections::BTreeSet;

use gpui::{AnyElement, Context, Window};
use ob_gui_views::RequestScope;

use super::{
    Overlay, Shell, content_host, output_side, proposals_side, requests_side, split_view,
    view_mode_host,
};
use crate::diff_column::{Placement, Width};
use crate::sides::{Content, Side};

/// In the order they take the diff's place.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Kind {
    Requests,
    Proposals,
}

impl Kind {
    const ALL: [Self; 2] = [Self::Requests, Self::Proposals];

    const fn content(self) -> Content {
        match self {
            Self::Requests => Content::Requests,
            Self::Proposals => Content::Proposals,
        }
    }

    fn focused(self, shell: &Shell) -> bool {
        match self {
            Self::Requests => requests_side::focused(shell),
            Self::Proposals => proposals_side::focused(shell),
        }
    }

    fn wants_escape(self, shell: &Shell) -> bool {
        match self {
            Self::Requests => requests_side::wants_escape(shell),
            Self::Proposals => proposals_side::wants_escape(shell),
        }
    }

    const fn release(self, shell: &mut Shell) {
        match self {
            Self::Requests => requests_side::release(shell),
            Self::Proposals => proposals_side::release(shell),
        }
    }

    fn raised(self, shell: &mut Shell) {
        match self {
            Self::Requests => requests_side::raised(shell),
            Self::Proposals => proposals_side::raised(shell),
        }
    }
}

type Items = BTreeSet<(Kind, String)>;

#[derive(Debug)]
struct Shown {
    ws: String,
    kind: Kind,
}

#[derive(Debug, Default)]
pub(super) struct PendingSide {
    shown: Option<Shown>,
    /// What the user put away while it waited.
    dismissed: Items,
    /// What waited while the diff was not on screen.
    met: Items,
    /// The workspace and width of the last render.
    at: Option<(String, Width)>,
}

/// Whether the diff is there to be replaced.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Place {
    /// Something that closes again is over it.
    Busy,
    /// Its side shows something else.
    Taken,
    Open,
}

/// What the user is doing in the pane shown.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Hold {
    Idle,
    Focused,
    /// A note, or a decision to confirm.
    Writing,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Step {
    Keep,
    Show(Kind),
    GiveBack,
}

/// `fresh` is what waits and neither was put away nor met the diff off screen.
fn next(held: Option<(Kind, Hold)>, fresh: &Items) -> Step {
    let first = fresh.first().map(|(kind, _)| *kind);
    match (held, first) {
        (Some((_, Hold::Writing)), _) | (None, None) => Step::Keep,
        (Some(_), None) => Step::GiveBack,
        (Some((kind, Hold::Focused)), Some(_)) if fresh.iter().any(|(of, _)| *of == kind) => {
            Step::Keep
        }
        (Some((kind, _)), Some(first)) if kind == first => Step::Keep,
        (_, Some(first)) => Step::Show(first),
    }
}

fn place(shell: &Shell, ws: &str) -> Place {
    let busy = shell.layers.overlay != Overlay::None
        || shell.diff.over.peek.state.open(ws).is_some()
        || shell.full_diff().is_some()
        || shell.diff.over.back.contains_key(ws)
        || view_mode_host::on(shell, ws).is_some();
    let drawn = match shell.diff.column.width() {
        Width::Wide => split_view::draws(shell, ws, Content::Diff),
        Width::Narrow => shell.placement(ws) == Placement::Full,
    };
    match (busy, drawn) {
        (true, _) => Place::Busy,
        (false, false) => Place::Taken,
        (false, true) => Place::Open,
    }
}

fn waiting(shell: &Shell, scope: &RequestScope) -> Items {
    let requests = shell.requests.pending(scope).into_iter();
    let proposals = shell.proposals.pending(scope).into_iter();

    requests
        .map(|id| (Kind::Requests, id))
        .chain(proposals.map(|id| (Kind::Proposals, id)))
        .collect()
}

fn waiting_in(shell: &Shell, ws: &str) -> Items {
    waiting(shell, &RequestScope::Workspace(ws.to_owned()))
}

/// What is drawn in the place of the diff of `ws`.
pub(super) fn covering(shell: &Shell, ws: &str) -> Option<Content> {
    let shown = shell
        .pending
        .shown
        .as_ref()
        .filter(|shown| shown.ws == ws)?;

    (place(shell, ws) == Place::Open).then(|| shown.kind.content())
}

/// Whether `content` is drawn in the diff's place now.
pub(super) fn covers(shell: &Shell, content: Content) -> bool {
    let ws = shell.controller.workspaces().focused();

    ws.is_some_and(|ws| covering(shell, ws) == Some(content))
}

/// What `side` draws: its own content, or what covers the diff there.
pub(super) fn content_of(shell: &Shell, ws: &str, side: Side) -> Content {
    let own = shell.diff.column.sides.of(side);

    covering(shell, ws)
        .filter(|_| own == Content::Diff)
        .unwrap_or(own)
}

/// Whether the diff keeps the keyboard from the panes. A pane covering the diff of a one-pane window can take it.
pub(super) fn diff_has_keys(shell: &Shell, ws: &str) -> bool {
    let width = shell.diff.column.width();

    shell.diff.column.has_keyboard(ws, width)
        && (width == Width::Wide || covering(shell, ws).is_none())
        && !output_side::covering(shell, ws)
}

fn hold(shell: &Shell, ws: &str, kind: Kind) -> Hold {
    let elsewhere = content_host::picked_side(shell, ws, kind.content()).is_some();
    match () {
        () if elsewhere || !kind.focused(shell) => Hold::Idle,
        () if kind.wants_escape(shell) => Hold::Writing,
        () => Hold::Focused,
    }
}

/// The diff is drawn again, with the keyboard if the pane over it had it.
fn give_back(shell: &mut Shell, ws: &str) {
    if let Some(kind) = shell.pending.shown.as_ref().map(|shown| shown.kind)
        && hold(shell, ws, kind) != Hold::Idle
    {
        kind.release(shell);
        shell.diff.column.focus(ws);
    }
    shell.pending.shown = None;
}

/// The user asked for the diff: what waits now does not take its place again. False when nothing covered it.
pub(super) fn dismiss(shell: &mut Shell) -> bool {
    let ws = shell.controller.workspaces().focused().map(str::to_owned);
    let Some(ws) = ws else {
        return false;
    };
    let put_away = waiting_in(shell, &ws);
    shell.pending.dismissed.extend(put_away);
    let shown = shell.pending.shown.as_ref();
    let covered = shown.is_some_and(|shown| shown.ws == ws);
    if covered {
        give_back(shell, &ws);
    }

    covered
}

/// The diff chord or button over a covered diff shows it with the keyboard. False when nothing covers it.
pub(super) fn uncover(shell: &mut Shell, window: &mut Window, cx: &mut Context<'_, Shell>) -> bool {
    let ws = shell.controller.workspaces().focused().map(str::to_owned);
    let Some(ws) = ws.filter(|ws| covering(shell, ws).is_some()) else {
        return false;
    };
    dismiss(shell);
    shell.focus_top(false);
    shell.focus_turns(false);
    shell.diff.column.focus(&ws);
    window.focus(&shell.window.focus, cx);
    cx.notify();

    true
}

/// Once a render, before the panes settle what they list. Never moves the keyboard to a pane.
pub(super) fn sync(shell: &mut Shell) {
    let Some(ws) = shell.controller.workspaces().focused().map(str::to_owned) else {
        shell.pending.shown = None;
        shell.pending.at = None;
        return;
    };
    let now = (ws.clone(), shell.diff.column.width());
    let moved = shell.pending.at.as_ref() != Some(&now);
    let every = waiting(shell, &RequestScope::Every);
    let here = waiting_in(shell, &ws);
    let opened: Items = Kind::ALL
        .into_iter()
        .filter(|kind| content_host::picked_side(shell, &ws, kind.content()).is_some())
        .flat_map(|kind| here.iter().filter(move |(of, _)| *of == kind).cloned())
        .collect();

    let state = &mut shell.pending;
    state.at = Some(now);
    state.dismissed = &(&state.dismissed & &every) | &opened;
    state.met = if moved {
        Items::new()
    } else {
        &state.met & &every
    };
    if state.shown.as_ref().is_some_and(|shown| shown.ws != ws) {
        state.shown = None;
    }

    match place(shell, &ws) {
        Place::Busy => {}
        Place::Taken => {
            let left = shell.pending.shown.take().is_some() && !moved;
            if left {
                // the user gave the side to something else
                shell.pending.dismissed.extend(here);
            } else {
                shell.pending.met.extend(here);
            }
        }
        Place::Open => settle(shell, &ws, &here),
    }
}

fn settle(shell: &mut Shell, ws: &str, here: &Items) {
    if shell.diff.diffs.writing(ws) {
        give_back(shell, ws);
        return;
    }
    let not_fresh = &shell.pending.dismissed | &shell.pending.met;
    let kind = shell.pending.shown.as_ref().map(|shown| shown.kind);
    let held = kind.map(|kind| (kind, hold(shell, ws, kind)));
    let step = if held.is_some() && here.is_empty() {
        Step::GiveBack
    } else {
        next(held, &here.difference(&not_fresh).cloned().collect())
    };
    match step {
        Step::Keep => {}
        Step::GiveBack => give_back(shell, ws),
        Step::Show(kind) => {
            give_back(shell, ws);
            // a pane that comes up unasked holds no keyboard it was once given
            kind.release(shell);
            kind.raised(shell);
            shell.pending.shown = Some(Shown {
                ws: ws.to_owned(),
                kind,
            });
        }
    }
}

/// The pane over the diff of a one-pane window.
pub(super) fn area(shell: &Shell, ws: &str, cx: &Context<'_, Shell>) -> Option<AnyElement> {
    covering(shell, ws)?;
    let kind = shell.pending.shown.as_ref()?.kind;

    Some(match kind {
        Kind::Requests => requests_side::area(shell, cx),
        Kind::Proposals => proposals_side::area(shell, cx),
    })
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;

    use super::*;

    #[test]
    fn what_waits_takes_the_diffs_place_requests_first_and_leaves_a_pane_in_use() {
        use Kind::{Proposals, Requests};

        type Case<'a> = (&'a str, Option<(Kind, Hold)>, &'a [Kind], Step);

        let cases: [Case<'_>; 10] = [
            ("nothing waits", None, &[], Step::Keep),
            ("a proposal", None, &[Proposals], Step::Show(Proposals)),
            ("both", None, &[Proposals, Requests], Step::Show(Requests)),
            (
                "still waiting",
                Some((Requests, Hold::Idle)),
                &[Requests],
                Step::Keep,
            ),
            (
                "all decided",
                Some((Requests, Hold::Focused)),
                &[],
                Step::GiveBack,
            ),
            (
                "a request beside an idle proposal",
                Some((Proposals, Hold::Idle)),
                &[Requests, Proposals],
                Step::Show(Requests),
            ),
            (
                "a request while the user reads a proposal",
                Some((Proposals, Hold::Focused)),
                &[Requests, Proposals],
                Step::Keep,
            ),
            (
                "the proposals read are decided",
                Some((Proposals, Hold::Focused)),
                &[Requests],
                Step::Show(Requests),
            ),
            (
                "only a proposal is left",
                Some((Requests, Hold::Focused)),
                &[Proposals],
                Step::Show(Proposals),
            ),
            (
                "a note being typed",
                Some((Proposals, Hold::Writing)),
                &[],
                Step::Keep,
            ),
        ];

        for (name, held, fresh, expected) in cases {
            let fresh = fresh.iter().map(|&kind| (kind, "1".to_owned())).collect();

            assert_eq!(next(held, &fresh), expected, "{name}");
        }
    }
}
