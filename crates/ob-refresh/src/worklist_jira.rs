//! The Jira board reader of `overbridge worklist refresh`: one row per assigned ticket.

use std::collections::{HashMap, HashSet};

use ob_proto::gui::LevelNames;
use serde_json::{Value, json};

use crate::worklist_board::{
    Columns, Ctx, Fail, Scope, js_trim, opt_obj, opt_str, row_json, status_from_column, str_list,
};
use crate::worklist_waits::{MAX_OUTSIDE, Walk};

/// The JQL filter used when the config sets none.
const DEFAULT_JQL: &str = r#"(sprint in openSprints() OR statusCategory = "In Progress")"#;

/// How long a parent ticket stays cached.
const PARENT_TTL_MS: i64 = 10 * 60_000;

/// How many levels above a listed ticket are read to find its epic.
const EPIC_LOOKUPS: usize = 2;

/// How many levels above a listed ticket are read to find its initiative.
const INITIATIVE_LOOKUPS: usize = 3;

const BLOCKED_BATCH: usize = 50;

const NO_RESULT: &str = "No result found";

fn priority_of(name: &str) -> Option<i64> {
    match js_trim(name).to_lowercase().as_str() {
        "highest" | "blocker" | "critical" => Some(0),
        "high" => Some(1),
        "medium" => Some(2),
        "low" | "lowest" | "trivial" => Some(3),
        _ => None,
    }
}

/// What is read of a ticket.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Info {
    key: String,
    summary: Option<String>,
    kind: Option<String>,
    parent: Option<String>,
    subtask: bool,
    /// The type's `hierarchyLevel`: -1 subtask, 0 task, 1 epic, above that an initiative.
    tier: Option<i64>,
    /// The level the user listed the type's name under.
    mapped: Option<&'static str>,
}

impl Info {
    /// The level from the type's place in the hierarchy, else its name and `subtask` flag.
    fn level(&self) -> &'static str {
        let kind = self.kind.as_deref().unwrap_or("").to_lowercase();

        if let Some(level) = self.mapped {
            return level;
        }

        match kind.as_str() {
            _ if self.tier.is_some_and(|tier| tier >= 2) => "initiative",
            _ if self.tier == Some(1) => "epic",
            _ if self.tier == Some(-1) => "subtask",
            "initiative" => "initiative",
            "epic" => "epic",
            "sub-task" | "subtask" => "subtask",
            _ if self.subtask => "subtask",
            _ => "task",
        }
    }

    fn is_epic(&self) -> bool {
        self.level() == "epic"
    }

    fn parent_key(&self) -> Option<&str> {
        self.parent.as_deref().filter(|part| !part.is_empty())
    }
}

/// The type name (`issueType`, else `issuetype`) and the other fields a listed ticket is read by.
fn info_of(issue: &Value, levels: &LevelNames) -> Result<Info, Fail> {
    let key = issue
        .get("key")
        .and_then(Value::as_str)
        .ok_or(Fail::Unsupported)?
        .to_owned();
    let fields = opt_obj(issue.get("fields"))?;
    let field = |key_k: &str| fields.and_then(|file| file.get(key_k));
    let kind_obj = opt_obj(field("issueType"))?
        .map_or_else(|| opt_obj(field("issuetype")), |obj| Ok(Some(obj)))?;

    let kind = opt_str(kind_obj.and_then(|obj| obj.get("name")))?;

    Ok(Info {
        key,
        mapped: kind.as_deref().and_then(|kind| levels.level_of(kind)),
        summary: opt_str(field("summary"))?,
        kind,
        parent: opt_str(opt_obj(field("parent"))?.and_then(|part| part.get("key")))?,
        subtask: kind_obj
            .and_then(|obj| obj.get("subtask"))
            .and_then(Value::as_bool)
            .unwrap_or(false),
        tier: kind_obj
            .and_then(|obj| obj.get("hierarchyLevel"))
            .and_then(Value::as_i64),
    })
}

