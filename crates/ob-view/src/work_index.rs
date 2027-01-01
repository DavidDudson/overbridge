//! The `work-index` view: the tickets and PRs tied to local work, joined from what is already
//! cached. It reads nothing from a tracker or a forge.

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
    /// Registered repos, with the slug of each that has one.
    #[serde(default)]
    pub repos: BTreeMap<String, Option<String>>,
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
    /// The repos whose rows are carried from an older read, with when that read was.
    #[serde(default)]
    pub carried: BTreeMap<String, u64>,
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
    #[serde(default, rename = "ageMs")]
    pub age_ms: u64,
}

#[derive(Debug, Deserialize)]
pub struct Listed<Row> {
    #[serde(default)]
    pub at: Option<u64>,
    #[serde(default = "Vec::new")]
    pub rows: Vec<Row>,
    /// The repos whose rows are carried from an older read, with when that read was.
    #[serde(default)]
    pub carried: BTreeMap<String, u64>,
}

impl<Row> Default for Listed<Row> {
    fn default() -> Self {
        Self {
            at: None,
            rows: Vec::new(),
            carried: BTreeMap::new(),
        }
    }
}

/// What is read of a work list row.
#[derive(Debug, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Work {
    pub repo: String,
    pub repos: Vec<String>,
    pub id: String,
    pub title: String,
    pub url: String,
    pub status: String,
    pub owner: Option<String>,
    pub level: Option<String>,
    pub parent: Option<String>,
    pub epic: Option<String>,
    pub epic_title: Option<String>,
    pub initiative: Option<String>,
    pub initiative_title: Option<String>,
    pub pr: Option<ListedWorkPr>,
    pub links: Vec<ListedLink>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
pub struct ListedLink {
    pub kind: String,
    pub url: String,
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
    pub merged: bool,
}

/// Registered repo names by lowercased slug.
struct Names(BTreeMap<String, String>);

impl Names {
    fn new(repos: &BTreeMap<String, Option<String>>) -> Self {
        Self(
            repos
                .iter()
                .filter_map(|(name, slug)| {
                    Some((slug.as_ref()?.to_ascii_lowercase(), name.clone()))
                })
                .collect(),
        )
    }

    fn of(&self, slug: &str) -> Option<&str> {
        self.0.get(&slug.to_ascii_lowercase()).map(String::as_str)
    }

