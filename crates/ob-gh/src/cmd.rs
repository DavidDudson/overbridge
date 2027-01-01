//! `overbridge gh`: bulk, cached GitHub reads, each one server request answered from its shared cache or one
//! GraphQL call. Pure over [`GhDeps`] (server, directory and stdio injected).

use std::borrow::Cow;
use std::collections::BTreeMap;

use ob_ids::RepoSlug;
use serde_json::{Map, Value, json};

use crate::api::{GhReply, GhRequest};
use crate::bulk::{ItemRead, Need, Source};
use crate::failure::GhFailure;
use crate::item::{
    DEFAULT_FIELDS, ITEM_FIELDS, PR_ONLY_FIELDS, STATE_FIELDS, age_text, item_line, linked_lines,
    pick,
};
use crate::query::search_text;
use ob_forge::{ForgeItem, ItemKind};

/// The `overbridge gh` usage text.
pub(crate) const GH_USAGE: &str = "usage: overbridge gh issues <n|owner/repo#n>... [--repo r] [--fields a,b] [--body] [--json] [--fresh]   issues and PRs together, one query
       overbridge gh pr-state [<n>...] [--repo r] [--json] [--fresh]                 checks, mergeability, review decision, unresolved threads (no number: this workspace's PR)
       overbridge gh linked <n>... [--repo r] [--json]                               PRs that close an issue / issues a PR closes
       overbridge gh prs [--head <branch>... | --search <text>] [--base <branch>] [--state open|closed|merged|all] [--repo r] [--limit n] [--json] [--fresh]
       overbridge gh search <query> [--repo r] [--type issues|prs] [--limit n] [--json] [--fresh]
       overbridge gh list [--state open|closed|all] [--label l]... [--assignee u] [--repo r] [--limit n] [--json] [--fresh]   issues, newest update first
       overbridge gh api <endpoint> [gh api flags] [--fresh]                         gh api, with reads from the server's shared cache
       overbridge gh diff <n> [--repo r] [--fresh]                                  the PR's diff, cached by its head commit
       --comments: the newest 30 conversation comments under each issue or PR
Reads come from the server's shared cache and say how old they are; --fresh reads live. Write issues with overbridge item, PRs with gh.";

/// The workspace's claimed PR, for `pr-state` with no number.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ClaimedPr {
    /// `owner/name`.
    pub repo: String,
    /// PR number.
    pub pr: u64,
    /// The local head commit.
    pub head: Option<String>,
}

/// What the command needs from outside.
pub trait GhDeps: Sync {
    /// Answer a request: the server's reply, or a local one-shot store's when no server answers.
    fn ask(&self, req: &GhRequest) -> impl Future<Output = Result<GhReply, GhFailure>> + Send;
    /// The default repo: this directory's, else the workspace's only one.
    fn repo(&self) -> Option<String>;
    /// This workspace's claimed PR and the local head.
    fn claimed(&self) -> Option<ClaimedPr>;
    /// A PR's unified diff: the server's cached one, or a local read when no server answers.
    fn diff(
        &self,
        repo: &str,
        number: u64,
        fresh: bool,
    ) -> impl Future<Output = Result<String, String>> + Send;
    /// Standard output.
    fn out(&self, text: &str);
    /// Standard error.
    fn err(&self, text: &str);
}

fn all_fields() -> Vec<String> {
    ITEM_FIELDS
        .iter()
        .chain(PR_ONLY_FIELDS.iter())
        .chain(std::iter::once(&"closedBy"))
        .map(|text| (*text).to_owned())
        .collect()
}

