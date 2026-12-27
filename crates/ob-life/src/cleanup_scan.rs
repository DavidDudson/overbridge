//! The pure half of `cleanup`: what to do with a workspace given its facts. It removes nothing; the skill asks the user and runs `overbridge rm`.

use serde_json::{Map, Value, json};

/// What the scan says to do with a workspace.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Verdict {
    /// Finished and holds nothing unsaved: safe to remove once the user confirms.
    Remove,
    /// Finished, but something in it would be lost: the user looks first.
    Review,
    /// Named for a finished item while it holds another item's open PR: move the PR, don't remove.
    Rebind,
    /// Nothing was ever done here and its item is still open: only the user knows whether it is wanted.
    Ask,
    Keep,
}

impl Verdict {
    pub(crate) const fn word(self) -> &'static str {
        match self {
            Self::Remove => "remove",
            Self::Review => "review",
            Self::Rebind => "rebind",
            Self::Ask => "ask",
            Self::Keep => "keep",
        }
    }
}

/// Why a workspace got its verdict.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Reason {
    /// Every claimed branch's recorded PR has merged.
    Merged,
    /// A claimed branch has no merged PR recorded, but a PR found by the item's id has merged.
    MergedByItem,
    /// The item is done and no PR is open.
    ItemDone,
    /// A task branch with no PR and no commits, and its session is at rest.
    TaskIdle,
    /// A folder with worktrees that state does not know.
    Orphan,
    /// The workspace's own item is done, and it holds an open PR for a different item.
    HoldsOtherItem,
    /// No PR, no commits, nothing unsaved, session at rest, item not done.
    NeverStarted,
    InProgress,
    /// The agent ended with no PR to ship and marked the workspace ready for cleanup.
    AgentRecommended,
    /// `top sweep` judged it removable and recorded `markedForRemoval`; no HEAD has moved since.
    Marked,
    /// A read failed, so nothing can be said about it.
    Unreadable,
}

impl Reason {
    pub(crate) const fn word(self) -> &'static str {
        match self {
            Self::Merged => "merged",
            Self::MergedByItem => "merged-by-item",
            Self::ItemDone => "item-done",
            Self::TaskIdle => "task-idle",
            Self::Orphan => "orphan",
            Self::HoldsOtherItem => "holds-other-item",
            Self::NeverStarted => "never-started",
            Self::InProgress => "in-progress",
            Self::AgentRecommended => "agent-recommended",
            Self::Marked => "marked",
            Self::Unreadable => "unreadable",
        }
    }
}

/// What would be lost, or cut off, by removing a workspace.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum BlockerKind {
    Uncommitted,
    /// Commits on no remote branch and in no merged PR.
    Unpushed,
    /// Commits neither the claim's merged PR nor the default branch holds.
    Unmerged,
    Stash,
    /// Files in the workspace folder that overbridge did not generate and no worktree holds.
    StrayFiles,
    SessionActive,
    OpenProposals,
}

impl BlockerKind {
    pub(crate) const fn word(self) -> &'static str {
        match self {
            Self::Uncommitted => "uncommitted",
            Self::Unpushed => "unpushed",
            Self::Unmerged => "unmerged",
            Self::Stash => "stash",
            Self::StrayFiles => "stray-files",
            Self::SessionActive => "session-active",
            Self::OpenProposals => "open-proposals",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum PrState {
    Open,
    Merged,
    Closed,
}

impl PrState {
    const fn word(self) -> &'static str {
        match self {
            Self::Open => "open",
            Self::Merged => "merged",
            Self::Closed => "closed",
        }
    }
}

/// Whether an item still needs work.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ItemStatus {
    Open,
    Done,
}

