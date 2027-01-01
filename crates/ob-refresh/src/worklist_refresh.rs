//! `overbridge worklist refresh`: read every registered repo's board into the list obd holds.
//!
//! Input that cannot be judged (an odd config, a reply of an unexpected shape, a `gh` token in the environment) is refused before the list is handed over.

use std::collections::{BTreeSet, HashMap, HashSet};
use std::path::Path;

use ob_config::{ConfigError, RootLayers, load_root_layers, parse_yaml, resolve_config};
use ob_ids::{GithubRepo, RepoSlug};
use ob_prlist::Bots;
use ob_proto::gui::LevelMapping;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::refresh::{Asked, Exit, Server, ask};
use crate::worklist_board::{
    Columns, CommandRunner, Ctx, Fail, Project, Rows, Runner, Scope, add_hierarchy, github_login,
    github_rows, key_of, parse_project, project_rows, pull_rows,
};
use crate::worklist_jira::{follow_blocked, jira_rows, jql_of};
use crate::worklist_join::{UNJOINED, carry_joined, join_rows};
use crate::worklist_pr::{add_issue_facts, add_key_facts};
use crate::worklist_values::Values;
use crate::worklist_waits::Walk;
use ob_env::env::Env;
use ob_git::worktree::Git;

/// A repo's `project-management` block, as the resolved config holds it.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Pm {
    name: String,
    project: String,
    url: Option<String>,
    jql: Option<String>,
    scope: Option<Scope>,
    worklist_project: Option<String>,
    statuses: Option<Vec<String>>,
    /// Whether its issues and PRs may be joined into tickets.
    join: bool,
}

/// What the plan reads of one repo.
#[derive(Debug, Clone, PartialEq, Eq)]
struct RepoBoard {
    repo: String,
    url: String,
    pm: Option<Pm>,
    columns: Columns,
}

/// One board read.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Source {
    Github {
        repo: String,
        slug: String,
        columns: Columns,
        scope: Option<Scope>,
        project: Option<Project>,
        /// Whether to list its PRs, as a ticket system's rows may claim them.
        list_pulls: bool,
        join: bool,
    },
    Jira {
        project: String,
        repos: Vec<String>,
        filter: Option<String>,
        site: Option<String>,
        /// Set by a caller's choice; `worklist-scope` does not shape a Jira read.
        scope: Option<Scope>,
        /// The GitHub repos whose PRs may name its tickets: (repo, `owner/name`).
        slugs: Vec<(String, String)>,
    },
}

impl Source {
    fn name(&self) -> &str {
        match self {
            Self::Github { repo, .. } => repo,
            Self::Jira { project, .. } => project,
        }
    }
}

fn github_slug(url: &str, project: &str) -> Option<String> {
    url.parse::<GithubRepo>()
        .ok()
        .map(|repo| repo.to_string())
        .or_else(|| {
            project
                .parse::<RepoSlug>()
                .ok()
                .map(|slug| slug.to_string())
        })
}

/// Repos on one Jira project, filter and site: they share a read.
type JiraGroup<'a> = (
    (String, Option<String>, Option<String>),
    Vec<(&'a RepoBoard, &'a Pm)>,
);

/// the reads a refresh makes, and a note for each repo whose board could not be planned.
fn board_sources(repos: &[RepoBoard]) -> Result<(Vec<Source>, Vec<String>), Fail> {
    let with_pm: Vec<(&RepoBoard, &Pm)> = repos
        .iter()
        .filter_map(|result| result.pm.as_ref().map(|pm| (result, pm)))
        .collect();
    let github: Vec<(&RepoBoard, &Pm, Option<String>)> = with_pm
        .iter()
        .filter(|(_, pm)| pm.name == "github")
        .map(|(result, pm)| {
            let slug = github_slug(&result.url, &pm.project);

            (*result, *pm, slug)
        })
        .collect();
    let mut groups: Vec<JiraGroup<'_>> = Vec::new();

    for (result, pm) in with_pm.iter().filter(|(_, pm)| pm.name == "jira") {
        if !pm.project.is_ascii() {
            return Err(Fail::Unsupported);
        }
        let key = (pm.project.to_uppercase(), pm.jql.clone(), pm.url.clone());

        match groups.iter_mut().find(|(key_k, _)| *key_k == key) {
            Some((_, group)) => group.push((result, pm)),
            None => groups.push((key, vec![(result, pm)])),
        }
    }
    let mut sources = Vec::new();
    let mut cannot = Vec::new();
    let mut bad = Vec::new();

    for (result, pm, slug) in &github {
        let Some(slug) = slug else {
            cannot.push(format!(
                "{}: cannot tell the GitHub repo from {}",
                result.repo, result.url
            ));

            continue;
        };
        let owner = slug.split('/').next();
        let project = pm
            .worklist_project
            .as_deref()
            .filter(|pred| !pred.is_empty())
            .and_then(|spec| {
                let parsed = parse_project(spec, owner, pm.statuses.as_deref());

                if parsed.is_none() {
                    bad.push(format!("{}: bad worklist-project {spec}", result.repo));
                }

                parsed
            });

        sources.push(Source::Github {
            repo: result.repo.clone(),
            slug: slug.clone(),
            columns: result.columns.clone(),
            scope: pm.scope,
            project,
            list_pulls: false,
            join: pm.join,
        });
    }

    if !groups.is_empty() {
        for source in &mut sources {
            if let Source::Github {
                list_pulls, join, ..
            } = source
            {
                *list_pulls = *join;
            }
        }
    }

    for ((project, filter, site), group) in groups {
        sources.push(Source::Jira {
            slugs: group
                .iter()
                .filter(|(result, _)| result.pm.as_ref().is_some_and(|pm| pm.join))
                .filter_map(|(result, _)| {
                    result
                        .url
                        .parse::<GithubRepo>()
                        .ok()
                        .map(|repo| repo.to_string())
                        .map(|slug| (result.repo.clone(), slug))
                })
                .collect(),
            project,
            repos: group
                .iter()
                .map(|(result, _)| result.repo.clone())
                .collect(),
            filter,
            site: site.filter(|state| !state.is_empty()),
            scope: None,
        });
    }
    cannot.extend(bad);

    Ok((sources, cannot))
}

/// GitHub boards owned by one of `orgs` (any case); no orgs keeps all.
fn filter_by_org(sources: Vec<Source>, orgs: &[String]) -> Vec<Source> {
    if orgs.is_empty() {
        return sources;
    }
    let owners: HashSet<String> = orgs.iter().map(|opts| opts.to_lowercase()).collect();

    sources
        .into_iter()
        .filter(|state| match state {
            Source::Github { slug, .. } => {
                owners.contains(&slug.split('/').next().unwrap_or("").to_lowercase())
            }
            Source::Jira { .. } => true,
        })
        .collect()
}

/// What a plan's reads returned.
#[derive(Debug, Default, Clone, Serialize, Deserialize)]
pub struct Read {
    /// The work rows read.
    pub rows: Vec<Value>,
    /// What went wrong, one line per source.
    pub notes: Vec<String>,
    /// The repos whose read failed: their last good rows stay in the cache.
    pub failed: Vec<String>,
    /// The open PRs read beside a ticket system's rows.
    pub pulls: Vec<Value>,
    /// Why a PR or hierarchy read beside the rows failed; each is in `notes` too.
    pub partial: Vec<String>,
    /// The repos whose PRs were not read: their tickets keep the PR links they had.
    pub unread: Vec<String>,
    /// The repos whose owners and pull requests were not read: their rows keep the last ones.
    pub stale_facts: Vec<String>,
    pub waits: Vec<Value>,
    pub stale_waits: Vec<String>,
    pub reread_blockers: Vec<String>,
    #[serde(default)]
    pub viewers: Vec<String>,
    #[serde(default)]
    pub viewers_unread: bool,
    /// Whose tickets the rows are; none when the read has no such limit to name.
    #[serde(default)]
    pub scope: Option<String>,
}

