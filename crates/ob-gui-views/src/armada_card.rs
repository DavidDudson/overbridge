//! What an armada's graph card says of an item, joined from the views the server serves. A value no view has gets no
//! row.

use std::collections::BTreeMap;

use ob_gui_api::Token;
use ob_proto::gui::{ArmadaItem, PrRow, Prs, Sidebar, SidebarRow, WorkRow, Worklist};
use ob_worklist::row_repos;

use crate::key::plain;
use crate::lines::Span;
use crate::prs::stage_of;
use crate::work_graph::priority_span;

pub(crate) type Facts = Vec<(&'static str, Span)>;

/// The other views, indexed once for every card of a graph.
pub(crate) struct Sources<'model> {
    rows: BTreeMap<&'model str, &'model SidebarRow>,
    pulls: BTreeMap<&'model str, &'model PrRow>,
    work: BTreeMap<(&'model str, &'model str), &'model WorkRow>,
}

impl<'model> Sources<'model> {
    pub(crate) fn new(
        sidebar: Option<&'model Sidebar>,
        prs: Option<&'model Prs>,
        list: Option<&'model Worklist>,
    ) -> Self {
        Self {
            rows: sidebar
                .into_iter()
                .flat_map(|view| &view.workspaces)
                .map(|row| (row.ws.as_str(), row))
                .collect(),
            pulls: prs
                .into_iter()
                .flat_map(|view| &view.rows)
                .map(|pr| (pr.url.as_str(), pr))
                .collect(),
            work: list
                .into_iter()
                .flat_map(|view| &view.rows)
                .flat_map(|work| {
                    row_repos(work)
                        .into_iter()
                        .map(move |repo| ((repo, work.id.as_str()), work))
                })
                .collect(),
        }
    }

    /// The effective priority, `ahead.place`; without a class place, the tracker's own.
    pub(crate) fn priority(&self, item: &ArmadaItem, ahead: u32) -> Option<Span> {
        let work = self.work.get(&(item.repo.as_str(), item.id.as_str()))?;
        let own = priority_span(work);
        let Some(place) = work.place else {
            return own;
        };
        let token = own.map_or(Token::Ink, |span| span.token);

        Some(Span::new(format!("{ahead}.{place}"), token))
    }

    /// `workspace` is the item's while it still needs one.
    pub(crate) fn facts(
        &self,
        item: &ArmadaItem,
        workspace: Option<&str>,
        undrawn: &[String],
    ) -> Facts {
        let card = workspace
            .and_then(|ws| self.rows.get(ws))
            .and_then(|row| row.state.as_ref());
        let agent = card.map(|card| {
            let line = &card.headline;

            Span::new(plain(&line.text), class_token(&line.class))
        });
        let steps = card
            .and_then(|card| card.progress.as_ref()?.steps.as_ref())
            .map(|steps| Span::new(plain(&steps.headline), Token::Ink));
        let pull = item.pr_url.as_deref().and_then(|url| self.pulls.get(url));
        let undrawn = (!undrawn.is_empty()).then(|| Span::new(undrawn.join(", "), Token::Ink));

        [
            ("Repo", Some(Span::new(plain(&item.repo), Token::Ink))),
            (
                "Workspace",
                workspace.map(|ws| {
                    let title = self.rows.get(ws).and_then(|row| row.title.as_deref());
                    let said =
                        title.map_or_else(|| ws.to_owned(), |title| format!("{title} ({ws})"));

                    Span::new(plain(&said), Token::Ink)
                }),
            ),
            ("Agent", agent),
            ("Steps", steps),
            (
                "PR",
                item.pr.map(|pr| Span::new(format!("#{pr}"), Token::Ink)),
            ),
            ("CI", pull.and_then(|pr| ci(pr))),
            ("Review", pull.and_then(|pr| review(pr))),
            (
                "Merge",
                pull.map(|pr| Span::new(stage_of(pr).title(), Token::Ink)),
            ),
            ("Also after", undrawn),
        ]
        .into_iter()
        .filter_map(|(label, value)| Some((label, value?)))
        .collect()
    }
}

/// The colour of a state headline's class.
fn class_token(class: &str) -> Token {
    match class {
        "pending" => Token::StatusAttention,
        "failure" => Token::StatusFailed,
        "running" => Token::StatusRunning,
        _ => Token::Ink,
    }
}

fn ci(pr: &PrRow) -> Option<Span> {
    let (word, token) = match pr.ci.as_deref()? {
        "failure" => ("Failing", Token::StatusFailed),
        "pending" => ("Running", Token::StatusRunning),
        "success" => ("Passing", Token::StatusDone),
        _ => return None,
    };

    Some(Span::new(word, token))
}

fn review(pr: &PrRow) -> Option<Span> {
    let (word, token) = match pr.decision.as_deref()? {
        "APPROVED" => ("Approved", Token::StatusDone),
        "CHANGES_REQUESTED" => ("Changes requested", Token::StatusAttention),
        "REVIEW_REQUIRED" => ("Required", Token::Ink),
        _ => return None,
    };

    Some(Span::new(word, token))
}
