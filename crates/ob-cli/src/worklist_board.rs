//! The GitHub board readers of `overbridge worklist refresh`: GitHub Projects and issue boards.
//!
//! A reply of the wrong shape (a missing field, a value of the wrong type) is [`Fail::Unsupported`]: the refresh fails that source with its own note.

use std::collections::HashMap;
use std::io::Read as _;
use std::process::{Command, Stdio};
use std::sync::mpsc;
use std::time::Duration;

use ob_proto::gui::LevelNames;
use serde_json::{Map, Value, json};

use crate::gh_facts;
use crate::worklist_values::Values;

/// How long one `gh` or `jira` call may run.
const RUN_LIMIT: Duration = Duration::from_mins(15);

/// Most pages read per repo.
const MAX_PAGES: usize = 50;

/// What a finished command printed, trimmed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Out {
    pub ok: bool,
    pub stdout: String,
    pub stderr: String,
}

/// The process boundary: tests inject a fake.
pub trait Runner {
    fn run(&self, cmd: &[String]) -> Out;

    /// Whether `program` can be started at all.
    fn available(&self, _program: &str) -> bool {
        true
    }
}

/// Runs the command with the `PATH` of this process, every call time-limited.
#[derive(Debug, Clone, Copy, Default)]
pub struct CommandRunner;

impl Runner for CommandRunner {
    fn available(&self, program: &str) -> bool {
        std::env::var_os("PATH")
            .is_some_and(|path| std::env::split_paths(&path).any(|dir| dir.join(program).is_file()))
    }

    fn run(&self, cmd: &[String]) -> Out {
        let failed = |why: String| Out {
            ok: false,
            stdout: String::new(),
            stderr: why,
        };
        let Some((program, args)) = cmd.split_first() else {
            return failed(String::new());
        };
        ob_meter::count_spawn(program);
        let spawned = Command::new(program)
            .args(args)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn();
        let Ok(mut child) = spawned else {
            return failed(format!("{program}: cannot run"));
        };
        let (tx, rx) = mpsc::channel();

        if let Some(mut pipe) = child.stdout.take() {
            let tx = tx.clone();
            std::thread::spawn(move || {
                let mut buf = Vec::new();
                pipe.read_to_end(&mut buf).unwrap_or_default();
                tx.send((true, buf)).unwrap_or_default();
            });
        }

        if let Some(mut pipe) = child.stderr.take() {
            std::thread::spawn(move || {
                let mut buf = Vec::new();
                pipe.read_to_end(&mut buf).unwrap_or_default();
                tx.send((false, buf)).unwrap_or_default();
            });
        }
        let (mut stdout, mut stderr) = (Vec::new(), Vec::new());

        for _ in 0..2 {
            let Ok((is_stdout, buf)) = rx.recv_timeout(RUN_LIMIT) else {
                child.kill().unwrap_or_default();
                drop(child.wait());

                return failed(format!(
                    "{program} timed out after {}s",
                    RUN_LIMIT.as_secs()
                ));
            };

            if is_stdout {
                stdout = buf;
            } else {
                stderr = buf;
            }
        }
        let code = child.wait().ok().and_then(|string| string.code());

        let out = Out {
            ok: code == Some(0),
            stdout: String::from_utf8_lossy(&stdout).trim().to_owned(),
            stderr: String::from_utf8_lossy(&stderr).trim().to_owned(),
        };
        ob_meter::gh::spawned(program, args, out.ok, &out.stderr);
        out
    }
}

/// Why a board could not be read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Fail {
    /// The source adds a note with this message and no rows.
    Failed(String),
    /// A reply shape or other input that cannot be judged.
    Unsupported,
}

pub type Rows = Result<Vec<Value>, Fail>;

/// What the readers share: the process boundary, the values cache, the environment and the clock.
pub struct Ctx<'a> {
    pub runner: &'a dyn Runner,
    pub values: &'a Values,
    pub vars: &'a dyn Fn(&str) -> Option<String>,
    pub now: &'a dyn Fn() -> i64,
}

impl std::fmt::Debug for Ctx<'_> {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.debug_struct("Ctx").finish_non_exhaustive()
    }
}

/// A column name to a status, as `columns` (`board.columns`, keys lower-cased) maps it.
pub type Columns = HashMap<String, String>;

/// JavaScript's `String.prototype.trim`: its whitespace is not Rust's (`U+0085` stays, `U+FEFF`
/// goes).
#[must_use]
pub fn js_trim(string: &str) -> &str {
    string.trim_matches(|ch: char| {
        matches!(
            ch,
            '\t' | '\n' | '\u{b}' | '\u{c}' | '\r' | ' ' | '\u{a0}' | '\u{1680}' | '\u{2000}'
                ..='\u{200a}'
                    | '\u{2028}'
                    | '\u{2029}'
                    | '\u{202f}'
                    | '\u{205f}'
                    | '\u{3000}'
                    | '\u{feff}'
        )
    })
}

#[must_use]
pub fn status_from_column(column: Option<&str>, columns: &Columns) -> &'static str {
    let Some(column) = column.filter(|ch| !ch.is_empty()) else {
        return "todo";
    };
    let key = js_trim(column).to_lowercase();

    if let Some(status) = columns.get(&key) {
        return match status.as_str() {
            "todo" => "todo",
            "in-progress" => "in-progress",
            "blocked" => "blocked",
            _ => "done",
        };
    }

    if matches!(
        key.as_str(),
        "done" | "closed" | "complete" | "completed" | "released"
    ) {
        "done"
    } else if ["progress", "doing", "review", "started"]
        .iter()
        .any(|work| key.contains(work))
    {
        "in-progress"
    } else if key.contains("blocked") {
        "blocked"
    } else {
        "todo"
    }
}

