//! Keep the tracker in step with what workspaces claim: a claimed item is assigned to the user and given its configured
//! fields and labels, and its status (on GitHub, the board's) follows the claim and its PRs. Only a change of stage writes, so a status a person sets by hand
//! stands.

use ob_shellview::Vocabulary;
use std::cell::RefCell;
use std::collections::BTreeMap;
use std::path::Path;

use ob_automation::{Log, Note};
use ob_env::Env;
use ob_git::worktree::Cli as GitCli;
use ob_proto::state_view::{self, StateError, Workspaces};
use ob_refresh::gh_facts;
use ob_refresh::worklist_values::Values;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::pm::{Edit, JiraSync, Proc, Provider, Rest, RouteFile, Settings, fill, set_status};

/// How long a claim whose write failed waits before the next try.
const RETRY_MS: u64 = 60 * 60 * 1000;

/// Where a claimed issue stands.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
enum Stage {
    InProgress,
    InReview,
    Done,
}

impl Stage {
    /// The `sync.status` key that names this stage's option.
    const fn key(self) -> &'static str {
        match self {
            Self::InProgress => "inProgress",
            Self::InReview => "inReview",
            Self::Done => "done",
        }
    }
}

/// The statuses of the stages after the one named `option`: a ticket there is past it. `todo` is a move back from
/// in progress, so it leaves a ticket at any later stage where it is.
fn later_than<'board>(board: &'board Value, option: &str) -> Vec<&'board str> {
    let name = |key: &str| board.get(key).and_then(Value::as_str);
    let option = if name("todo") == Some(option) {
        name(Stage::InProgress.key()).unwrap_or(option)
    } else {
        option
    };

    [Stage::InProgress, Stage::InReview, Stage::Done]
        .iter()
        .map(|stage| board.get(stage.key()).and_then(Value::as_str))
        .skip_while(|stage| *stage != Some(option))
        .skip(1)
        .flatten()
        .collect()
}

/// The stage the claim's PR facts show; none when they cannot say, which leaves the Status alone.
fn stage_of(top: Option<&Value>, repo: &str, branch: &str, has_pr: bool) -> Option<Stage> {
    // facts read for another branch say nothing about this claim
    let top = top.filter(|top| {
        top.get("branches")
            .and_then(|held| held.get(repo))
            .and_then(Value::as_str)
            == Some(branch)
    });
    let flag = |key: &str| top.and_then(|top| top.get(key)) == Some(&Value::Bool(true));
    let merged = top
        .and_then(|top| top.get("merged"))
        .is_some_and(|heads| heads.get(repo).is_some());

    match (merged, has_pr, flag("draftOnly"), flag("prsOpen")) {
        (true, ..) => Some(Stage::Done),
        (false, false, ..) | (false, true, true, _) => Some(Stage::InProgress),
        (false, true, false, true) => Some(Stage::InReview),
        (false, true, false, false) => None,
    }
}

/// A repo a workspace holds on a branch.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
struct Claim {
    ws: String,
    repo: String,
    branch: String,
    /// A PR is recorded for the branch.
    #[serde(default)]
    pr: bool,
}

/// A claim whose repo asks for something to be written.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Wanted {
    claim: Claim,
    id: String,
    jira: bool,
    assign: bool,
    /// The resolved `sync.status` block.
    board: Option<Value>,
    /// The resolved `sync` block, when it names fields or labels to give a claimed ticket.
    fill: Option<Value>,
    stage: Option<Stage>,
}

/// What overbridge did for one claim, kept in `<meta>/tracker.json`. It holds all a release needs, since the worktree is
/// gone by then.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
struct Entry {
    claim: Claim,
    id: String,
    jira: bool,
    /// The issue's `owner/name`, or the Jira server.
    slug: Option<String>,
    board: Option<Value>,
    /// Whether overbridge added the assignee, so may take it off; none until assignment was tried.
    assigned: Option<bool>,
    /// The fields and labels were given.
    filled: bool,
    /// The stage last written.
    stage: Option<Stage>,
    /// The write failed; try again from this time.
    retry_at: Option<u64>,
}

type Ledger = BTreeMap<String, Entry>;