    /// Whether `slug` is the repo `repo`; a repo registered with no slug goes by the last segment.
    fn is(&self, repo: &str, slug: &str) -> bool {
        self.of(slug).map_or_else(
            || {
                !self.0.values().any(|name| name == repo)
                    && slug
                        .rsplit('/')
                        .next()
                        .is_some_and(|name| name.eq_ignore_ascii_case(repo))
            },
            |name| name == repo,
        )
    }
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
        self.key.clone()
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
    (now, names): (u64, &'a Names),
) -> impl Iterator<Item = IndexTicket> + 'a {
    held.nodes.iter().enumerate().map(move |(place, node)| {
        let read = held.at.saturating_sub(node.age_ms);
        let current = fresh(read, now) || node.category.as_deref() == Some("done");
        let leaf = place.saturating_add(1) == held.nodes.len();

        IndexTicket {
            key: key_of(names, &node.id, &node.url),
            kind: kind_of(node.kind.iter().chain(&node.labels).map(String::as_str)),
            title: filled(&node.title),
            status: filled(&node.status).filter(|_| current),
            category: node.category.clone().filter(|_| current),
            assignee: node.assignee.clone().filter(|_| current),
            parent: place
                .checked_sub(1)
                .and_then(|above| held.nodes.get(above))
                .map(|above| key_of(names, &above.id, &above.url)),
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

/// The owner, repo name and number of a PR or issue address of one `sort` (`pull` or `issues`).
fn address_of<'a>(url: &'a str, sort: &str) -> Option<(&'a str, &'a str, u64)> {
    let mut parts = url.split('/').skip(3);
    let (owner, name) = (parts.next()?, parts.next()?);
    if parts.next()? != sort {
        return None;
    }

    Some((owner, name, parts.next()?.parse().ok()?))
}

/// An issue with a number is keyed `repo#number` by its registered name, as the work list names it,
/// else by its slug; any other ticket by its id.
fn key_of(names: &Names, id: &str, url: &str) -> String {
    address_of(url, "issues").map_or_else(
        || id.to_owned(),
        |(owner, name, number)| {
            let slug = format!("{owner}/{name}");

            format!("{}#{number}", names.of(&slug).unwrap_or(&slug))
        },
    )
}

fn bare_pr(url: &str, workspace: Option<&str>, ticket: Option<&str>) -> Option<IndexPr> {
    let (owner, name, number) = address_of(url, "pull")?;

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

const fn rollup(failing: &[String], pending: u64, passed: u64) -> Option<IndexChecks> {
    match (failing.is_empty(), pending, passed) {
        (false, _, _) => Some(IndexChecks::Failing),
        (true, 1.., _) => Some(IndexChecks::Pending),
        (true, 0, 1..) => Some(IndexChecks::Passing),
        (true, 0, 0) => None,
    }
}

/// A top link's PR.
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
    // a status names one fact at a time, so it is evidence only of a failing check
    let checks = pr
        .checks
        .as_ref()
        .and_then(|checks| rollup(&checks.failing, checks.pending, checks.passed))
        .or(match (link.status.as_ref(), pr.checks_pending) {
            (Some(PrStatus::Failing), _) => Some(IndexChecks::Failing),
            (_, Some(true)) => Some(IndexChecks::Pending),
            _ => None,
        });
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

fn record_pr(pr: &PullRequest, workspace: &str, ticket: Option<&str>) -> Option<IndexPr> {
    let row = bare_pr(pr.url.as_deref()?, Some(workspace), ticket)?;
    let state = pr.state.as_deref().and_then(|state| match state {
        "merged" => Some(IndexPrState::Merged),
        "closed" => Some(IndexPrState::Closed),
        "open" | "draft" | "mergeable" | "failing" | "conflict" | "pending" | "blocked" => {
            Some(IndexPrState::Open)
        }
        _ => None,
    });
    // a record does not date its reads: only what is final is trusted
    let current = matches!(state, Some(IndexPrState::Merged | IndexPrState::Closed));
    let checks = pr
        .checks
        .as_ref()
        .and_then(|checks| rollup(&checks.failing, checks.pending, checks.passed));

    Some(IndexPr {
        title: pr.title.clone(),
        state: state.filter(|_| current),
        checks: checks.filter(|_| current),
        review: pr.review.clone().filter(|_| current),
        ..row
    })
}

/// The stored hierarchy a finished ticket's key names. An issue number counts only in a repo the
/// workspace held.
fn stored<'a>(
    by_leaf: &BTreeMap<&str, Vec<&'a Lineage>>,
    item: &str,
    repos: &[String],
    names: &Names,
) -> Option<&'a Lineage> {
    by_leaf.get(item)?.iter().copied().find(|held| {
        held.nodes.last().is_some_and(|leaf| {
            address_of(&leaf.url, "issues").is_none_or(|(owner, name, _)| {
                let slug = format!("{owner}/{name}");

                repos.iter().any(|repo| names.is(repo, &slug))
            })
        })
    })
}

fn live(input: &Input, names: &Names, tickets: &mut Rows<IndexTicket>, prs: &mut Rows<IndexPr>) {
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
                Some(held) => {
                    chain(held, workspace, (input.now, names)).for_each(|row| tickets.add(row));
                }
                None => tickets.add(IndexTicket {
                    title: filled(&item.title),
                    status: filled(&item.status).filter(|_| new),
                    url: filled(url),
                    ..bare_ticket(&key_of(names, &item.id, url), Some(workspace))
                }),
            }
        }
        let ticket = item.map(|(item, url)| key_of(names, &item.id, url));
        let ticket = ticket.as_deref();