/// `/^[A-Z][A-Z0-9_]*-\d+$/`.
fn is_jira_key(id: &str) -> bool {
    let Some((head, tail)) = id.rsplit_once('-') else {
        return false;
    };
    let mut chars = head.chars();

    chars.next().is_some_and(|ch| ch.is_ascii_uppercase())
        && chars.all(|ch| ch.is_ascii_uppercase() || ch.is_ascii_digit() || ch == '_')
        && !tail.is_empty()
        && tail.bytes().all(|byte| byte.is_ascii_digit())
}

#[must_use]
pub fn key_of(repo: &str, id: &str) -> String {
    if is_jira_key(id) {
        id.to_owned()
    } else {
        format!("{repo}#{id}")
    }
}

/// `String(n)` of a JSON integer JavaScript holds exactly.
///
/// # Errors
///
/// Returns [`Fail::Unsupported`] when the value is absent, not an integer or beyond 2^53.
pub fn id_of(value: Option<&Value>) -> Result<String, Fail> {
    value
        .and_then(Value::as_i64)
        .filter(|count| count.unsigned_abs() <= (1 << 53))
        .map(|count| count.to_string())
        .ok_or(Fail::Unsupported)
}

/// An optional string: absent and null are none, another type is not judged here.
///
/// # Errors
///
/// Returns [`Fail::Unsupported`] when the value is neither absent, null nor a string.
pub fn opt_str(value: Option<&Value>) -> Result<Option<String>, Fail> {
    match value {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(string)) => Ok(Some(string.clone())),
        Some(_) => Err(Fail::Unsupported),
    }
}

/// An optional list of strings; absent and null are empty.
///
/// # Errors
///
/// Returns [`Fail::Unsupported`] when the value is not an array or an item is not a string.
pub fn str_list(value: Option<&Value>) -> Result<Vec<String>, Fail> {
    match value {
        None | Some(Value::Null) => Ok(Vec::new()),
        Some(Value::Array(arg)) => arg
            .iter()
            .map(|string| string.as_str().map(str::to_owned).ok_or(Fail::Unsupported))
            .collect(),
        Some(_) => Err(Fail::Unsupported),
    }
}

/// An object member that must be an object (or absent or null).
///
/// # Errors
///
/// Returns [`Fail::Unsupported`] when the value is another type.
pub const fn opt_obj(value: Option<&Value>) -> Result<Option<&Map<String, Value>>, Fail> {
    match value {
        None | Some(Value::Null) => Ok(None),
        Some(Value::Object(obj)) => Ok(Some(obj)),
        Some(_) => Err(Fail::Unsupported),
    }
}

/// A work row's JSON, its fields in cache order.
#[must_use]
pub fn row_json(fields: Vec<(&str, Value)>) -> Value {
    Value::Object(
        fields
            .into_iter()
            .map(|(kind, value)| (kind.to_owned(), value))
            .collect(),
    )
}

fn parse(text: &str) -> Result<Value, Fail> {
    serde_json::from_str(text).ok().ok_or(Fail::Unsupported)
}

/// `worklist-scope`: whose issues the list shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Scope {
    Assigned,
    Unassigned,
    All,
}

impl Scope {
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::Assigned => "assigned",
            Self::Unassigned => "unassigned",
            Self::All => "all",
        }
    }

    #[must_use]
    pub fn parse(string: &str) -> Option<Self> {
        match string {
            "assigned" => Some(Self::Assigned),
            "unassigned" => Some(Self::Unassigned),
            "all" => Some(Self::All),
            _ => None,
        }
    }
}

const BOARD_FIELDS: &str = "pageInfo{hasNextPage endCursor} nodes{number title url updatedAt assignees(first:1){totalCount} projectItems(first:10){nodes{project{number title resourcePath} fieldValueByName(name:\"Status\"){...on ProjectV2ItemFieldSingleSelectValue{name}}}} labels(first:20){nodes{name}}";

/// What an issue's place in the hierarchy, its PRs and its description are read from.
const HIERARCHY_FIELDS: &str = "body repository{nameWithOwner} issueType{name} subIssuesSummary{total completed} blockedBy(first:20){nodes{number state title url repository{nameWithOwner}}} subIssues(first:50){nodes{subIssuesSummary{total}}} parent{number title repository{nameWithOwner} issueType{name} subIssuesSummary{total completed} subIssues(first:50){nodes{subIssuesSummary{total}}} parent{number title repository{nameWithOwner} issueType{name} subIssuesSummary{total completed}}} closedByPullRequestsReferences(first:5){nodes{number url title headRefName body repository{nameWithOwner}}}";

fn board_query(scope: Scope) -> String {
    let assigned = scope == Scope::Assigned;

    format!(
        "query($owner:String!,$name:String!{},$after:String){{repository(owner:$owner,name:$name){{issues(first:100,after:$after,states:OPEN,{}orderBy:{{field:UPDATED_AT,direction:DESC}}){{{BOARD_FIELDS} {HIERARCHY_FIELDS}}}}}}}}}",
        if assigned { ",$login:String!" } else { "" },
        if assigned {
            "filterBy:{assignee:$login},"
        } else {
            ""
        },
    )
}

/// The member `key` of an object, or none when `v` is absent, null or has no such member.
fn member<'a>(value: Option<&'a Value>, key: &str) -> Result<Option<&'a Value>, Fail> {
    match value {
        None | Some(Value::Null) => Ok(None),
        Some(Value::Object(obj)) => Ok(obj.get(key).filter(|value| !value.is_null())),
        Some(_) => Err(Fail::Unsupported),
    }
}

fn nodes_of(reply: &Value) -> Result<Option<&Value>, Fail> {
    let issues = member(
        member(member(Some(reply), "data")?, "repository")?,
        "issues",
    )?;

    Ok(issues)
}

