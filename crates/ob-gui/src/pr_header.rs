use ob_gui_api::{Header, HeaderPr, PrState, Token};

use crate::{pr_log, pr_merge};

pub(crate) const ROW: u16 = ob_gui_api::metrics::size::PANE_HEADER;
pub(crate) const CARD_ROW: u16 = 24;

const NO_PR: &str = "no pull request";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum HeaderAction {
    Details,
    CopyLink,
    Open,
    Merge,
    FailedLog,
    Apps,
}

impl HeaderAction {
    pub(crate) const ALL: [Self; 6] = [
        Self::Details,
        Self::CopyLink,
        Self::Open,
        Self::Merge,
        Self::FailedLog,
        Self::Apps,
    ];

    pub(crate) const fn id(self) -> &'static str {
        match self {
            Self::Details => "header:details",
            Self::CopyLink => "header:copy-link",
            Self::Open => "header:open",
            Self::Merge => "header:merge",
            Self::FailedLog => "header:failed-log",
            Self::Apps => "header:apps",
        }
    }

    pub(crate) const fn title(self) -> &'static str {
        match self {
            Self::Details => "Pull request details",
            Self::CopyLink => "Copy pull request link",
            Self::Open => "Open pull request in the browser",
            Self::Merge => "Merge pull request",
            Self::FailedLog => "Show the failed check's log",
            Self::Apps => "Apps",
        }
    }

    pub(crate) const fn leader_key(self) -> Option<&'static str> {
        match self {
            Self::Details => Some("i"),
            Self::CopyLink => Some("y"),
            Self::Open => None,
            Self::Merge => Some("m"),
            Self::FailedLog => Some("l"),
            Self::Apps => Some("a"),
        }
    }

    pub(crate) fn of_leader_key(name: &str) -> Option<Self> {
        Self::ALL
            .into_iter()
            .find(|action| action.leader_key() == Some(name))
    }

    pub(crate) fn blocked(
        self,
        header: &Header,
        refusal: Option<&'static str>,
    ) -> Option<&'static str> {
        let lead = lead(header);
        let has = match self {
            Self::Apps => return None,
            Self::Merge => return refusal.or_else(|| pr_merge::target(header).err()),
            Self::Details => lead.is_some(),
            Self::CopyLink | Self::Open => lead.is_some_and(|pr| !pr.url.is_empty()),
            Self::FailedLog => {
                return match (lead, pr_log::target(header)) {
                    (None, _) => Some(NO_PR),
                    (_, None) => Some(pr_log::NOTHING_FAILED),
                    _ => None,
                };
            }
        };

        (!has).then_some(NO_PR)
    }
}

pub(crate) fn lead(header: &Header) -> Option<&HeaderPr> {
    let mut all = header.repos.iter().flat_map(|repo| repo.prs.iter());
    let first = all.clone().next();

    all.find(|pr| !matches!(pr.state, PrState::Merged | PrState::Closed))
        .or(first)
}

pub(crate) const fn state_word(pr: &HeaderPr) -> (&'static str, Token) {
    match pr.state {
        PrState::Merged => ("Merged", Token::StageMerged),
        PrState::Closed => ("Closed", Token::InkMuted),
        _ if pr.draft => ("Draft", Token::InkMuted),
        PrState::Mergeable => ("Mergeable", Token::StatusDone),
        PrState::Failing => ("Failing", Token::StatusFailed),
        PrState::Conflict => ("Conflict", Token::StatusFailed),
        PrState::Pending => ("Pending", Token::StatusAttention),
        PrState::Blocked => ("Blocked", Token::StatusAttention),
        PrState::Unknown => ("Open", Token::InkMuted),
    }
}

pub(crate) fn checks_text(pr: &HeaderPr) -> Option<(String, Token)> {
    let checks = pr.checks.as_ref()?;

    Some(match checks.failing.as_slice() {
        [] if checks.pending > 0 => (
            format!("{} passed, {} running", checks.passed, checks.pending),
            Token::StatusRunning,
        ),
        [] => (format!("{} passed", checks.passed), Token::StatusDone),
        failing => (
            format!("failing: {}", failing.join(", ")),
            Token::StatusFailed,
        ),
    })
}

