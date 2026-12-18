//! The sidebar the window shows: ob-proto's `gui` models turned into the cards of `ob-gui-api`.

use std::fmt;
use std::path::Path;

use ob_gui_api::{Activity, Card, Ci, Claim, Command, Target};
use ob_proto::gui::{Prs, RepoClaim, Sidebar, SidebarRow, Top};
use serde::de::DeserializeOwned;

#[derive(Debug)]
pub(crate) enum LoadError {
    Read(std::io::Error),
    Json(serde_json::Error),
}

impl fmt::Display for LoadError {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Read(error) => write!(out, "cannot read it: {error}"),
            Self::Json(error) => write!(out, "it is not a sidebar: {error}"),
        }
    }
}

/// A `GET /gui/sidebar` or `GET /gui/top/<ws>` body saved to a file, until the window reads the server itself.
pub(crate) fn load<T: DeserializeOwned>(path: &Path) -> Result<T, LoadError> {
    let text = std::fs::read_to_string(path).map_err(LoadError::Read)?;
    serde_json::from_str(&text).map_err(LoadError::Json)
}

/// The cards of `sidebar` in its order; a claim's PR takes its check result from `prs` when that lists it.
pub(crate) fn cards(sidebar: &Sidebar, prs: Option<&Prs>) -> Vec<Card> {
    sidebar
        .workspaces
        .iter()
        .map(|row| card(row, prs))
        .collect()
}

/// One palette command per configured button of the top panel, titled with its text or key.
pub(crate) fn buttons(top: &Top) -> Vec<Command> {
    top.buttons
        .iter()
        .map(|button| Command {
            title: format!("Button: {}", button.text.as_deref().unwrap_or(&button.key)),
            target: Target::Button(button.key.clone()),
        })
        .collect()
}

fn card(row: &SidebarRow, prs: Option<&Prs>) -> Card {
    Card {
        ws: row.ws.clone(),
        activity: Activity::from_name(row.agent.state.as_str()),
        claims: row.repos.iter().map(|claim| claim_of(claim, prs)).collect(),
        iceboxed: row.iceboxed,
        blocked: row.blocked,
    }
}

fn claim_of(claim: &RepoClaim, prs: Option<&Prs>) -> Claim {
    let ci = claim.pr.and_then(|number| {
        prs?.rows
            .iter()
            .find(|row| row.repo == claim.repo && row.number == number)
            .and_then(|row| row.ci.as_deref())
            .and_then(Ci::from_name)
    });
    Claim {
        repo: claim.repo.clone(),
        branch: claim.branch.clone(),
        pr: claim.pr,
        ci,
    }
}

#[cfg(test)]
mod tests {
    use ob_gui_api::{Activity, Ci};
    use ob_gui_api::{Command, Target};
    use ob_proto::gui::{Prs, Sidebar, Top};
    use pretty_assertions::assert_eq;

    use super::{buttons, cards};

    const SIDEBAR: &str = include_str!("../../../proto/fixtures/gui/gui-sidebar.full.json");
    const TOP: &str = include_str!("../../../proto/fixtures/gui/gui-top.full.json");
    const PRS: &str = include_str!("../../../proto/fixtures/gui/gui-prs.full.json");

    #[test]
    fn the_fixture_sidebar_becomes_cards() -> Result<(), serde_json::Error> {
        let sidebar: Sidebar = serde_json::from_str(SIDEBAR)?;
        let list = cards(&sidebar, None);
        let shape: Vec<_> = list
            .iter()
            .map(|card| {
                (
                    card.ws.as_str(),
                    card.activity,
                    card.claims.len(),
                    card.iceboxed,
                    card.blocked,
                )
            })
            .collect();
        assert_eq!(
            shape,
            [
                ("ws1", Activity::Busy, 2, false, false),
                ("ws2", Activity::Waiting, 0, true, true)
            ]
        );
        let first = list.first().and_then(|card| card.claims.first());
        assert_eq!(first.map(|claim| claim.pr), Some(Some(7)));
        assert_eq!(first.map(|claim| claim.ci), Some(None));
        Ok(())
    }

    #[test]
    fn a_claimed_pr_takes_its_check_result_from_the_pr_list() -> Result<(), serde_json::Error> {
        let sidebar: Sidebar = serde_json::from_str(SIDEBAR)?;
        let mut prs: Prs = serde_json::from_str(PRS)?;
        for row in prs.rows.iter_mut().filter(|row| row.number == 7) {
            row.ci = Some("failure".to_owned());
        }
        let ci: Vec<_> = cards(&sidebar, Some(&prs))
            .iter()
            .flat_map(|card| {
                card.claims
                    .iter()
                    .map(|claim| (claim.repo.clone(), claim.ci))
            })
            .collect();
        assert_eq!(
            ci,
            [
                ("app".to_owned(), Some(Ci::Failing)),
                ("lib".to_owned(), None)
            ]
        );
        Ok(())
    }

    #[test]
    fn each_top_button_becomes_a_palette_command() -> Result<(), serde_json::Error> {
        let top: Top = serde_json::from_str(TOP)?;
        assert_eq!(
            buttons(&top),
            [Command {
                title: "Button: open".to_owned(),
                target: Target::Button("app/open".to_owned()),
            }]
        );
        Ok(())
    }
}