fn next_cursor(reply: &Value) -> Result<Option<String>, Fail> {
    let info = member(nodes_of(reply)?, "pageInfo")?;
    let more = member(info, "hasNextPage")?;
    let cursor = member(info, "endCursor")?;

    match (more, cursor) {
        (Some(Value::Bool(true)), Some(Value::String(ch))) if !ch.is_empty() => {
            Ok(Some(ch.clone()))
        }
        (Some(Value::Bool(true)), Some(_)) => Err(Fail::Unsupported),
        (Some(Value::Bool(_)) | None, _) => Ok(None),
        (Some(_), _) => Err(Fail::Unsupported),
    }
}

fn truthy_name(value: Option<&Value>) -> Result<Option<String>, Fail> {
    match value {
        None | Some(Value::Null | Value::Bool(false)) => Ok(None),
        Some(Value::String(string)) if string.is_empty() => Ok(None),
        Some(Value::String(string)) => Ok(Some(string.clone())),
        Some(_) => Err(Fail::Unsupported),
    }
}

fn in_scope(count: &Value, scope: Scope) -> Result<bool, Fail> {
    if scope != Scope::Unassigned {
        return Ok(true);
    }
    let unheld = member(member(Some(count), "assignees")?, "totalCount")?
        .is_none_or(|value| value.as_f64() == Some(0.0));

    Ok(unheld)
}

/// The `Status` of the first project item that has one.
fn board_column(count: &Value) -> Result<Option<String>, Fail> {
    let Some(items) = member(Some(count), "projectItems")? else {
        return Ok(None);
    };
    let Some(Value::Array(nodes)) = items.get("nodes") else {
        return Err(Fail::Unsupported);
    };

    for item in nodes {
        let name = member(member(Some(item), "fieldValueByName")?, "name")?;

        if let Some(name) = truthy_name(name)? {
            return Ok(Some(name));
        }
    }

    Ok(None)
}

fn status_from_labels(labels: &[String]) -> &'static str {
    let none = Columns::new();
    let found: Vec<&str> = labels
        .iter()
        .map(|line| status_from_column(Some(line), &none))
        .collect();

    if found.contains(&"blocked") {
        "blocked"
    } else if found.contains(&"in-progress") {
        "in-progress"
    } else {
        "todo"
    }
}

fn required_str(value: Option<&Value>) -> Result<String, Fail> {
    value
        .and_then(Value::as_str)
        .map(str::to_owned)
        .ok_or(Fail::Unsupported)
}

fn type_of(issue: &Value) -> Result<Option<String>, Fail> {
    opt_str(member(member(Some(issue), "issueType")?, "name")?)
        .map(|name| name.map(|name| name.to_lowercase()))
}

/// Whether one of the issue's sub-issues has sub-issues of its own.
fn has_grandchildren(issue: &Value) -> bool {
    issue
        .pointer("/subIssues/nodes")
        .and_then(Value::as_array)
        .is_some_and(|nodes| {
            nodes.iter().any(|node| {
                node.pointer("/subIssuesSummary/total")
                    .and_then(Value::as_u64)
                    .is_some_and(|total| total > 0)
            })
        })
}

/// The level the user listed the issue's type under.
fn mapped(issue: &Value, levels: &LevelNames) -> Result<Option<&'static str>, Fail> {
    Ok(type_of(issue)?.and_then(|kind| levels.level_of(&kind)))
}

fn is_epic(issue: &Value, levels: &LevelNames) -> Result<bool, Fail> {
    if let Some(level) = mapped(issue, levels)? {
        return Ok(level == "epic");
    }

    Ok(match type_of(issue)?.as_deref() {
        Some("epic") => true,
        Some("initiative") => false,
        _ => has_grandchildren(issue),
    })
}

fn is_initiative(issue: &Value, levels: &LevelNames) -> Result<bool, Fail> {
    Ok(match mapped(issue, levels)? {
        Some(level) => level == "initiative",
        None => type_of(issue)?.as_deref() == Some("initiative"),
    })
}

fn repo_of(node: &Value) -> Option<&str> {
    node.pointer("/repository/nameWithOwner")
        .and_then(Value::as_str)
}

/// Whether `node` is in another repo than `issue`, so this repo's name cannot key it.
fn elsewhere(issue: &Value, node: &Value) -> bool {
    matches!((repo_of(issue), repo_of(node)), (Some(own), Some(other)) if own != other)
}

fn level_of(issue: &Value, under_task: bool, levels: &LevelNames) -> Result<&'static str, Fail> {
    if let Some(level) = mapped(issue, levels)? {
        return Ok(level);
    }

    Ok(if is_initiative(issue, levels)? {
        "initiative"
    } else if is_epic(issue, levels)? {
        "epic"
    } else if under_task {
        "subtask"
    } else {
        "task"
    })
}

/// An issue's first project is its initiative, keyed by path: numbers repeat across owners.
fn initiative_of(issue: &Value) -> Result<Vec<(&'static str, Value)>, Fail> {
    let project = issue
        .pointer("/projectItems/nodes")
        .and_then(Value::as_array)
        .and_then(|nodes| nodes.iter().find_map(|node| node.get("project")));
    let Some(project) = project.filter(|project| !project.is_null()) else {
        return Ok(Vec::new());
    };
    let key = opt_str(project.get("resourcePath"))?.ok_or(Fail::Unsupported)?;
    let mut fields = vec![("initiative", json!(key))];

    if let Some(title) = opt_str(project.get("title"))? {
        fields.push(("initiativeTitle", json!(title)));
    }

    Ok(fields)
}

fn epic_fields(repo: &str, epic: &Value) -> Result<Vec<(&'static str, Value)>, Fail> {
    let mut fields = vec![("epic", json!(key_of(repo, &id_of(epic.get("number"))?)))];

    if let Some(title) = opt_str(epic.get("title"))? {
        fields.push(("epicTitle", json!(title)));
    }
    if let Some(progress) = progress_of(epic) {
        fields.push(("epicProgress", progress));
    }

    Ok(fields)
}

