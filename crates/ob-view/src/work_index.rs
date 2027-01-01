//! The `work-index` view: the tickets and PRs tied to local work, joined from what is already
//! cached. It reads nothing from a tracker or GitHub.

use std::collections::BTreeMap;

use ob_fs::outcome::{Outcome, PullRequest};
use ob_proto::gui::{
    IndexChecks, IndexKind, IndexPr, IndexPrState, IndexTicket, PrStatus, TopLink, WorkIndex,
};
use serde::Deserialize;
use serde_json::Value;

/// A changeable field read longer ago than this is left out, unless its subject is finished.
const STALE_MS: u64 = 24 * 60 * 60 * 1000;

#[derive(Debug, Default, Deserialize)]
pub struct Input {
    /// `state.json`'s claims: workspace, then repo.
    #[serde(default)]
    pub claims: BTreeMap<String, BTreeMap<String, Claim>>,
    /// obd's top data by workspace.
    #[serde(default)]
    pub tops: BTreeMap<String, Top>,
    /// `lineage.json` by its key.
    #[serde(default)]
    pub lineage: BTreeMap<String, Lineage>,
    /// Every outcome record by workspace.
    #[serde(default)]
    pub records: BTreeMap<String, Outcome>,
    /// obd's held work list.
    #[serde(default)]
    pub worklist: Listed<Work>,
    /// Your PR list and the review requests.
    #[serde(default)]
    pub lists: Vec<Listed<ListedPr>>,
    #[serde(default)]
    pub now: u64,
}

#[derive(Debug, Default, Deserialize)]
pub struct Claim {
    #[serde(default)]
    pub branch: Option<String>,
    #[serde(default)]
    pub pr: Option<u64>,
}

#[derive(Debug, Default, Deserialize)]
pub struct Top {
    #[serde(default)]
    pub at: u64,
    #[serde(default)]
    pub links: Vec<TopLink>,
}

#[derive(Debug, Default, Deserialize)]
pub struct Lineage {
    #[serde(default)]
    pub at: u64,
    /// Parents first, the item last.
    #[serde(default)]
    pub nodes: Vec<Node>,
}

#[derive(Debug, Default, Deserialize)]
pub struct Node {
    pub id: String,
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub status: String,
    #[serde(default)]
    pub url: String,
    #[serde(default)]
    pub labels: Vec<String>,
    #[serde(default)]
    pub category: Option<String>,
    #[serde(default)]
    pub assignee: Option<String>,
    #[serde(default)]
    pub kind: Option<String>,
}

#[derive(Debug, Deserialize)]
pub struct Listed<Row> {
    #[serde(default)]
    pub at: Option<u64>,
    #[serde(default = "Vec::new")]
    pub rows: Vec<Row>,
}

impl<Row> Default for Listed<Row> {
    fn default() -> Self {
        Self {
            at: None,
            rows: Vec::new(),
        }
    }
}

/// What is read of a work list row.
#[derive(Debug, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Work {
    pub id: String,
    pub title: String,
    pub url: String,
    pub status: String,
    pub owner: Option<String>,
    pub level: Option<String>,
    pub epic: Option<String>,
    pub epic_title: Option<String>,
    pub initiative: Option<String>,
    pub initiative_title: Option<String>,
    pub pr: Option<ListedWorkPr>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
pub struct ListedWorkPr {
    pub url: String,
    pub state: String,
    pub checks: Option<String>,
}

/// What is read of a PR list row.
#[derive(Debug, Default, Deserialize)]
#[serde(default)]
pub struct ListedPr {
    pub repo: String,
    pub number: u64,
    pub title: String,
    pub url: String,
    pub author: String,
    pub draft: Option<bool>,
    pub branch: Option<String>,
    pub ci: Option<String>,
    pub decision: Option<String>,
}

fn filled(text: &str) -> Option<String> {
    (!text.is_empty()).then(|| text.to_owned())
}

const fn fresh(at: u64, now: u64) -> bool {
    now.saturating_sub(at) < STALE_MS
}

/// Rows by identity, in the order first seen. A later source only fills what an earlier one lacks.
struct Rows<Row>(Vec<Row>, BTreeMap<String, usize>);

