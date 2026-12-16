//! The Jira board reader of `overbridge worklist refresh`: the twin of `src/pm/board-jira.ts`.

use std::collections::{HashMap, HashSet};

use serde_json::{Value, json};

use crate::worklist_board::{
    Columns, Ctx, Fail, Rows, js_trim, opt_obj, opt_str, row_json, status_from_column, str_list,
};

/// `DEFAULT_WORKLIST_JQL`.
const DEFAULT_JQL: &str = r#"(sprint in openSprints() OR statusCategory = "In Progress")"#;

/// How long a parent ticket stays cached: `PARENT_TTL_MS`.
const PARENT_TTL_MS: i64 = 10 * 60_000;

/// How many levels above a listed ticket are read to find its epic: `EPIC_LOOKUPS`.
const EPIC_LOOKUPS: usize = 2;

/// `priorityFromJira`.
fn priority_of(name: &str) -> Option<i64> {
    match js_trim(name).to_lowercase().as_str() {
        "highest" | "blocker" | "critical" => Some(0),
        "high" => Some(1),
        "medium" => Some(2),
        "low" | "lowest" | "trivial" => Some(3),
        _ => None,
    }
}

/// What `epicOf` and `ancestorsOf` read of a ticket.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Info {
    key: String,
    summary: Option<String>,
    kind: Option<String>,
    parent: Option<String>,
}

impl Info {
    fn is_epic(&self) -> bool {
        self.kind
            .as_deref()
            .is_some_and(|k| k.eq_ignore_ascii_case("epic"))
    }

    fn parent_key(&self) -> Option<&str> {
        self.parent.as_deref().filter(|p| !p.is_empty())
    }
}

/// `(issueType ?? issuetype)?.name` and the other fields a listed ticket is read by.
fn info_of(issue: &Value) -> Result<Info, Fail> {
    let key = issue
        .get("key")
        .and_then(Value::as_str)
        .ok_or(Fail::Unsupported)?
        .to_owned();
    let fields = opt_obj(issue.get("fields"))?;
    let field = |k: &str| fields.and_then(|f| f.get(k));
    let kind_obj = opt_obj(field("issueType"))?
        .map_or_else(|| opt_obj(field("issuetype")), |o| Ok(Some(o)))?;

    Ok(Info {
        key,
        summary: opt_str(field("summary"))?,
        kind: opt_str(kind_obj.and_then(|o| o.get("name")))?,
        parent: opt_str(opt_obj(field("parent"))?.and_then(|p| p.get("key")))?,
    })
}

/// `parseTicket`: one ticket from `jira issue view --raw` (or the cache), cut to what `epicOf` reads.
fn parse_ticket(text: &str) -> Option<Info> {
    let parsed: Value = serde_json::from_str(text).ok()?;
    let key = parsed.get("key")?.as_str()?.to_owned();
    let empty = serde_json::Map::new();
    let fields = parsed
        .get("fields")
        .and_then(Value::as_object)
        .unwrap_or(&empty);
    let name = |v: Option<&Value>| {
        v.and_then(|v| v.get("name"))
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_owned()
    };
    let kind = Some(name(fields.get("issuetype")))
        .filter(|n| !n.is_empty())
        .unwrap_or_else(|| name(fields.get("issueType")));
    let parent = fields
        .get("parent")
        .and_then(|p| p.get("key"))
        .and_then(Value::as_str)
        .map(str::to_owned);

    Some(Info {
        key,
        summary: Some(
            fields
                .get("summary")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_owned(),
        ),
        kind: Some(kind),
        parent,
    })
}

/// The ticket as `JSON.stringify` stores it in the values cache.
fn ticket_json(info: &Info) -> String {
    json!({
        "key": info.key,
        "fields": {
            "summary": info.summary.clone().unwrap_or_default(),
            "issuetype": { "name": info.kind.clone().unwrap_or_default() },
            "parent": info.parent.as_ref().map_or(Value::Null, |k| json!({ "key": k })),
        },
    })
    .to_string()
}

/// `cachedTicket(viewTicket(runner))`: a ticket, kept in `values.json` for `PARENT_TTL_MS`.
fn read_ticket(ctx: &Ctx<'_>, key: &str) -> Result<Option<Info>, Fail> {
    let stored = ctx.values.cached(
        &format!("jira:ticket:{key}"),
        PARENT_TTL_MS,
        (ctx.now)(),
        || {
            let cmd: Vec<String> = ["jira", "issue", "view", key, "--raw"]
                .map(str::to_owned)
                .to_vec();
            let r = ctx.runner.run(&cmd);

            r.ok.then(|| parse_ticket(&r.stdout))
                .flatten()
                .map(|i| ticket_json(&i))
        },
    )?;

    Ok(stored
        .filter(|s| !s.is_empty())
        .and_then(|s| parse_ticket(&s)))
}