fn progress_of(epic: &Value) -> Option<Value> {
    let count = |key: &str| {
        epic.get("subIssuesSummary")?
            .get(key)
            .and_then(Value::as_u64)
    };
    let total = count("total").filter(|total| *total > 0)?;

    Some(json!({"done": count("completed")?, "total": total}))
}

/// The level, epic and initiative of an issue, then the `text` and `pulls` the join reads.
fn hierarchy(
    repo: &str,
    issue: &Value,
    levels: &LevelNames,
) -> Result<Vec<(&'static str, Value)>, Fail> {
    let parent = member(Some(issue), "parent")?;
    let parent_is_epic = parent
        .map(|parent| is_epic(parent, levels))
        .transpose()?
        .unwrap_or(false);
    let parent_is_initiative = parent
        .map(|parent| is_initiative(parent, levels))
        .transpose()?
        .unwrap_or(false);
    let under_task = parent.is_some() && !parent_is_epic && !parent_is_initiative;
    let level = level_of(issue, under_task, levels)?;
    let mut fields = vec![("level", json!(level))];
    // a grandparent has sub-issues with their own, so it is an epic unless its type says initiative
    let epic = match parent {
        _ if level == "epic" || level == "initiative" || parent_is_initiative => None,
        Some(parent) if parent_is_epic => Some(parent),
        _ => match member(parent, "parent")? {
            Some(above)
                if !is_initiative(above, levels)?
                    && !matches!(mapped(above, levels)?, Some("task" | "subtask")) =>
            {
                Some(above)
            }
            _ => None,
        },
    }
    .filter(|epic| !elsewhere(issue, epic));

    if let Some(epic) = epic {
        fields.extend(epic_fields(repo, epic)?);
    }
    fields.extend(initiative_of(issue)?);

    fields.extend(graph_fields(repo, issue)?);

    if let Some(body) = opt_str(issue.get("body"))?.filter(|body| !body.is_empty()) {
        fields.push(("text", json!(body)));
    }
    let pulls = issue
        .pointer("/closedByPullRequestsReferences/nodes")
        .and_then(Value::as_array)
        .map_or(&[][..], Vec::as_slice);

    if !pulls.is_empty() {
        let pulls = pulls
            .iter()
            .map(|pull| {
                let other = repo_of(pull)
                    .filter(|_| elsewhere(issue, pull))
                    .and_then(|slug| slug.rsplit('/').next());

                pull_json(other.unwrap_or(repo), pull)
            })
            .collect::<Result<Vec<_>, _>>()?;

        fields.push(("pulls", Value::Array(pulls)));
    }

    Ok(fields)
}

fn graph_fields(repo: &str, issue: &Value) -> Result<Vec<(&'static str, Value)>, Fail> {
    let mut fields = Vec::new();

    if let Some(progress) = progress_of(issue) {
        fields.push(("subtaskProgress", progress));
    }
    let finished = finished_blockers(repo, issue)?;

    if !finished.is_empty() {
        fields.push(("finishedBlockers", Value::Array(finished)));
    }

    Ok(fields)
}

fn finished_blockers(repo: &str, issue: &Value) -> Result<Vec<Value>, Fail> {
    issue
        .pointer("/blockedBy/nodes")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter(|node| node.get("state").and_then(Value::as_str) == Some("CLOSED"))
        .map(|node| {
            let other = repo_of(node)
                .filter(|_| elsewhere(issue, node))
                .and_then(|slug| slug.rsplit('/').next());
            let text = |key: &str| opt_str(node.get(key)).map(Option::unwrap_or_default);

            Ok(json!({
                "id": key_of(other.unwrap_or(repo), &id_of(node.get("number"))?),
                "title": text("title")?,
                "url": text("url")?,
            }))
        })
        .collect()
}

/// A PR as the join reads it.
fn pull_json(repo: &str, pull: &Value) -> Result<Value, Fail> {
    let text = |key: &str| opt_str(pull.get(key)).map(Option::unwrap_or_default);

    Ok(json!({
        "repo": repo,
        "number": pull.get("number").and_then(Value::as_u64).ok_or(Fail::Unsupported)?,
        "url": text("url")?,
        "title": text("title")?,
        "branch": text("headRefName")?,
        "body": text("body")?,
    }))
}

/// Your open PRs of `slug`, for a ticket system's rows to claim.
///
/// # Errors
///
/// Returns [`Fail::Failed`] when `gh` cannot list them, and [`Fail::Unsupported`] when the reply is not shaped as expected.
pub fn pull_rows(ctx: &Ctx<'_>, slug: &str, repo: &str) -> Rows {
    let cmd: Vec<String> = [
        "gh",
        "pr",
        "list",
        "-R",
        slug,
        "--state",
        "open",
        "--author",
        "@me",
        "--limit",
        "100",
        "--json",
        "number,url,title,headRefName,body",
    ]
    .map(str::to_owned)
    .to_vec();
    let out = ctx.runner.run(&cmd);

    if !out.ok {
        return Err(Fail::Failed(format!(
            "github: reading the PRs of {slug} failed: {}",
            first_line(out.stderr.trim())
        )));
    }
    let Value::Array(pulls) = parse(&out.stdout)? else {
        return Err(Fail::Unsupported);
    };

    pulls.iter().map(|pull| pull_json(repo, pull)).collect()
}