/// Giving a claimed ticket its fields and labels, apart from the other writes so neither port grows too wide.
trait Fill {
    fn fill(&mut self, entry: &Entry, sync: &Value) -> Option<()>;
}

/// The writes, behind a port; `None` is a failure the implementation has logged.
trait Effects: Fill {
    fn slug(&mut self, entry: &Entry) -> Option<String>;
    /// Assign the user; whether this call added them.
    fn assign(&mut self, entry: &Entry) -> Option<bool>;
    fn unassign(&mut self, entry: &Entry) -> Option<()>;
    /// Whether the issue is still open.
    fn open(&mut self, entry: &Entry) -> Option<bool>;
    fn status(&mut self, entry: &Entry, option: &str) -> Option<()>;
}

/// The issue a write changed, for the caller to drop from the GitHub cache.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Written {
    pub repo: String,
    pub number: String,
}

fn option<'board>(entry: &'board Entry, key: &str) -> Option<&'board str> {
    entry.board.as_ref()?.get(key)?.as_str()
}

/// Bring one claim's entry up to date; false when a write failed.
fn apply(entry: &mut Entry, wanted: &Wanted, effects: &mut impl Effects) -> bool {
    if entry.slug.is_none() {
        entry.slug = effects.slug(entry);
    }

    if entry.slug.is_none() {
        return false;
    }

    let assigned = !wanted.assign || entry.assigned.is_some() || {
        entry.assigned = effects.assign(entry);
        entry.assigned.is_some()
    };
    if let Some(sync) = wanted.fill.as_ref().filter(|_| !entry.filled) {
        entry.filled = effects.fill(entry, sync).is_some();
    }
    let filled = wanted.fill.is_none() || entry.filled;
    // a refused assignment must not hold back the status
    let moved = move_status(entry, wanted.stage, effects);

    assigned && filled && moved
}

/// Write the status of a stage not written yet; false when that failed.
fn move_status(entry: &mut Entry, stage: Option<Stage>, effects: &mut impl Effects) -> bool {
    let Some(stage) = stage.filter(|stage| entry.stage != Some(*stage)) else {
        return true;
    };
    let Some(name) = option(entry, stage.key()).map(str::to_owned) else {
        return true;
    };
    let wrote = effects.status(entry, &name).is_some();

    if wrote {
        entry.stage = Some(stage);
    }

    wrote
}

/// Undo what overbridge wrote for a claim released without a PR; false when a write failed. A closed issue is left alone.
fn release(entry: &mut Entry, effects: &mut impl Effects) -> bool {
    let todo = option(entry, "todo")
        .filter(|_| entry.stage == Some(Stage::InProgress))
        .map(str::to_owned);

    if entry.assigned != Some(true) && todo.is_none() {
        return true;
    }

    match effects.open(entry) {
        None => false,
        Some(false) => true,
        Some(true) => undo(entry, todo.as_deref(), effects),
    }
}

fn undo(entry: &mut Entry, todo: Option<&str>, effects: &mut impl Effects) -> bool {
    if entry.assigned == Some(true) {
        if effects.unassign(entry).is_none() {
            return false;
        }
        entry.assigned = Some(false);
    }

    todo.is_none_or(|todo| effects.status(entry, todo).is_some())
}