pub(crate) fn reviewers_text(pr: &HeaderPr) -> Option<String> {
    let listed: Vec<_> = pr
        .reviewers
        .iter()
        .map(|reviewer| format!("{}: {}", reviewer.name, reviewer.state))
        .collect();

    (!listed.is_empty()).then(|| listed.join(" · "))
}

pub(crate) fn title(header: &Header) -> Option<&str> {
    header
        .title
        .as_deref()
        .or_else(|| lead(header).map(|pr| pr.title.as_str()))
        .filter(|title| !title.is_empty())
}

pub(crate) fn card_line(header: &Header) -> Option<String> {
    let card = header.card.as_ref()?;
    let parts: Vec<&str> = std::iter::once(card.headline.as_str())
        .chain(card.chips.iter().map(String::as_str))
        .chain(card.progress.as_deref())
        .chain(card.pending.iter().map(String::as_str))
        .filter(|part| !part.is_empty())
        .collect();

    (!parts.is_empty()).then(|| parts.join(" · "))
}

pub(crate) fn shown(header: &Header) -> bool {
    header.item.is_some() || title(header).is_some() || card_line(header).is_some()
}

pub(crate) fn drawn(header: &Header, apps: bool) -> bool {
    apps || shown(header)
}

pub(crate) fn height(header: &Header, apps: bool) -> u16 {
    if !drawn(header, apps) {
        0
    } else if card_line(header).is_some() {
        ROW.saturating_add(CARD_ROW)
    } else {
        ROW
    }
}

#[cfg(test)]
mod tests {
    use ob_gui_views::header;
    use pretty_assertions::assert_eq;

    use super::*;

    fn read(text: &str) -> Header {
        header(&serde_json::from_str(text).expect("fixture parses"))
    }

    const BARE: &str = include_str!("../../../proto/fixtures/gui/gui-top.bare.json");
    const DRAFT: &str = include_str!("../../../proto/fixtures/gui/gui-top.draft.json");
    const FAILING: &str = include_str!("../../../proto/fixtures/gui/gui-top.failing.json");
    const STACKED: &str = include_str!("../../../proto/fixtures/gui/gui-top.stacked.json");

    #[test]
    fn the_lead_pr_says_its_state_and_checks() {
        let cases = [
            (DRAFT, "Draft", None),
            (FAILING, "Failing", Some("failing: lint")),
        ];
        for (text, state, checks) in cases {
            let header = read(text);
            let pr = lead(&header).expect("a PR");

            assert_eq!(state_word(pr).0, state);
            assert_eq!(
                checks_text(pr).map(|(text, _)| text),
                checks.map(str::to_owned)
            );
        }
    }

    #[test]
    fn a_stack_leads_with_its_lowest_open_pr() {
        let mut header = read(STACKED);
        assert_eq!(lead(&header).map(|pr| pr.number), Some(7));

        header.repos[0].prs[0].state = PrState::Merged;

        assert_eq!(lead(&header).map(|pr| pr.number), Some(8));
    }

    #[test]
    fn without_a_pr_every_action_on_one_says_why() {
        let header = read(BARE);

        for action in HeaderAction::ALL {
            let want = (action != HeaderAction::Apps).then_some("no pull request");

            assert_eq!(action.blocked(&header, None), want);
        }
    }

    #[test]
    fn a_refused_merge_says_why_before_the_pr_does() {
        assert_eq!(
            HeaderAction::Merge.blocked(&read(STACKED), Some("server disconnected")),
            Some("server disconnected")
        );
    }

    #[test]
    fn a_leader_key_names_its_action() {
        assert_eq!(
            HeaderAction::of_leader_key("i"),
            Some(HeaderAction::Details)
        );
        assert_eq!(
            HeaderAction::of_leader_key("y"),
            Some(HeaderAction::CopyLink)
        );
        assert_eq!(HeaderAction::of_leader_key("1"), None);
    }
}