/// Reads the hierarchy of a project board's issues, which `gh project item-list` does not give.
pub(crate) fn add_hierarchy(
    ctx: &Ctx<'_>,
    slug: &str,
    repo: &str,
    rows: &mut [Value],
) -> Result<(), Fail> {
    let (owner, name) = slug.split_once('/').unwrap_or((slug, ""));
    let levels = ctx.values.mapping().github;

    for chunk in rows.chunks_mut(50) {
        let issues = chunk
            .iter()
            .filter_map(|row| row.get("id").and_then(Value::as_str))
            .map(|id| format!("i{id}:issue(number:{id}){{projectItems(first:10){{nodes{{project{{title resourcePath}}}}}} {HIERARCHY_FIELDS}}}"))
            .collect::<Vec<_>>()
            .join(" ");
        let cmd: Vec<String> = [
            "gh",
            "api",
            "graphql",
            "-f",
            &format!("query=query($owner:String!,$name:String!){{repository(owner:$owner,name:$name){{{issues}}}}}"),
            "-F",
            &format!("owner={owner}"),
            "-F",
            &format!("name={name}"),
        ]
        .map(str::to_owned)
        .to_vec();
        let out = ctx.runner.run(&cmd);

        if !out.ok {
            return Err(Fail::Failed(format!(
                "github: reading {slug} failed: {}",
                first_line(out.stderr.trim())
            )));
        }
        let reply = parse(&out.stdout)?;
        let found = member(member(Some(&reply), "data")?, "repository")?;

        for row in chunk {
            let alias = format!("i{}", row.get("id").and_then(Value::as_str).unwrap_or(""));
            let Some(issue) = member(found, &alias)? else {
                continue;
            };
            let parent = member(Some(issue), "parent")?
                .filter(|parent| !elsewhere(issue, parent))
                .map(|parent| id_of(parent.get("number")))
                .transpose()?;
            let fields = hierarchy(repo, issue, &levels)?;
            let Value::Object(row) = row else {
                continue;
            };

            if let Some(parent) = parent {
                row.insert("parent".to_owned(), json!(key_of(repo, &parent)));
            }
            row.extend(
                fields
                    .into_iter()
                    .map(|(key, value)| (key.to_owned(), value)),
            );
        }
    }

    Ok(())
}

fn rows_from_graphql(
    reply: &Value,
    repo: &str,
    columns: &Columns,
    scope: Scope,
    levels: &LevelNames,
) -> Result<Vec<Value>, Fail> {
    let nodes = match member(nodes_of(reply)?, "nodes")? {
        None => return Ok(Vec::new()),
        Some(Value::Array(arg)) => arg,
        Some(_) => return Err(Fail::Unsupported),
    };
    let mut rows = Vec::new();

    for count in nodes {
        if !in_scope(count, scope)? {
            continue;
        }
        let Some(Value::Array(label_nodes)) = count.pointer("/labels/nodes") else {
            return Err(Fail::Unsupported);
        };
        let labels = label_nodes
            .iter()
            .map(|line| required_str(line.get("name")))
            .collect::<Result<Vec<_>, _>>()?;
        let column = board_column(count)?;
        let from_column = status_from_column(column.as_deref(), columns);
        let status = if from_column == "todo" {
            status_from_labels(&labels)
        } else {
            from_column
        };
        let Some(Value::Array(blockers)) = count.pointer("/blockedBy/nodes") else {
            return Err(Fail::Unsupported);
        };
        let mut blocked_by = Vec::new();

        for byte in blockers {
            if byte.get("state").and_then(Value::as_str) == Some("OPEN") {
                blocked_by.push(json!(key_of(repo, &id_of(byte.get("number"))?)));
            }
        }
        let mut fields = vec![
            ("repo", json!(repo)),
            ("id", json!(id_of(count.get("number"))?)),
            ("title", json!(required_str(count.get("title"))?)),
            ("url", json!(required_str(count.get("url"))?)),
            ("status", json!(status)),
            ("labels", json!(labels)),
            ("blockedBy", Value::Array(blocked_by)),
            ("updatedAt", json!(required_str(count.get("updatedAt"))?)),
        ];

        if let Some(parent) =
            member(Some(count), "parent")?.filter(|parent| !elsewhere(count, parent))
        {
            fields.push(("parent", json!(key_of(repo, &id_of(parent.get("number"))?))));
        }
        fields.extend(hierarchy(repo, count, levels)?);

        rows.push(row_json(fields));
    }

    Ok(rows)
}

/// The first line of what a failed command printed.
fn first_line(string: &str) -> &str {
    string.lines().next().unwrap_or("")
}

/// Who `gh` is signed in as, kept per account for an hour in `values.json`.
pub(crate) fn github_login(ctx: &Ctx<'_>) -> Result<String, Fail> {
    let mut failure = String::new();
    let found = gh_facts::login(ctx.values, ctx.vars, (ctx.now)(), |args| {
        let cmd: Vec<String> = std::iter::once(&"gh")
            .chain(args)
            .map(|word| (*word).to_owned())
            .collect();
        let who = ctx.runner.run(&cmd);
        first_line(if who.stderr.is_empty() {
            &who.stdout
        } else {
            &who.stderr
        })
        .clone_into(&mut failure);

        who.ok.then_some(who.stdout)
    });

    found.ok_or_else(|| {
        Fail::Failed(format!(
            "github: cannot tell who is signed in. gh api user failed: {}",
            if failure.is_empty() {
                "gh printed nothing"
            } else {
                &failure
            }
        ))
    })
}

/// Open issues of `slug` as work rows of `repo`.
///
/// # Errors
///
/// Returns [`Fail::Failed`] with the `gh` failure text when a query fails, and [`Fail::Unsupported`] when a reply has an unexpected shape.
pub fn github_rows(ctx: &Ctx<'_>, slug: &str, repo: &str, columns: &Columns, scope: Scope) -> Rows {
    let (owner, name) = slug.split_once('/').unwrap_or((slug, ""));
    let name = name.split('/').next().unwrap_or("");
    let mut login = Vec::new();

    if scope == Scope::Assigned {
        login.extend(["-F".to_owned(), format!("login={}", github_login(ctx)?)]);
    }
    let mut rows = Vec::new();
    let mut after: Option<String> = None;

    for _ in 0..MAX_PAGES {
        let mut cmd: Vec<String> = [
            "gh",
            "api",
            "graphql",
            "-f",
            &format!("query={}", board_query(scope)),
            "-F",
            &format!("owner={owner}"),
            "-F",
            &format!("name={name}"),
        ]
        .map(str::to_owned)
        .to_vec();

        cmd.extend(login.iter().cloned());

        if let Some(after) = &after {
            cmd.extend(["-F".to_owned(), format!("after={after}")]);
        }
        let row = ctx.runner.run(&cmd);

        if !row.ok {
            return Err(Fail::Failed(format!(
                "github: reading {slug} failed: {}",
                if row.stderr.is_empty() {
                    &row.stdout
                } else {
                    &row.stderr
                }
            )));
        }
        let reply = parse(&row.stdout)?;

        let levels = ctx.values.mapping().github;

        rows.extend(rows_from_graphql(&reply, repo, columns, scope, &levels)?);
        after = next_cursor(&reply)?;

        if after.is_none() {
            return Ok(rows);
        }
    }

    Err(Fail::Failed(format!(
        "github: {slug} has more than {} open issues, stopping",
        MAX_PAGES * 100
    )))
}