/// One read of a [`Plan`]: a GitHub board or a Jira project. The server caches each read by its [`Board::key`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Board(Source);

impl Board {
    /// The cache key of the read: the source's kind and name, then a digest of what else shapes the read.
    #[must_use]
    pub fn key(&self) -> String {
        use std::hash::{Hash as _, Hasher as _};

        let mut hasher = std::collections::hash_map::DefaultHasher::new();

        format!("{:?}", self.0).hash(&mut hasher);
        let digest = hasher.finish() & 0xff_ffff_ffff;

        match &self.0 {
            Source::Github { slug, repo, .. } => format!("board:gh:{slug}:{repo}:{digest:010x}"),
            Source::Jira { project, .. } => format!("board:jira:{project}:{digest:010x}"),
        }
    }

    /// The same read for a chosen scope. It reads the issues of a repo, not its Projects board.
    #[must_use]
    pub fn scoped(self, chosen: Scope) -> Self {
        Self(match self.0 {
            Source::Github {
                repo,
                slug,
                columns,
                list_pulls,
                join,
                ..
            } => Source::Github {
                repo,
                slug,
                columns,
                scope: Some(chosen),
                project: None,
                list_pulls,
                join,
            },
            Source::Jira {
                project,
                repos,
                filter,
                site,
                slugs,
                ..
            } => Source::Jira {
                project,
                repos,
                filter,
                site,
                scope: Some(chosen),
                slugs,
            },
        })
    }

    /// The repo or project the note of a failed read starts with.
    #[must_use]
    pub fn name(&self) -> &str {
        self.0.name()
    }

    /// Whether the read calls GitHub, which a rate pause stops.
    #[must_use]
    pub const fn is_github(&self) -> bool {
        matches!(self.0, Source::Github { .. })
    }

    /// The scope this read lists; what [`Read::scope`] holds, also when it fails.
    #[must_use]
    pub fn scope(&self) -> Option<String> {
        scope_of(&self.0)
    }

    /// What [`Read::failed`] holds when this read fails.
    #[must_use]
    pub fn failed(&self) -> Vec<String> {
        failed_of(&self.0)
    }
}

fn repos_of(source: &Source) -> Vec<String> {
    match source {
        Source::Github { repo, .. } => vec![repo.clone()],
        Source::Jira { repos, .. } => repos.clone(),
    }
}

/// What a failed read holds on to: its repos, and a Jira project, which is the `repo` of its rows.
fn failed_of(source: &Source) -> Vec<String> {
    let mut failed = repos_of(source);

    if let Source::Jira { project, .. } = source {
        failed.push(project.clone());
    }

    failed
}

/// The reads of one refresh and the notes of the repos that could not be planned.
#[derive(Debug, Clone, Default)]
pub struct Plan {
    /// The reads to make.
    pub boards: Vec<Board>,
    /// A note for each repo whose board could not be planned.
    pub notes: Vec<String>,
}

/// The reads of one refresh, for a server.
///
/// # Errors
/// [`Fail::Unsupported`] when the config or repo list cannot be read here.
pub fn plan_boards(env: &Env, git: &dyn Git) -> Result<Plan, Fail> {
    let (sources, notes) = plan(env, git)?;

    Ok(Plan {
        boards: sources.into_iter().map(Board).collect(),
        notes,
    })
}

/// Reads one board of a plan.
#[must_use]
pub fn read_board(ctx: &Ctx<'_>, board: &Board, facts: bool) -> Read {
    read_source(ctx, &board.0, facts)
}

/// `row` with the priority the user listed one of its labels under, when the tracker names none.
fn with_priority(mut row: Value, mapping: &LevelMapping) -> Value {
    let labels: Vec<&str> = row
        .get("labels")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .collect();
    let named = mapping.priority_of(&labels);

    if let (Some(priority), Some(fields)) = (named, row.as_object_mut()) {
        fields.entry("priority").or_insert_with(|| json!(priority));
    }

    row
}

/// The scope every read shares; none when they differ or one names none.
fn common_scope(reads: &[Read]) -> Option<String> {
    let first = reads.first()?.scope.as_ref()?;

    reads
        .iter()
        .all(|read| read.scope.as_ref() == Some(first))
        .then(|| first.clone())
}

/// Merges the plan's notes and the reads, keeping the last good rows of a failed repo.
#[must_use]
pub fn merge(previous: Option<&Value>, plan_notes: &[String], reads: Vec<Read>, now: i64) -> Value {
    let last = previous_rows(previous);
    let partial = lacks_rows(&last, &reads);
    let scope = common_scope(&reads);
    let mut read = Read::default();

    for part in reads {
        read.rows.extend(part.rows);
        read.notes.extend(part.notes);
        read.failed.extend(part.failed);
        read.pulls.extend(part.pulls);
        read.unread.extend(part.unread);
        read.stale_facts.extend(part.stale_facts);
        read.waits.extend(part.waits);
        read.stale_waits.extend(part.stale_waits);
        read.reread_blockers.extend(part.reread_blockers);
        read.viewers.extend(part.viewers);
        read.viewers_unread |= part.viewers_unread;
    }
    let viewers = viewers_of(
        previous,
        read.viewers,
        read.viewers_unread || !read.failed.is_empty() || !read.stale_facts.is_empty(),
    );
    let mut fresh = read.rows;

    keep_facts(&last, &mut fresh, &read.stale_facts);
    carry_joined(&mut fresh, &last, &read.failed, &read.unread);
    read.stale_waits.extend(read.failed.iter().cloned());
    let waits = keep_waits(
        previous_waits(previous),
        read.waits,
        &read.stale_waits,
        &read.reread_blockers,
    );
    let rows = join_rows(keep_last_good(last, fresh, &read.failed), &read.pulls);
    let mut notes = plan_notes.to_vec();

    notes.extend(read.notes);
    let mut cache = json!({ "at": now, "rows": rows, "notes": notes });

    if let Some(scope) = scope
        && let Some(fields) = cache.as_object_mut()
    {
        fields.insert("scope".to_owned(), Value::String(scope));
    }

    if !viewers.is_empty()
        && let Some(fields) = cache.as_object_mut()
    {
        fields.insert("viewers".to_owned(), json!(viewers));
    }

    if !waits.is_empty()
        && let Some(fields) = cache.as_object_mut()
    {
        fields.insert("waits".to_owned(), Value::Array(waits));
    }

    if partial && let Some(fields) = cache.as_object_mut() {
        fields.insert("partial".to_owned(), Value::Bool(true));
    }

    cache
}

fn lacks_rows(last: &[Value], reads: &[Read]) -> bool {
    let held = |name: &String| {
        last.iter().any(|row| {
            row.get("repo").and_then(Value::as_str) == Some(name)
                || row
                    .get("repos")
                    .and_then(Value::as_array)
                    .is_some_and(|repos| repos.iter().any(|repo| repo.as_str() == Some(name)))
        })
    };

    reads.iter().any(|part| {
        (!part.failed.is_empty() && !last.iter().any(|row| of_failed(row, &part.failed)))
            || part.unread.iter().any(|name| !held(name))
    })
}