trait Merge {
    fn identity(&self) -> String;
    fn fill(&mut self, later: Self);
}

impl<Row: Merge> Rows<Row> {
    const fn new() -> Self {
        Self(Vec::new(), BTreeMap::new())
    }

    fn add(&mut self, row: Row) {
        let key = row.identity();

        if let Some(held) = self.1.get(&key).and_then(|at| self.0.get_mut(*at)) {
            held.fill(row);
        } else {
            self.1.insert(key, self.0.len());
            self.0.push(row);
        }
    }
}

impl Merge for IndexTicket {
    fn identity(&self) -> String {
        self.url.clone().unwrap_or_else(|| self.key.clone())
    }

    fn fill(&mut self, later: Self) {
        if self.kind == IndexKind::Ticket {
            self.kind = later.kind;
        }
        self.title = self.title.take().or(later.title);
        self.status = self.status.take().or(later.status);
        self.category = self.category.take().or(later.category);
        self.assignee = self.assignee.take().or(later.assignee);
        self.parent = self.parent.take().or(later.parent);
        self.url = self.url.take().or(later.url);
        self.workspace = self.workspace.take().or(later.workspace);
    }
}

impl Merge for IndexPr {
    fn identity(&self) -> String {
        self.url.clone()
    }

    fn fill(&mut self, later: Self) {
        self.title = self.title.take().or(later.title);
        self.state = self.state.take().or(later.state);
        self.draft = self.draft.take().or(later.draft);
        self.checks = self.checks.take().or(later.checks);
        self.review = self.review.take().or(later.review);
        self.author = self.author.take().or(later.author);
        self.ticket = self.ticket.take().or(later.ticket);
        self.workspace = self.workspace.take().or(later.workspace);
    }
}

fn kind_of<'a>(names: impl IntoIterator<Item = &'a str>) -> IndexKind {
    names
        .into_iter()
        .find_map(|name| match name.to_ascii_lowercase().as_str() {
            "epic" => Some(IndexKind::Epic),
            "initiative" => Some(IndexKind::Initiative),
            _ => None,
        })
        .unwrap_or(IndexKind::Ticket)
}

/// The rows of one stored hierarchy, the item last and owned by `workspace`.
fn chain<'a>(
    held: &'a Lineage,
    workspace: &'a str,
    now: u64,
) -> impl Iterator<Item = IndexTicket> + 'a {
    let new = fresh(held.at, now);

    held.nodes.iter().enumerate().map(move |(place, node)| {
        let current = new || node.category.as_deref() == Some("done");
        let leaf = place.saturating_add(1) == held.nodes.len();

        IndexTicket {
            key: key_of(&node.id, &node.url),
            kind: kind_of(node.kind.iter().chain(&node.labels).map(String::as_str)),
            title: filled(&node.title),
            status: filled(&node.status).filter(|_| current),
            category: node.category.clone().filter(|_| current),
            assignee: node.assignee.clone().filter(|_| current),
            parent: place
                .checked_sub(1)
                .and_then(|above| held.nodes.get(above))
                .map(|above| key_of(&above.id, &above.url)),
            url: filled(&node.url),
            workspace: leaf.then(|| workspace.to_owned()),
        }
    })
}

fn bare_ticket(key: &str, workspace: Option<&str>) -> IndexTicket {
    IndexTicket {
        key: key.to_owned(),
        kind: IndexKind::Ticket,
        title: None,
        status: None,
        category: None,
        assignee: None,
        parent: None,
        url: None,
        workspace: workspace.map(str::to_owned),
    }
}

/// The owner, repo name and number of a GitHub address of one `sort` (`pull` or `issues`).
fn github_of<'a>(url: &'a str, sort: &str) -> Option<(&'a str, &'a str, u64)> {
    let mut parts = url.split('/').skip(3);
    let (owner, name) = (parts.next()?, parts.next()?);
    if parts.next()? != sort {
        return None;
    }

    Some((owner, name, parts.next()?.parse().ok()?))
}