/// `ancestorsOf`: the tickets above `issues` up to their epics, one level at a time.
fn ancestors_of(
    ctx: &Ctx<'_>,
    issues: &[Info],
    known: &HashSet<String>,
    level: usize,
) -> Result<Vec<Info>, Fail> {
    let mut missing: Vec<&str> = Vec::new();

    for i in issues.iter().filter(|i| !i.is_epic()) {
        if let Some(p) = i.parent_key()
            && !missing.contains(&p)
            && !known.contains(p)
        {
            missing.push(p);
        }
    }

    if missing.is_empty() || level >= EPIC_LOOKUPS {
        return Ok(Vec::new());
    }
    let mut found = Vec::new();

    for k in missing {
        found.extend(read_ticket(ctx, k)?);
    }
    let mut next = known.clone();

    next.extend(found.iter().map(|i| i.key.clone()));
    let mut all = found.clone();

    all.extend(ancestors_of(ctx, &found, &next, level + 1)?);

    Ok(all)
}

/// `epicOf`: the epic above `issue`: its parent when that is an epic, else its parent's epic.
fn epic_of<'a>(issue: &Info, known: &'a HashMap<String, Info>, depth: usize) -> Option<&'a Info> {
    let parent = issue.parent_key().and_then(|k| known.get(k));

    match parent {
        Some(p) if depth < EPIC_LOOKUPS => {
            if p.is_epic() {
                Some(p)
            } else {
                epic_of(p, known, depth + 1)
            }
        }
        _ => None,
    }
}

/// `openBlockers`: tickets that block `issue` and are still open.
fn open_blockers(issue: &Value) -> Result<Vec<Value>, Fail> {
    let links = match issue.pointer("/fields/issueLinks") {
        None | Some(Value::Null) => return Ok(Vec::new()),
        Some(Value::Array(a)) => a,
        Some(_) => return Err(Fail::Unsupported),
    };
    let none = Columns::new();
    let mut out = Vec::new();

    for l in links {
        let kind = opt_obj(l.get("type"))?;
        let name = opt_str(kind.and_then(|t| t.get("name")))?;
        let inward = opt_str(kind.and_then(|t| t.get("inward")))?;

        if name.as_deref() != Some("Blocks") && inward.as_deref() != Some("is blocked by") {
            continue;
        }
        let Some(linked) = opt_obj(l.get("inwardIssue"))? else {
            continue;
        };
        let status = opt_str(
            opt_obj(linked.get("fields").and_then(|f| f.get("status")))?
                .and_then(|s| s.get("name")),
        )?;
        let resolved = opt_str(
            opt_obj(linked.get("fields").and_then(|f| f.get("resolution")))?
                .and_then(|r| r.get("name")),
        )?
        .is_some_and(|n| !n.is_empty());

        if status_from_column(status.as_deref(), &none) == "done" || resolved {
            continue;
        }
        let key = linked
            .get("key")
            .and_then(Value::as_str)
            .ok_or(Fail::Unsupported)?;

        out.push(json!(key));
    }

    Ok(out)
}

/// `worklistJql`.
fn jql_of(project: &str, filter: Option<&str>) -> String {
    let filter = js_trim(filter.unwrap_or(DEFAULT_JQL));

    format!(
        "project = {project} AND assignee = currentUser() AND statusCategory != Done AND issuetype != Epic{}",
        if filter.is_empty() {
            String::new()
        } else {
            format!(" AND ({filter})")
        }
    )
}