fn viewers_of(previous: Option<&Value>, fresh: Vec<String>, incomplete: bool) -> BTreeSet<String> {
    let mut viewers: BTreeSet<String> = fresh.into_iter().collect();

    if incomplete && let Some(Value::Array(last)) = previous.and_then(|cache| cache.get("viewers"))
    {
        viewers.extend(last.iter().filter_map(Value::as_str).map(str::to_owned));
    }

    viewers
}

fn source_viewers(
    ctx: &Ctx<'_>,
    source: &Source,
    rows: &[Value],
    facts: bool,
) -> (Vec<String>, bool) {
    let (mut viewers, on_github): (Vec<String>, bool) = match source {
        Source::Github { .. } => (Vec::new(), true),
        // only your own tickets name you
        Source::Jira {
            scope: Some(Scope::Unassigned | Scope::All),
            slugs,
            ..
        } => (Vec::new(), !slugs.is_empty()),
        Source::Jira { slugs, .. } => (
            rows.iter()
                .filter_map(|row| row.get("owner").and_then(Value::as_str))
                .map(str::to_owned)
                .collect(),
            !slugs.is_empty(),
        ),
    };

    let mut unread = false;

    if facts && on_github {
        match github_login(ctx) {
            Ok(login) => viewers.push(login),
            Err(_) => unread = true,
        }
    }

    (viewers, unread)
}

/// A Projects board read for no chosen scope lists everyone's items, so it names none.
fn scope_of(source: &Source) -> Option<String> {
    let scope = match source {
        Source::Github {
            project: Some(_), ..
        } => None,
        Source::Github { scope, .. } | Source::Jira { scope, .. } => {
            Some(scope.unwrap_or(Scope::Assigned))
        }
    };

    scope.map(|scope| scope.name().to_owned())
}

fn read_source(ctx: &Ctx<'_>, state: &Source, facts: bool) -> Read {
    let read = read_tracker(ctx, state, facts);
    let mapping = ctx.values.mapping();

    Read {
        rows: read
            .rows
            .into_iter()
            .map(|row| with_priority(row, &mapping))
            .collect(),
        ..read
    }
}

/// A source that fails adds a note and no rows.
fn read_tracker(ctx: &Ctx<'_>, state: &Source, facts: bool) -> Read {
    let mut unread = None;
    let mut uncounted = None;
    let mut waits = Vec::new();
    let mut limits = Vec::new();
    let mut reread = Vec::new();
    let rows: Rows = match state {
        Source::Github {
            repo,
            slug,
            columns,
            scope,
            project,
            ..
        } => project
            .as_ref()
            .map_or_else(
                || github_rows(ctx, slug, repo, columns, scope.unwrap_or(Scope::Assigned)),
                |pred| project_rows(ctx, pred, slug, repo, columns),
            )
            .map(|mut rows| {
                if facts {
                    let mut walk = Walk::new(&rows);

                    unread = add_issue_facts(ctx, slug, &mut rows, &mut walk).err();

                    if unread.is_none() {
                        uncounted = walk.follow(ctx).err();
                    }
                    limits = walk.limits();
                    reread = walk.reread();
                    waits = walk.waits(repo);
                }

                rows
            }),
        Source::Jira {
            project,
            repos,
            slugs,
            filter,
            site,
            scope,
        } => jira_rows(
            ctx,
            project,
            repos,
            &jql_of(project, filter.as_deref(), scope.unwrap_or(Scope::Assigned)),
            site.as_deref(),
        )
        .map(|(mut rows, mut walk)| {
            uncounted = follow_blocked(ctx, &mut walk)
                .err()
                .map(|fail| why(&fail).to_owned());
            limits = walk.limits();
            reread = walk.reread();
            waits = walk.waits(project);

            if facts {
                let names: Vec<String> = slugs.iter().map(|(_, slug)| slug.clone()).collect();

                unread = add_key_facts(ctx, &names, &mut rows).err();
            }

            rows
        }),
    };

    let rows = match state {
        Source::Github { join: false, .. } => rows.map(unjoined),
        Source::Github { .. } | Source::Jira { .. } => rows,
    };

    match rows {
        Ok(rows) => {
            let (viewers, viewers_unread) = source_viewers(ctx, state, &rows, facts);
            let mut read = read_beside(ctx, state, rows, facts);

            read.viewers = viewers;
            read.viewers_unread = viewers_unread;
            read.scope = scope_of(state);

            if !facts || unread.is_some() {
                read.stale_facts = repos_of(state);
            }

            read.stale_waits = stale_waits(state, facts && unread.is_none(), uncounted.as_deref());

            if let Some(why) = uncounted {
                let note = format!("{}: {why}", state.name());

                read.partial.push(note.clone());
                read.notes.push(note);
            }
            read.waits = waits;
            read.reread_blockers = reread;
            read.notes.extend(
                limits
                    .into_iter()
                    .map(|why| format!("{}: {why}", state.name())),
            );
            read.notes
                .extend(unread.map(|why| format!("{}: {why}", state.name())));

            read
        }
        Err(fail) => Read {
            notes: vec![format!("{}: {}", state.name(), why(&fail))],
            failed: failed_of(state),
            scope: scope_of(state),
            ..Read::default()
        },
    }
}

/// Marks the rows that stay their own, never a ticket.
fn unjoined(rows: Vec<Value>) -> Vec<Value> {
    rows.into_iter()
        .map(|mut row| {
            if let Some(fields) = row.as_object_mut() {
                fields.insert(UNJOINED.to_owned(), Value::Bool(true));
            }

            row
        })
        .collect()
}

fn stale_waits(source: &Source, read_facts: bool, uncounted: Option<&str>) -> Vec<String> {
    match source {
        Source::Github { .. } if !read_facts || uncounted.is_some() => repos_of(source),
        Source::Jira { project, .. } if uncounted.is_some() => vec![project.clone()],
        Source::Github { .. } | Source::Jira { .. } => Vec::new(),
    }
}

/// The rows with what is read beside them; a failure there keeps the rows and adds a note.
fn read_beside(ctx: &Ctx<'_>, state: &Source, mut rows: Vec<Value>, facts: bool) -> Read {
    let mut read = Read::default();
    let mut slugs: Vec<(&str, &str)> = Vec::new();

    match state {
        Source::Github {
            repo,
            slug,
            project,
            list_pulls,
            ..
        } => {
            if project.is_some()
                && let Err(fail) = add_hierarchy(ctx, slug, repo, &mut rows)
            {
                read.partial.push(format!("{repo}: {}", why(&fail)));
            }

            if *list_pulls {
                slugs.push((repo, slug));
            }
        }
        Source::Jira { slugs: named, .. } if !facts => {
            for (repo, _) in named {
                read.partial
                    .push(format!("{repo}: GitHub is paused, PRs not read"));
                read.unread.push(repo.clone());
            }
        }
        Source::Jira { slugs: named, .. } => slugs.extend(
            named
                .iter()
                .map(|(repo, slug)| (repo.as_str(), slug.as_str())),
        ),
    }

    for (repo, slug) in slugs {
        match pull_rows(ctx, slug, repo) {
            Ok(pulls) => read.pulls.extend(pulls),
            Err(fail) => {
                read.partial.push(format!("{repo}: {}", why(&fail)));
                read.unread.push(repo.to_owned());
            }
        }
    }
    read.notes.clone_from(&read.partial);
    read.rows = rows;

    read
}