/// One ticket from `jira issue view --raw` (or the cache), cut to what [`epic_of`] reads.
fn parse_ticket(text: &str) -> Option<Info> {
    let parsed: Value = serde_json::from_str(text).ok()?;
    let key = parsed.get("key")?.as_str()?.to_owned();
    let empty = serde_json::Map::new();
    let fields = parsed
        .get("fields")
        .and_then(Value::as_object)
        .unwrap_or(&empty);
    let name = |value: Option<&Value>| {
        value
            .and_then(|value| value.get("name"))
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_owned()
    };
    let kind = Some(name(fields.get("issuetype")))
        .filter(|count| !count.is_empty())
        .unwrap_or_else(|| name(fields.get("issueType")));
    let parent = fields
        .get("parent")
        .and_then(|part| part.get("key"))
        .and_then(Value::as_str)
        .map(str::to_owned);

    let subtask = ["issuetype", "issueType"].iter().any(|key| {
        fields
            .get(*key)
            .and_then(|kind| kind.get("subtask"))
            .and_then(Value::as_bool)
            .unwrap_or(false)
    });

    let tier = ["issuetype", "issueType"].iter().find_map(|key| {
        fields
            .get(*key)
            .and_then(|kind| kind.get("hierarchyLevel"))
            .and_then(Value::as_i64)
    });

    Some(Info {
        key,
        subtask,
        tier,
        summary: Some(
            fields
                .get("summary")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_owned(),
        ),
        kind: Some(kind),
        parent,
        mapped: None,
    })
}

/// The ticket as `JSON.stringify` stores it in the values cache.
fn ticket_json(info: &Info) -> String {
    let mut kind = serde_json::Map::from_iter([(
        "name".to_owned(),
        json!(info.kind.clone().unwrap_or_default()),
    )]);

    if info.subtask {
        kind.insert("subtask".to_owned(), json!(true));
    }

    if let Some(tier) = info.tier {
        kind.insert("hierarchyLevel".to_owned(), json!(tier));
    }

    json!({
        "key": info.key,
        "fields": {
            "summary": info.summary.clone().unwrap_or_default(),
            "issuetype": kind,
            "parent": info.parent.as_ref().map_or(Value::Null, |key_k| json!({ "key": key_k })),
        },
    })
    .to_string()
}

/// A ticket, kept in `values.json` for `PARENT_TTL_MS`.
fn read_ticket(ctx: &Ctx<'_>, key: &str) -> Option<Info> {
    let stored = ctx.values.cached(
        &format!("jira:ticket:{key}"),
        PARENT_TTL_MS,
        (ctx.now)(),
        || {
            let cmd: Vec<String> = std::iter::once("jira")
                .chain(ob_tickets::jira::view(key))
                .map(str::to_owned)
                .collect();
            let result = ctx.runner.run(&cmd);

            result
                .ok
                .then(|| parse_ticket(&result.stdout))
                .flatten()
                .map(|index| ticket_json(&index))
        },
    );

    stored
        .filter(|string| !string.is_empty())
        .and_then(|string| parse_ticket(&string))
        .map(|info| {
            let kind = info.kind.as_deref().unwrap_or("");
            let mapped = ctx.values.mapping().jira.level_of(kind);

            Info { mapped, ..info }
        })
}

/// The tickets above `issues` up to their initiatives, one level at a time.
fn ancestors_of(
    ctx: &Ctx<'_>,
    issues: &[Info],
    known: &HashSet<String>,
    level: usize,
) -> Result<Vec<Info>, Fail> {
    let mut missing: Vec<&str> = Vec::new();

    for index in issues.iter().filter(|index| index.level() != "initiative") {
        if let Some(part) = index.parent_key()
            && !missing.contains(&part)
            && !known.contains(part)
        {
            missing.push(part);
        }
    }

    if missing.is_empty() || level >= INITIATIVE_LOOKUPS {
        return Ok(Vec::new());
    }
    let mut found = Vec::new();

    for key_k in missing {
        found.extend(read_ticket(ctx, key_k));
    }
    let mut next = known.clone();

    next.extend(found.iter().map(|index| index.key.clone()));
    let mut all = found.clone();

    all.extend(ancestors_of(ctx, &found, &next, level.saturating_add(1))?);

    Ok(all)
}

/// The epic above `issue`: its parent when that is an epic, else its parent's epic.
fn epic_of<'a>(issue: &Info, known: &'a HashMap<String, Info>, depth: usize) -> Option<&'a Info> {
    let parent = issue.parent_key().and_then(|key_k| known.get(key_k));

    match parent {
        Some(part) if depth < EPIC_LOOKUPS => {
            if part.is_epic() {
                Some(part)
            } else {
                epic_of(part, known, depth.saturating_add(1))
            }
        }
        _ => None,
    }
}

