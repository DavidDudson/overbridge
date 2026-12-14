//! `overbridge status [--all] [--json]`, from the state file and git.
//!
//! Every input TypeScript derives more from than this reads (a removal in flight, a cleanup mark, an open proposal batch,
//! a blocked icebox, a name whose sort order is not known here, a catalog of an odd shape) is left to TypeScript.

use std::collections::HashMap;
use std::path::Path;

use serde_json::{Map, Value};

use crate::env::Env;
use crate::git::Git;
use crate::natural;
use crate::stack::{Stack, read_stacks, stack_of};
use crate::table;

/// The flags `status` takes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Flags {
    pub all: bool,
    pub json: bool,
}

/// `status`'s arguments after the command word; None for anything else, which TypeScript parses.
pub fn parse_flags(args: &[&str]) -> Option<Flags> {
    let mut flags = Flags {
        all: false,
        json: false,
    };

    for a in args {
        match *a {
            "--all" | "-a" => flags.all = true,
            "--json" => flags.json = true,
            _ => return None,
        }
    }

    Some(flags)
}

/// The text `status` prints, or None to leave it to TypeScript.
pub fn render(env: &Env, git: &dyn Git, flags: Flags) -> Option<String> {
    let rows = rows(env, git, flags)?;

    if flags.json {
        let rows: Vec<Value> = rows.into_iter().map(|r| Value::Object(r.json)).collect();

        return Some(format!(
            "{}\n",
            serde_json::to_string_pretty(&Value::Array(rows)).ok()?
        ));
    }
    let cells: Vec<Vec<String>> = rows.iter().map(|r| r.cells(env.name.as_deref())).collect();

    Some(table::render(
        &["ws", "repo", "claim", "pr", "head", "stack", ""],
        &cells,
    ))
}

/// One printed row: the JSON object and what the table needs beside it.
struct Row {
    json: Map<String, Value>,
    stack: Option<Stack>,
}

impl Row {
    fn text(&self, key: &str) -> &str {
        self.json
            .get(key)
            .and_then(Value::as_str)
            .unwrap_or_default()
    }

    fn flag(&self, key: &str) -> bool {
        self.json.get(key).and_then(Value::as_bool).unwrap_or(false)
    }

    fn cells(&self, cur: Option<&str>) -> Vec<String> {
        let (ws, repo, branch, head) = (
            self.text("ws"),
            self.text("repo"),
            self.text("branch"),
            self.text("head"),
        );
        let pr = self
            .json
            .get("pr")
            .and_then(Value::as_u64)
            .map_or_else(String::new, |n| format!("#{n}"));
        let agent = self.text("agent");
        let from = self.json.get("reboundFrom").map(|r| {
            let pr = r
                .get("pr")
                .and_then(Value::as_u64)
                .map_or_else(String::new, |n| format!(" #{n}"));

            format!(
                "from {}{pr}",
                r.get("branch").and_then(Value::as_str).unwrap_or_default()
            )
        });
        let notes = [
            (agent != "claude").then(|| agent.to_owned()),
            self.flag("removing").then(|| "removing".to_owned()),
            Some(self.text("reason").to_owned()),
            self.flag("dirty").then(|| "dirty".to_owned()),
            from,
        ];

        vec![
            if cur == Some(ws) {
                format!("{ws}*")
            } else {
                ws.to_owned()
            },
            repo.to_owned(),
            if branch.is_empty() && !repo.is_empty() {
                "-".to_owned()
            } else {
                branch.to_owned()
            },
            pr,
            if head == branch {
                String::new()
            } else {
                head.to_owned()
            },
            self.stack
                .as_ref()
                .map_or_else(String::new, |s| stack_cell(s, head)),
            notes
                .into_iter()
                .flatten()
                .filter(|n| !n.is_empty())
                .collect::<Vec<_>>()
                .join(" "),
        ]
    }
}

/// `#724 1/3 (#724 #725 -)`: the stack's PR (or `local`), the layer HEAD is on, and each layer's PR.
fn stack_cell(s: &Stack, head: &str) -> String {
    let at = s
        .layers
        .iter()
        .position(|l| l.branch == head)
        .map_or_else(|| "-".to_owned(), |i| (i + 1).to_string());
    let prs: Vec<String> = s
        .layers
        .iter()
        .map(|l| l.pr.map_or_else(|| "-".to_owned(), |n| format!("#{n}")))
        .collect();
    let id = s
        .number
        .map_or_else(|| "local".to_owned(), |n| format!("#{n}"));

    format!("{id} {at}/{} ({})", s.layers.len(), prs.join(" "))
}

fn rows(env: &Env, git: &dyn Git, flags: Flags) -> Option<Vec<Row>> {
    let state = read_state(&env.meta())?;
    let workspaces = state.get("workspaces")?.as_object()?;
    let mut names: Vec<&str> = if flags.all || env.name.is_none() {
        workspaces.keys().map(String::as_str).collect()
    } else {
        vec![workspaces.get_key_value(env.name.as_deref()?)?.0.as_str()]
    };

    if !names.iter().all(|n| natural::judgeable(n)) {
        return None;
    }
    names.sort_by(|a, b| natural::compare(a, b));
    let mut stacks: HashMap<String, Vec<Stack>> = HashMap::new();
    let mut out = Vec::new();

    for ws in names {
        out.extend(workspace_rows(
            env,
            git,
            ws,
            workspaces.get(ws)?.as_object()?,
            &mut stacks,
        )?);
    }

    Some(out)
}