/// The line a note gives for a failed read.
fn why(fail: &Fail) -> &str {
    match fail {
        Fail::Failed(why) => why.lines().next().unwrap_or(""),
        Fail::Unsupported => UNREADABLE_REPLY,
    }
}

/// The note of a source whose reply is not the shape the reader expects.
const UNREADABLE_REPLY: &str = "unexpected reply shape";

/// Every field present has its type.
fn is_work_row(value: &Value) -> bool {
    let Some(opts) = value.as_object() else {
        return false;
    };
    let text = |key_k: &str| opts.get(key_k).is_some_and(Value::is_string);
    let strings = |value: &Value| {
        value
            .as_array()
            .is_some_and(|arg| arg.iter().all(Value::is_string))
    };
    let listed = |key_k: &str| opts.get(key_k).is_some_and(strings);
    let optional = |key_k: &str, check: &dyn Fn(&Value) -> bool| opts.get(key_k).is_none_or(check);

    ["repo", "id", "title", "url", "updatedAt"]
        .iter()
        .all(|key_k| text(key_k))
        && opts
            .get("status")
            .and_then(Value::as_str)
            .is_some_and(|state| ["todo", "in-progress", "blocked", "done"].contains(&state))
        && listed("blockedBy")
        && listed("labels")
        && optional("repos", &strings)
        && [
            "parent",
            "epic",
            "epicTitle",
            "level",
            "initiative",
            "initiativeTitle",
            "type",
        ]
        .iter()
        .all(|key_k| optional(key_k, &Value::is_string))
        && ["links", "guesses", "finishedBlockers"]
            .iter()
            .all(|key_k| optional(key_k, &Value::is_array))
        && optional("priority", &Value::is_number)
        && ["epicProgress", "subtaskProgress"]
            .iter()
            .all(|key_k| optional(key_k, &Value::is_object))
}

/// A number JavaScript would print differently from `serde_json`.
fn has_float(value: &Value) -> bool {
    match value {
        Value::Number(num) => !(num.is_i64() || num.is_u64()),
        Value::Array(arg) => arg.iter().any(has_float),
        Value::Object(opts) => opts.values().any(has_float),
        Value::Null | Value::Bool(_) | Value::String(_) => false,
    }
}

/// The cached rows that are work rows; none for a missing or unusable file.
fn previous_rows(previous: Option<&Value>) -> Vec<Value> {
    let Some(Value::Object(opts)) = previous else {
        return Vec::new();
    };
    let (Some(Value::Array(rows)), Some(Value::Array(_))) = (opts.get("rows"), opts.get("notes"))
    else {
        return Vec::new();
    };
    let kept: Vec<Value> = rows
        .iter()
        .filter(|result| is_work_row(result))
        .cloned()
        .map(without_numbered_initiative)
        .collect();

    // a row that cannot be rewritten byte for byte is not carried over, so the refresh that replaces it can run
    if kept.iter().any(has_float) {
        return Vec::new();
    }

    kept
}

/// A bare number is ambiguous across owners and would split from the path-keyed rows.
fn without_numbered_initiative(mut row: Value) -> Value {
    let numbered = row
        .get("initiative")
        .and_then(Value::as_str)
        .is_some_and(|key| key.bytes().all(|byte| byte.is_ascii_digit()));

    if let Some(fields) = row.as_object_mut().filter(|_| numbered) {
        fields.retain(|name, _| name != "initiative" && name != "initiativeTitle");
    }
    row
}

fn row_key(row: &Value) -> String {
    let text = |key_k: &str| row.get(key_k).and_then(Value::as_str).unwrap_or("");

    key_of(text("repo"), text("id"))
}

/// Puts the last `owner` and `pr` back on the fresh rows of a repo whose facts were not read.
fn keep_facts(previous: &[Value], fresh: &mut [Value], stale: &[String]) {
    let last: HashMap<String, &Value> = previous.iter().map(|row| (row_key(row), row)).collect();

    for row in fresh {
        let repo = row.get("repo").and_then(Value::as_str).unwrap_or("");

        if !stale.iter().any(|name| name == repo) {
            continue;
        }
        let Some(before) = last.get(&row_key(row)) else {
            continue;
        };
        let Some(fields) = row.as_object_mut() else {
            continue;
        };

        for name in ["owner", "pr"] {
            if let Some(value) = before.get(name) {
                fields.entry(name).or_insert_with(|| value.clone());
            }
        }
    }
}

/// the fresh rows, plus the last good rows of every repo whose read failed.
fn keep_last_good(previous: Vec<Value>, fresh: Vec<Value>, failed: &[String]) -> Vec<Value> {
    let have: HashSet<String> = fresh.iter().map(row_key).collect();
    let mut rows = fresh;

    rows.extend(
        previous
            .into_iter()
            .filter(|result| of_failed(result, failed) && !have.contains(&row_key(result))),
    );

    rows
}

fn of_failed(row: &Value, failed: &[String]) -> bool {
    let is_failed = |name: &str| failed.iter().any(|func| func == name);
    let repo = row.get("repo").and_then(Value::as_str).unwrap_or("");
    // two reads can share a Jira project, so a ticket must also be one of the failed read's
    let ours = row
        .get("repos")
        .and_then(Value::as_array)
        .is_none_or(|repos| repos.iter().filter_map(Value::as_str).any(is_failed));

    is_failed(repo) && ours
}

fn previous_waits(previous: Option<&Value>) -> Vec<Value> {
    let Some(Value::Array(waits)) = previous.and_then(|cache| cache.get("waits")) else {
        return Vec::new();
    };

    waits
        .iter()
        .filter(|wait| {
            ["repo", "blocker", "blocked"]
                .iter()
                .all(|key| wait.get(key).is_some_and(Value::is_string))
        })
        .cloned()
        .collect()
}

fn keep_waits(
    previous: Vec<Value>,
    fresh: Vec<Value>,
    stale: &[String],
    reread: &[String],
) -> Vec<Value> {
    let reread: HashSet<&str> = reread.iter().map(String::as_str).collect();
    let kept: Vec<Value> = previous
        .into_iter()
        .filter(|wait| {
            let repo = wait.get("repo").and_then(Value::as_str).unwrap_or("");

            let blocker = wait.get("blocker").and_then(Value::as_str).unwrap_or("");

            stale.iter().any(|name| name == repo) && !reread.contains(blocker)
        })
        .collect();

    fresh.into_iter().chain(kept).collect()
}

fn object<'a>(value: &'a Value, key: &str) -> Option<&'a serde_json::Map<String, Value>> {
    value.get(key).and_then(Value::as_object)
}

/// A string member that is not empty.
fn text_of(opts: &serde_json::Map<String, Value>, key: &str) -> Option<String> {
    opts.get(key).and_then(Value::as_str).map(str::to_owned)
}

fn columns_of(config: &Value) -> Columns {
    object(config, "boardColumns").map_or_else(Columns::new, |cols| {
        cols.iter()
            .filter_map(|(key_k, value)| {
                value.as_str().map(|text| (key_k.clone(), text.to_owned()))
            })
            .collect()
    })
}