/// A number as typed: `12`, `#12`, or `owner/name#12`.
///
/// # Errors
/// The token is no number, or names no repo and there is no default.
pub(crate) fn parse_ref(token: &str, repo: Option<&str>) -> Result<(String, u64), GhFailure> {
    let bad = || GhFailure::Usage(format!("'{token}' is not an issue or PR number"));
    let (slug, rest) = match token.rsplit_once('#') {
        Some((slug, number)) if !slug.is_empty() => (Some(slug), number),
        Some((_, number)) => (None, number),
        None => (None, token),
    };
    if slug.is_some_and(|text| text.parse::<RepoSlug>().is_err())
        || rest.is_empty()
        || !rest.bytes().all(|byte| byte.is_ascii_digit())
    {
        return Err(bad());
    }
    let number: u64 = rest.parse().ok().ok_or_else(bad)?;
    let Some(slug) = slug.or(repo) else {
        return Err(GhFailure::Usage(format!(
            "no repo for '{token}': pass --repo owner/name, or run inside a repo"
        )));
    };
    if number == 0 {
        return Err(bad());
    }
    Ok((slug.to_owned(), number))
}

/// The numbers grouped by repo, in the order first seen.
///
/// # Errors
/// As `parse_ref`.
pub(crate) fn group_refs(
    tokens: &[String],
    repo: Option<&str>,
) -> Result<Vec<(String, Vec<u64>)>, GhFailure> {
    let mut out: Vec<(String, Vec<u64>)> = Vec::new();
    for text in tokens {
        let (slug, number) = parse_ref(text, repo)?;
        match out.iter_mut().find(|(repo_name, _)| *repo_name == slug) {
            Some((_, list)) => {
                if !list.contains(&number) {
                    list.push(number);
                }
            }
            None => out.push((slug, vec![number])),
        }
    }
    Ok(out)
}

fn fields_of(raw: Option<&str>, fallback: &[&str], body: bool) -> Result<Vec<String>, GhFailure> {
    let mut list: Vec<String> = raw.map_or_else(
        || fallback.iter().map(|text| (*text).to_owned()).collect(),
        |names| {
            names
                .split(',')
                .map(str::trim)
                .filter(|field| !field.is_empty())
                .map(str::to_owned)
                .collect()
        },
    );
    let all = all_fields();
    if let Some(bad) = list.iter().find(|field| !all.contains(field)) {
        return Err(GhFailure::Usage(format!(
            "unknown field '{bad}'; fields: {}",
            all.join(", ")
        )));
    }
    if body && !list.iter().any(|field| field == "body") {
        list.push("body".into());
    }
    Ok(list)
}

fn seen(item_read: &ItemRead) -> String {
    match item_read.source {
        Source::Live => "live".into(),
        Source::Cache => format!("cached {}", age_text(item_read.age_ms)),
        Source::Stale => format!("cached {}, refreshing", age_text(item_read.age_ms)),
    }
}

/// Render `asked` numbers' reads: a line per item (or one JSON document) with its age. A `Need::State` read shows each item's state.
#[must_use]
pub(crate) fn render_items(
    asked: &[u64],
    items: &BTreeMap<u64, ItemRead>,
    json: bool,
    fields: &[String],
    need: Need,
) -> Vec<String> {
    let state = need == Need::State;
    if json {
        let rows: Vec<Value> = asked
            .iter()
            .map(|node| match items.get(node) {
                None => json!({ "number": node, "error": "not read" }),
                Some(ItemRead { item: None, .. }) => {
                    json!({ "number": node, "error": "not found" })
                }
                Some(read) => {
                    let mut row = pick(
                        read.item.as_ref().unwrap_or_else(|| unreachable_item()),
                        fields,
                    );
                    row.insert("source".into(), json!(read.source));
                    row.insert(
                        "ageSec".into(),
                        json!(read.age_ms.saturating_add(500) / 1000),
                    );
                    Value::Object(row)
                }
            })
            .collect();
        return vec![Value::Array(rows).to_string()];
    }
    asked
        .iter()
        .map(|node| {
            items.get(node).map_or_else(
                || format!("#{node} not read"),
                |read| text_block(*node, read, state, fields),
            )
        })
        .collect()
}

fn text_line(node: u64, read: &ItemRead, state: bool) -> String {
    read.item.as_ref().map_or_else(
        || format!("#{node} not found  ({})", seen(read)),
        |item| format!("{}  ({})", item_line(item, state), seen(read)),
    )
}