/// The next ledger. `claimed` is every claim of every workspace, so one that is merely skipped keeps its entry.
fn advance(
    wanted: &[Wanted],
    claimed: &[Claim],
    ledger: &Ledger,
    now_ms: u64,
    effects: &mut impl Effects,
) -> Ledger {
    let still_claimed = |held: &Claim| {
        claimed.iter().any(|claim| {
            (&claim.ws, &claim.repo, &claim.branch) == (&held.ws, &held.repo, &held.branch)
        })
    };
    let mut next: Ledger = BTreeMap::new();

    for item in wanted
        .iter()
        .filter(|item| item.assign || item.board.is_some() || item.fill.is_some())
    {
        let key = format!("{}/{}#{}", item.claim.ws, item.claim.repo, item.id);
        // a claim that moved to another workspace takes what was written for it along
        let held = ledger.get(&key).or_else(|| {
            ledger.values().find(|held| {
                held.claim.repo == item.claim.repo
                    && held.id == item.id
                    && !still_claimed(&held.claim)
            })
        });
        let entry = update(held.cloned().unwrap_or_default(), item, now_ms, effects);
        next.insert(key, entry);
    }

    for (key, held) in ledger {
        if next.contains_key(key) {
            continue;
        }
        let off = wanted.iter().any(|item| {
            (&item.claim.ws, &item.claim.repo, &item.id)
                == (&held.claim.ws, &held.claim.repo, &held.id)
        });
        // a claim not yet visited holds the issue as much as one already in the next ledger
        let holders = ledger
            .values()
            .filter(|other| still_claimed(&other.claim))
            .chain(next.values());
        let holder = holding(holders.filter(|other| other.claim != held.claim), held);
        let kept = if off {
            None
        } else if still_claimed(&held.claim) {
            Some(held.clone())
        } else if let Some(owned) = holder {
            // kept while no other holder knows obd added the assignee, so it still comes off
            (!owned && held.assigned == Some(true) && !held.claim.pr).then(|| held.clone())
        } else {
            let_go(held, now_ms, effects)
        };
        next.extend(kept.map(|entry| (key.clone(), entry)));
    }

    next
}

/// Whether another entry holds the issue of `held`, and if so whether one of them records the added assignee.
fn holding<'ledger>(others: impl Iterator<Item = &'ledger Entry>, held: &Entry) -> Option<bool> {
    others
        .filter(|other| (&other.slug, &other.id) == (&held.slug, &held.id))
        .map(|other| other.assigned == Some(true))
        .reduce(|one, two| one || two)
}

fn waiting(entry: &Entry, now_ms: u64) -> bool {
    entry.retry_at.is_some_and(|at| now_ms < at)
}

/// The entry of a claim that asks for writes, brought up to date.
fn update(mut entry: Entry, item: &Wanted, now_ms: u64, effects: &mut impl Effects) -> Entry {
    entry.id.clone_from(&item.id);
    entry.jira = item.jira;
    entry.board.clone_from(&item.board);
    entry.assigned = entry.assigned.filter(|_| item.assign);
    // a PR once recorded stays one: a release after it is not "without a PR"
    entry.claim = Claim {
        pr: entry.claim.pr || item.claim.pr,
        ..item.claim.clone()
    };

    if !waiting(&entry, now_ms) {
        entry.retry_at =
            (!apply(&mut entry, item, effects)).then(|| now_ms.saturating_add(RETRY_MS));
    }

    entry
}

/// What is left of a released claim's entry: none once nothing more is owed.
fn let_go(held: &Entry, now_ms: u64, effects: &mut impl Effects) -> Option<Entry> {
    if held.claim.pr {
        return None;
    }
    let mut entry = held.clone();

    if waiting(held, now_ms) {
        return Some(entry);
    }
    entry.retry_at = Some(now_ms.saturating_add(RETRY_MS));

    (!release(&mut entry, effects)).then_some(entry)
}

/// Every claim of every workspace, and whether that workspace does its own work: admin, review, iceboxed and leaving ones
/// are written for by no one.
fn claims(state: &Value) -> Result<Vec<(Claim, bool)>, StateError> {
    let claims = Workspaces::of(state)?
        .all()?
        .into_iter()
        .map(|record| {
            let working = ["admin", "review", "iceboxed", "removing"]
                .iter()
                .all(|flag| {
                    matches!(
                        record.fields().get(*flag),
                        None | Some(Value::Null | Value::Bool(false))
                    )
                });

            record
                .claims()?
                .into_iter()
                .filter_map(|held| claim_of(record.name(), held).transpose())
                .map(|claim| claim.map(|claim| (claim, working)))
                .collect::<Result<Vec<_>, _>>()
        })
        .collect::<Result<Vec<_>, StateError>>()?;

    Ok(claims.concat())
}

/// The claim `ws` holds in `held`; none when it names no branch.
fn claim_of(ws: &str, held: state_view::Claim<'_>) -> Result<Option<Claim>, StateError> {
    let pr = held.pr()?.is_some();
    let Some(branch) = held.branch()?.filter(|name| !name.is_empty()) else {
        return Ok(None);
    };

    Ok(Some(Claim {
        ws: ws.to_owned(),
        repo: held.repo().to_owned(),
        branch: branch.to_owned(),
        pr,
    }))
}