/// A Projects v2 board: `worklist-project`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Project {
    pub owner: String,
    pub number: u64,
    pub statuses: Option<Vec<String>>,
}

/// Parses `<owner>/<number>`, or a bare number for `default_owner`.
pub fn parse_project(
    spec: &str,
    default_owner: Option<&str>,
    statuses: Option<&[String]>,
) -> Option<Project> {
    let spec = js_trim(spec);
    let (owner, number) = match spec.rsplit_once('/') {
        Some((owner, number)) => (Some(owner), number),
        None => (None, spec),
    };

    if owner.is_some_and(|obj| obj.is_empty() || !obj.chars().all(is_word_char)) {
        return None;
    }

    if number.is_empty() || !number.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    let owner = owner.or(default_owner).filter(|obj| !obj.is_empty())?;

    Some(Project {
        owner: owner.to_owned(),
        number: number.parse().ok()?,
        statuses: statuses.map(<[String]>::to_vec),
    })
}

/// `[\w.-]`.
#[must_use]
pub const fn is_word_char(ch: char) -> bool {
    ch.is_ascii_alphanumeric() || matches!(ch, '_' | '.' | '-')
}

/// Items of a Projects v2 board that belong to `slug`.
///
/// # Errors
///
/// Returns [`Fail::Failed`] with the `gh` failure text when the item list cannot be read, and [`Fail::Unsupported`] when the reply has an unexpected shape.
pub fn project_rows(
    ctx: &Ctx<'_>,
    board: &Project,
    slug: &str,
    repo: &str,
    columns: &Columns,
) -> Rows {
    let cmd: Vec<String> = [
        "gh",
        "project",
        "item-list",
        &board.number.to_string(),
        "--owner",
        &board.owner,
        "--limit",
        "500",
        "--format",
        "json",
    ]
    .map(str::to_owned)
    .to_vec();
    let row = ctx.runner.run(&cmd);

    if !row.ok {
        let why = if row.stderr.is_empty() {
            &row.stdout
        } else {
            &row.stderr
        };

        return Err(Fail::Failed(format!(
            "github: reading project {}/{} failed: {}. Check `gh auth refresh -s project`",
            board.owner,
            board.number,
            first_line(why.trim())
        )));
    }

    rows_from_project(
        &parse(&row.stdout)?,
        slug,
        repo,
        board.statuses.as_deref(),
        columns,
    )
}

fn rows_from_project(
    reply: &Value,
    slug: &str,
    repo: &str,
    statuses: Option<&[String]>,
    columns: &Columns,
) -> Rows {
    let items = match member(Some(reply), "items")? {
        None => return Ok(Vec::new()),
        Some(Value::Array(arg)) => arg,
        Some(_) => return Err(Fail::Unsupported),
    };
    let want: Option<Vec<String>> = statuses.map(|string| {
        string
            .iter()
            .map(|string| js_trim(string).to_lowercase())
            .collect()
    });
    let mut rows = Vec::new();

    for index in items {
        let Value::Object(item) = index else {
            return Err(Fail::Unsupported);
        };
        let Some(Value::Object(ch)) = item.get("content") else {
            if item.get("content").is_none_or(Value::is_null) {
                continue;
            }

            return Err(Fail::Unsupported);
        };

        if ch.get("type").and_then(Value::as_str) != Some("Issue")
            || !ch.contains_key("number")
            || ch.get("repository").and_then(Value::as_str) != Some(slug)
        {
            continue;
        }
        let item_status = opt_str(item.get("status"))?;
        let status = status_from_column(item_status.as_deref(), columns);
        let skip = want.as_ref().map_or_else(
            || status == "done",
            |want| !want.contains(&js_trim(item_status.as_deref().unwrap_or("")).to_lowercase()),
        );

        if skip {
            continue;
        }
        let mut labels = str_list(item.get("labels"))?;

        if let Some(priority) = truthy_name(item.get("priority"))? {
            labels.push(priority);
        }
        let title = match opt_str(ch.get("title"))? {
            Some(tag) => tag,
            None => opt_str(item.get("title"))?.unwrap_or_default(),
        };

        rows.push(row_json(vec![
            ("repo", json!(repo)),
            ("id", json!(id_of(ch.get("number"))?)),
            ("title", json!(title)),
            ("url", json!(opt_str(ch.get("url"))?.unwrap_or_default())),
            ("status", json!(status)),
            ("labels", json!(labels)),
            ("blockedBy", json!([])),
            ("updatedAt", json!("")),
        ]));
    }

    Ok(rows)
}

#[cfg(test)]
mod tests {
    use super::*;
    use pretty_assertions::assert_eq;

    fn columns(pairs: &[(&str, &str)]) -> Columns {
        pairs
            .iter()
            .map(|(kind, value)| ((*kind).to_owned(), (*value).to_owned()))
            .collect()
    }