fn linked_on<'a>(issue: &'a Value, side: &str) -> Result<Vec<(&'a str, &'a Value, bool)>, Fail> {
    let links = match issue.pointer("/fields/issueLinks") {
        None | Some(Value::Null) => return Ok(Vec::new()),
        Some(Value::Array(arg)) => arg,
        Some(_) => return Err(Fail::Unsupported),
    };
    let none = Columns::new();
    let mut out = Vec::new();

    for left in links {
        let kind = opt_obj(left.get("type"))?;
        let name = opt_str(kind.and_then(|item| item.get("name")))?;
        let inward = opt_str(kind.and_then(|item| item.get("inward")))?;

        if name.as_deref() != Some("Blocks") && inward.as_deref() != Some("is blocked by") {
            continue;
        }
        let Some(linked) = left.get(side).filter(|linked| !linked.is_null()) else {
            continue;
        };
        let status = opt_str(
            opt_obj(linked.get("fields").and_then(|file| file.get("status")))?
                .and_then(|string| string.get("name")),
        )?;
        let resolved = opt_str(
            opt_obj(linked.get("fields").and_then(|file| file.get("resolution")))?
                .and_then(|result| result.get("name")),
        )?
        .is_some_and(|count| !count.is_empty());

        let key = linked
            .get("key")
            .and_then(Value::as_str)
            .ok_or(Fail::Unsupported)?;

        let finished = status_from_column(status.as_deref(), &none) == "done" || resolved;

        out.push((key, linked, finished));
    }

    Ok(out)
}

/// Tickets on one side of `issue`'s blocking links that are still open.
fn open_linked(issue: &Value, side: &str) -> Result<Vec<String>, Fail> {
    Ok(linked_on(issue, side)?
        .into_iter()
        .filter(|&(_, _, finished)| !finished)
        .map(|(key, _, _)| key.to_owned())
        .collect())
}

fn finished_blockers(issue: &Value, base: Option<&str>) -> Result<Vec<Value>, Fail> {
    linked_on(issue, "inwardIssue")?
        .into_iter()
        .filter(|&(_, _, finished)| finished)
        .map(|(key, linked, _)| {
            let title = opt_str(linked.pointer("/fields/summary"))?.unwrap_or_default();

            Ok(json!({"id": key, "title": title, "url": browse_url(base, key)}))
        })
        .collect()
}

fn browse_url(base: Option<&str>, key: &str) -> String {
    match base {
        Some(base) if !base.is_empty() => ob_tickets::jira::browse(base, key),
        _ => String::new(),
    }
}

fn take_blocked(walk: &mut Walk<String>, issue: &Value) -> Result<(), Fail> {
    let Some(key) = issue.get("key").and_then(Value::as_str) else {
        return Err(Fail::Unsupported);
    };

    walk.reading(key);

    for blocked in open_linked(issue, "outwardIssue")? {
        walk.edge(key, &blocked, blocked.clone());
    }

    Ok(())
}

pub(crate) fn follow_blocked(ctx: &Ctx<'_>, walk: &mut Walk<String>) -> Result<(), Fail> {
    let mut followed: usize = 0;

    while !walk.queue.is_empty() {
        if followed >= MAX_OUTSIDE {
            walk.capped = true;
            break;
        }
        let size = BLOCKED_BATCH
            .min(walk.queue.len())
            .min(MAX_OUTSIDE.saturating_sub(followed));
        let batch: Vec<String> = walk.queue.drain(..size).collect();

        followed = followed.saturating_add(size);
        let jql = format!(
            "project IS NOT EMPTY AND statusCategory != Done AND key in ({})",
            batch.join(",")
        );
        let issues = match search(ctx, &jql, "the blocked tickets") {
            Err(Fail::Failed(why)) if why.contains(NO_RESULT) => Vec::new(),
            found => found?,
        };
        let mut open = HashSet::new();

        for issue in &issues {
            take_blocked(walk, issue)?;
            open.extend(issue.get("key").and_then(Value::as_str));
        }

        for key in batch.iter().filter(|key| !open.contains(key.as_str())) {
            walk.finished(key);
        }
    }

    Ok(())
}