/// The claim's item, when its repo's resolved config can be read; with syncing off it asks for no write.
fn wanted(env: &Env, claim: Claim, top: Option<&Value>) -> Option<Wanted> {
    let dir = env.root.join(&claim.ws).join(&claim.repo);
    let config = dir
        .is_dir()
        .then(|| ob_config_run::config_get::resolve(env, &GitCli, Some(&dir.to_string_lossy())))
        .flatten()?;
    let block = config.get("projectManagement")?;
    let sync = block.get("sync");
    let id = ob_config::item_id_of(Some(block), Some(&claim.branch));

    (!id.is_empty()).then(|| Wanted {
        assign: sync.and_then(|sync| sync.get("assign")) == Some(&Value::Bool(true)),
        board: sync.and_then(|sync| sync.get("status")).cloned(),
        fill: sync
            .filter(|sync| sync.get("fields").is_some() || sync.get("labels").is_some())
            .cloned(),
        stage: stage_of(top, &claim.repo, &claim.branch, claim.pr),
        claim,
        id,
        jira: block.get("name").and_then(Value::as_str) == Some("jira"),
    })
}

/// The real writes: `gh` in the claim's worktree (or at the root once that is gone), or the Jira REST API.
struct Gh<'run> {
    env: &'run Env,
    log: Log,
    now_ms: u64,
    written: Vec<Written>,
}

impl Gh<'_> {
    fn note(entry: &Entry, note: Note<'_>, log: &Log) {
        let target = format!("#{}", entry.id);
        log.note(
            &note
                .ws(&entry.claim.ws)
                .repo(&entry.claim.repo)
                .target(&target),
        );
    }

    /// Run `work` on the entry's provider and log how it went; `done` gives the reason to log when it wrote.
    fn with<Out>(
        &mut self,
        entry: &Entry,
        action: &'static str,
        work: impl FnOnce(&Provider<'_>, &Proc<'_>) -> Result<Out, String>,
        done: impl FnOnce(&Out) -> Option<String>,
    ) -> Option<Out> {
        let worktree = self.env.root.join(&entry.claim.ws).join(&entry.claim.repo);
        let dir = if worktree.is_dir() {
            worktree
        } else {
            self.env.root.clone()
        };
        let proc = Proc(&dir);
        // without a slug yet, the repo is read from the worktree's own config and remote
        let block = entry.slug.as_ref().map_or_else(
            || {
                ob_config_run::config_get::resolve(self.env, &GitCli, Some(&dir.to_string_lossy()))
                    .and_then(|config| config.get("projectManagement").cloned())
                    .unwrap_or(Value::Null)
            },
            |slug| json!({"name": "github", "project": slug}),
        );
        let answer = Settings::from_json(&block)
            .ok_or_else(|| "project-management names no tracker".to_owned())
            .and_then(|settings| Provider::new(settings, &proc).map_err(|refusal| refusal.0))
            .and_then(|provider| work(&provider, &proc));

        self.settle(entry, action, answer, done)
    }

    /// Run `work` on the Jira server of jira-cli's config, and log how it went.
    fn jira<Out>(
        &mut self,
        entry: &Entry,
        action: &'static str,
        work: impl FnOnce(&JiraSync<'_>, &str, Option<u64>) -> Result<Out, String>,
        done: impl FnOnce(&Out) -> Option<String>,
    ) -> Option<Out> {
        let answer = Rest::load(&|key: &str| std::env::var(key).ok()).and_then(|rest| {
            if entry
                .slug
                .as_ref()
                .is_some_and(|held| held != rest.server())
            {
                return Err(
                    "jira: jira-cli now points at another server than this claim's".to_owned(),
                );
            }
            let routes = RouteFile {
                path: self.env.meta().join("jira-transitions.json"),
                server: rest.server().to_owned(),
                failed: RefCell::default(),
            };
            let out = work(
                &JiraSync {
                    api: &rest,
                    routes: &routes,
                },
                rest.server(),
                rest.board(),
            );

            if let Some(why) = routes.failed.take() {
                Self::note(entry, Note::idle(("tracker", "routes"), &why), &self.log);
            }

            out
        });

        self.settle(entry, action, answer, done)
    }

    /// Log a write or its failure, and keep what the GitHub cache must drop.
    fn settle<Out>(
        &mut self,
        entry: &Entry,
        action: &'static str,
        answer: Result<Out, String>,
        done: impl FnOnce(&Out) -> Option<String>,
    ) -> Option<Out> {
        match answer {
            Ok(out) => {
                if let Some(reason) = done(&out) {
                    Self::note(entry, Note::done(("tracker", action), &reason), &self.log);
                    let github = entry.slug.clone().filter(|_| !entry.jira);
                    self.written.extend(github.map(|repo| Written {
                        repo,
                        number: entry.id.clone(),
                    }));
                }
                Some(out)
            }
            Err(why) => {
                Self::note(entry, Note::idle(("tracker", action), &why), &self.log);
                None
            }
        }
    }
}