    #[test]
    fn column_names_map_to_statuses() {
        let none = Columns::new();
        let custom = columns(&[("qa", "blocked")]);

        assert_eq!(
            [
                status_from_column(Some(" Released "), &none),
                status_from_column(Some("In Review"), &none),
                status_from_column(Some("Blocked on QA"), &none),
                status_from_column(Some("Backlog"), &none),
                status_from_column(None, &none),
                status_from_column(Some("QA"), &custom),
            ],
            ["done", "in-progress", "blocked", "todo", "todo", "blocked"]
        );
    }

    #[rstest::rstest]
    #[case::typed_epic(json!({"issueType":{"name":"Epic"}}), "epic", None)]
    #[case::initiative(json!({"issueType":{"name":"Initiative"}}), "initiative", None)]
    #[case::grandchildren(json!({"subIssues":{"nodes":[{"subIssuesSummary":{"total":1}}]}}), "epic", None)]
    #[case::plain(json!({}), "task", None)]
    #[case::under_epic(json!({"parent":{"number":2,"issueType":{"name":"Epic"}}}), "task", Some("app#2"))]
    #[case::under_task(json!({"parent":{"number":2}}), "subtask", None)]
    #[case::under_task_under_epic(json!({"parent":{"number":2,"parent":{"number":1}}}), "subtask", Some("app#1"))]
    fn an_issue_takes_its_level_from_type_and_sub_issues(
        #[case] issue: Value,
        #[case] level: &str,
        #[case] epic: Option<&str>,
    ) {
        let fields = row_json(hierarchy("app", &issue, &LevelNames::default()).unwrap());
        let text = |key: &str| fields.get(key).and_then(Value::as_str);

        assert_eq!((text("level"), text("epic")), (Some(level), epic));
    }