pub(crate) fn jql_of(project: &str, filter: Option<&str>, scope: Scope) -> String {
    let assignee = match scope {
        Scope::Assigned => " AND assignee = currentUser()",
        Scope::Unassigned => " AND assignee is EMPTY",
        Scope::All => "",
    };

    // a chosen Unassigned or All list is not narrowed to the sprint unless the config says so
    let fallback = match scope {
        Scope::Assigned => DEFAULT_JQL,
        Scope::Unassigned | Scope::All => "",
    };
    let filter = js_trim(filter.unwrap_or(fallback));

    format!(
        "project = {project}{assignee} AND statusCategory != Done AND issuetype != Epic{}",
        if filter.is_empty() {
            String::new()
        } else {
            format!(" AND ({filter})")
        }
    )
}

/// What every row of one listing shares.
struct Listing<'a> {
    project: &'a str,
    repos: &'a [String],
    base: Option<&'a str>,
    known: HashMap<String, Info>,
}

/// `jira issue list`'s tickets for `jql`, as the JSON array it prints.
fn search(ctx: &Ctx<'_>, jql: &str, what: &str) -> Result<Vec<Value>, Fail> {
    let cmd: Vec<String> = ["jira", "issue", "list", "--jql", jql, "--raw"]
        .map(str::to_owned)
        .to_vec();
    let result = ctx.runner.run(&cmd);

    if !result.ok {
        return Err(Fail::Failed(format!(
            "jira: reading {what} failed: {}. Check `jira me` works and project-management.worklist-jql is valid JQL",
            if result.stderr.is_empty() {
                &result.stdout
            } else {
                &result.stderr
            }
            .trim()
        )));
    }
    let text = if result.stdout.is_empty() {
        "[]"
    } else {
        &result.stdout
    };
    let Ok(Value::Array(issues)) = serde_json::from_str::<Value>(text) else {
        return Err(Fail::Unsupported);
    };

    Ok(issues)
}

const SEARCH_PAGE: usize = 100;

fn is_done(issue: &Value) -> bool {
    let name = |field: &str| {
        issue
            .pointer(&format!("/fields/{field}/name"))
            .and_then(Value::as_str)
    };

    status_from_column(name("status"), &Columns::default()) == "done"
        || name("resolution").is_some_and(|resolution| !resolution.is_empty())
}

fn add_epic_progress(ctx: &Ctx<'_>, rows: &mut [Value]) {
    let mut read: HashMap<String, Option<Value>> = HashMap::new();

    for row in rows {
        let Some(epic) = row.get("epic").and_then(Value::as_str).map(str::to_owned) else {
            continue;
        };
        let progress = read.entry(epic).or_insert_with_key(|epic| {
            let children = search(
                ctx,
                &format!("project IS NOT EMPTY AND parent = {epic}"),
                epic,
            )
            .ok()?;
            let total = children.len();
            let done = children.iter().filter(|child| is_done(child)).count();

            (1..SEARCH_PAGE)
                .contains(&total)
                .then(|| json!({"done": done, "total": total}))
        });

        if let (Some(progress), Value::Object(row)) = (progress.clone(), row) {
            row.insert("epicProgress".to_owned(), progress);
        }
    }
}

const PARENT_BATCH: usize = 20;

fn children_of(ctx: &Ctx<'_>, parents: &[&str]) -> Result<Option<Vec<Value>>, Fail> {
    let jql = format!("project IS NOT EMPTY AND parent in ({})", parents.join(","));
    let children = match search(ctx, &jql, "the subtasks") {
        Err(Fail::Failed(why)) if why.contains(NO_RESULT) => Vec::new(),
        found => found?,
    };

    Ok((children.len() < SEARCH_PAGE).then_some(children))
}

fn add_subtask_progress(ctx: &Ctx<'_>, rows: &mut [Value]) {
    for batch in rows.chunks_mut(PARENT_BATCH) {
        let keys: Vec<&str> = batch
            .iter()
            .filter_map(|row| row.get("id").and_then(Value::as_str))
            .collect();
        let children = match children_of(ctx, &keys) {
            Ok(Some(children)) => children,
            Ok(None) => keys
                .iter()
                .filter_map(|&key| children_of(ctx, &[key]).ok().flatten())
                .flatten()
                .collect(),
            Err(_) => return,
        };
        let mut counts: HashMap<&str, (usize, usize)> = HashMap::new();

        for child in &children {
            let Some(parent) = child.pointer("/fields/parent/key").and_then(Value::as_str) else {
                continue;
            };
            let (done, total) = counts.entry(parent).or_default();

            *done = done.saturating_add(usize::from(is_done(child)));
            *total = total.saturating_add(1);
        }

        for row in batch {
            let found = row
                .get("id")
                .and_then(Value::as_str)
                .and_then(|key| counts.get(key))
                .copied();

            if let (Some((done, total)), Value::Object(row)) = (found, row) {
                row.insert(
                    "subtaskProgress".to_owned(),
                    json!({"done": done, "total": total}),
                );
            }
        }
    }
}