        for (top, link) in top
            .into_iter()
            .flat_map(|top| top.links.iter().map(move |link| (top, link)))
        {
            let read = link
                .pr
                .as_ref()
                .and_then(|pr| top.carried.get(&pr.repo))
                .map_or(top.at, |at| *at);

            if let Some(row) = top_pr(link, workspace, ticket, fresh(read, input.now)) {
                prs.add(row);
            }
        }
        // no top data yet: what the outcome record kept of the claimed PRs
        if top.is_none() {
            recorded(input, claims, workspace, ticket).for_each(|row| prs.add(row));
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
                    .any(|(repo, claim)| holds(names, (repo, claim), listed, *own))
            })
            .filter_map(|(_, listed)| bare_pr(&listed.url, Some(workspace), ticket))
            .for_each(|row| prs.add(row));
    }
}

/// The PRs of `workspace`'s outcome record that it still claims.
fn recorded<'a>(
    input: &'a Input,
    claims: &'a BTreeMap<String, Claim>,
    workspace: &'a str,
    ticket: Option<&'a str>,
) -> impl Iterator<Item = IndexPr> + 'a {
    input
        .records
        .get(workspace)
        .into_iter()
        .flat_map(|record| record.layers.values())
        .filter_map(move |layer| {
            let claim = claims.get(&layer.repo)?;
            let pr = layer.pr.as_ref()?;
            let held = claim.pr.map_or_else(
                || claim.branch.as_deref() == Some(layer.branch.as_str()),
                |number| number == pr.number,
            );

            held.then(|| record_pr(pr, workspace, ticket))?
        })
}

fn holds(names: &Names, (repo, claim): (&str, &Claim), listed: &ListedPr, own: bool) -> bool {
    names.is(repo, &listed.repo)
        && claim.pr.map_or_else(
            || own && claim.branch.is_some() && claim.branch == listed.branch,
            |number| number == listed.number,
        )
}

fn finished(
    input: &Input,
    names: &Names,
    tickets: &mut Rows<IndexTicket>,
    prs: &mut Rows<IndexPr>,
) {
    let mut ended: Vec<_> = input
        .records
        .iter()
        .filter(|(workspace, _)| !input.claims.contains_key(*workspace))
        .filter_map(|(workspace, record)| Some((workspace, record, record.end.as_ref()?)))
        .collect();
    // the last to end owns a ticket two workspaces worked on
    ended.sort_by_key(|(_, _, end)| std::cmp::Reverse(end.at));
    let mut by_leaf: BTreeMap<&str, Vec<&Lineage>> = BTreeMap::new();
    for held in input.lineage.values() {
        if let Some(leaf) = held.nodes.last() {
            by_leaf.entry(&leaf.id).or_default().push(held);
        }
    }

    for (workspace, record, end) in ended {
        // a card writes a numbered item as `#7`, the stores as `7`
        let item = end.item.as_deref().map(|item| item.trim_start_matches('#'));
        let held = item.and_then(|item| stored(&by_leaf, item, &end.repos, names));
        let key = held
            .and_then(|held| held.nodes.last())
            .map(|leaf| key_of(names, &leaf.id, &leaf.url))
            .or_else(|| {
                item.map(|item| match end.repos.as_slice() {
                    [repo] if item.parse::<u64>().is_ok() => format!("{repo}#{item}"),
                    _ => item.to_owned(),
                })
            });

        match (held, key.as_deref()) {
            (Some(held), _) => {
                chain(held, workspace, (input.now, names)).for_each(|row| tickets.add(row));
            }
            (None, Some(key)) => tickets.add(bare_ticket(key, Some(workspace))),
            (None, None) => {}
        }
        for layer in record.layers.values() {
            let row = layer
                .pr
                .as_ref()
                .and_then(|pr| record_pr(pr, workspace, key.as_deref()));

            if let Some(row) = row {
                prs.add(row);
            }
        }
    }
}