impl Fill for Gh<'_> {
    // config gives a GitHub repo no fields or labels, so this is only ever a Jira ticket
    fn fill(&mut self, entry: &Entry, sync: &Value) -> Option<()> {
        self.jira(
            entry,
            "fill",
            |jira, _, board| fill(jira.api, &entry.id, sync, board),
            |_| Some("filled its blank fields and labels".to_owned()),
        )
        .map(|skipped| {
            for why in skipped {
                Self::note(entry, Note::idle(("tracker", "fill"), &why), &self.log);
            }
        })
    }
}

impl Effects for Gh<'_> {
    fn slug(&mut self, entry: &Entry) -> Option<String> {
        if entry.jira {
            return self.jira(
                entry,
                "read",
                |_, server, _| Ok(server.to_owned()),
                |_| None,
            );
        }

        self.with(
            entry,
            "read",
            |provider, _| provider.repo().map_err(|refusal| refusal.0),
            |_| None,
        )
    }

    fn assign(&mut self, entry: &Entry) -> Option<bool> {
        let claimed = |added: &bool| added.then(|| "a workspace claimed it".to_owned());

        if entry.jira {
            return self.jira(
                entry,
                "assign",
                |jira, _, _| jira.assign(&entry.id),
                claimed,
            );
        }
        let meta = self.env.meta();
        let now = i64::try_from(self.now_ms).unwrap_or(i64::MAX);

        self.with(
            entry,
            "assign",
            |provider, proc| {
                let login = gh_facts::login(
                    &Values::new(&meta),
                    &|key: &str| std::env::var(key).ok(),
                    now,
                    |args| {
                        let said = super::pm::Cli::run(proc, "gh", args);
                        said.ok.then_some(said.stdout)
                    },
                )
                .ok_or("cannot read your GitHub login")?;

                provider
                    .assign_issue(&entry.id, &login)
                    .map_err(|refusal| refusal.0)
            },
            claimed,
        )
    }

    fn open(&mut self, entry: &Entry) -> Option<bool> {
        if entry.jira {
            return self.jira(
                entry,
                "read",
                |jira, _, _| jira.is_open(&entry.id),
                |_| None,
            );
        }

        self.with(
            entry,
            "read",
            |provider, _| provider.is_open(&entry.id).map_err(|refusal| refusal.0),
            |_| None,
        )
    }

    fn unassign(&mut self, entry: &Entry) -> Option<()> {
        let released = |(): &()| Some("released without a PR".to_owned());

        if entry.jira {
            return self.jira(
                entry,
                "unassign",
                |jira, _, _| jira.unassign(&entry.id),
                released,
            );
        }
        let edit = Edit {
            remove_assignees: vec!["@me".to_owned()],
            ..Edit::default()
        };

        self.with(
            entry,
            "unassign",
            |provider, _| {
                provider
                    .edit_item(&entry.id, &edit)
                    .map_err(|refusal| refusal.0)
            },
            released,
        )
    }

    fn status(&mut self, entry: &Entry, option: &str) -> Option<()> {
        let reason = format!("set the status to {option}");

        if entry.jira {
            let later = later_than(entry.board.as_ref()?, option);

            return self
                .jira(
                    entry,
                    "status",
                    |jira, _, _| jira.move_to(&entry.id, option, &later),
                    |moved| moved.then_some(reason),
                )
                .map(drop);
        }
        let board = entry.board.as_ref()?.get("project")?.as_str()?.to_owned();

        self.with(
            entry,
            "status",
            |provider, _| {
                set_status(provider, &entry.id, &board, option).map_err(|refusal| refusal.0)
            },
            |()| Some(reason),
        )
    }
}