/// A GitHub issue is keyed `repo#number`, as the work list names it; any other ticket by its id.
fn key_of(id: &str, url: &str) -> String {
    github_of(url, "issues").map_or_else(
        || id.to_owned(),
        |(_, name, number)| format!("{name}#{number}"),
    )
}

fn bare_pr(url: &str, workspace: Option<&str>, ticket: Option<&str>) -> Option<IndexPr> {
    let (owner, name, number) = github_of(url, "pull")?;

    Some(IndexPr {
        repo: format!("{owner}/{name}"),
        number,
        url: url.to_owned(),
        title: None,
        state: None,
        draft: None,
        checks: None,
        review: None,
        author: None,
        ticket: ticket.map(str::to_owned),
        workspace: workspace.map(str::to_owned),
    })
}

/// A top link's PR. The status names one fact at a time, so checks are told only when it is theirs.
fn top_pr(link: &TopLink, workspace: &str, ticket: Option<&str>, new: bool) -> Option<IndexPr> {
    let pr = link.pr.as_ref()?;
    let row = bare_pr(&link.url, Some(workspace), ticket)?;
    let state = link.status.as_ref().and_then(|status| match status {
        PrStatus::Merged => Some(IndexPrState::Merged),
        PrStatus::Closed => Some(IndexPrState::Closed),
        PrStatus::Unknown => None,
        PrStatus::Mergeable
        | PrStatus::Failing
        | PrStatus::Conflict
        | PrStatus::Pending
        | PrStatus::Blocked => Some(IndexPrState::Open),
    });
    let checks = match (link.status.as_ref(), pr.checks_pending) {
        (Some(PrStatus::Failing), _) => Some(IndexChecks::Failing),
        (Some(PrStatus::Pending), _) | (_, Some(true)) => Some(IndexChecks::Pending),
        (Some(PrStatus::Mergeable), _) => Some(IndexChecks::Passing),
        _ => None,
    };
    let finished = matches!(state, Some(IndexPrState::Merged | IndexPrState::Closed));
    let current = new || finished;

    Some(IndexPr {
        title: filled(&pr.title),
        state: state.filter(|_| current),
        draft: current.then_some(pr.draft),
        checks: checks.filter(|_| current && !finished),
        review: pr.decision.clone().filter(|_| current),
        ..row
    })
}

fn record_pr(
    pr: &PullRequest,
    workspace: &str,
    ticket: Option<&str>,
    new: bool,
) -> Option<IndexPr> {
    let row = bare_pr(pr.url.as_deref()?, Some(workspace), ticket)?;
    let state = pr.state.as_deref().map(|state| match state {
        "merged" => IndexPrState::Merged,
        "closed" => IndexPrState::Closed,
        _ => IndexPrState::Open,
    });
    let current = new || matches!(state, Some(IndexPrState::Merged | IndexPrState::Closed));
    let checks = pr.checks.as_ref().and_then(|checks| {
        match (checks.failing.is_empty(), checks.pending, checks.passed) {
            (false, _, _) => Some(IndexChecks::Failing),
            (true, 1.., _) => Some(IndexChecks::Pending),
            (true, 0, 1..) => Some(IndexChecks::Passing),
            (true, 0, 0) => None,
        }
    });

    Some(IndexPr {
        title: pr.title.clone(),
        state: state.filter(|_| current),
        checks: checks.filter(|_| current),
        review: pr.review.clone().filter(|_| current),
        ..row
    })
}

/// The stored hierarchy a finished ticket's key names. A GitHub number counts only in a repo the
/// workspace held.
fn stored<'a>(
    lineage: &'a BTreeMap<String, Lineage>,
    item: &str,
    repos: &[String],
) -> Option<&'a Lineage> {
    lineage.values().find(|held| {
        held.nodes.last().is_some_and(|leaf| {
            leaf.id == item
                && (!leaf.url.contains("/issues/")
                    || repos
                        .iter()
                        .any(|repo| leaf.url.contains(&format!("/{repo}/issues/"))))
        })
    })
}