/// The item's line, then whatever `fields` asks for that the line leaves out.
fn text_block(node: u64, read: &ItemRead, state: bool, fields: &[String]) -> String {
    let line = text_line(node, read, state);
    let Some(item) = &read.item else {
        return line;
    };
    let asked = |name: &str| fields.iter().any(|field| field == name);
    let assignees = item
        .assignees
        .as_ref()
        .filter(|_| asked("assignees"))
        .map(|logins| format!("assignees: {}", logins.join(", ")));
    let milestone = item
        .milestone
        .as_ref()
        .filter(|_| asked("milestone"))
        .map(|title| format!("milestone: {title}"));
    let links = link_lines(item, &asked);
    let body = item.body.clone().filter(|_| asked("body"));
    let comments = asked("comments")
        .then(|| comment_lines(item))
        .into_iter()
        .flatten();
    std::iter::once(line)
        .chain(assignees)
        .chain(milestone)
        .chain(links)
        .chain(body)
        .chain(comments)
        .collect::<Vec<_>>()
        .join("\n")
}

/// A line each for the asked parent, sub-issues and blockers; another repo's is `owner/name#n`.
fn link_lines(item: &ForgeItem, asked: &dyn Fn(&str) -> bool) -> Vec<String> {
    let parent = item.parent.iter().map(|link| ("parent", "parent", link));
    let subs = item
        .sub_issues
        .iter()
        .flatten()
        .map(|link| ("subIssues", "sub-issue", link));
    let blockers = item
        .blocked_by
        .iter()
        .flatten()
        .map(|link| ("blockedBy", "blocked by", link));
    parent
        .chain(subs)
        .chain(blockers)
        .filter(|(field, ..)| asked(field))
        .map(|(_, label, link)| {
            let repo = if link.repo == item.repo {
                ""
            } else {
                &link.repo
            };
            format!(
                "{label}: {repo}#{} {} \"{}\"",
                link.number, link.state, link.title
            )
        })
        .collect()
}

fn comment_lines(item: &ForgeItem) -> Vec<String> {
    let Some(comments) = &item.comments else {
        return vec!["no comments read: read again with --fresh".into()];
    };
    let total = item.comment_count.unwrap_or_default();
    let shown = u64::try_from(comments.len()).unwrap_or(u64::MAX);
    let note = match total {
        0 => Some("no comments".to_owned()),
        all if all > shown => Some(format!("{all} comments, showing the newest {shown}")),
        _ => None,
    };
    note.into_iter()
        .chain(comments.iter().map(|comment| {
            format!(
                "--- {} {}\n{}",
                comment.author.as_deref().unwrap_or("(deleted)"),
                comment.at.as_deref().unwrap_or_default(),
                comment.body
            )
        }))
        .collect()
}

fn unreachable_item() -> &'static ForgeItem {
    static EMPTY: std::sync::OnceLock<ForgeItem> = std::sync::OnceLock::new();
    EMPTY.get_or_init(|| ForgeItem {
        parent: None,
        sub_issues: None,
        blocked_by: None,
        number: 0,
        kind: ItemKind::Issue,
        repo: String::new(),
        title: String::new(),
        state: String::new(),
        url: String::new(),
        labels: Vec::new(),
        author: None,
        updated_at: None,
        closed_at: None,
        merged_at: None,
        body: None,
        is_draft: None,
        head: None,
        base: None,
        head_sha: None,
        mergeable: None,
        merge_state_status: None,
        review_decision: None,
        checks: None,
        unresolved: None,
        review_comments: None,
        closes: None,
        closed_by: None,
        comments: None,
        comment_count: None,
        assignees: None,
        milestone: None,
        complete: true,
    })
}

fn list_lines(
    items: &[ForgeItem],
    as_json: bool,
    fields: &[String],
    age: &str,
    total: Option<u64>,
) -> Vec<String> {
    if as_json {
        let rows: Vec<Value> = items
            .iter()
            .map(|index| {
                let mut row = pick(index, fields);
                row.insert("repo".into(), json!(index.repo));
                Value::Object(row)
            })
            .collect();
        return vec![Value::Array(rows).to_string()];
    }
    let mut lines: Vec<String> = items
        .iter()
        .map(|index| {
            if index.repo.is_empty() {
                item_line(index, false)
            } else {
                format!("{} {}", index.repo, item_line(index, false))
            }
        })
        .collect();
    lines.push(if items.is_empty() {
        format!("no matches  ({age})")
    } else {
        let more = match total {
            Some(text) if text > u64::try_from(items.len()).unwrap_or(u64::MAX) => {
                format!("; {text} match, showing {}", items.len())
            }
            _ => String::new(),
        };
        format!("({age}{more})")
    });
    lines
}