/// Open tickets assigned to the signed-in user in `project`, one row per ticket.
///
/// # Errors
///
/// Returns [`Fail::Failed`] when `jira` cannot list the tickets or their ancestors, and [`Fail::Unsupported`] when a reply has an unexpected shape.
pub(crate) fn jira_rows(
    ctx: &Ctx<'_>,
    project: &str,
    repos: &[String],
    jql: &str,
    site: Option<&str>,
) -> Result<(Vec<Value>, Walk<String>), Fail> {
    let issues = search(ctx, jql, project)?;
    let levels = ctx.values.mapping().jira;
    let listed = issues
        .iter()
        .map(|issue| info_of(issue, &levels))
        .collect::<Result<Vec<_>, _>>()?;
    let keys: HashSet<String> = listed.iter().map(|index| index.key.clone()).collect();
    let mut walk = Walk::default();

    walk.see(keys.iter().cloned());

    for issue in &issues {
        take_blocked(&mut walk, issue)?;
    }
    let ancestors = ancestors_of(ctx, &listed, &keys, 0)?;
    let known: HashMap<String, Info> = listed
        .iter()
        .chain(&ancestors)
        .map(|index| (index.key.clone(), index.clone()))
        .collect();
    let listing = Listing {
        project,
        repos,
        base: site.map(|string| string.trim_end_matches('/')),
        known,
    };
    let mut rows = Vec::new();

    for (issue, info) in issues.iter().zip(&listed) {
        rows.push(ticket_row(&listing, issue, info)?);
    }
    add_epic_progress(ctx, &mut rows);
    add_subtask_progress(ctx, &mut rows);

    Ok((rows, walk))
}