fn read_state(meta: &Path) -> Option<Value> {
    match std::fs::read_to_string(meta.join("state.json")) {
        Ok(text) => serde_json::from_str(&text).ok(),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound && meta.is_dir() => {
            serde_json::from_str(r#"{"version":1,"workspaces":{}}"#).ok()
        }
        Err(_) => None,
    }
}

/// The rows of one workspace: one per repo claim, or one bare row when it holds none.
fn workspace_rows(
    env: &Env,
    git: &dyn Git,
    ws: &str,
    w: &Map<String, Value>,
    stacks: &mut HashMap<String, Vec<Stack>>,
) -> Option<Vec<Row>> {
    let present = |key: &str| w.get(key).is_some_and(|v| !v.is_null());

    if present("removing")
        || present("cleanup")
        || env
            .meta()
            .join("propose")
            .join(format!("{ws}.json"))
            .exists()
    {
        return None;
    }
    let agent = match w.get("agent") {
        None | Some(Value::Null) => "claude",
        Some(a) => a.as_str()?,
    };
    let (iceboxed, reason) = icebox(w.get("iceboxed"))?;
    let build = |repo: &str, branch: &str, head: &str, dirty: bool, pr: Option<Value>| {
        let mut j = Map::new();
        j.insert("ws".to_owned(), ws.into());
        j.insert("agent".to_owned(), agent.into());
        j.insert("repo".to_owned(), repo.into());
        j.insert("branch".to_owned(), branch.into());
        if let Some(pr) = pr {
            j.insert("pr".to_owned(), pr);
        }
        j.insert("head".to_owned(), head.into());
        j.insert("dirty".to_owned(), dirty.into());
        j.insert("iceboxed".to_owned(), iceboxed.into());
        if let Some(r) = &reason {
            j.insert("reason".to_owned(), r.as_str().into());
        }

        j
    };
    let repos = match w.get("repos") {
        None | Some(Value::Null) => Map::new(),
        Some(r) => r.as_object()?.clone(),
    };

    if repos.is_empty() {
        let mut j = build("", "", "", false, None);
        tail(&mut j, None, None);

        return Some(vec![Row {
            json: j,
            stack: None,
        }]);
    }
    let mut rows = Vec::new();

    for (repo, claim) in &repos {
        let claim = claim.as_object()?;
        let branch = match claim.get("branch") {
            None | Some(Value::Null) => "",
            Some(b) => b.as_str()?,
        };
        let pr = match claim.get("pr") {
            None | Some(Value::Null) => None,
            Some(n) => Some(Value::from(n.as_u64()?)),
        };
        let rebound = match claim.get("reboundFrom") {
            None | Some(Value::Null) => None,
            Some(r) => Some(r.as_object().map(|_| r.clone())?),
        };
        if !stacks.contains_key(repo) {
            stacks.insert(
                repo.clone(),
                read_stacks(&env.root.join(".bare").join(format!("{repo}.git")))?,
            );
        }
        let known = stacks.get(repo)?;
        let wt = env.root.join(ws).join(repo);
        let head = git.head(&wt);
        let found = stack_of(known, &head)
            .or_else(|| stack_of(known, branch))
            .cloned();
        let changed = git.changed(&wt);
        let mut j = build(repo, branch, &head, !changed.is_empty(), pr);
        tail(&mut j, found.as_ref(), rebound);
        if !changed.is_empty() {
            j.insert(
                "changed".to_owned(),
                Value::Array(changed.into_iter().map(Value::from).collect()),
            );
        }
        rows.push(Row {
            json: j,
            stack: found,
        });
    }

    Some(rows)
}

/// Whether the workspace is iceboxed and why; None when the record is one TypeScript labels (a blocker) or cannot read.
fn icebox(record: Option<&Value>) -> Option<(bool, Option<String>)> {
    let Some(record) = record.filter(|r| !r.is_null()) else {
        return Some((false, None));
    };
    let record = record.as_object()?;
    let blocked = record.get("blocked").is_some_and(|b| !b.is_null());
    let reason = match record.get("reason") {
        None | Some(Value::Null) => {
            if blocked {
                "blocked"
            } else {
                "frozen"
            }
        }
        Some(r) => r.as_str()?,
    };

    (reason != "blocked").then(|| (true, Some(reason.to_owned())))
}

/// The keys after `reason`: the stack, where it was rebound from, then `removing` and `proposals`.
fn tail(j: &mut Map<String, Value>, stack: Option<&Stack>, rebound: Option<Value>) {
    if let Some(s) = stack {
        j.insert("stack".to_owned(), s.to_json());
    }
    if let Some(r) = rebound {
        j.insert("reboundFrom".to_owned(), r);
    }
    j.insert("removing".to_owned(), false.into());
    j.insert("proposals".to_owned(), 0.into());
}