fn live(input: &Input, tickets: &mut Rows<IndexTicket>, prs: &mut Rows<IndexPr>) {
    let by_url: BTreeMap<&str, &Lineage> = input
        .lineage
        .values()
        .filter_map(|held| Some((held.nodes.last()?.url.as_str(), held)))
        .collect();

    for (workspace, claims) in &input.claims {
        let top = input.tops.get(workspace);
        let new = top.is_some_and(|top| fresh(top.at, input.now));
        let item = top.and_then(|top| {
            top.links
                .iter()
                .rev()
                .find_map(|link| Some((link.item.as_ref()?, link.url.as_str())))
        });

        if let Some((item, url)) = item {
            match by_url.get(url) {
                Some(held) => chain(held, workspace, input.now).for_each(|row| tickets.add(row)),
                None => tickets.add(IndexTicket {
                    title: filled(&item.title),
                    status: filled(&item.status).filter(|_| new),
                    url: filled(url),
                    ..bare_ticket(&key_of(&item.id, url), Some(workspace))
                }),
            }
        }
        let ticket = item.map(|(item, url)| key_of(&item.id, url));
        let ticket = ticket.as_deref();

        for link in top.into_iter().flat_map(|top| &top.links) {
            if let Some(row) = top_pr(link, workspace, ticket, new) {
                prs.add(row);
            }
        }
        // a claim with no top data yet still has its PR in the lists
        // the first list is your own: another author's PR on a same-named branch is not yours
        input
            .lists
            .iter()
            .enumerate()
            .flat_map(|(place, list)| list.rows.iter().map(move |listed| (place == 0, listed)))
            .filter(|(own, listed)| {
                claims
                    .iter()
                    .any(|(repo, claim)| holds(repo, claim, listed, *own))
            })
            .filter_map(|(_, listed)| bare_pr(&listed.url, Some(workspace), ticket))
            .for_each(|row| prs.add(row));
    }
}

fn holds(repo: &str, claim: &Claim, listed: &ListedPr, own: bool) -> bool {
    listed.repo.rsplit('/').next() == Some(repo)
        && claim.pr.map_or_else(
            || own && claim.branch.is_some() && claim.branch == listed.branch,
            |number| number == listed.number,
        )
}

fn finished(input: &Input, tickets: &mut Rows<IndexTicket>, prs: &mut Rows<IndexPr>) {
    let mut ended: Vec<_> = input
        .records
        .iter()
        .filter(|(workspace, _)| !input.claims.contains_key(*workspace))
        .filter_map(|(workspace, record)| Some((workspace, record, record.end.as_ref()?)))
        .collect();
    // the last to end owns a ticket two workspaces worked on
    ended.sort_by_key(|(_, _, end)| std::cmp::Reverse(end.at));

    for (workspace, record, end) in ended {
        // a card writes a GitHub item as `#7`, the stores as `7`
        let item = end.item.as_deref().map(|item| item.trim_start_matches('#'));
        let held = item.and_then(|item| stored(&input.lineage, item, &end.repos));
        let key = held
            .and_then(|held| held.nodes.last())
            .map(|leaf| key_of(&leaf.id, &leaf.url))
            .or_else(|| {
                item.map(|item| match end.repos.as_slice() {
                    [repo] if item.parse::<u64>().is_ok() => format!("{repo}#{item}"),
                    _ => item.to_owned(),
                })
            });

        match (held, key.as_deref()) {
            (Some(held), _) => {
                chain(held, workspace, input.now).for_each(|row| tickets.add(row));
            }
            (None, Some(key)) => tickets.add(bare_ticket(key, Some(workspace))),
            (None, None) => {}
        }
        for layer in record.layers.values() {
            let new = fresh(layer.updated_at, input.now);
            let row = layer
                .pr
                .as_ref()
                .and_then(|pr| record_pr(pr, workspace, key.as_deref(), new));

            if let Some(row) = row {
                prs.add(row);
            }
        }
    }
}