/// The parent, epic, priority and type of a ticket, for the ones that have them.
fn push_optional(
    row: &mut Vec<(&'static str, Value)>,
    listing: &Listing<'_>,
    info: &Info,
    priority: Option<i64>,
) {
    if let Some(part) = info.parent_key() {
        row.push(("parent", json!(part)));
    }

    row.push(("level", json!(info.level())));
    let epic = epic_of(info, &listing.known, 0);

    if let Some(epic) = epic {
        row.push(("epic", json!(epic.key)));

        if let Some(title) = epic.summary.as_deref().filter(|string| !string.is_empty()) {
            row.push(("epicTitle", json!(title)));
        }
    }

    if let Some(above) = epic.and_then(Info::parent_key) {
        row.push(("initiative", json!(above)));

        if let Some(title) = listing
            .known
            .get(above)
            .and_then(|found| found.summary.as_deref())
            .filter(|string| !string.is_empty())
        {
            row.push(("initiativeTitle", json!(title)));
        }
    }

    if let Some(part) = priority {
        row.push(("priority", json!(part)));
    }

    if let Some(kind) = info.kind.as_deref().filter(|key_k| !key_k.is_empty()) {
        row.push(("type", json!(kind)));
    }
}

/// The words of a description: a string, or the `text` nodes of an Atlassian document, a line per block.
fn plain_text(node: &Value, out: &mut String) {
    match node {
        Value::String(text) => out.push_str(text),
        Value::Object(obj) => {
            if let Some(text) = obj.get("text").and_then(Value::as_str) {
                out.push_str(text);
            }

            if let Some(content) = obj.get("content") {
                plain_text(content, out);
            }

            let kind = obj.get("type").and_then(Value::as_str);

            if matches!(
                kind,
                Some("paragraph" | "heading" | "codeBlock" | "hardBreak")
            ) {
                out.push('\n');
            }
        }
        Value::Array(nodes) => nodes.iter().for_each(|node| plain_text(node, out)),
        Value::Null | Value::Bool(_) | Value::Number(_) => {}
    }
}

/// One ticket as a row.
fn ticket_row(listing: &Listing<'_>, issue: &Value, info: &Info) -> Result<Value, Fail> {
    let (project, repos, base) = (listing.project, listing.repos, listing.base);
    let fields = opt_obj(issue.get("fields"))?;
    let field = |key_k: &str| fields.and_then(|file| file.get(key_k));
    let priority = match opt_obj(field("priority"))? {
        Some(part) => opt_str(part.get("name"))?.and_then(|count| priority_of(&count)),
        None => None,
    };
    let owner = match opt_obj(field("assignee"))? {
        Some(part) => opt_str(part.get("displayName"))?,
        None => None,
    };
    let state = match opt_obj(field("status"))? {
        Some(part) => opt_str(part.get("name"))?,
        None => None,
    };
    let mut row = vec![
        ("repo", json!(project)),
        ("repos", json!(repos)),
        ("id", json!(info.key)),
        ("title", json!(info.summary.clone().unwrap_or_default())),
        ("url", json!(browse_url(base, &info.key))),
        (
            "status",
            json!(status_from_column(state.as_deref(), &Columns::new())),
        ),
        ("labels", json!(str_list(field("labels"))?)),
        ("blockedBy", json!(open_linked(issue, "inwardIssue")?)),
        (
            "updatedAt",
            json!(opt_str(field("updated"))?.unwrap_or_default()),
        ),
    ];

    push_optional(&mut row, listing, info, priority);
    let mut body = String::new();

    if let Some(description) = field("description") {
        plain_text(description, &mut body);
    }

    if !body.trim().is_empty() {
        row.push(("text", json!(body.trim())));
    }

    if let Some(owner) = owner {
        row.push(("owner", json!(owner)));
    }

    if let Some(state) = state {
        row.push(("state", json!(state)));
    }
    let finished = finished_blockers(issue, base)?;

    if !finished.is_empty() {
        row.push(("finishedBlockers", Value::Array(finished)));
    }

    Ok(row_json(row))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::worklist_board::{Out, Runner};
    use crate::worklist_values::Values;
    use pretty_assertions::assert_eq;
    use std::cell::RefCell;

    struct Fake {
        replies: Vec<(&'static str, Out)>,
        calls: RefCell<Vec<String>>,
    }

    impl Runner for Fake {
        fn run(&self, cmd: &[String]) -> Out {
            let line = cmd.join(" ");

            self.calls.borrow_mut().push(line.clone());

            self.replies
                .iter()
                .find(|(needle, _)| line.contains(needle))
                .map_or_else(
                    || Out {
                        ok: false,
                        stdout: String::new(),
                        stderr: "no such ticket".to_owned(),
                    },
                    |(_, out)| out.clone(),
                )
        }
    }

    fn ok(text: &str) -> Out {
        Out {
            ok: true,
            stdout: text.to_owned(),
            stderr: String::new(),
        }
    }

    #[test]
    fn rows_carry_priority_type_blockers_and_the_epic_found_through_a_parent() {
        let dir = tempfile::tempdir().unwrap();
        let values = Values::new(dir.path());
        let runner = Fake {
            replies: vec![
                (
                    "parent in (ENG-2)",
                    ok(
                        r#"[{"key":"ENG-3","fields":{"status":{"name":"Done"},"parent":{"key":"ENG-2"}}},{"key":"ENG-4","fields":{"status":{"name":"To Do"},"parent":{"key":"ENG-2"}}}]"#,
                    ),
                ),
                (
                    "project IS NOT EMPTY AND parent = ENG-0",
                    ok(
                        r#"[{"key":"ENG-1","fields":{"status":{"name":"Done"}}},{"key":"ENG-5","fields":{"status":{"name":"To Do"},"resolution":{"name":"Fixed"}}},{"key":"ENG-6","fields":{"status":{"name":"To Do"}}}]"#,
                    ),
                ),
                (
                    "issue list",
                    ok(
                        r#"[{"key":"ENG-2","fields":{"summary":"Sub","status":{"name":"In Progress"},"priority":{"name":"High"},"issueType":{"name":"Sub-task"},"labels":["x"],"parent":{"key":"ENG-1"},"assignee":{"displayName":"Dee"},"updated":"t","issueLinks":[{"type":{"name":"Blocks"},"inwardIssue":{"key":"ENG-9","fields":{"status":{"name":"To Do"}}}},{"type":{"name":"Blocks"},"inwardIssue":{"key":"ENG-8","fields":{"summary":"Old","status":{"name":"Done"}}}}]}}]"#,
                    ),
                ),
                (
                    "view ENG-1 ",
                    ok(
                        r#"{"key":"ENG-1","fields":{"summary":"The task","issuetype":{"name":"Task"},"parent":{"key":"ENG-0"}}}"#,
                    ),
                ),
                (
                    "view ENG-0 ",
                    ok(
                        r#"{"key":"ENG-0","fields":{"summary":"The epic","issuetype":{"name":"Epic"}}}"#,
                    ),
                ),
            ],
            calls: RefCell::new(Vec::new()),
        };
        let vars = |_: &str| None;
        let now = || 1_000;
        let ctx = Ctx {
            bots: crate::testkit_bots::BOTS,
            runner: &runner,
            values: &values,
            vars: &vars,
            now: &now,
        };
        let rows = jira_rows(
            &ctx,
            "ENG",
            &["app".to_owned()],
            &jql_of("ENG", None, Scope::Assigned),
            Some("https://j.example/"),
        )
        .unwrap()
        .0;

        assert_eq!(
            rows,
            vec![json!({
                "repo":"ENG","repos":["app"],"id":"ENG-2","title":"Sub",
                "url":"https://j.example/browse/ENG-2","status":"in-progress","labels":["x"],
                "blockedBy":["ENG-9"],"updatedAt":"t","parent":"ENG-1","level":"subtask","epic":"ENG-0",
                "epicTitle":"The epic","priority":1,"type":"Sub-task","owner":"Dee","state":"In Progress",
                "epicProgress":{"done":2,"total":3},
                "subtaskProgress":{"done":1,"total":2},
                "finishedBlockers":[{"id":"ENG-8","title":"Old","url":"https://j.example/browse/ENG-8"}]
            })]
        );
        assert_eq!(
            std::fs::read_to_string(dir.path().join("values.json"))
                .unwrap()
                .contains("jira:ticket:ENG-0"),
            true
        );
    }

    #[test]
    fn a_failed_subtask_search_is_not_retried() {
        let dir = tempfile::tempdir().unwrap();
        let values = Values::new(dir.path());
        let runner = Fake {
            replies: Vec::new(),
            calls: RefCell::new(Vec::new()),
        };
        let ctx = Ctx {
            bots: crate::testkit_bots::BOTS,
            runner: &runner,
            values: &values,
            vars: &|_| None,
            now: &|| 0,
        };
        let mut rows: Vec<Value> = (0..25)
            .map(|number| json!({"id": format!("ENG-{number}")}))
            .collect();

        add_subtask_progress(&ctx, &mut rows);

        assert_eq!(runner.calls.borrow().len(), 1);
    }

    #[test]
    fn whatever_is_above_the_epic_is_the_initiative() {
        let dir = tempfile::tempdir().unwrap();
        let values = Values::new(dir.path());
        let runner = Fake {
            replies: vec![
                (
                    "issue list",
                    ok(
                        r#"[{"key":"ENG-3","fields":{"issueType":{"name":"Story"},"parent":{"key":"ENG-2"},"description":{"content":[{"type":"paragraph","content":[{"text":"after ENG-1"}]}]}}}]"#,
                    ),
                ),
                (
                    "view ENG-2 ",
                    ok(
                        r#"{"key":"ENG-2","fields":{"summary":"Epic","issuetype":{"name":"Epic"},"parent":{"key":"ENG-1"}}}"#,
                    ),
                ),
                (
                    "view ENG-1 ",
                    ok(
                        r#"{"key":"ENG-1","fields":{"summary":"Payouts","issuetype":{"name":"Theme"}}}"#,
                    ),
                ),
            ],
            calls: RefCell::new(Vec::new()),
        };
        let (vars, now) = (|_: &str| None, || 1_000);
        let ctx = Ctx {
            bots: crate::testkit_bots::BOTS,
            runner: &runner,
            values: &values,
            vars: &vars,
            now: &now,
        };

        let rows = jira_rows(
            &ctx,
            "ENG",
            &[],
            &jql_of("ENG", None, Scope::Assigned),
            None,
        )
        .unwrap()
        .0;
        let read = ["level", "epic", "initiative", "initiativeTitle", "text"]
            .map(|key| rows[0].get(key).and_then(Value::as_str));

        assert_eq!(
            read,
            ["task", "ENG-2", "ENG-1", "Payouts", "after ENG-1"].map(Some)
        );
    }

    #[test]
    fn the_default_filter_and_an_empty_one_shape_the_jql() {
        assert_eq!(
            jql_of("ENG", Some("  "), Scope::Assigned),
            "project = ENG AND assignee = currentUser() AND statusCategory != Done AND issuetype != Epic"
        );
        assert_eq!(
            jql_of("ENG", None, Scope::Assigned),
            "project = ENG AND assignee = currentUser() AND statusCategory != Done AND issuetype != Epic AND ((sprint in openSprints() OR statusCategory = \"In Progress\"))"
        );
    }

    #[rstest::rstest]
    #[case::unassigned(
        Scope::Unassigned,
        "project = ENG AND assignee is EMPTY AND statusCategory != Done AND issuetype != Epic"
    )]
    #[case::all(
        Scope::All,
        "project = ENG AND statusCategory != Done AND issuetype != Epic"
    )]
    fn a_chosen_scope_shapes_the_assignee_clause(#[case] scope: Scope, #[case] jql: &str) {
        assert_eq!(jql_of("ENG", Some(""), scope), jql);
        assert_eq!(
            jql_of("ENG", None, scope).contains("openSprints"),
            scope == Scope::Assigned
        );
    }

    #[test]
    fn the_hierarchy_level_wins_over_the_type_name() {
        let level = |tier: i64| {
            let issue = json!({"key":"ENG-1","fields":{"issuetype":{"name":"Theme","hierarchyLevel":tier}}});

            info_of(&issue, &LevelNames::default()).unwrap().level()
        };

        assert_eq!(
            [2, 1, 0, -1].map(level),
            ["initiative", "epic", "task", "subtask"]
        );
    }

    fn linked(key: &str, side: &str, other: &str, status: &str) -> Value {
        json!({"key":key,"fields":{"issueLinks":[{"type":{"name":"Blocks"},side:{"key":other,"fields":{"status":{"name":status}}}}]}})
    }

    #[test]
    fn open_blocked_tickets_outside_the_list_are_followed() {
        let dir = tempfile::tempdir().unwrap();
        let values = Values::new(dir.path());
        let listed = json!([
            linked("ENG-1", "outwardIssue", "OPS-2", "To Do"),
            linked("ENG-5", "outwardIssue", "OPS-9", "Done"),
            linked("ENG-6", "outwardIssue", "OPS-4", "Cancelled"),
        ]);
        let outside = json!([linked("OPS-2", "outwardIssue", "OPS-3", "To Do")]);
        let runner = Fake {
            replies: vec![
                ("currentUser", ok(&listed.to_string())),
                ("key in (OPS-2,OPS-4)", ok(&outside.to_string())),
                (
                    "key in (OPS-3)",
                    Out {
                        ok: false,
                        stdout: String::new(),
                        stderr: "No result found for given query".to_owned(),
                    },
                ),
            ],
            calls: RefCell::new(Vec::new()),
        };
        let ctx = Ctx {
            bots: crate::testkit_bots::BOTS,
            runner: &runner,
            values: &values,
            vars: &|_| None,
            now: &|| 0,
        };
        let (_, mut walk) = jira_rows(
            &ctx,
            "ENG",
            &[],
            &jql_of("ENG", None, Scope::Assigned),
            None,
        )
        .unwrap();
        follow_blocked(&ctx, &mut walk).unwrap();

        assert_eq!(
            walk.waits("ENG"),
            [json!({"repo":"ENG","blocker":"ENG-1","blocked":"OPS-2"}),]
        );
    }

    #[test]
    fn the_walk_stops_at_the_cap_and_says_so() {
        let dir = tempfile::tempdir().unwrap();
        let values = Values::new(dir.path());
        let runner = Fake {
            replies: vec![("key in (", ok("[]"))],
            calls: RefCell::new(Vec::new()),
        };
        let ctx = Ctx {
            bots: crate::testkit_bots::BOTS,
            runner: &runner,
            values: &values,
            vars: &|_| None,
            now: &|| 0,
        };
        let mut walk = Walk::default();

        for number in 0..201 {
            let key = format!("OPS-{number}");

            walk.edge("ENG-1", &key, key.clone());
        }
        follow_blocked(&ctx, &mut walk).unwrap();

        assert_eq!(runner.calls.borrow().len(), 4);
        assert_eq!(
            walk.limits(),
            ["more than 200 tickets wait outside the list, counting stopped there"]
        );
    }
}
