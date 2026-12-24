//! What a workspace's top cache says of its PRs (`stacksOf`, `prsOf` and `checksOf` of `src/sidebar.ts`).

use std::collections::BTreeMap;

use serde::Deserialize;

use crate::entry::{Checks, PrRef, Stack};

/// A PR a link names.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct LinkPr {
    pub repo: String,
    pub number: u64,
    /// The layers of its stack, bottom first.
    pub stack: Vec<u64>,
    /// False for a PR the workspace only mentions.
    #[serde(default)]
    pub claimed: Option<bool>,
    pub draft: bool,
    #[serde(default)]
    pub behind: Option<bool>,
}

/// One link of a top cache: a ticket or branch with its PR and the PR's state.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct Link {
    #[serde(default)]
    pub pr: Option<LinkPr>,
    #[serde(default)]
    pub status: Option<String>,
}

/// A check in the queue.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct Ticket {
    pub ws: String,
    #[serde(default)]
    pub heavy: bool,
}

/// The checks that run and wait.
#[derive(Debug, Clone, PartialEq, Eq, Default, Deserialize)]
pub struct QueueView {
    pub running: Vec<Ticket>,
    pub waiting: Vec<Ticket>,
}

const LAND: &str = "\u{25cf}";
const REMOTE: &str = "\u{25d1}";
const PEOPLE: &str = "\u{25d5}";

fn is_claimed(pr: &LinkPr) -> bool {
    pr.claimed != Some(false)
}

/// The glyph of the group a PR has reached, read from its status alone: a draft or a run of checks is remote, a mergeable, merged,
/// conflicting or behind PR is landing, the rest waits on people.
fn group_glyph(status: Option<&str>, pr: &LinkPr) -> &'static str {
    if matches!(status, Some("merged" | "mergeable" | "conflict")) || pr.behind == Some(true) {
        LAND
    } else if pr.draft || matches!(status, None | Some("failing" | "pending" | "unknown")) {
        REMOTE
    } else {
        PEOPLE
    }
}

/// One glyph per stack layer for the group its PR has reached; a layer with no link shows none.
fn layer_glyphs(links: &[Link], repo: &str, prs: &[u64]) -> BTreeMap<String, String> {
    prs.iter()
        .filter_map(|number| {
            // PR numbers repeat across repos, so a layer matches on both
            let link = links.iter().find(|link| {
                link.pr
                    .as_ref()
                    .is_some_and(|pr| pr.repo == repo && pr.number == *number)
            })?;
            let pr = link.pr.as_ref()?;
            let glyph = group_glyph(link.status.as_deref(), pr);

            Some((number.to_string(), glyph.to_owned()))
        })
        .collect()
}

/// The stacks in `links`: each claimed stacked PR's layers, bottom first.
#[must_use]
pub fn stacks_of(links: &[Link]) -> Vec<Stack> {
    links
        .iter()
        .filter_map(|link| {
            let pr = link
                .pr
                .as_ref()
                .filter(|pr| pr.stack.len() > 1 && is_claimed(pr))?;

            Some(Stack {
                prs: pr.stack.clone(),
                current: pr.number,
                reached: layer_glyphs(links, &pr.repo, &pr.stack),
            })
        })
        .collect()
}

/// The claimed PRs in `links` with their state.
#[must_use]
pub fn prs_of(links: &[Link]) -> Vec<PrRef> {
    links
        .iter()
        .filter_map(|link| {
            let pr = link.pr.as_ref().filter(|pr| is_claimed(pr))?;

            Some(PrRef {
                number: pr.number,
                status: link.status.clone().unwrap_or_else(|| "unknown".to_owned()),
            })
        })
        .collect()
}

/// How many of `ws`'s checks run and wait; none for none.
#[must_use]
pub fn checks_of(queue: Option<&QueueView>, ws: &str) -> Option<Checks> {
    let queue = queue?;
    let count = |tickets: &[Ticket], only_heavy: bool| {
        let mine = tickets
            .iter()
            .filter(|ticket| ticket.ws == ws && (ticket.heavy || !only_heavy));

        u64::try_from(mine.count()).unwrap_or(u64::MAX)
    };
    let (running, waiting) = (count(&queue.running, false), count(&queue.waiting, false));

    (running > 0 || waiting > 0).then(|| Checks {
        running,
        waiting,
        heavy_running: count(&queue.running, true),
        heavy_waiting: count(&queue.waiting, true),
    })
}