    struct Gh(fn(&str) -> &'static str);

    impl Runner for Gh {
        fn run(&self, cmd: &[String]) -> Out {
            Out {
                ok: true,
                stdout: (self.0)(&cmd.join(" ")).to_owned(),
                stderr: String::new(),
            }
        }
    }

    fn with_gh<T>(gh: &Gh, read: impl Fn(&Ctx<'_>) -> T) -> T {
        let dir = tempfile::tempdir().unwrap();
        let values = Values::new(dir.path());
        let (vars, now) = (|_: &str| None, || 1_000);

        read(&Ctx {
            runner: gh,
            values: &values,
            vars: &vars,
            now: &now,
        })
    }

    #[test]
    fn a_project_board_reads_the_hierarchy_of_its_issues() {
        let gh = Gh(|line| {
            if line.contains("i5:issue(number:5)") {
                r#"{"data":{"repository":{"i5":{"parent":{"number":2,"title":"E","issueType":{"name":"Epic"}}}}}}"#
            } else {
                r#"{"items":[{"status":"Todo","content":{"type":"Issue","number":5,"repository":"acme/app"}}]}"#
            }
        });
        let board = parse_project("acme/3", None, None).unwrap();

        let rows = with_gh(&gh, |ctx| {
            let mut rows = project_rows(ctx, &board, "acme/app", "app", &Columns::new()).unwrap();

            add_hierarchy(ctx, "acme/app", "app", &mut rows).unwrap();
            rows
        });
        let read = ["level", "parent", "epic", "epicTitle"]
            .map(|key| rows[0].get(key).and_then(Value::as_str));

        assert_eq!(read, ["task", "app#2", "app#2", "E"].map(Some));
    }

    #[rstest::rstest]
    #[case::counted(json!({"total":3,"completed":2}), Some(json!({"done":2,"total":3})))]
    #[case::childless(json!({"total":0,"completed":0}), None)]
    #[case::unread(json!(null), None)]
    fn the_epic_brings_its_progress(#[case] summary: Value, #[case] progress: Option<Value>) {
        let issue =
            json!({"parent":{"number":2,"issueType":{"name":"Epic"},"subIssuesSummary":summary}});
        let fields = row_json(hierarchy("app", &issue, &LevelNames::default()).unwrap());

        assert_eq!(fields.get("epicProgress"), progress.as_ref());
    }

    #[test]
    fn a_parent_in_another_repo_or_an_initiative_is_not_the_epic() {
        for parent in [
            json!({"number":2,"issueType":{"name":"Epic"},"repository":{"nameWithOwner":"acme/lib"}}),
            json!({"number":2,"issueType":{"name":"Initiative"},"subIssues":{"nodes":[{"subIssuesSummary":{"total":1}}]}}),
        ] {
            let issue = json!({"repository":{"nameWithOwner":"acme/app"},"parent":parent});
            let fields = hierarchy("app", &issue, &LevelNames::default()).unwrap();

            assert!(fields.iter().all(|(key, _)| *key != "epic"), "{parent}");
        }
    }

    #[test]
    fn same_numbered_projects_of_two_owners_are_two_initiatives() {
        let read = ["acme", "globex"].map(|owner| {
            let project = json!({"number":1,"title":owner,"resourcePath":format!("/orgs/{owner}/projects/1")});
            let issue = json!({"projectItems":{"nodes":[{"project":project}]}});
            let fields = row_json(hierarchy("app", &issue, &LevelNames::default()).unwrap());

            ["initiative", "initiativeTitle"]
                .map(|key| fields.get(key).and_then(Value::as_str).map(str::to_owned))
        });
        let want = [
            ["/orgs/acme/projects/1", "acme"],
            ["/orgs/globex/projects/1", "globex"],
        ]
        .map(|row| row.map(|text| Some(text.to_owned())));

        assert_eq!(read, want);
    }

    #[test]
    fn open_prs_are_read_with_their_branch() {
        let gh =
            Gh(|_| r#"[{"number":9,"url":"u","title":"t","headRefName":"eng-1-fix","body":""}]"#);

        let pulls = with_gh(&gh, |ctx| pull_rows(ctx, "acme/app", "app").unwrap());

        assert_eq!(
            pulls,
            vec![
                json!({"repo":"app","number":9,"url":"u","title":"t","branch":"eng-1-fix","body":""})
            ]
        );
    }

    #[test]
    fn jira_keys_stand_alone_and_numbers_need_a_repo() {
        assert_eq!(
            (key_of("app", "ENG-12"), key_of("app", "12")),
            ("ENG-12".to_owned(), "app#12".to_owned())
        );
    }

    #[test]
    fn projects_parse_with_or_without_an_owner() {
        let want = |owner: &str, number| {
            Some(Project {
                owner: owner.to_owned(),
                number,
                statuses: None,
            })
        };

        assert_eq!(parse_project("acme/2", Some("x"), None), want("acme", 2));
        assert_eq!(parse_project(" 7 ", Some("x"), None), want("x", 7));
        assert_eq!(parse_project("acme/two", Some("x"), None), None);
        assert_eq!(parse_project("7", None, None), None);
    }

    #[test]
    fn the_unassigned_query_leaves_the_login_out() {
        assert_eq!(board_query(Scope::Unassigned).contains("login"), false);
        assert!(board_query(Scope::Assigned).contains("filterBy:{assignee:$login}"));
    }

    #[test]
    fn unassigned_keeps_an_issue_on_no_board_and_drops_a_held_one() {
        let free = json!({"assignees":{"totalCount":0},"projectItems":{"nodes":[]}});
        let held = json!({"assignees":{"totalCount":1},"projectItems":{"nodes":[]}});

        assert_eq!(
            [free, held].map(|issue| in_scope(&issue, Scope::Unassigned)),
            [Ok(true), Ok(false)]
        );
    }

    #[test]
    fn graphql_rows_take_status_from_the_column_then_the_labels() {
        let reply = json!({"data":{"repository":{"issues":{"nodes":[
            {"number":1,"title":"a","url":"u1","updatedAt":"t","assignees":{"totalCount":1},
             "projectItems":{"nodes":[{"fieldValueByName":{"name":"Done"}}]},
             "labels":{"nodes":[{"name":"blocked"}]},"parent":{"number":9},
             "subIssuesSummary":{"total":3,"completed":2},
             "blockedBy":{"nodes":[{"number":4,"state":"OPEN"},{"number":5,"state":"CLOSED","title":"old","url":"u5"}]}},
            {"number":2,"title":"b","url":"u2","updatedAt":"t","projectItems":{"nodes":[null]},
             "labels":{"nodes":[{"name":"In Progress"}]},"parent":null,"blockedBy":{"nodes":[]}}
        ]}}}});
        let rows = rows_from_graphql(
            &reply,
            "app",
            &Columns::new(),
            Scope::Assigned,
            &LevelNames::default(),
        )
        .unwrap();
        let status = |index: usize| rows.get(index).and_then(|row| row.get("status")).cloned();

        assert_eq!(
            (status(0), status(1)),
            (Some(json!("done")), Some(json!("in-progress")))
        );
        assert_eq!(
            rows.first().and_then(|row| row.get("blockedBy")).cloned(),
            Some(json!(["app#4"]))
        );
        assert_eq!(
            rows.first()
                .and_then(|row| row.get("finishedBlockers"))
                .cloned(),
            Some(json!([{"id":"app#5","title":"old","url":"u5"}]))
        );
        assert_eq!(
            rows.first()
                .and_then(|row| row.get("subtaskProgress"))
                .cloned(),
            Some(json!({"done":2,"total":3}))
        );
        assert_eq!(
            rows.first().and_then(|row| row.get("parent")).cloned(),
            Some(json!("app#9"))
        );
    }

    #[test]
    fn a_node_without_labels_is_left_to_typescript() {
        let reply = json!({"data":{"repository":{"issues":{"nodes":[{"number":1}]}}}});

        assert_eq!(
            rows_from_graphql(
                &reply,
                "app",
                &Columns::new(),
                Scope::All,
                &LevelNames::default()
            ),
            Err(Fail::Unsupported)
        );
    }

    #[test]
    fn project_items_of_other_repos_drafts_and_done_are_left_out() {
        let reply = json!({"items":[
            {"title":"keep","status":"Todo","priority":"P1","labels":["x"],"content":{"type":"Issue","number":3,"repository":"acme/app","title":"Three","url":"u3"}},
            {"title":"other","status":"Todo","content":{"type":"Issue","number":4,"repository":"acme/lib"}},
            {"title":"draft","status":"Todo","content":{"type":"DraftIssue"}},
            {"title":"gone","status":"Done","content":{"type":"Issue","number":5,"repository":"acme/app"}}
        ]});
        let rows = rows_from_project(&reply, "acme/app", "app", None, &Columns::new()).unwrap();

        assert_eq!(
            rows,
            vec![
                json!({"repo":"app","id":"3","title":"Three","url":"u3","status":"todo","labels":["x","P1"],"blockedBy":[],"updatedAt":""})
            ]
        );
    }

    #[test]
    fn a_cursor_pages_only_while_there_is_a_next_page() {
        let more = json!({"data":{"repository":{"issues":{"pageInfo":{"hasNextPage":true,"endCursor":"c1"}}}}});
        let last = json!({"data":{"repository":{"issues":{"pageInfo":{"hasNextPage":false,"endCursor":"c2"}}}}});

        assert_eq!(
            (next_cursor(&more), next_cursor(&last)),
            (Ok(Some("c1".to_owned())), Ok(None))
        );
    }

    #[test]
    fn a_listed_type_sets_the_level_of_an_issue_and_its_children() {
        let levels = LevelNames {
            epic: vec!["Feature".to_owned()],
            ..LevelNames::default()
        };
        let issue = json!({"number":3,"issueType":{"name":"Task"},"parent":{"number":2,"issueType":{"name":"feature"}}});

        let fields = row_json(hierarchy("app", &issue, &levels).unwrap());

        assert_eq!(
            (fields["level"].as_str(), fields["epic"].as_str()),
            (Some("task"), Some("app#2"))
        );
    }
}