/// What an item read prints besides its line.
#[derive(Default, Clone, Copy)]
struct Print {
    body: bool,
    comments: bool,
}

#[derive(Default)]
struct Flags {
    repo: Option<String>,
    fields: Option<String>,
    print: Print,
    labels: Vec<String>,
    assignee: Option<String>,
    json: bool,
    fresh: bool,
    head: Vec<String>,
    search: Option<String>,
    base: Option<String>,
    state: Option<String>,
    kind: Option<String>,
    limit: Option<String>,
}

fn parse_flags(args: &[String]) -> Result<(Flags, Vec<String>), GhFailure> {
    let mut flags = Flags::default();
    let mut positionals = Vec::new();
    let mut it = args.iter();
    let usage = |msg: String| GhFailure::Usage(format!("{msg}\n{GH_USAGE}"));
    while let Some(arg) = it.next() {
        let Some(flag) = arg.strip_prefix("--").filter(|text| !text.is_empty()) else {
            positionals.push(arg.clone());
            continue;
        };
        let (name, inline) = match flag.split_once('=') {
            Some((name, value)) => (name, Some(value.to_owned())),
            None => (flag, None),
        };
        match name {
            "body" | "comments" | "json" | "fresh" => {
                if inline.is_some() {
                    return Err(usage(format!(
                        "Option '--{name}' does not take an argument"
                    )));
                }
                match name {
                    "body" => flags.print.body = true,
                    "comments" => flags.print.comments = true,
                    "json" => flags.json = true,
                    _ => flags.fresh = true,
                }
            }
            "repo" | "fields" | "head" | "base" | "search" | "state" | "type" | "limit"
            | "label" | "assignee" => {
                let value = match inline {
                    Some(value) => value,
                    None => it.next().cloned().ok_or_else(|| {
                        usage(format!("Option '--{name} <value>' argument missing"))
                    })?,
                };
                match name {
                    "repo" => flags.repo = Some(value),
                    "fields" => flags.fields = Some(value),
                    "head" => flags.head.push(value),
                    "base" => flags.base = Some(value),
                    "search" => flags.search = Some(value),
                    "state" => flags.state = Some(value),
                    "type" => flags.kind = Some(value),
                    "label" => flags.labels.push(value),
                    "assignee" => flags.assignee = Some(value),
                    _ => flags.limit = Some(value),
                }
            }
            _ => return Err(usage(format!("Unknown option '--{name}'"))),
        }
    }
    Ok((flags, positionals))
}

struct Run<'a, Deps: GhDeps> {
    deps: &'a Deps,
    flags: Flags,
    repo: Option<String>,
}

impl<Deps: GhDeps> Run<'_, Deps> {
    async fn items(
        &self,
        tokens: &[String],
        need: Need,
        fields: &[String],
    ) -> Result<i32, GhFailure> {
        let groups = group_refs(tokens, self.repo.as_deref())?;
        let mut replies = Vec::new();
        for (repo, numbers) in groups {
            let req = GhRequest::Items {
                repo,
                numbers: numbers.clone(),
                need,
                fresh: self.flags.fresh,
                // only a full read holds comments, as it does the body
                body: self.flags.print.body || self.flags.print.comments,
                links: false,
                heads: BTreeMap::new(),
            };
            replies.push((numbers, self.deps.ask(&req).await?));
        }
        let mut lines = Vec::new();
        let mut failed = 0;
        let empty = BTreeMap::new();
        for (numbers, reply) in &replies {
            lines.extend(render_items(
                numbers,
                reply.items.as_ref().unwrap_or(&empty),
                self.flags.json,
                fields,
                need,
            ));
            if let Some(error) = &reply.error {
                self.deps.err(&format!("overbridge gh: {error}"));
            }
            if numbers.iter().any(|number| {
                reply
                    .items
                    .as_ref()
                    .is_none_or(|items| !items.contains_key(number))
            }) {
                failed = 1;
            }
        }
        // one JSON document, not one per repo
        let text = if self.flags.json && replies.len() > 1 {
            let inner: Vec<&str> = lines
                .iter()
                .filter_map(|line| line.get(1..line.len().saturating_sub(1)))
                .filter(|text| !text.is_empty())
                .collect();
            format!("[{}]", inner.join(","))
        } else {
            lines.join("\n")
        };
        self.deps.out(&format!("{text}\n"));
        Ok(failed)
    }

    fn age(reply: &GhReply) -> String {
        match reply.age_ms {
            Some(ms) if ms > 0 => format!("cached {}", age_text(ms)),
            _ => "live".into(),
        }
    }
}