fn pm_of(config: &Value) -> Option<Pm> {
    let pm = object(config, "projectManagement")?;

    Some(Pm {
        name: text_of(pm, "name")?,
        project: text_of(pm, "project")?,
        url: text_of(pm, "url"),
        jql: text_of(pm, "worklistJql"),
        scope: text_of(pm, "worklistScope").and_then(|state| Scope::parse(&state)),
        worklist_project: text_of(pm, "worklistProject"),
        statuses: pm
            .get("worklistStatuses")
            .and_then(Value::as_array)
            .map(|arg| {
                arg.iter()
                    .filter_map(|state| state.as_str().map(str::to_owned))
                    .collect()
            }),
        join: pm
            .get("worklistJoin")
            .and_then(Value::as_bool)
            .unwrap_or(true),
    })
}

/// A repo's bare clone, the branch whose committed config is read and the repo's name.
struct Head<'a> {
    bare: &'a Path,
    branch: &'a str,
    name: &'a str,
}

/// Ok(Err(note)) is a config that does not load.
fn committed(
    git: &dyn Git,
    head: &Head<'_>,
    layers: &RootLayers,
    owner: Option<&str>,
) -> Result<Result<Value, String>, Fail> {
    let Head { bare, branch, name } = *head;
    let file = format!("{name}:overbridge.yml");
    let raw = match git.show(bare, &format!("origin/{branch}:overbridge.yml")) {
        Some(text) => match parse_yaml(&text, &file) {
            Ok(value) => Some(value),
            Err(_) => return Err(Fail::Unsupported),
        },
        None => None,
    };

    match resolve_config(raw.as_ref(), Some(name), &file, layers, owner) {
        Ok(config) => Ok(Ok(config)),
        Err(ConfigError::Rejected(why)) => Ok(Err(why.lines().next().unwrap_or("").to_owned())),
        Err(_) => Err(Fail::Unsupported),
    }
}

/// The reads a refresh makes, and the notes for repos whose config cannot be read.
fn plan(env: &Env, git: &dyn Git) -> Result<(Vec<Source>, Vec<String>), Fail> {
    let text = match std::fs::read_to_string(env.root.join("repos.toml")) {
        Ok(ticket) => ticket,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => String::new(),
        Err(_) => return Err(Fail::Unsupported),
    };
    let data: toml::Table = toml::from_str(&text).ok().ok_or(Fail::Unsupported)?;
    let layers = load_root_layers(&env.root.join("config.yml"), env.vocabulary)
        .ok()
        .ok_or(Fail::Unsupported)?;
    let json = layers.to_json();

    let orgs: Vec<String> = json
        .get("githubOrgs")
        .and_then(Value::as_array)
        .ok_or(Fail::Unsupported)?
        .iter()
        .map(|opts| opts.as_str().map(str::to_owned).ok_or(Fail::Unsupported))
        .collect::<Result<_, _>>()?;
    let mut boards = Vec::new();
    let mut notes = Vec::new();

    if let Some(toml::Value::Table(repos)) = data.get("repos") {
        for (name, spec) in repos {
            let spec = spec.as_table().ok_or(Fail::Unsupported)?;
            let url = spec
                .get("url")
                .and_then(toml::Value::as_str)
                .filter(|unit| !unit.is_empty())
                .ok_or(Fail::Unsupported)?;

            // JavaScript lists keys that are array indexes first
            if name.bytes().all(|second| second.is_ascii_digit()) {
                return Err(Fail::Unsupported);
            }
            let bare = env.root.join(".bare").join(format!("{name}.git"));
            let branch = match spec.get("default_branch") {
                Some(toml::Value::String(second)) if !second.is_empty() => Some(second.clone()),
                _ => git.symbolic_head(&bare),
            }
            .ok_or(Fail::Unsupported)?;

            let owner =
                ob_env::repos::owner_of(env, layers.to_json(), name).ok_or(Fail::Unsupported)?;

            let head = Head {
                bare: &bare,
                branch: &branch,
                name,
            };

            match committed(git, &head, &layers, owner.as_deref())? {
                Ok(config) => boards.push(RepoBoard {
                    repo: name.clone(),
                    url: url.to_owned(),
                    pm: pm_of(&config),
                    columns: columns_of(&config),
                }),
                Err(why) => notes.push(format!("{name}: {why}")),
            }
        }
    }
    let (sources, planned) = board_sources(&boards)?;

    notes.extend(planned);

    Ok((filter_by_org(sources, &orgs), notes))
}

/// What `refresh` says when a config, cache or reply is of a shape that is not read.
const UNSUPPORTED: &str =
    "refresh stopped: a config, cache or reply has an unreadable shape. Nothing was written";

#[derive(Debug, Clone, Serialize, Deserialize)]
struct Batch {
    at: i64,
    notes: Vec<String>,
    reads: Vec<Read>,
}

fn gather(env: &Env, git: &dyn Git, ctx: &Ctx<'_>, now: i64) -> Result<Batch, Fail> {
    let (sources, notes) = plan(env, git)?;
    let needs = |program: &str| {
        sources.iter().any(|state| match state {
            Source::Github { .. } => program == "gh",
            Source::Jira { .. } => program == "jira",
        })
    };

    if ["gh", "jira"]
        .iter()
        .any(|pred| needs(pred) && !ctx.runner.available(pred))
    {
        return Err(Fail::Failed("gh or jira is not installed".to_owned()));
    }

    Ok(Batch {
        at: now,
        notes,
        reads: sources
            .iter()
            .map(|state| read_source(ctx, state, true))
            .collect(),
    })
}

fn summary(batch: &Batch, count: usize) -> String {
    let mut notes = batch.notes.clone();

    notes.extend(batch.reads.iter().flat_map(|part| part.notes.clone()));

    counted(count, &notes)
}

/// The summary of the list obd holds.
fn held_summary(held: Option<&Value>) -> String {
    let list = |key: &str| {
        held.and_then(|held| held.get(key)?.as_array())
            .into_iter()
            .flatten()
    };
    let notes: Vec<String> = list("notes")
        .filter_map(Value::as_str)
        .map(str::to_owned)
        .collect();

    counted(list("rows").count(), &notes)
}

fn counted(count: usize, notes: &[String]) -> String {
    format!(
        "worklist: {count} open item(s){}",
        if notes.is_empty() {
            String::new()
        } else {
            format!("; {}", notes.join("; "))
        }
    )
}

fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .ok()
        .and_then(|dir| i64::try_from(dir.as_millis()).ok())
        .unwrap_or_default()
}

#[must_use]
pub fn read_now(env: &Env, bots: Bots, git: &dyn Git) -> Option<Value> {
    let values = Values::new(&env.meta());
    let ctx = Ctx {
        bots,
        runner: &CommandRunner,
        values: &values,
        vars: &|key| std::env::var(key).ok(),
        now: &now_ms,
    };
    let batch = gather(env, git, &ctx, now_ms()).ok()?;

    Some(merge(None, &batch.notes, batch.reads, batch.at))
}

pub struct Ports<'a> {
    pub bots: Bots,
    pub runner: &'a dyn Runner,
    pub vars: &'a dyn Fn(&str) -> Option<String>,
    pub now: &'a dyn Fn() -> i64,
    pub ready: &'a dyn Fn() -> Result<(), String>,
    pub hand: &'a dyn Fn(&Value) -> Result<usize, String>,
    /// The user asked for this run, so no held PR detail is served.
    pub forced: bool,
}