/// Write what the claims of the root at `root` changed since last time; `top` is a workspace's held top cache. Every
/// write and failure goes to the automation log.
#[must_use]
pub fn sync_tracker(
    root: &Path,
    now_ms: u64,
    top: &dyn Fn(&str) -> Option<Value>,
    vocabulary: Vocabulary,
) -> Vec<Written> {
    let env = Env {
        root: root.to_path_buf(),
        cwd: root.to_path_buf(),
        name: None,
        vocabulary,
    };
    let meta = env.meta();
    let read = |name: &str| std::fs::read_to_string(meta.join(name)).ok();
    let held = state_view::read(std::fs::read_to_string(meta.join("state.json")))
        .and_then(|state| state.as_ref().map(claims).transpose());
    let held = match held {
        Ok(Some(held)) => held,
        Ok(None) => return Vec::new(),
        // a claim that cannot be read is not a released one, so nothing is written
        Err(fault) => {
            ob_automation::root_log(root, &meta)
                .note(&Note::idle(("tracker", "state"), &fault.to_string()));

            return Vec::new();
        }
    };
    let ledger: Ledger = read("tracker.json")
        .and_then(|text| serde_json::from_str(&text).ok())
        .unwrap_or_default();
    let (claimed, working): (Vec<Claim>, Vec<bool>) = held.into_iter().unzip();
    let wanted: Vec<Wanted> = claimed
        .iter()
        .zip(working)
        .filter(|(_, working)| *working)
        .filter_map(|(claim, _)| wanted(&env, claim.clone(), top(&claim.ws).as_ref()))
        .collect();
    let mut effects = Gh {
        env: &env,
        log: ob_automation::root_log(root, &meta),
        now_ms,
        written: Vec::new(),
    };
    let next = advance(&wanted, &claimed, &ledger, now_ms, &mut effects);

    if next != ledger
        && let Err(err) = ob_fs::write_json(&meta.join("tracker.json"), &next)
    {
        effects
            .log
            .note(&Note::idle(("tracker", "ledger"), &err.to_string()));
    }

    effects.written
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;
    use rstest::rstest;
    use serde_json::json;

    use super::*;

    /// Records each write; `fail` makes every write fail.
    #[derive(Default)]
    struct Fake {
        calls: Vec<String>,
        fail: bool,
        fail_assign: bool,
        closed: bool,
    }

    impl Fake {
        fn call<Out>(&mut self, what: String, out: Out) -> Option<Out> {
            self.calls.push(what);
            (!self.fail).then_some(out)
        }
    }

    impl Fill for Fake {
        fn fill(&mut self, _: &Entry, _: &Value) -> Option<()> {
            self.call("fill".into(), ())
        }
    }

    impl Effects for Fake {
        fn slug(&mut self, _: &Entry) -> Option<String> {
            Some("acme/app".to_owned())
        }
        fn assign(&mut self, _: &Entry) -> Option<bool> {
            self.call("assign".into(), true)
                .filter(|_| !self.fail_assign)
        }
        fn open(&mut self, _: &Entry) -> Option<bool> {
            Some(!self.closed)
        }
        fn unassign(&mut self, _: &Entry) -> Option<()> {
            self.call("unassign".into(), ())
        }
        fn status(&mut self, _: &Entry, option: &str) -> Option<()> {
            self.call(format!("status {option}"), ())
        }
    }

    fn claim(pr: bool) -> Claim {
        Claim {
            ws: "w".into(),
            repo: "app".into(),
            branch: "7-fix".into(),
            pr,
        }
    }

    fn item(stage: Option<Stage>, pr: bool) -> Wanted {
        Wanted {
            claim: claim(pr),
            id: "7".into(),
            jira: false,
            assign: true,
            board: Some(
                json!({"project": "acme/1", "todo": "Todo", "inProgress": "Doing", "inReview": "Review"}),
            ),
            fill: None,
            stage,
        }
    }

    fn off() -> Wanted {
        Wanted {
            assign: false,
            board: None,
            ..item(Some(Stage::InProgress), false)
        }
    }

    fn moved() -> Wanted {
        let mut item = item(Some(Stage::InProgress), false);
        item.claim.ws = "x".into();
        item
    }

    /// One pass per step over the same ledger; each step is the claimed item, or none once released.
    fn run(steps: &[Option<Wanted>], effects: &mut Fake) -> Ledger {
        steps.iter().fold(Ledger::new(), |ledger, step| {
            let claimed: Vec<Claim> = step.iter().map(|item| item.claim.clone()).collect();
            let wanted: Vec<Wanted> = step.iter().cloned().collect();

            advance(&wanted, &claimed, &ledger, 0, effects)
        })
    }

    #[rstest]
    #[case::claimed_once(&[item(Some(Stage::InProgress), false), item(Some(Stage::InProgress), false)].map(Some), &["assign", "status Doing"])]
    #[case::to_review(&[item(Some(Stage::InProgress), false), item(Some(Stage::InReview), true)].map(Some), &["assign", "status Doing", "status Review"])]
    #[case::unknown_facts(&[item(Some(Stage::InReview), true), item(None, true)].map(Some), &["assign", "status Review"])]
    #[case::unnamed_stage(&[item(Some(Stage::Done), true)].map(Some), &["assign"])]
    #[case::released_without_a_pr(&[Some(item(Some(Stage::InProgress), false)), None], &["assign", "status Doing", "unassign", "status Todo"])]
    #[case::released_with_a_pr(&[Some(item(Some(Stage::InReview), true)), None], &["assign", "status Review"])]
    #[case::turned_off(&[Some(item(Some(Stage::InProgress), false)), Some(off()), None], &["assign", "status Doing"])]
    #[case::moved_workspace(&[Some(item(Some(Stage::InProgress), false)), Some(moved()), None], &["assign", "status Doing", "unassign", "status Todo"])]
    fn writes_only_what_changed(#[case] steps: &[Option<Wanted>], #[case] calls: &[&str]) {
        let mut effects = Fake::default();

        run(steps, &mut effects);

        assert_eq!(effects.calls, calls);
    }

    #[rstest]
    #[case::in_progress("Doing", &["Review", "Shipped"])]
    #[case::back_to_todo("Todo", &["Review", "Shipped"])]
    #[case::done("Shipped", &[])]
    fn a_ticket_at_a_later_stage_is_past_the_move(#[case] option: &str, #[case] later: &[&str]) {
        let board =
            json!({"todo": "Todo", "inProgress": "Doing", "inReview": "Review", "done": "Shipped"});

        assert_eq!(later_than(&board, option), later);
    }

    #[test]
    fn a_closed_issue_is_left_alone() {
        let mut effects = Fake {
            closed: true,
            ..Fake::default()
        };

        run(
            &[Some(item(Some(Stage::InProgress), false)), None],
            &mut effects,
        );

        assert_eq!(effects.calls, ["assign", "status Doing"]);
    }

    #[test]
    fn a_refused_assignment_still_moves_the_status() {
        let mut effects = Fake {
            fail_assign: true,
            ..Fake::default()
        };

        run(&[Some(item(Some(Stage::InProgress), false))], &mut effects);

        assert_eq!(effects.calls, ["assign", "status Doing"]);
    }

    #[test]
    fn an_issue_another_claim_holds_is_not_undone() {
        let mut effects = Fake::default();
        let both = [item(Some(Stage::InProgress), false), moved()];
        let claimed = both.clone().map(|item| item.claim);
        let held = advance(&both, &claimed, &Ledger::new(), 0, &mut effects);
        effects.calls.clear();

        let kept = advance(&both[1..], &claimed[1..], &held, 0, &mut effects);

        assert_eq!(effects.calls, Vec::<String>::new());

        advance(&[], &[], &kept, 0, &mut effects);

        assert_eq!(effects.calls, ["unassign", "status Todo"]);
    }

    #[test]
    fn a_failed_write_waits_an_hour() {
        let mut effects = Fake {
            fail: true,
            ..Fake::default()
        };
        let wanted = [item(Some(Stage::InProgress), false)];
        let claimed = [claim(false)];

        let first = advance(&wanted, &claimed, &Ledger::new(), 0, &mut effects);
        let early = advance(&wanted, &claimed, &first, 3_599_999, &mut effects);
        advance(&wanted, &claimed, &early, 3_600_000, &mut effects);

        assert_eq!(
            effects.calls,
            ["assign", "status Doing", "assign", "status Doing"]
        );
    }

    #[test]
    fn a_skipped_workspace_keeps_its_entry() {
        let mut effects = Fake::default();
        let held = run(&[Some(item(Some(Stage::InProgress), false))], &mut effects);

        let next = advance(&[], &[claim(false)], &held, 0, &mut effects);

        assert_eq!((next, effects.calls.len()), (held, 2));
    }

    #[rstest]
    #[case::no_pr(json!({}), false, Some(Stage::InProgress))]
    #[case::open(json!({"prsOpen": true}), true, Some(Stage::InReview))]
    #[case::draft(json!({"prsOpen": true, "draftOnly": true}), true, Some(Stage::InProgress))]
    #[case::merged(json!({"prsOpen": false, "merged": {"app": "abc"}}), true, Some(Stage::Done))]
    #[case::unread(json!({"prsOpen": false}), true, None)]
    #[case::another_branch(json!({"branches": {"app": "6-old"}, "merged": {"app": "abc"}}), false, Some(Stage::InProgress))]
    fn the_stage_follows_the_pr_facts(
        #[case] top: Value,
        #[case] pr: bool,
        #[case] stage: Option<Stage>,
    ) {
        let mut facts = json!({"branches": {"app": "7-fix"}});
        facts
            .as_object_mut()
            .into_iter()
            .for_each(|facts| facts.extend(top.as_object().cloned().unwrap_or_default()));

        assert_eq!(stage_of(Some(&facts), "app", "7-fix", pr), stage);
    }

    #[rstest]
    #[case::record(json!({"a": 1}), "state.json: workspaces.a is a number, not a mapping")]
    #[case::claim(
        json!({"a": {"repos": {"app": "7-fix"}}}),
        "state.json: workspaces.a.repos.app is a string, not a mapping"
    )]
    #[case::branch(
        json!({"a": {"repos": {"app": {"branch": 7}}}}),
        "state.json: workspaces.a.repos.app.branch is a number, not a string"
    )]
    #[case::pr(
        json!({"a": {"repos": {"app": {"branch": "7-fix", "pr": "3"}}}}),
        "state.json: workspaces.a.repos.app.pr is a string, not a PR number"
    )]
    #[case::pr_without_a_branch(
        json!({"a": {"repos": {"app": {"branch": "", "pr": "3"}}}}),
        "state.json: workspaces.a.repos.app.pr is a string, not a PR number"
    )]
    fn a_damaged_claim_is_not_read_as_released(#[case] workspaces: Value, #[case] want: &str) {
        let state = json!({ "workspaces": workspaces });

        let got = claims(&state).map(drop).map_err(|fault| fault.to_string());

        assert_eq!(got, Err(want.to_owned()));
    }

    #[test]
    fn claims_say_which_workspaces_work() {
        let state = json!({"workspaces": {
            "a": {"repos": {"app": {"branch": "7-fix", "pr": 3}, "lib": {}}},
            "b": {"admin": true, "repos": {"app": {"branch": "8-x"}}},
            "d": {"iceboxed": "2026-01-01", "repos": {"app": {"branch": "10-x"}}},
        }});

        let held: Vec<_> = claims(&state)
            .unwrap()
            .into_iter()
            .map(|(claim, working)| (claim.ws, claim.pr, working))
            .collect();

        assert_eq!(
            held,
            [
                ("a".to_owned(), true, true),
                ("b".to_owned(), false, false),
                ("d".to_owned(), false, false)
            ]
        );
    }
}