/// How one reply prints.
enum Show {
    /// `pr-state` for the workspace's claimed PR.
    Claimed { pr: u64, fields: Vec<String> },
    /// A list of items; `total` says whether the reply's match count is shown.
    List {
        fields: Vec<String>,
        total: bool,
        /// Keep only PRs on this base: a heads read cannot ask GitHub for it.
        base: Option<String>,
    },
}

/// What a subcommand does once its flags are checked.
enum Plan {
    /// Grouped item reads, rendered by `Run::items`.
    Items {
        tokens: Vec<String>,
        need: Need,
        fields: Vec<String>,
    },
    /// One PR's diff.
    Diff { repo: String, number: u64 },
    /// One request and how its reply prints.
    One { request: GhRequest, show: Show },
    /// One request per repo; the numbers asked of each, in order.
    Linked {
        requests: Vec<GhRequest>,
        groups: Vec<Vec<u64>>,
    },
}

/// Why a `gh` subcommand could not be planned.
enum PlanError {
    Usage,
    Limit,
    Repo(String),
    NoClaim,
    NoRepo,
    Type,
    State,
    Failure(GhFailure),
    Other(String),
}

impl From<GhFailure> for PlanError {
    fn from(failure: GhFailure) -> Self {
        Self::Failure(failure)
    }
}

impl From<PlanError> for GhFailure {
    fn from(error: PlanError) -> Self {
        if let PlanError::Failure(failure) = error {
            failure
        } else {
            Self::Usage(error.into())
        }
    }
}

impl From<PlanError> for String {
    fn from(error: PlanError) -> Self {
        match error {
            PlanError::Usage => GH_USAGE.into(),
            PlanError::Limit => "--limit takes a positive number".into(),
            PlanError::Repo(read) => format!(
                "--repo must be owner/name, got '{read}'; for example: overbridge gh issues 12 --repo acme/app"
            ),
            PlanError::NoClaim => "no PR number given and this workspace has no single claimed PR: overbridge gh pr-state <n>...".into(),
            PlanError::NoRepo => "no repo: pass --repo owner/name, or run inside a repo".into(),
            PlanError::Type => "--type takes issues or prs".into(),
            PlanError::State => "--state takes open, closed or all".into(),
            PlanError::Failure(failure) => failure.to_string(),
            PlanError::Other(message) => message,
        }
    }
}

fn limit_of(flags: &Flags) -> Result<usize, PlanError> {
    flags.limit.as_deref().map_or(Ok(30), |line| {
        line.parse::<usize>()
            .ok()
            .filter(|number| *number > 0)
            .ok_or(PlanError::Limit)
    })
}

fn check_repo_flag(flags: &Flags) -> Result<(), PlanError> {
    match &flags.repo {
        Some(read) if read.parse::<RepoSlug>().is_err() => Err(PlanError::Repo(read.clone())),
        _ => Ok(()),
    }
}