impl std::fmt::Debug for Ports<'_> {
    fn fmt(&self, out: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        out.debug_struct("Ports").finish_non_exhaustive()
    }
}

/// `overbridge worklist refresh` with the process boundary, the environment and the clock injected.
///
/// The line to log comes back with the exit instead of through a callback.
pub fn run_with(env: &Env, git: &dyn Git, ports: &Ports<'_>) -> (Exit, Option<String>) {
    let Ports {
        bots,
        runner,
        vars,
        now,
        ready,
        hand,
        forced,
    } = *ports;

    if let Err(why) = ready() {
        return unsaved(&why);
    }
    let values = Values::new(&env.meta()).forced(forced);
    let ctx = Ctx {
        bots,
        runner,
        values: &values,
        vars,
        now,
    };

    match gather(env, git, &ctx, now()) {
        Ok(batch) => match hand(&json!(batch)) {
            Ok(count) => (Exit::Code(0), Some(summary(&batch, count))),
            Err(why) => unsaved(&why),
        },
        Err(Fail::Failed(why)) => (Exit::Code(1), Some(format!("worklist: {why}"))),
        Err(Fail::Unsupported) => (Exit::Code(1), Some(format!("worklist: {UNSUPPORTED}"))),
    }
}

fn unsaved(why: &str) -> (Exit, Option<String>) {
    (Exit::Code(1), Some(format!("worklist: not saved: {why}")))
}

/// `overbridge worklist refresh [--force]`: obd reads the boards, this process only when it cannot.
pub fn run(
    env: &Env,
    git: &dyn Git,
    args: &[&str],
    server: &Server<'_>,
    log: &mut dyn FnMut(&str),
) -> Exit {
    let forced = args.contains(&"--force");

    if (server.ready)().is_ok() {
        match ask(server, "/refresh/worklist", forced) {
            Asked::Done => {
                log(&(server.fetch)().map_or_else(
                    || "worklist: refreshed, but the count could not be read".to_owned(),
                    |held| held_summary(Some(&held)),
                ));

                return Exit::Code(0);
            }
            Asked::Failed(why) => {
                log(&format!("worklist: {why}"));

                return Exit::Code(1);
            }
            Asked::NotServed => {}
        }
    }
    let ports = Ports {
        bots: server.bots,
        runner: &CommandRunner,
        vars: &|key_k| std::env::var(key_k).ok(),
        now: &now_ms,
        ready: server.ready,
        hand: server.hand,
        forced,
    };
    let (exit, line) = run_with(env, git, &ports);

    if let Some(line) = line {
        log(&line);
    }

    exit
}

#[cfg(test)]
mod tests {
    use super::*;
    use pretty_assertions::assert_eq;

    fn pm(name: &str, project: &str) -> Pm {
        Pm {
            name: name.to_owned(),
            project: project.to_owned(),
            url: None,
            jql: None,
            scope: None,
            worklist_project: None,
            statuses: None,
            join: true,
        }
    }

    fn board(repo: &str, url: &str, pm: Pm) -> RepoBoard {
        RepoBoard {
            repo: repo.to_owned(),
            url: url.to_owned(),
            pm: Some(pm),
            columns: Columns::new(),
        }
    }

    #[test]
    fn repos_on_one_jira_project_share_a_read_and_a_bad_remote_adds_a_note() {
        let (sources, notes) = board_sources(&[
            board("a", "u", pm("jira", "eng")),
            board("b", "u", pm("jira", "ENG")),
            board("c", "elsewhere", pm("github", "nope")),
        ])
        .unwrap();

        assert_eq!(
            sources,
            vec![Source::Jira {
                project: "ENG".to_owned(),
                repos: vec!["a".to_owned(), "b".to_owned()],
                slugs: vec![],
                filter: None,
                site: None,
                scope: None
            }]
        );
        assert_eq!(notes, vec!["c: cannot tell the GitHub repo from elsewhere"]);
    }

    #[test]
    fn a_bad_worklist_project_adds_a_note_and_reads_the_issues() {
        let mut pred = pm("github", "x");

        pred.worklist_project = Some("acme/two".to_owned());
        let (sources, notes) =
            board_sources(&[board("a", "git@github.com:acme/a.git", pred)]).unwrap();

        assert_eq!(notes, vec!["a: bad worklist-project acme/two"]);
        assert_eq!(sources.len(), 1);
    }

    #[test]
    fn orgs_keep_their_boards_and_every_jira_source() {
        let github = |slug: &str| Source::Github {
            repo: "r".to_owned(),
            slug: slug.to_owned(),
            columns: Columns::new(),
            scope: None,
            project: None,
            list_pulls: false,
            join: true,
        };
        let jira = Source::Jira {
            project: "ENG".to_owned(),
            repos: vec![],
            slugs: vec![],
            filter: None,
            site: None,
            scope: None,
        };
        let kept = filter_by_org(
            vec![github("Acme/a"), github("other/b"), jira.clone()],
            &["acme".to_owned()],
        );

        assert_eq!(kept, vec![github("Acme/a"), jira]);
    }

    #[test]
    fn a_failed_repo_keeps_its_last_rows_and_fresh_rows_win() {
        let row = |repo: &str, id: &str, title: &str| json!({"repo":repo,"id":id,"title":title,"url":"","status":"todo","labels":[],"blockedBy":[],"updatedAt":""});
        let rows = keep_last_good(
            vec![
                row("a", "1", "old"),
                row("a", "2", "old"),
                row("b", "1", "old"),
            ],
            vec![row("a", "1", "new")],
            &["a".to_owned()],
        );

        assert_eq!(rows, vec![row("a", "1", "new"), row("a", "2", "old")]);
    }

    #[test]
    fn a_failed_jira_read_keeps_the_projects_last_rows() {
        use crate::worklist_board::Out;

        struct Down;

        impl Runner for Down {
            fn run(&self, _: &[String]) -> Out {
                Out {
                    ok: false,
                    stdout: String::new(),
                    stderr: "HTTP 502".to_owned(),
                }
            }
        }
        let dir = tempfile::tempdir().unwrap();
        let values = Values::new(dir.path());
        let ctx = Ctx {
            bots: crate::testkit_bots::BOTS,
            runner: &Down,
            values: &values,
            vars: &|_| None,
            now: &|| 0,
        };
        let source = Source::Jira {
            project: "ENG".to_owned(),
            repos: vec!["app".to_owned()],
            slugs: vec![],
            filter: None,
            site: None,
            scope: None,
        };
        let held = json!({"repo":"ENG","repos":["app"],"id":"ENG-1"});
        let other = json!({"repo":"ENG","repos":["web"],"id":"ENG-5"});

        let read = read_source(&ctx, &source, true);

        assert_eq!(
            keep_last_good(vec![held.clone(), other], read.rows, &read.failed),
            vec![held]
        );
    }

