//! What a stub window draws, as the `state` lines a scripted flow's `expect` step waits for. Written before each
//! `frame` line under `OB_GUI_FRAMES`, and only on a stub, so no real title or terminal text is ever printed.

use std::io::Write as _;

use gpui::App;
use ob_gui_views::ViewLine;

use super::{Overlay, Shell};
use crate::diff_column::Placement;
use crate::layout::Shows;
use crate::screens::Screen;

pub(super) fn write(shell: &mut Shell, cx: &App) {
    if shell.stub.is_none() {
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

    if matches!(shell.overlay, Overlay::Requests) {
        let sections = shell.requests.sections();
        let lines = [&sections.card, &sections.queue, &sections.decided];
        facts.extend(
            lines
                .into_iter()
                .flatten()
                .map(|line| format!("requests {}", text(line))),
        );
    }
    if !matches!(screen, Screen::Fleet | Screen::Reviews) {
        return facts;
    }
    facts.extend(
        shell
            .terminals
            .shown_text(cx)
            .into_iter()
            .map(|row| format!("term {row}")),
    );
    let wide = shell.diff_column.split.shows == Shows::Right;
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
    if let Some(ws) = focused
        && let placement = shell.placement(&ws)
        && placement != Placement::Hidden
        && let Some(pane) = shell.diffs.get(&ws)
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

fn text(line: &ViewLine) -> String {
    line.spans.iter().map(|span| span.text.as_str()).collect()
}