impl ItemStatus {
    const fn word(self) -> &'static str {
        match self {
            Self::Open => "open",
            Self::Done => "done",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct PrFact {
    pub(crate) number: u64,
    pub(crate) state: PrState,
    /// The PR's head branch.
    pub(crate) branch: String,
    pub(crate) url: String,
    /// The item the PR's branch or title names.
    pub(crate) item: Option<String>,
    /// The PR's head commit.
    pub(crate) head_sha: Option<String>,
}

impl PrFact {
    fn to_json(&self) -> Value {
        let mut out = Map::new();
        out.insert("number".to_owned(), json!(self.number));
        out.insert("state".to_owned(), json!(self.state.word()));
        out.insert("branch".to_owned(), json!(self.branch));
        out.insert("url".to_owned(), json!(self.url));

        if let Some(item) = &self.item {
            out.insert("item".to_owned(), json!(item));
        }

        Value::Object(out)
    }
}

/// What a claimed branch is for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ClaimKind {
    /// A task branch: work started with no item.
    Task,
    Other,
}

/// Where a claim stands in a gh stack.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum StackState {
    /// Not a layer of a stack with more than one layer.
    Alone,
    /// A layer whose peers have not all merged (a layer with no PR, an open one or an unreadable one counts as unmerged).
    Unfinished,
    /// A layer whose peers all merged.
    Merged,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct RepoFacts {
    pub(crate) repo: String,
    /// The claimed branch.
    pub(crate) claim: Option<String>,
    /// The checked-out branch; none when detached.
    pub(crate) head: Option<String>,
    /// HEAD's commit id; none when git failed.
    pub(crate) sha: Option<String>,
    /// What the claim is for.
    pub(crate) kind: ClaimKind,
    /// Whether the claim is a layer of a gh stack, and if so whether every other layer merged.
    pub(crate) stack: StackState,
    pub(crate) dirty: bool,
    /// Commits on HEAD that the default branch does not have.
    pub(crate) ahead: u64,
    /// HEAD holds commits that are on no remote branch and in no merged PR, or that the claim's merged PR and the
    /// default branch both lack.
    pub(crate) unpushed: bool,
    /// Those the merged PR and the default branch lack, as `<short sha> <subject>`.
    pub(crate) leftover: Vec<String>,
    /// Stash entries made on this worktree's branch.
    pub(crate) stashes: usize,
    /// The claim's PR: the recorded one, else the one GitHub has for the claimed branch.
    pub(crate) pr: Option<PrFact>,
    /// Other PRs that name the workspace's item.
    pub(crate) item_prs: Vec<PrFact>,
}

impl RepoFacts {
    fn to_json(&self) -> Value {
        let mut out = Map::new();
        out.insert("repo".to_owned(), json!(self.repo));
        out.insert("dirty".to_owned(), json!(self.dirty));

        if let Some(head) = &self.head {
            out.insert("head".to_owned(), json!(head));
        }

        if let Some(sha) = &self.sha {
            out.insert("sha".to_owned(), json!(sha));
        }
        out.insert("ahead".to_owned(), json!(self.ahead));
        out.insert("unpushed".to_owned(), json!(self.unpushed));
        if !self.leftover.is_empty() {
            out.insert("leftover".to_owned(), json!(self.leftover));
        }
        out.insert("task".to_owned(), json!(self.kind == ClaimKind::Task));
        out.insert("stacked".to_owned(), json!(self.stack != StackState::Alone));
        out.insert("stashes".to_owned(), json!(self.stashes));
        out.insert(
            "itemPrs".to_owned(),
            Value::Array(self.item_prs.iter().map(PrFact::to_json).collect()),
        );

        if let Some(claim) = &self.claim {
            out.insert("claim".to_owned(), json!(claim));
        }

        if let Some(pr) = &self.pr {
            out.insert("pr".to_owned(), pr.to_json());
        }

        Value::Object(out)
    }

    /// The PRs this repo's claim has: the recorded one, then those found by the item.
    fn prs(&self) -> impl Iterator<Item = &PrFact> {
        self.pr.iter().chain(&self.item_prs)
    }