    #[test]
    fn a_reply_of_the_wrong_shape_fails_its_source_with_a_note_and_keeps_its_repo_for_last_good_rows()
     {
        use crate::worklist_board::Out;

        struct Odd;

        impl Runner for Odd {
            fn run(&self, _: &[String]) -> Out {
                Out {
                    ok: true,
                    stdout: r#"{"data":{"repository":{"issues":{"nodes":[{"number":1}]}}}}"#
                        .to_owned(),
                    stderr: String::new(),
                }
            }
        }
        let dir = tempfile::tempdir().unwrap();
        let values = Values::new(dir.path());
        let ctx = Ctx {
            bots: crate::testkit_bots::BOTS,
            runner: &Odd,
            values: &values,
            vars: &|_| None,
            now: &|| 0,
        };
        let source = Source::Github {
            repo: "app".to_owned(),
            slug: "acme/app".to_owned(),
            columns: Columns::new(),
            scope: Some(Scope::All),
            project: None,
            list_pulls: false,
            join: true,
        };
        let read = read_source(&ctx, &source, true);

        assert_eq!(
            (read.rows, read.notes, read.failed),
            (
                vec![],
                vec!["app: unexpected reply shape".to_owned()],
                vec!["app".to_owned()]
            )
        );
    }

    #[test]
    fn a_failed_hierarchy_read_keeps_the_board_rows() {
        use crate::worklist_board::Out;

        struct Down;

        impl Runner for Down {
            fn run(&self, cmd: &[String]) -> Out {
                let graphql = cmd.iter().any(|arg| arg == "graphql");

                Out {
                    ok: !graphql,
                    stdout: r#"{"items":[{"status":"Todo","content":{"type":"Issue","number":5,"repository":"acme/app"}}]}"#
                        .to_owned(),
                    stderr: "502".to_owned(),
                }
            }
        }
        let dir = tempfile::tempdir().unwrap();
        let values = Values::new(dir.path());
        let ctx = Ctx {
            bots: crate::testkit_bots::BOTS,
            runner: &Down,
            values: &values,
            vars: &|_| None,
            now: &|| 0,
        };
        let source = Source::Github {
            repo: "app".to_owned(),
            slug: "acme/app".to_owned(),
            columns: Columns::new(),
            scope: None,
            project: parse_project("acme/3", None, None),
            list_pulls: false,
            join: true,
        };
        let read = read_source(&ctx, &source, true);

        assert_eq!(
            (read.rows.len(), read.failed, read.partial),
            (
                1,
                vec![],
                vec!["app: github: reading acme/app failed: 502".to_owned()]
            )
        );
    }

    #[test]
    fn a_repo_with_unread_facts_keeps_its_last_owner_and_pr() {
        let previous = [
            json!({"repo":"app","id":"1","owner":"ann","pr":{"number":3}}),
            json!({"repo":"web","id":"1","owner":"bo"}),
        ];
        let mut fresh = [
            json!({"repo":"app","id":"1"}),
            json!({"repo":"web","id":"1"}),
        ];

        keep_facts(&previous, &mut fresh, &["app".to_owned()]);

        assert_eq!(
            fresh,
            [
                json!({"repo":"app","id":"1","owner":"ann","pr":{"number":3}}),
                json!({"repo":"web","id":"1"}),
            ]
        );
    }

    #[derive(Clone, Copy)]
    struct Chain {
        walk_fails: bool,
    }

    impl Runner for Chain {
        fn run(&self, cmd: &[String]) -> crate::worklist_board::Out {
            let line = cmd.join(" ");
            let node = |number| json!({"number":number,"url":format!("u{number}"),"state":"OPEN","repository":{"nameWithOwner":"acme/app"}});
            let (ok, reply) = if line.contains("fragment I on Issue") {
                (true, json!({"i1":{"blocking":{"nodes":[node(2)]}}}))
            } else if line.contains("i2:issue(number:2){url blocking") {
                (
                    !self.walk_fails,
                    json!({"i2":{"url":"u2","blocking":{"nodes":[node(3)]}}}),
                )
            } else if line.contains("i3:issue(number:3){url blocking") {
                (true, json!({"i3":{"url":"u3","blocking":{"nodes":[]}}}))
            } else {
                return crate::worklist_board::Out {
                    ok: true,
                    stdout: json!({"data":{"repository":{"issues":{"pageInfo":{"hasNextPage":false},"nodes":[
                        {"number":1,"title":"a","url":"u1","updatedAt":"t","projectItems":{"nodes":[]},
                         "labels":{"nodes":[]},"blockedBy":{"nodes":[]}}
                    ]}}}})
                    .to_string(),
                    stderr: String::new(),
                };
            };

            crate::worklist_board::Out {
                ok,
                stdout: json!({"data":{"repository":reply}}).to_string(),
                stderr: if ok {
                    String::new()
                } else {
                    "API rate limit exceeded".to_owned()
                },
            }
        }
    }

    fn read_chain(runner: Chain, facts: bool) -> Read {
        let dir = tempfile::tempdir().unwrap();
        let values = Values::new(dir.path());
        let ctx = Ctx {
            bots: crate::testkit_bots::BOTS,
            runner: &runner,
            values: &values,
            vars: &|_| None,
            now: &|| 0,
        };
        let source = Source::Github {
            repo: "app".to_owned(),
            slug: "acme/app".to_owned(),
            columns: Columns::new(),
            scope: Some(Scope::All),
            project: None,
            list_pulls: false,
            join: true,
        };

        read_source(&ctx, &source, facts)
    }

    fn wait(from: &str, to: &str) -> Value {
        json!({"repo":"app","blocker":from,"blocked":to})
    }