/// `jiraRows`: open tickets assigned to the signed-in user in `project`, one row per ticket.
pub fn jira_rows(
    ctx: &Ctx<'_>,
    project: &str,
    repos: &[String],
    filter: Option<&str>,
    site: Option<&str>,
) -> Rows {
    let cmd: Vec<String> = [
        "jira",
        "issue",
        "list",
        "--jql",
        &jql_of(project, filter),
        "--raw",
    ]
    .map(str::to_owned)
    .to_vec();
    let r = ctx.runner.run(&cmd);

    if !r.ok {
        return Err(Fail::Failed(format!(
            "jira: reading {project} failed: {}. Check `jira me` works and project-management.worklist-jql is valid JQL",
            if r.stderr.is_empty() {
                &r.stdout
            } else {
                &r.stderr
            }
            .trim()
        )));
    }
    let text = if r.stdout.is_empty() { "[]" } else { &r.stdout };
    let Ok(Value::Array(issues)) = serde_json::from_str::<Value>(text) else {
        return Err(Fail::Unsupported);
    };
    let listed = issues.iter().map(info_of).collect::<Result<Vec<_>, _>>()?;
    let keys: HashSet<String> = listed.iter().map(|i| i.key.clone()).collect();
    let ancestors = ancestors_of(ctx, &listed, &keys, 0)?;
    let known: HashMap<String, Info> = listed
        .iter()
        .chain(&ancestors)
        .map(|i| (i.key.clone(), i.clone()))
        .collect();
    let base = site.map(|s| s.trim_end_matches('/'));
    let mut rows = Vec::new();

    for (issue, info) in issues.iter().zip(&listed) {
        let fields = opt_obj(issue.get("fields"))?;
        let field = |k: &str| fields.and_then(|f| f.get(k));
        let priority = match opt_obj(field("priority"))? {
            Some(p) => opt_str(p.get("name"))?.and_then(|n| priority_of(&n)),
            None => None,
        };
        let mut row = vec![
            ("repo", json!(project)),
            ("repos", json!(repos)),
            ("id", json!(info.key)),
            ("title", json!(info.summary.clone().unwrap_or_default())),
            (
                "url",
                json!(match base {
                    Some(b) if !b.is_empty() => format!("{b}/browse/{}", info.key),
                    _ => String::new(),
                }),
            ),
            (
                "status",
                json!(status_from_column(
                    opt_str(opt_obj(field("status"))?.and_then(|s| s.get("name")))?.as_deref(),
                    &Columns::new()
                )),
            ),
            ("labels", json!(str_list(field("labels"))?)),
            ("blockedBy", Value::Array(open_blockers(issue)?)),
            (
                "updatedAt",
                json!(opt_str(field("updated"))?.unwrap_or_default()),
            ),
        ];

        if let Some(p) = info.parent_key() {
            row.push(("parent", json!(p)));
        }

        if let Some(epic) = epic_of(info, &known, 0) {
            row.push(("epic", json!(epic.key)));

            if let Some(title) = epic.summary.as_deref().filter(|s| !s.is_empty()) {
                row.push(("epicTitle", json!(title)));
            }
        }

        if let Some(p) = priority {
            row.push(("priority", json!(p)));
        }

        if let Some(kind) = info.kind.as_deref().filter(|k| !k.is_empty()) {
            row.push(("type", json!(kind)));
        }

        rows.push(row_json(row));
    }

    Ok(rows)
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
                    "issue list",
                    ok(
                        r#"[{"key":"ENG-2","fields":{"summary":"Sub","status":{"name":"In Progress"},"priority":{"name":"High"},"issueType":{"name":"Sub-task"},"labels":["x"],"parent":{"key":"ENG-1"},"updated":"t","issueLinks":[{"type":{"name":"Blocks"},"inwardIssue":{"key":"ENG-9","fields":{"status":{"name":"To Do"}}}},{"type":{"name":"Blocks"},"inwardIssue":{"key":"ENG-8","fields":{"status":{"name":"Done"}}}}]}}]"#,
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
            runner: &runner,
            values: &values,
            vars: &vars,
            now: &now,
        };
        let rows = jira_rows(
            &ctx,
            "ENG",
            &["app".to_owned()],
            None,
            Some("https://j.example/"),
        )
        .unwrap();

        assert_eq!(
            rows,
            vec![json!({
                "repo":"ENG","repos":["app"],"id":"ENG-2","title":"Sub",
                "url":"https://j.example/browse/ENG-2","status":"in-progress","labels":["x"],
                "blockedBy":["ENG-9"],"updatedAt":"t","parent":"ENG-1","epic":"ENG-0",
                "epicTitle":"The epic","priority":1,"type":"Sub-task"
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
    fn the_default_filter_and_an_empty_one_shape_the_jql() {
        assert_eq!(
            jql_of("ENG", Some("  ")),
            "project = ENG AND assignee = currentUser() AND statusCategory != Done AND issuetype != Epic"
        );
        assert_eq!(
            jql_of("ENG", None),
            "project = ENG AND assignee = currentUser() AND statusCategory != Done AND issuetype != Epic AND ((sprint in openSprints() OR statusCategory = \"In Progress\"))"
        );
    }
}