fn plan_issues(positionals: &[String], flags: &Flags) -> Result<Plan, PlanError> {
    if positionals.is_empty() {
        return Err(PlanError::Usage);
    }
    let defaults: Vec<&str> = DEFAULT_FIELDS
        .iter()
        .copied()
        .chain(["parent", "subIssues", "blockedBy"])
        .collect();
    let mut fields = fields_of(flags.fields.as_deref(), &defaults, flags.print.body)?;
    if flags.print.comments {
        fields.extend(["comments", "commentCount"].map(str::to_owned));
    }
    Ok(Plan::Items {
        tokens: positionals.to_vec(),
        need: Need::Meta,
        fields,
    })
}

/// A value safe inside a search qualifier.
fn qualifier(name: &str, value: &str) -> Result<String, PlanError> {
    if value.is_empty() || value.contains(['"', '\n']) {
        return Err(PlanError::Other(format!("bad --{name} '{value}'")));
    }
    Ok(format!("{name}:\"{value}\""))
}

fn plan_list<Deps: GhDeps>(
    positionals: &[String],
    run: &Run<'_, Deps>,
    limit: usize,
) -> Result<Plan, PlanError> {
    let flags = &run.flags;
    if !positionals.is_empty() {
        return Err(PlanError::Usage);
    }
    let Some(repo) = &run.repo else {
        return Err(PlanError::NoRepo);
    };
    let state = flags.state.as_deref().unwrap_or("open");
    if !["open", "closed", "all"].contains(&state) {
        return Err(PlanError::State);
    }
    let terms = flags
        .labels
        .iter()
        .map(|label| qualifier("label", label))
        .chain(flags.assignee.iter().map(|who| qualifier("assignee", who)))
        .chain(std::iter::once(Ok("sort:updated-desc".to_owned())))
        .collect::<Result<Vec<_>, _>>()?
        .join(" ");
    let request = GhRequest::Search {
        query: search_text(Some(repo), Some(ItemKind::Issue), Some(state), Some(&terms)),
        limit,
        fresh: flags.fresh,
    };
    let defaults: Vec<&str> = DEFAULT_FIELDS
        .iter()
        .copied()
        .chain(["assignees", "milestone"])
        .collect();
    let show = Show::List {
        fields: fields_of(flags.fields.as_deref(), &defaults, false)?,
        total: true,
        base: None,
    };
    Ok(Plan::One { request, show })
}

fn plan_pr_state<Deps: GhDeps>(
    positionals: &[String],
    run: &Run<'_, Deps>,
) -> Result<Plan, PlanError> {
    let flags = &run.flags;
    let claim = if positionals.is_empty() {
        run.deps.claimed()
    } else {
        None
    };
    if positionals.is_empty() && claim.is_none() {
        return Err(PlanError::NoClaim);
    }
    let fields = fields_of(flags.fields.as_deref(), &STATE_FIELDS, false)?;
    if let Some(ClaimedPr {
        repo,
        pr,
        head: Some(head),
    }) = &claim
    {
        let request = GhRequest::Items {
            repo: repo.clone(),
            numbers: vec![*pr],
            need: Need::State,
            fresh: flags.fresh,
            body: false,
            links: false,
            heads: BTreeMap::from([(*pr, head.clone())]),
        };
        let show = Show::Claimed { pr: *pr, fields };
        return Ok(Plan::One { request, show });
    }
    let tokens = match (positionals, &claim) {
        ([], Some(claim)) => vec![format!("{}#{}", claim.repo, claim.pr)],
        _ => positionals.to_vec(),
    };
    Ok(Plan::Items {
        tokens,
        need: Need::State,
        fields,
    })
}

fn plan_linked<Deps: GhDeps>(
    positionals: &[String],
    run: &Run<'_, Deps>,
) -> Result<Plan, PlanError> {
    if positionals.is_empty() {
        return Err(PlanError::Usage);
    }
    let grouped = group_refs(positionals, run.repo.as_deref())?;
    let requests = grouped
        .iter()
        .map(|(repo_name, numbers)| GhRequest::Items {
            repo: repo_name.clone(),
            numbers: numbers.clone(),
            need: Need::Meta,
            fresh: run.flags.fresh,
            body: false,
            links: true,
            heads: BTreeMap::new(),
        })
        .collect();
    let groups = grouped.into_iter().map(|(_, numbers)| numbers).collect();
    Ok(Plan::Linked { requests, groups })
}