    #[rstest::rstest]
    #[case::whole_chain(Chain { walk_fails: false }, true, vec![wait("u1", "u2"), wait("u2", "u3")], vec![], vec![])]
    #[case::paused(Chain { walk_fails: false }, false, vec![], vec!["app"], vec![])]
    #[case::rate_limited(
        Chain { walk_fails: true },
        true,
        vec![wait("u1", "u2")],
        vec!["app"],
        vec!["app: reading the blocked tickets of acme/app failed: API rate limit exceeded".to_owned()]
    )]
    fn blocked_tickets_are_followed_outside_the_list_behind_the_gate(
        #[case] runner: Chain,
        #[case] facts: bool,
        #[case] waits: Vec<Value>,
        #[case] stale: Vec<&str>,
        #[case] partial: Vec<String>,
    ) {
        let read = read_chain(runner, facts);

        assert_eq!(
            (read.waits, read.stale_waits, read.partial),
            (
                waits,
                stale.into_iter().map(str::to_owned).collect::<Vec<_>>(),
                partial
            )
        );
    }

    #[rstest::rstest]
    #[case::github_reads_paused(false, false, vec![], vec![])]
    #[case::walk_failed(
        true,
        true,
        vec!["ENG"],
        vec!["ENG: jira: reading the blocked tickets failed: HTTP 502. Check `jira me` works and project-management.worklist-jql is valid JQL".to_owned()]
    )]
    fn jira_edges_go_stale_only_when_the_walk_fails(
        #[case] walk_fails: bool,
        #[case] facts: bool,
        #[case] stale: Vec<&str>,
        #[case] partial: Vec<String>,
    ) {
        use crate::worklist_board::Out;

        struct Jira {
            walk_fails: bool,
        }

        impl Runner for Jira {
            fn run(&self, cmd: &[String]) -> Out {
                let walking = cmd.join(" ").contains("key in (");
                let listed = json!([{"key":"ENG-1","fields":{"issueLinks":[{"type":{"name":"Blocks"},"outwardIssue":{"key":"OPS-2"}}]}}]);
                let ok = !(walking && self.walk_fails);
                let found = json!([{"key":"OPS-2","fields":{}}]);

                Out {
                    ok,
                    stdout: if walking {
                        found.to_string()
                    } else {
                        listed.to_string()
                    },
                    stderr: if ok {
                        String::new()
                    } else {
                        "HTTP 502".to_owned()
                    },
                }
            }
        }
        let dir = tempfile::tempdir().unwrap();
        let values = Values::new(dir.path());
        let runner = Jira { walk_fails };
        let ctx = Ctx {
            bots: crate::testkit_bots::BOTS,
            runner: &runner,
            values: &values,
            vars: &|_| None,
            now: &|| 0,
        };
        let source = Source::Jira {
            project: "ENG".to_owned(),
            repos: vec!["app".to_owned()],
            slugs: vec![],
            filter: None,
            site: None,
            scope: None,
        };

        let read = read_source(&ctx, &source, facts);

        assert_eq!(
            (read.waits, read.stale_waits, read.partial),
            (
                vec![json!({"repo":"ENG","blocker":"ENG-1","blocked":"OPS-2"})],
                stale.into_iter().map(str::to_owned).collect::<Vec<_>>(),
                partial
            )
        );
    }

    #[test]
    fn viewers_are_the_names_read_and_an_incomplete_refresh_keeps_the_last_ones() {
        let held = json!({"at":1,"rows":[],"notes":[],"viewers":["Ann B"]});
        let complete = Read {
            viewers: vec!["ann".to_owned(), "ann".to_owned()],
            ..Read::default()
        };
        let incomplete = Read {
            viewers: vec!["ann".to_owned()],
            failed: vec!["ENG".to_owned()],
            ..Read::default()
        };

        let no_login = Read {
            viewers_unread: true,
            ..Read::default()
        };

        assert_eq!(
            [complete, incomplete, no_login]
                .map(|read| merge(Some(&held), &[], vec![read], 5)["viewers"].clone()),
            [json!(["ann"]), json!(["Ann B", "ann"]), json!(["Ann B"])]
        );
    }

    #[test]
    fn a_held_row_drops_an_initiative_keyed_by_bare_number() {
        let row = |id: &str, initiative: Option<&str>| {
            let mut row = json!({"repo":"app","id":id,"title":"t","url":"","status":"todo","labels":[],"blockedBy":[],"updatedAt":""});

            if let Some(key) = initiative {
                row["initiative"] = json!(key);
                row["initiativeTitle"] = json!("Goal");
            }
            row
        };
        let held = json!({"at":1,"rows":[row("1", Some("3")),row("2", Some("ENG-3"))],"notes":[]});
        let failed = Read {
            failed: vec!["app".to_owned()],
            ..Read::default()
        };

        let list = merge(Some(&held), &[], vec![failed], 5);

        assert_eq!(
            list["rows"],
            json!([row("1", None), row("2", Some("ENG-3"))])
        );
    }

    #[test]
    fn a_failed_repo_keeps_its_held_rows_and_waits() {
        let row = |repo: &str, id: &str| json!({"repo":repo,"id":id,"title":"t","url":"","status":"todo","labels":[],"blockedBy":[],"updatedAt":""});
        let held = json!({"at":1,"rows":[row("app","1"),row("web","2")],"notes":[],"waits":[wait("u1","u2")]});
        let failed = Read {
            notes: vec!["app: HTTP 502".to_owned()],
            failed: vec!["app".to_owned()],
            ..Read::default()
        };

        let list = merge(Some(&held), &["plan".to_owned()], vec![failed], 5);

        assert_eq!(
            list,
            json!({"at":5,"rows":[row("app","1")],"notes":["plan","app: HTTP 502"],"waits":[wait("u1","u2")]})
        );
    }

    #[test]
    fn a_list_missing_a_failed_repo_with_no_held_rows_is_partial() {
        let failed = || Read {
            failed: vec!["app".to_owned()],
            ..Read::default()
        };
        let held = json!({"at":1,"rows":[{"repo":"app","id":"1","title":"t","url":"","status":"todo","labels":[],"blockedBy":[],"updatedAt":""}],"notes":[]});

        assert_eq!(
            (
                merge(None, &[], vec![failed()], 5)["partial"].clone(),
                merge(Some(&held), &[], vec![failed()], 5)["partial"].clone()
            ),
            (json!(true), Value::Null)
        );
    }

    #[test]
    fn a_ticket_of_another_board_in_the_same_project_does_not_count_as_held() {
        let failed = Read {
            failed: vec!["web".to_owned(), "PROJ".to_owned()],
            ..Read::default()
        };
        let held = json!({"at":1,"rows":[{"repo":"PROJ","repos":["app"],"id":"PROJ-1","title":"t","url":"","status":"todo","labels":[],"blockedBy":[],"updatedAt":""}],"notes":[]});

        assert_eq!(
            merge(Some(&held), &[], vec![failed], 5)["partial"],
            json!(true)
        );
    }

    #[test]
    fn only_a_stale_repo_keeps_its_last_blocking_edges() {
        let other = json!({"repo":"web","blocker":"w1","blocked":"w2"});

        assert_eq!(
            keep_waits(
                vec![
                    wait("u1", "u2"),
                    wait("u1", "gone"),
                    wait("u2", "u3"),
                    other
                ],
                vec![wait("u1", "u2")],
                &["app".to_owned()],
                &["u1".to_owned()]
            ),
            vec![wait("u1", "u2"), wait("u2", "u3")]
        );
    }

    #[test]
    fn a_chosen_scope_reads_the_issues_instead_of_the_projects_board() {
        let source = Source::Github {
            repo: "app".to_owned(),
            slug: "acme/app".to_owned(),
            columns: Columns::new(),
            scope: None,
            project: parse_project("acme/3", None, None),
            list_pulls: false,
            join: false,
        };

        let scoped = Board(source.clone()).scoped(Scope::All).0;

        assert_eq!(
            (scope_of(&source), scope_of(&scoped)),
            (None, Some("all".to_owned()))
        );
        assert!(matches!(scoped, Source::Github { project: None, .. }));
    }

    #[rstest::rstest]
    #[case::shared(&[Some("all"), Some("all")], Some("all"))]
    #[case::mixed(&[Some("all"), Some("assigned")], None)]
    #[case::one_board_names_none(&[Some("assigned"), None], None)]
    fn a_list_names_the_scope_only_when_every_read_shares_it(
        #[case] scopes: &[Option<&str>],
        #[case] shared: Option<&str>,
    ) {
        let reads = scopes
            .iter()
            .map(|scope| Read {
                scope: scope.map(str::to_owned),
                ..Read::default()
            })
            .collect();

        let list = merge(None, &[], reads, 1);

        assert_eq!(list.get("scope").and_then(Value::as_str), shared);
    }

    #[test]
    fn a_cached_row_with_a_wrong_field_is_not_a_work_row() {
        let good = json!({"repo":"a","id":"1","title":"t","url":"","status":"todo","labels":[],"blockedBy":[],"updatedAt":"","priority":1});
        let mut bad = good.clone();

        bad["labels"] = json!("x");

        assert_eq!((is_work_row(&good), is_work_row(&bad)), (true, false));
    }

    #[test]
    fn a_listed_label_sets_a_priority_the_tracker_does_not() {
        let mut mapping = LevelMapping::default();
        mapping.priority.p1 = vec!["urgent".to_owned()];

        let priorities = [
            json!({"labels":["Urgent"]}),
            json!({"labels":["Urgent"],"priority":3}),
            json!({"labels":["x"]}),
        ]
        .map(|row| with_priority(row, &mapping)["priority"].as_u64());

        assert_eq!(priorities, [Some(1), Some(3), None]);
    }
}