/// The work list's rows in progress, with the epic and initiative over each.
fn listed(input: &Input, names: &Names, tickets: &mut Rows<IndexTicket>, prs: &mut Rows<IndexPr>) {
    for row in input
        .worklist
        .rows
        .iter()
        .filter(|row| row.status == "in-progress")
    {
        // an unreadable age is not a fresh one
        let read = std::iter::once(&row.repo)
            .chain(&row.repos)
            .filter_map(|repo| input.worklist.carried.get(repo).copied())
            .min()
            .or(input.worklist.at);
        let new = read.is_some_and(|at| fresh(at, input.now));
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
        let key = key_of(names, &row.id, &row.url);
        let above = row.epic.as_ref().or(row.initiative.as_ref());
        if let Some(pr) = row.pr.as_ref().and_then(|pr| listed_pr(pr, &key, new)) {
            prs.add(pr);
        }

        row.links
            .iter()
            .filter(|link| link.kind == "pr")
            .filter_map(|link| bare_pr(&link.url, None, Some(&key)))
            .for_each(|pr| prs.add(pr));

        tickets.add(IndexTicket {
            kind: kind_of(row.level.as_deref()),
            title: filled(&row.title),
            category: new.then(|| "indeterminate".to_owned()),
            assignee: row.owner.clone().filter(|_| new),
            parent: row.parent.clone().or_else(|| above.cloned()),
            url: filled(&row.url),
            ..bare_ticket(&key, None)
        });
        // a subtask's own parent sits between it and the epic
        let between = row
            .parent
            .as_ref()
            .filter(|parent| Some(*parent) != above && Some(*parent) != row.initiative.as_ref());
        if let Some(parent) = between {
            tickets.add(IndexTicket {
                parent: above.cloned(),
                ..bare_ticket(parent, None)
            });
        }
        for (key, title, kind, parent) in over {
            let Some(key) = key else {
                continue;
            };

            tickets.add(IndexTicket {
                kind,
                title: title.clone(),
                parent: parent.cloned(),
                ..bare_ticket(key, None)
            });
        }
    }
}

/// A work list row's PR, which no workspace need hold.
fn listed_pr(pr: &ListedWorkPr, ticket: &str, new: bool) -> Option<IndexPr> {
    let row = bare_pr(&pr.url, None, Some(ticket))?;
    let state = match pr.state.as_str() {
        "merged" => Some(IndexPrState::Merged),
        "open" | "draft" => Some(IndexPrState::Open),
        _ => None,
    };
    let merged = state == Some(IndexPrState::Merged);
    let current = state.is_some() && (new || merged);
    let checks = pr.checks.as_deref().and_then(checks_of);

    Some(IndexPr {
        state: state.filter(|_| current),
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
        let new = list.at.is_some_and(|at| fresh(at, input.now));

        for row in &list.rows {
            let Some(held) = prs.1.get(&row.url).and_then(|at| prs.0.get_mut(*at)) else {
                continue;
            };
            let checks = row.ci.as_deref().and_then(checks_of);

            // a merge is final; any other row of a list is an open PR
            if row.merged {
                held.state = Some(IndexPrState::Merged);
                held.checks = None;
            } else {
                held.state = held
                    .state
                    .take()
                    .or_else(|| new.then_some(IndexPrState::Open));
            }
            held.title = held.title.take().or_else(|| filled(&row.title));
            held.author = held.author.take().or_else(|| filled(&row.author));
            held.draft = held.draft.or_else(|| row.draft.filter(|_| new));
            held.checks = held
                .checks
                .take()
                .or_else(|| checks.filter(|_| new && !row.merged));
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
        // a failed read stamps a new time over the old rows
        at: doc
            .filter(|doc| doc.get("error").is_none())
            .and_then(|doc| doc.get("at")?.as_u64()),
        carried: doc
            .and_then(|doc| BTreeMap::deserialize(doc.get("carried")?).ok())
            .unwrap_or_default(),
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
    let names = Names::new(&input.repos);

    live(input, &names, &mut tickets, &mut prs);
    finished(input, &names, &mut tickets, &mut prs);
    listed(input, &names, &mut tickets, &mut prs);
    fill_from_lists(input, &mut prs);

    WorkIndex {
        tickets: tickets.0,
        prs: prs.0,
    }
}