fn plan_prs<Deps: GhDeps>(run: &Run<'_, Deps>, limit: usize) -> Result<Plan, PlanError> {
    let flags = &run.flags;
    let state = flags.state.clone().unwrap_or_else(|| "open".into());
    let defaults: Vec<&str> = DEFAULT_FIELDS
        .iter()
        .copied()
        .chain(["head", "checks", "mergeable"])
        .collect();
    let fields = fields_of(flags.fields.as_deref(), &defaults, false)?;
    if !flags.head.is_empty() {
        let Some(repo) = &run.repo else {
            return Err(PlanError::NoRepo);
        };
        let request = GhRequest::Heads {
            repo: repo.clone(),
            heads: flags.head.clone(),
            state,
            limit,
            fresh: flags.fresh,
        };
        let show = Show::List {
            fields,
            total: false,
            base: flags.base.clone(),
        };
        return Ok(Plan::One { request, show });
    }
    let base = flags
        .base
        .as_deref()
        .map(|base| qualifier("base", base))
        .transpose()?;
    if flags.search.is_none() {
        if base.is_none() {
            return Err(PlanError::Usage);
        }
        if run.repo.is_none() {
            return Err(PlanError::NoRepo);
        }
    }
    let text = flags
        .search
        .iter()
        .chain(&base)
        .map(String::as_str)
        .collect::<Vec<_>>()
        .join(" ");
    let query = search_text(
        run.repo.as_deref(),
        Some(ItemKind::Pr),
        Some(&state),
        Some(&text),
    );
    let request = GhRequest::Search {
        query,
        limit,
        fresh: flags.fresh,
    };
    let show = Show::List {
        fields,
        total: true,
        base: None,
    };
    Ok(Plan::One { request, show })
}

fn plan_search(positionals: &[String], flags: &Flags, limit: usize) -> Result<Plan, PlanError> {
    if positionals.is_empty() {
        return Err(PlanError::Usage);
    }
    let kind = match flags.kind.as_deref() {
        Some("prs") => Some(ItemKind::Pr),
        Some("issues") => Some(ItemKind::Issue),
        Some(_) => return Err(PlanError::Type),
        None => None,
    };
    // an explicit --repo only: a search is the one read that may span repos
    let query = search_text(
        flags.repo.as_deref(),
        kind,
        flags.state.as_deref(),
        Some(&positionals.join(" ")),
    );
    let request = GhRequest::Search {
        query,
        limit,
        fresh: flags.fresh,
    };
    let fields = fields_of(flags.fields.as_deref(), &DEFAULT_FIELDS, false)?;
    let show = Show::List {
        fields,
        total: true,
        base: None,
    };
    Ok(Plan::One { request, show })
}

fn plan_diff(positionals: &[String], repo: Option<&str>) -> Result<Plan, PlanError> {
    let [token] = positionals else {
        return Err(PlanError::Usage);
    };
    let (repo, number) = parse_ref(token, repo)?;
    Ok(Plan::Diff { repo, number })
}

fn plan<Deps: GhDeps>(
    sub: &str,
    positionals: &[String],
    run: &Run<'_, Deps>,
    limit: usize,
) -> Result<Plan, PlanError> {
    match sub {
        "issues" | "items" | "view" => plan_issues(positionals, &run.flags),
        "pr-state" => plan_pr_state(positionals, run),
        "linked" => plan_linked(positionals, run),
        "prs" => plan_prs(run, limit),
        "search" => plan_search(positionals, &run.flags, limit),
        "list" => plan_list(positionals, run, limit),
        "diff" => plan_diff(positionals, run.repo.as_deref()),
        _ => Err(PlanError::Usage),
    }
}

fn report_error<Deps: GhDeps>(deps: &Deps, reply: &GhReply) {
    if let Some(error) = &reply.error {
        deps.err(&format!("overbridge gh: {error}"));
    }
}