    fn claimed(&self) -> bool {
        self.claim
            .as_deref()
            .is_some_and(|branch| !branch.is_empty())
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct ItemFact {
    pub(crate) id: String,
    pub(crate) status: Option<ItemStatus>,
}

impl ItemFact {
    fn to_json(&self) -> Value {
        let mut out = Map::new();
        out.insert("id".to_owned(), json!(self.id));

        if let Some(status) = self.status {
            out.insert("status".to_owned(), json!(status.word()));
        }

        Value::Object(out)
    }

    fn done(fact: Option<&Self>) -> bool {
        fact.is_some_and(|found| found.status == Some(ItemStatus::Done))
    }
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct WorkspaceFacts {
    pub(crate) ws: String,
    /// A folder on disk that state does not list.
    pub(crate) orphan: bool,
    pub(crate) repos: Vec<RepoFacts>,
    /// The item the claimed branch names.
    pub(crate) item: Option<ItemFact>,
    /// The item the workspace's name stands for.
    pub(crate) named: Option<ItemFact>,
    /// The agent's cleanup mark, as state holds it (live or not: `classify` checks).
    pub(crate) mark: Option<Value>,
    /// The sweep's `markedForRemoval`, as state holds it (live or not: `classify` checks).
    pub(crate) marked: Option<Value>,
    pub(crate) agent: Option<String>,
    /// No turn is in progress in the workspace's session.
    pub(crate) agent_at_rest: bool,
    pub(crate) stray_files: Vec<String>,
    pub(crate) open_proposals: usize,
    /// Reads that failed. A failed read never makes a workspace look finished.
    pub(crate) problems: Vec<String>,
}

impl WorkspaceFacts {
    /// A workspace whose facts could not be read at all.
    pub(crate) fn unreadable(ws: &str, orphan: bool, problem: String) -> Self {
        Self {
            ws: ws.to_owned(),
            orphan,
            repos: Vec::new(),
            item: None,
            named: None,
            mark: None,
            marked: None,
            agent: None,
            agent_at_rest: false,
            stray_files: Vec::new(),
            open_proposals: 0,
            problems: vec![problem],
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Blocker {
    pub(crate) kind: BlockerKind,
    pub(crate) repo: Option<String>,
    pub(crate) detail: Option<String>,
}

impl Blocker {
    fn to_json(&self) -> Value {
        let mut out = Map::new();
        out.insert("kind".to_owned(), json!(self.kind.word()));

        if let Some(repo) = &self.repo {
            out.insert("repo".to_owned(), json!(repo));
        }

        if let Some(detail) = &self.detail {
            out.insert("detail".to_owned(), json!(detail));
        }

        Value::Object(out)
    }
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Finding {
    pub(crate) facts: WorkspaceFacts,
    pub(crate) verdict: Verdict,
    pub(crate) reason: Reason,
    pub(crate) blockers: Vec<Blocker>,
    /// A sentence for the report.
    pub(crate) summary: String,
}

impl Finding {
    /// A workspace whose facts could not be read is kept, with the reason.
    pub(crate) fn unreadable(ws: &str, orphan: bool, why: &str) -> Self {
        let facts = WorkspaceFacts::unreadable(ws, orphan, why.to_owned());

        Self {
            summary: format!("could not be read: {why}"),
            facts,
            verdict: Verdict::Keep,
            reason: Reason::Unreadable,
            blockers: Vec::new(),
        }
    }

    /// The finding as `JSON.stringify` writes it: the facts' keys in the order they were read, then the verdict.
    pub(crate) fn to_json(&self) -> Value {
        let facts = &self.facts;
        let mut out = Map::new();
        out.insert("ws".to_owned(), json!(facts.ws));
        out.insert("orphan".to_owned(), json!(facts.orphan));
        out.insert(
            "repos".to_owned(),
            Value::Array(facts.repos.iter().map(RepoFacts::to_json).collect()),
        );
        out.insert("agentAtRest".to_owned(), json!(facts.agent_at_rest));
        out.insert("strayFiles".to_owned(), json!(facts.stray_files));
        out.insert("problems".to_owned(), json!(facts.problems));

        if facts.open_proposals > 0 {
            out.insert("openProposals".to_owned(), json!(facts.open_proposals));
        }

        if let Some(item) = &facts.item {
            out.insert("item".to_owned(), item.to_json());
        }

        if let Some(mark) = &facts.mark {
            out.insert("mark".to_owned(), mark.clone());
        }

        if let Some(named) = &facts.named {
            out.insert("named".to_owned(), named.to_json());
        }

        if let Some(agent) = &facts.agent {
            out.insert("agent".to_owned(), json!(agent));
        }
        out.insert("verdict".to_owned(), json!(self.verdict.word()));
        out.insert("reason".to_owned(), json!(self.reason.word()));
        out.insert(
            "blockers".to_owned(),
            Value::Array(self.blockers.iter().map(Blocker::to_json).collect()),
        );
        out.insert("summary".to_owned(), json!(self.summary));

        Value::Object(out)
    }
}

/// Why one repo's claim is not finished, in a few words, or none when it is.
fn repo_unfinished(repo: &RepoFacts) -> Option<String> {
    let name = &repo.repo;

    match (&repo.pr, repo.stack) {
        (Some(pr), _) if pr.state == PrState::Open => {
            Some(format!("{name}: PR #{} is still open", pr.number))
        }
        (Some(pr), _) if pr.state == PrState::Closed => {
            Some(format!("{name}: PR #{} closed without merging", pr.number))
        }
        (_, StackState::Unfinished) => Some(format!(
            "{name}: another layer of its stack has no merged PR"
        )),
        (None, _) if repo.claimed() => Some(format!(
            "{name}: no PR for {}",
            repo.claim.as_deref().unwrap_or_default()
        )),
        _ => None,
    }
}

/// The words of `cleanup --explain`: the verdict, then one line for each thing that keeps or holds the workspace.
pub(crate) fn explain(found: &Finding) -> String {
    let mut lines = vec![format!(
        "{}: {} ({}): {}",
        found.facts.ws,
        found.verdict.word(),
        found.reason.word(),
        found.summary
    )];

    for blocker in &found.blockers {
        let repo = blocker.repo.as_deref().map(|name| format!("{name}: "));
        let detail = blocker.detail.as_deref().unwrap_or_default();
        let why = match blocker.kind {
            BlockerKind::Uncommitted => "uncommitted changes".to_owned(),
            BlockerKind::Unpushed => {
                format!("unpushed commits not in a merged PR ({detail})")
            }
            BlockerKind::Unmerged => {
                format!("commits in neither the merged PR nor the default branch ({detail})")
            }
            BlockerKind::Stash => format!("stash: {detail}"),
            BlockerKind::StrayFiles => format!("stray files: {detail}"),
            BlockerKind::SessionActive => format!("agent live ({detail})"),
            BlockerKind::OpenProposals => format!("proposals: {detail}"),
        };

        lines.push(format!("  kept: {}{why}", repo.unwrap_or_default()));
    }

    if found.verdict == Verdict::Keep {
        lines.extend(
            found
                .facts
                .repos
                .iter()
                .filter_map(repo_unfinished)
                .map(|line| format!("  kept: {line}")),
        );
    }

    if found.verdict == Verdict::Remove {
        lines.push("  nothing holds it back".to_owned());
    }

    lines.into_iter().map(|line| line + "\n").collect()
}

fn repo_blockers(repo: &RepoFacts) -> Vec<Blocker> {
    let mut found = Vec::new();
    let here = |kind, detail: Option<String>| Blocker {
        kind,
        repo: Some(repo.repo.clone()),
        detail,
    };

    if repo.dirty {
        found.push(here(BlockerKind::Uncommitted, None));
    }

    if !repo.leftover.is_empty() {
        found.push(here(BlockerKind::Unmerged, Some(repo.leftover.join("; "))));
    } else if repo.unpushed {
        found.push(here(
            BlockerKind::Unpushed,
            Some(format!("{} ahead of the default branch", repo.ahead)),
        ));
    }

    if repo.stashes > 0 {
        let branch = repo.head.as_deref().or(repo.claim.as_deref());
        found.push(here(
            BlockerKind::Stash,
            Some(format!(
                "{} on {}",
                repo.stashes,
                branch.unwrap_or("undefined")
            )),
        ));
    }

    found
}

/// Everything in `facts` that removing it would lose or cut off.
fn blockers_of(facts: &WorkspaceFacts) -> Vec<Blocker> {
    let mut found: Vec<Blocker> = facts.repos.iter().flat_map(repo_blockers).collect();

    if !facts.stray_files.is_empty() {
        found.push(Blocker {
            kind: BlockerKind::StrayFiles,
            repo: None,
            detail: Some(facts.stray_files.join(", ")),
        });
    }

    if !facts.agent_at_rest {
        found.push(Blocker {
            kind: BlockerKind::SessionActive,
            repo: None,
            detail: facts.agent.clone(),
        });
    }

    let merged = matches!(finished_reason(facts), Some(Reason::Merged));

    if facts.open_proposals > 0 && !merged {
        found.push(Blocker {
            kind: BlockerKind::OpenProposals,
            repo: None,
            detail: Some(format!("{} waiting for review", facts.open_proposals)),
        });
    }

    found
}

/// An open PR for an item other than the finished one the workspace is named for.
fn other_item_pr(facts: &WorkspaceFacts) -> Option<&PrFact> {
    if !ItemFact::done(facts.named.as_ref()) {
        return None;
    }
    let named = facts.named.as_ref().map(|fact| fact.id.as_str());

    facts
        .repos
        .iter()
        .filter_map(|repo| repo.pr.as_ref())
        .find(|pr| pr.state == PrState::Open && pr.item.is_some() && pr.item.as_deref() != named)
}

/// Why `facts` is finished, or none when it is not.
fn finished_reason(facts: &WorkspaceFacts) -> Option<Reason> {
    let claimed: Vec<&RepoFacts> = facts.repos.iter().filter(|repo| repo.claimed()).collect();

    // a stack is finished only when every one of its layers has merged
    if facts.repos.is_empty()
        || facts
            .repos
            .iter()
            .any(|repo| repo.stack == StackState::Unfinished)
    {
        return None;
    }

    if !claimed.is_empty()
        && claimed.iter().all(|repo| {
            repo.pr
                .as_ref()
                .is_some_and(|pr| pr.state == PrState::Merged)
        })
    {
        return Some(Reason::Merged);
    }

    if facts
        .repos
        .iter()
        .any(|repo| repo.prs().any(|pr| pr.state == PrState::Open))
    {
        return None;
    }

    if !claimed.is_empty()
        && claimed
            .iter()
            .all(|repo| repo.prs().any(|pr| pr.state == PrState::Merged))
    {
        return Some(Reason::MergedByItem);
    }

    if ItemFact::done(facts.item.as_ref())
        || (facts.item.is_none() && ItemFact::done(facts.named.as_ref()))
    {
        return Some(Reason::ItemDone);
    }

    let idle_task = !claimed.is_empty()
        && claimed
            .iter()
            .all(|repo| repo.kind == ClaimKind::Task && repo.prs().next().is_none())
        && facts.repos.iter().all(|repo| repo.ahead == 0)
        && facts.agent_at_rest;

    idle_task.then_some(Reason::TaskIdle)
}

fn never_started(facts: &WorkspaceFacts) -> bool {
    !facts.repos.is_empty()
        && facts.repos.iter().all(|repo| {
            repo.stack == StackState::Alone && repo.ahead == 0 && repo.prs().next().is_none()
        })
}

/// Whether the agent's mark still describes the workspace: every repo it names is at the recorded commit with no PR.
fn mark_live(facts: &WorkspaceFacts) -> bool {
    let Some(heads) = facts
        .mark
        .as_ref()
        .and_then(|mark| mark.get("heads"))
        .and_then(Value::as_object)
        .filter(|named| !named.is_empty() || facts.repos.is_empty())
    else {
        return false;
    };

    heads.iter().all(|(repo, sha)| {
        facts
            .repos
            .iter()
            .find(|found| &found.repo == repo)
            .is_some_and(|found| {
                found.sha.is_some()
                    && found.sha.as_deref() == sha.as_str()
                    && found.prs().next().is_none()
            })
    })
}

/// Whether the sweep's mark still describes the workspace: every repo it names is at the recorded commit.
fn marked_live(facts: &WorkspaceFacts) -> bool {
    let Some(heads) = facts
        .marked
        .as_ref()
        .and_then(|mark| mark.get("heads"))
        .and_then(Value::as_object)
        .filter(|named| !named.is_empty())
    else {
        return false;
    };

    heads.iter().all(|(repo, sha)| {
        facts
            .repos
            .iter()
            .find(|found| &found.repo == repo)
            .is_some_and(|found| found.sha.is_some() && found.sha.as_deref() == sha.as_str())
    })
}

/// One line for the report: the reason, then the follow-up items.
fn mark_text(mark: &Value) -> String {
    let reason = mark
        .get("reason")
        .and_then(Value::as_str)
        .unwrap_or_default();
    let items: Vec<&str> = mark
        .get("items")
        .and_then(Value::as_array)
        .map_or_default(|listed| listed.iter().filter_map(Value::as_str).collect());

    if items.is_empty() {
        reason.to_owned()
    } else {
        format!("{reason} (filed {})", items.join(", "))
    }
}

fn summary_of(reason: Reason, facts: &WorkspaceFacts) -> String {
    let id_of = |fact: Option<&ItemFact>| fact.map(|found| found.id.clone());
    let item = facts.item.as_ref().or(facts.named.as_ref());

    match reason {
        Reason::Merged => "every claimed PR has merged".to_owned(),
        Reason::MergedByItem => format!(
            "a PR for {} merged from another branch, so none was recorded here",
            id_of(item).unwrap_or_else(|| "its item".to_owned())
        ),
        Reason::ItemDone => format!(
            "{} is done and no PR is open",
            id_of(item).unwrap_or_else(|| "undefined".to_owned())
        ),
        Reason::TaskIdle => "task branch with no PR and no commits, session at rest".to_owned(),
        Reason::Orphan => "folder on disk that overbridge does not track".to_owned(),
        Reason::HoldsOtherItem => {
            let pr = other_item_pr(facts);

            format!(
                "{} is done, but the workspace holds {}'s open PR #{}",
                id_of(facts.named.as_ref()).unwrap_or_default(),
                pr.and_then(|found| found.item.clone()).unwrap_or_default(),
                pr.map_or_default(|found| found.number.to_string())
            )
        }
        Reason::NeverStarted => format!(
            "no commits and no PR{}",
            id_of(item).map_or_else(String::new, |id| format!("; {id} is not done"))
        ),
        Reason::AgentRecommended => format!(
            "agent recommends cleanup: {}",
            facts
                .mark
                .as_ref()
                .map_or_else(|| "no reason given".to_owned(), mark_text)
        ),
        Reason::Marked => format!(
            "the sweep marked it for removal ({})",
            facts
                .marked
                .as_ref()
                .and_then(|mark| mark.get("cause"))
                .and_then(Value::as_str)
                .unwrap_or("unknown cause")
        ),
        Reason::InProgress => "work in progress".to_owned(),
        Reason::Unreadable => format!("could not be read: {}", facts.problems.join("; ")),
    }
}

/// Decide one workspace. Unsaved work or a running session turns a removal into a review, never the other way round.
pub(crate) fn classify(facts: &WorkspaceFacts) -> Finding {
    let blockers = blockers_of(facts);
    let found = |verdict, reason| Finding {
        summary: summary_of(reason, facts),
        facts: facts.clone(),
        verdict,
        reason,
        blockers: blockers.clone(),
    };
    let remove_or_review = |reason| {
        found(
            if blockers.is_empty() {
                Verdict::Remove
            } else {
                Verdict::Review
            },
            reason,
        )
    };

    if !facts.problems.is_empty() {
        return found(Verdict::Keep, Reason::Unreadable);
    }

    if facts.orphan {
        return remove_or_review(Reason::Orphan);
    }

    if other_item_pr(facts).is_some() {
        return found(Verdict::Rebind, Reason::HoldsOtherItem);
    }

    if marked_live(facts) {
        return remove_or_review(Reason::Marked);
    }

    if let Some(reason) = finished_reason(facts) {
        return remove_or_review(reason);
    }

    // the agent's own word that it ended with nothing to ship; unsaved work still sends it to review
    if mark_live(facts) {
        return remove_or_review(Reason::AgentRecommended);
    }

    if never_started(facts) && blockers.is_empty() {
        return found(Verdict::Ask, Reason::NeverStarted);
    }

    found(Verdict::Keep, Reason::InProgress)
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;
    use rstest::rstest;

    use super::*;

    fn repo(stack: StackState, pr: Option<PrState>) -> RepoFacts {
        RepoFacts {
            repo: "app".to_owned(),
            claim: Some("task/x".to_owned()),
            head: Some("task/x".to_owned()),
            sha: Some("abc".to_owned()),
            kind: ClaimKind::Task,
            stack,
            dirty: false,
            ahead: 3,
            unpushed: false,
            leftover: Vec::new(),
            stashes: 0,
            pr: pr.map(|state| PrFact {
                number: 7,
                state,
                branch: "task/x".to_owned(),
                url: "u".to_owned(),
                item: None,
                head_sha: None,
            }),
            item_prs: Vec::new(),
        }
    }

    fn facts(repos: Vec<RepoFacts>, at_rest: bool) -> WorkspaceFacts {
        WorkspaceFacts {
            ws: "w1".to_owned(),
            orphan: false,
            repos,
            item: None,
            named: None,
            mark: None,
            marked: None,
            agent: Some("done".to_owned()),
            agent_at_rest: at_rest,
            stray_files: Vec::new(),
            open_proposals: 0,
            problems: Vec::new(),
        }
    }

    #[rstest]
    #[case::open_pr(
        facts(vec![repo(StackState::Alone, Some(PrState::Open))], true),
        "w1: keep (in-progress): work in progress\n  kept: app: PR #7 is still open\n"
    )]
    #[case::stack_layer(
        facts(vec![repo(StackState::Unfinished, Some(PrState::Merged))], true),
        "w1: keep (in-progress): work in progress\n  kept: app: another layer of its stack has no merged PR\n"
    )]
    #[case::no_pr(
        facts(vec![repo(StackState::Alone, None)], true),
        "w1: keep (in-progress): work in progress\n  kept: app: no PR for task/x\n"
    )]
    #[case::live_agent(
        facts(vec![repo(StackState::Alone, Some(PrState::Merged))], false),
        "w1: review (merged): every claimed PR has merged\n  kept: agent live (done)\n"
    )]
    #[case::unpushed(
        facts(vec![RepoFacts { unpushed: true, ..repo(StackState::Alone, Some(PrState::Merged)) }], true),
        "w1: review (merged): every claimed PR has merged\n  kept: app: unpushed commits not in a merged PR (3 ahead of the default branch)\n"
    )]
    #[case::removable(
        facts(vec![repo(StackState::Alone, Some(PrState::Merged))], true),
        "w1: remove (merged): every claimed PR has merged\n  nothing holds it back\n"
    )]
    fn explain_says_why_a_workspace_is_kept(#[case] input: WorkspaceFacts, #[case] want: &str) {
        assert_eq!(explain(&classify(&input)), want);
    }

    #[rstest]
    #[case::merged(Some(PrState::Merged), "w1: remove (merged)")]
    #[case::open(Some(PrState::Open), "proposals: 2 waiting for review")]
    fn open_proposals_hold_only_unmerged_work(#[case] pr: Option<PrState>, #[case] want: &str) {
        let input = WorkspaceFacts {
            open_proposals: 2,
            ..facts(vec![repo(StackState::Alone, pr)], true)
        };

        assert!(explain(&classify(&input)).contains(want));
    }

    #[test]
    fn open_proposals_hold_work_merged_from_another_branch() {
        let mut claimed = repo(StackState::Alone, Some(PrState::Closed));
        claimed.item_prs = repo(StackState::Alone, Some(PrState::Merged))
            .pr
            .into_iter()
            .collect();
        let input = WorkspaceFacts {
            open_proposals: 2,
            ..facts(vec![claimed], true)
        };

        assert!(explain(&classify(&input)).contains("proposals: 2 waiting for review"));
    }

    #[rstest]
    #[case::no_repo(Vec::new(), "w1: remove (agent-recommended)")]
    #[case::repo_added(vec![repo(StackState::Alone, None)], "w1: keep (in-progress)")]
    fn a_mark_with_no_heads_lasts_while_no_repo_is_held(
        #[case] repos: Vec<RepoFacts>,
        #[case] want: &str,
    ) {
        let input = WorkspaceFacts {
            mark: Some(serde_json::json!({"reason": "filed", "at": "t", "heads": {}})),
            ..facts(repos, true)
        };

        assert!(explain(&classify(&input)).starts_with(want));
    }

    #[rstest]
    #[case::plain_merged(
        repo(StackState::Alone, Some(PrState::Merged)),
        true,
        "remove",
        "merged"
    )]
    #[case::stack_all_merged(
        repo(StackState::Merged, Some(PrState::Merged)),
        true,
        "remove",
        "merged"
    )]
    #[case::stack_layer_open(
        repo(StackState::Unfinished, Some(PrState::Merged)),
        true,
        "keep",
        "in-progress"
    )]
    #[case::own_pr_open(
        repo(StackState::Merged, Some(PrState::Open)),
        true,
        "keep",
        "in-progress"
    )]
    #[case::live_agent(
        repo(StackState::Merged, Some(PrState::Merged)),
        false,
        "review",
        "merged"
    )]
    fn a_stack_is_finished_only_when_every_layer_merged(
        #[case] one: RepoFacts,
        #[case] at_rest: bool,
        #[case] verdict: &str,
        #[case] reason: &str,
    ) {
        let found = classify(&facts(vec![one], at_rest));

        assert_eq!(
            (found.verdict.word(), found.reason.word()),
            (verdict, reason)
        );
    }
}
