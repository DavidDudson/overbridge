//! What a stub window draws, as the `state` lines a scripted flow's `expect` step waits for. Written before each
//! `frame` line under `OB_GUI_FRAMES`, and only on a stub, so no real title or terminal text is ever printed.

use std::io::Write as _;

use gpui::App;
use ob_gui_views::{REPOS_PAGE, SettingsPane, ViewLine};

use super::more_host::more_rows;
use super::{Overlay, Shell, pending_side, proposals_side, requests_side, sdk_view};
use crate::diff_column::Placement;
use crate::layout::Shows;
use crate::screens::Screen;
use crate::tabs::Tab;

pub(super) fn write(shell: &mut Shell, cx: &App) {
    if shell.reach.stub.is_none() {
        return;
    }
    let block: String = facts(shell, cx)
        .iter()
        .map(|fact| ["state ", fact, "\n"].concat())
        .collect();
    write!(std::io::stderr(), "{block}").unwrap_or_default();
}

fn facts(shell: &mut Shell, cx: &App) -> Vec<String> {
    let screen = shell.controller.screen();
    let listed = shell.controller.workspaces();
    let focused = listed.focused().map(str::to_owned);
    let head = [format!("screen {screen:?}").to_lowercase()];
    let cards = listed.cards().iter().map(|card| {
        let activity = format!("{:?}", card.activity).to_lowercase();
        format!("workspace {} {activity}", card.ws)
    });
    let mut facts: Vec<String> = head.into_iter().chain(cards).collect();
    facts.extend(focused.iter().map(|ws| format!("focus {ws}")));

    facts.extend(overlay_facts(shell));
    facts.extend(request_facts(shell));
    facts.extend(proposal_facts(shell));
    if !matches!(screen, Screen::Fleet | Screen::Reviews) {
        return facts;
    }
    facts.extend(
        shell
            .panes
            .terminals
            .shown_text(cx)
            .into_iter()
            .map(|row| format!("term {row}")),
    );
    let wide = shell.diff.column.split.shows == Shows::Right;
    if screen == Screen::Reviews
        && let Some(pane) = shell.reviews.diff.pane()
    {
        let files = pane.state().files();
        facts.extend(
            files
                .iter()
                .map(|file| format!("review-diff {}", file.path)),
        );
    }
    if shell.reviews.diff.full() {
        facts.push("review-diff-pane full".to_owned());
    }
    if screen == Screen::Reviews
        && let Some(ws) = shell.reviews.agent.shown()
    {
        facts.push(format!("review-agent {ws}"));
    }
    if let Some(ws) = focused.as_deref() {
        facts.extend(sdk_view::facts(shell, ws, cx));
        facts.extend(more_facts(shell, ws));
    }
    if let Some(ws) = focused
        && let placement = shell.placement(&ws)
        && placement != Placement::Hidden
        && pending_side::covering(shell, &ws).is_none()
        && let Some(pane) = shell.diff.diffs.get(&ws)
    {
        facts.push(if wide {
            "diff-pane wide".to_owned()
        } else {
            format!("diff-pane {placement:?}").to_lowercase()
        });
        facts.extend(
            pane.state()
                .files()
                .iter()
                .map(|file| format!("diff {}", file.path)),
        );
    }

    facts
}

/// What the More menu lists.
fn more_facts(shell: &Shell, ws: &str) -> Vec<String> {
    if shell.more.menu.open.as_ref().is_none_or(|(of, _)| of != ws) {
        return Vec::new();
    }

    more_rows(shell, ws)
        .into_iter()
        .map(|row| format!("more {}", row.label))
        .collect()
}

/// What the requests pane draws.
fn request_facts(shell: &Shell) -> Vec<String> {
    if !requests_side::drawn(shell) {
        return Vec::new();
    }
    let sections = shell.requests.sections();
    let lines = [&sections.card, &sections.queue, &sections.decided];

    lines
        .into_iter()
        .flatten()
        .map(|line| format!("requests {}", text(line)))
        .collect()
}

/// What the proposals pane says of the change.
fn proposal_facts(shell: &Shell) -> Vec<String> {
    proposals_side::drawn(shell)
        .into_iter()
        .flatten()
        .map(|line| format!("proposals {}", text(&line)))
        .collect()
}

/// What a screen over the pane draws.
fn overlay_facts(shell: &Shell) -> Vec<String> {
    match shell.overlay {
        Overlay::Tab(Tab::Settings) => settings_facts(shell.tabs.settings_shown()),
        Overlay::None | Overlay::Tab(_) | Overlay::Review | Overlay::Composer => Vec::new(),
    }
}

fn settings_facts(pane: &SettingsPane) -> Vec<String> {
    let head = [
        format!("settings-page {}", pane.page().id),
        format!("settings-scope {}", pane.scope().unwrap_or("all")),
        format!("settings-unsaved {}", pane.unsaved()),
        format!(
            "settings-save {}",
            if pane.can_save() { "on" } else { "off" }
        ),
    ];
    let rows = pane.rows().into_iter().flat_map(|row| {
        let key = row.setting.key;
        let origin = format!("{:?}", row.origin).to_lowercase();
        let value = format!("setting {key} {origin} {}", row.text());
        let error = row
            .error
            .map(|error| format!("setting-error {key} {error}"));

        let differs = row
            .differs
            .into_iter()
            .map(move |other| format!("setting-differs {key} {} {}", other.repo, other.value));

        std::iter::once(value).chain(error).chain(differs)
    });

    let repos = (pane.page().id == REPOS_PAGE)
        .then(|| pane.repo_rows())
        .into_iter()
        .flatten()
        .map(|repo| format!("repo {} {}", repo.name, repo.on_github));

    let buttons = (pane.page().id == "buttons")
        .then(|| pane.button_items())
        .into_iter()
        .flatten()
        .enumerate()
        .map(|(at, item)| {
            let on = if item.on { "on" } else { "off" };

            format!("button {} {} {on}", at.saturating_add(1), item.id)
        });

    head.into_iter()
        .chain(rows)
        .chain(repos)
        .chain(buttons)
        .collect()
}

fn text(line: &ViewLine) -> String {
    line.spans.iter().map(|span| span.text.as_str()).collect()
}