fn print_one<Deps: GhDeps>(run: &Run<'_, Deps>, show: &Show, reply: &GhReply) -> i32 {
    let deps = run.deps;
    let json = run.flags.json;
    match show {
        Show::Claimed { pr, fields } => {
            let empty = BTreeMap::new();
            let lines = render_items(
                &[*pr],
                reply.items.as_ref().unwrap_or(&empty),
                json,
                fields,
                Need::State,
            );
            deps.out(&format!("{}\n", lines.join("\n")));
            report_error(deps, reply);
            i32::from(
                reply
                    .items
                    .as_ref()
                    .is_none_or(|items| !items.contains_key(pr)),
            )
        }
        Show::List {
            fields,
            total,
            base,
        } => {
            let all = reply.list.as_deref().unwrap_or(&[]);
            let rows = base.as_ref().map_or_else(
                || Cow::Borrowed(all),
                |base| {
                    all.iter()
                        .filter(|item| item.base.as_ref() == Some(base))
                        .cloned()
                        .collect()
                },
            );
            let lines = list_lines(
                &rows,
                json,
                fields,
                &Run::<Deps>::age(reply),
                if *total { reply.total } else { None },
            );
            deps.out(&format!("{}\n", lines.join("\n")));
            report_error(deps, reply);
            0
        }
    }
}

fn linked_json_row(number: u64, item: Option<&ForgeItem>) -> Value {
    let mut row = Map::new();
    row.insert("number".into(), json!(number));
    if let Some(index) = item {
        row.insert("kind".into(), json!(index.kind));
        if let Some(closes) = &index.closes {
            row.insert("closes".into(), json!(closes));
        }
        if let Some(closed_by) = &index.closed_by {
            row.insert("closedBy".into(), json!(closed_by));
        }
    }
    Value::Object(row)
}

fn linked_group_lines(numbers: &[u64], reply: &GhReply, as_json: bool) -> Vec<String> {
    let items: Vec<Option<&ForgeItem>> = numbers
        .iter()
        .map(|number| {
            reply
                .items
                .as_ref()
                .and_then(|held| held.get(number))
                .and_then(|read| read.item.as_ref())
        })
        .collect();
    if !as_json {
        return linked_lines(&items, numbers);
    }
    let rows: Vec<Value> = numbers
        .iter()
        .zip(&items)
        .map(|(number, item)| linked_json_row(*number, *item))
        .collect();
    vec![Value::Array(rows).to_string()]
}

fn print_linked<Deps: GhDeps>(
    run: &Run<'_, Deps>,
    groups: &[Vec<u64>],
    replies: &[GhReply],
) -> i32 {
    let mut lines = Vec::new();
    for (numbers, reply) in groups.iter().zip(replies) {
        lines.extend(linked_group_lines(numbers, reply, run.flags.json));
        report_error(run.deps, reply);
    }
    run.deps.out(&format!("{}\n", lines.join("\n")));
    0
}

/// Run `overbridge gh <args>`; the exit code, or the text of a usage error.
///
/// # Errors
/// A usage error (bad flag, bad number, no repo), or a failed read.
pub async fn gh_command<Deps: GhDeps>(args: &[String], deps: &Deps) -> Result<i32, GhFailure> {
    let Some((sub, rest)) = args.split_first() else {
        return Err(GhFailure::Usage(GH_USAGE.into()));
    };
    let (flags, positionals) = parse_flags(rest)?;
    let limit = limit_of(&flags)?;
    let repo = flags.repo.clone().or_else(|| deps.repo());
    check_repo_flag(&flags)?;
    let run = Run { deps, flags, repo };
    match plan(sub, &positionals, &run, limit)? {
        Plan::Items {
            tokens,
            need,
            fields,
        } => run.items(&tokens, need, &fields).await,
        Plan::Diff { repo, number } => {
            let diff = deps.diff(&repo, number, run.flags.fresh).await?;
            deps.out(&diff);
            Ok(0)
        }
        Plan::One { request, show } => {
            let reply = deps.ask(&request).await?;
            Ok(print_one(&run, &show, &reply))
        }
        Plan::Linked { requests, groups } => {
            let mut replies = Vec::new();
            for request in &requests {
                replies.push(deps.ask(request).await?);
            }
            Ok(print_linked(&run, &groups, &replies))
        }
    }
}