/// The work list's rows in progress, with the epic and initiative over each.
fn listed(input: &Input, tickets: &mut Rows<IndexTicket>, prs: &mut Rows<IndexPr>) {
    let new = input.worklist.at.is_none_or(|at| fresh(at, input.now));

    for row in input
        .worklist
        .rows
        .iter()
        .filter(|row| row.status == "in-progress")
    {
        let over = [
            (
                &row.initiative,
                &row.initiative_title,
                IndexKind::Initiative,
                None,
            ),
            (
                &row.epic,
                &row.epic_title,
                IndexKind::Epic,
                row.initiative.as_ref(),
            ),
        ];
        let key = key_of(&row.id, &row.url);
        if let Some(pr) = row.pr.as_ref().and_then(|pr| listed_pr(pr, &key, new)) {
            prs.add(pr);
        }

        tickets.add(IndexTicket {
            kind: kind_of(row.level.as_deref()),
            title: filled(&row.title),
            category: new.then(|| "indeterminate".to_owned()),
            assignee: row.owner.clone().filter(|_| new),
            parent: row.epic.clone().or_else(|| row.initiative.clone()),
            url: filled(&row.url),
            ..bare_ticket(&key, None)
        });
        for (key, title, kind, parent) in over {
            let Some(key) = key else {
                continue;
            };

            match tickets.0.iter_mut().find(|held| held.key == *key) {
                Some(held) => held.parent = held.parent.take().or_else(|| parent.cloned()),
                None => tickets.add(IndexTicket {
                    kind,
                    title: title.clone(),
                    parent: parent.cloned(),
                    ..bare_ticket(key, None)
                }),
            }
        }
    }
}

/// A work list row's PR, which no workspace need hold.
fn listed_pr(pr: &ListedWorkPr, ticket: &str, new: bool) -> Option<IndexPr> {
    let row = bare_pr(&pr.url, None, Some(ticket))?;
    let merged = pr.state == "merged";
    let current = new || merged;
    let checks = pr.checks.as_deref().and_then(checks_of);

    Some(IndexPr {
        state: current.then_some(if merged {
            IndexPrState::Merged
        } else {
            IndexPrState::Open
        }),
        draft: current.then_some(pr.state == "draft"),
        checks: checks.filter(|_| new && !merged),
        ..row
    })
}

fn checks_of(ci: &str) -> Option<IndexChecks> {
    match ci {
        "success" => Some(IndexChecks::Passing),
        "failure" => Some(IndexChecks::Failing),
        "pending" => Some(IndexChecks::Pending),
        _ => None,
    }
}

/// What the PR lists know of the PRs already tied to local work.
fn fill_from_lists(input: &Input, prs: &mut Rows<IndexPr>) {
    for list in &input.lists {
        let new = list.at.is_none_or(|at| fresh(at, input.now));

        for row in &list.rows {
            let Some(held) = prs.1.get(&row.url).and_then(|at| prs.0.get_mut(*at)) else {
                continue;
            };
            let checks = row.ci.as_deref().and_then(checks_of);

            held.title = held.title.take().or_else(|| filled(&row.title));
            held.author = held.author.take().or_else(|| filled(&row.author));
            held.draft = held.draft.or_else(|| row.draft.filter(|_| new));
            held.checks = held.checks.take().or_else(|| checks.filter(|_| new));
            held.review = held
                .review
                .take()
                .or_else(|| row.decision.clone().filter(|_| new));
        }
    }
}

/// An unreadable row of a cache is left out, not the whole view.
pub(crate) fn rows_of<Row: serde::de::DeserializeOwned>(doc: Option<&Value>) -> Listed<Row> {
    Listed {
        at: doc.and_then(|doc| doc.get("at")?.as_u64()),
        rows: doc
            .and_then(|doc| doc.get("rows")?.as_array())
            .into_iter()
            .flatten()
            .filter_map(|row| Row::deserialize(row).ok())
            .collect(),
    }
}

#[must_use]
pub fn work_index(input: &Input) -> WorkIndex {
    let mut tickets = Rows::new();
    let mut prs = Rows::new();

    live(input, &mut tickets, &mut prs);
    finished(input, &mut tickets, &mut prs);
    listed(input, &mut tickets, &mut prs);
    fill_from_lists(input, &mut prs);

    WorkIndex {
        tickets: tickets.0,
        prs: prs.0,
    }
}
