//! What the title bar's milestone log says and where a press on an entry goes.

use ob_proto::gui::{Milestone, MilestoneKind, Milestones};

use crate::hold;
use crate::lucide::Lucide;
use crate::needed::Spot;

#[derive(Debug, Default)]
pub(crate) struct Menu {
    pub(crate) open: bool,
    /// The press that closes the panel from outside must leave the button's own press to it.
    pub(crate) over_button: bool,
    pub(crate) entries: Vec<Milestone>,
}

impl Menu {
    /// A body that cannot be read keeps the log held. Returns whether to redraw.
    pub(crate) fn apply(&mut self, body: Option<String>) -> bool {
        let Some(view) = body.and_then(|text| serde_json::from_str::<Milestones>(&text).ok())
        else {
            return false;
        };
        let changed = self.entries != view.entries;
        self.entries = view.entries;

        changed && self.open
    }
}

/// One drawn entry.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Line {
    pub(crate) icon: Lucide,
    pub(crate) what: String,
    /// Such as `app#7 · feat: add it`.
    pub(crate) detail: String,
    pub(crate) when: String,
    pub(crate) target: Spot,
}

fn said(kind: MilestoneKind, by: Option<&str>) -> (Lucide, String) {
    match (kind, by) {
        (MilestoneKind::Opened, _) => (Lucide::GitPullRequest, "PR opened".to_owned()),
        (MilestoneKind::Merged, _) => (Lucide::GitMerge, "PR merged".to_owned()),
        (MilestoneKind::Approved, Some(by)) => (Lucide::Check, format!("{by} approved")),
        (MilestoneKind::Approved, None) => (Lucide::Check, "PR approved".to_owned()),
        (MilestoneKind::ReviewRequested, Some(by)) => {
            (Lucide::Users, format!("{by} asks for review"))
        }
        (MilestoneKind::ReviewRequested, None) => (Lucide::Users, "Review requested".to_owned()),
        (MilestoneKind::Unknown, _) => (Lucide::Milestone, "Milestone".to_owned()),
    }
}

/// The entry as drawn at `now_ms`: a press opens its workspace while that is one of `listed`, else its PR.
pub(crate) fn line(entry: &Milestone, now_ms: u64, listed: &[&str]) -> Line {
    let (icon, what) = said(entry.kind, entry.by.as_deref());
    let repo = entry.repo.rsplit('/').next().unwrap_or(&entry.repo);
    let target = entry
        .ws
        .as_deref()
        .filter(|ws| listed.contains(ws))
        .map_or_else(
            || Spot::Url(entry.url.clone()),
            |ws| Spot::Workspace(ws.to_owned()),
        );

    Line {
        icon,
        what,
        detail: format!("{repo}#{} · {}", entry.number, entry.title),
        when: hold::since(entry.at_ms, now_ms),
        target,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn approved(ws: Option<&str>) -> Milestone {
        Milestone {
            at_ms: 1_000,
            kind: MilestoneKind::Approved,
            repo: "o/app".to_owned(),
            number: 7,
            title: "feat: add it".to_owned(),
            url: "https://github.com/o/app/pull/7".to_owned(),
            ws: ws.map(str::to_owned),
            by: Some("bo".to_owned()),
        }
    }

    #[test]
    fn an_entry_says_who_what_and_when() {
        let drawn = line(&approved(Some("w1")), 7_201_000, &["w1"]);

        assert_eq!(
            (
                drawn.what.as_str(),
                drawn.detail.as_str(),
                drawn.when.as_str()
            ),
            ("bo approved", "app#7 · feat: add it", "2h ago")
        );
    }

    #[test]
    fn a_press_opens_the_workspace_or_the_pr() {
        let pr = || Spot::Url("https://github.com/o/app/pull/7".to_owned());

        for (ws, expected) in [
            (Some("w1"), Spot::Workspace("w1".to_owned())),
            (Some("gone"), pr()),
            (None, pr()),
        ] {
            assert_eq!(
                line(&approved(ws), 1_000, &["w1"]).target,
                expected,
                "{ws:?}"
            );
        }
    }
}
