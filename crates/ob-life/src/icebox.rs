//! `overbridge icebox <name>`: pause a workspace (`icebox` in `src/icebox.ts`).
//!
//! Refuses while a repo holds unsaved work, stops the workspace's running apps and queued checks, writes a handoff, marks the
//! workspace iceboxed (its claims stay) and closes its tab. `--prune` and `--drop-worktree` are TypeScript's, and so is leaving
//! the tab the caller runs in, which picks the next tab to land on from the agents' states.

use std::path::Path;

use serde_json::{Map, Value, json};

use ob_apps::{Found, Status, System, specs_of, status_of, stop_app};
use ob_checkq::run::stop_checks_for;
use ob_git::{Git, GitRead as _};
use ob_ws::{Handoff, Reason, Row, repo_config, write as write_handoff};

use crate::Ctx;
use crate::args::parse;
use crate::failure::Failure;
use crate::layout::ORCHESTRATION;
use crate::order::is_removing;
use crate::state::{read_workspace, repo_names, require_ws, with_state, workspace};

const USAGE: &str = "usage: overbridge icebox <name> [--prune] [--drop-worktree]";
const KILL_GRACE_ENV: &str = "OVERBRIDGE_CHECK_KILL_GRACE_MS";
const DEFAULT_KILL_GRACE_MS: u64 = 10_000;
const SHORT_SHA: usize = 7;

type Record = Map<String, Value>;

/// The repos of `record` whose worktree holds uncommitted changes or unpushed commits.
fn unsaved(root: &Path, ws: &str, repos: &[String]) -> Vec<String> {
    let git = Git::default();

    repos
        .iter()
        .filter(|repo| {
            let tree = root.join(ws).join(repo);

            tree.exists() && (git.is_dirty(&tree) || git.has_unpushed(&tree))
        })
        .cloned()
        .collect()
}

/// Why `ws` cannot be iceboxed, as TypeScript's `refuseIcebox` says it.
fn refuse(ctx: &Ctx<'_>, ws: &str, record: &Record, repos: &[String]) -> Result<(), Failure> {
    if ORCHESTRATION.iter().any(|(tab, _pane)| *tab == ws) {
        return Err(Failure::say(format!(
            "{ws} is an orchestration tab; it cannot be iceboxed"
        )));
    }
    if is_removing(record, ctx.now_ms) {
        return Err(Failure::say(format!("{ws} is being removed")));
    }
    if record.contains_key("iceboxed") {
        return Err(Failure::say(format!("{ws} is already iceboxed")));
    }
    let unsaved = unsaved(&ctx.env.root, ws, repos);

    if unsaved.is_empty() {
        Ok(())
    } else {
        Err(Failure::say(format!(
            "{ws} has uncommitted changes or unpushed commits in {}; commit and push first",
            unsaved.join(", ")
        )))
    }
}

/// The apps of every repo of `ws`; a config or an app of a kind this port does not read is TypeScript's.
fn discover(ctx: &Ctx<'_>, ws: &str, repos: &[String]) -> Result<Vec<Found>, Failure> {
    let mut found = Vec::new();

    for repo in repos {
        let dir = ctx.env.root.join(ws).join(repo);
        let config = repo_config(&ctx.env.root, &dir, repo).map_err(|_bad| Failure::Fallback)?;

        found.extend(
            specs_of(&config)
                .ok_or(Failure::Fallback)?
                .into_iter()
                .map(|spec| Found {
                    repo: repo.clone(),
                    dir: dir.clone(),
                    spec,
                }),
        );
    }

    Ok(found)
}

/// Each claim of `ws` with its worktree's HEAD, as a handoff's State table lists them.
pub(crate) fn rows(
    ctx: &Ctx<'_>,
    ws: &str,
    record: &Record,
    repos: &[String],
) -> Result<Vec<Row>, Failure> {
    let git = Git::default();
    let claims = record
        .get("repos")
        .and_then(Value::as_object)
        .ok_or(Failure::Fallback)?;

    repos
        .iter()
        .map(|repo| {
            let claim = claims.get(repo).ok_or(Failure::Fallback)?;
            let branch = match claim.get("branch") {
                None | Some(Value::Null) => String::new(),
                Some(Value::String(name)) => name.clone(),
                Some(_other) => return Err(Failure::Fallback),
            };
            let pr = match claim.get("pr") {
                None | Some(Value::Null) => None,
                Some(number) => Some(number.as_u64().ok_or(Failure::Fallback)?),
            };
            let head = git
                .head_sha(&ctx.env.root.join(ws).join(repo))
                .map_or_default(|sha| sha.chars().take(SHORT_SHA).collect());

            Ok(Row {
                repo: repo.clone(),
                branch,
                head,
                pr,
            })
        })
        .collect()
}

fn kill_grace_ms(ctx: &Ctx<'_>) -> u64 {
    (ctx.var)(KILL_GRACE_ENV)
        .filter(|raw| !raw.starts_with('0'))
        .and_then(|raw| raw.parse().ok())
        .unwrap_or(DEFAULT_KILL_GRACE_MS)
}

/// How a workspace is frozen: why, what it waits on and the handoff's Next line.
pub(crate) struct Freezing<'how> {
    pub(crate) reason: &'how str,
    pub(crate) blocked: Option<Value>,
    pub(crate) next: &'how str,
}

/// Pause `ws`: refuse unsaved work, stop its apps and queued checks, write the handoff, mark it iceboxed and close its tab.
/// Returns the handoff path. Anything this port does not do is `Fallback`, decided before a thing changes.
pub(crate) fn freeze(
    ctx: &mut Ctx<'_>,
    ws: &str,
    record: &Record,
    how: &Freezing<'_>,
) -> Result<String, Failure> {
    let repos = repo_names(record)?;

    refuse(ctx, ws, record, &repos)?;

    if ctx.mux.in_session() && ctx.mux.current_tab().as_deref() == Some(ws) {
        return Err(Failure::Fallback);
    }
    let apps = discover(ctx, ws, &repos)?;
    let rows = rows(ctx, ws, record, &repos)?;
    let host = System;

    for app in &apps {
        if matches!(
            status_of(&ctx.env.root, &host, ws, app),
            Status::Running | Status::Starting
        ) {
            stop_app(&host, &ctx.env.root, ws, app)
                .map_err(|failed| Failure::say(failed.to_string()))?;
        }
    }
    stop_checks_for(ws, &ctx.env.meta().join("check-queue"), kill_grace_ms(ctx))
        .map_err(|failed| Failure::say(failed.to_string()))?;
    let handoff = write_handoff(
        &ctx.env.root,
        &Handoff {
            ws,
            reason: Reason::Icebox,
            next: how.next,
            rows: &rows,
        },
        ctx.now_ms,
    )
    .map_err(|failed| Failure::say(failed.to_string()))?;
    let path = handoff.display().to_string();
    let mut mark = json!({
        "since": ob_gh::iso_text(ctx.now_ms),
        "handoff": path,
        "reason": how.reason,
    });

    if let (Some(blocked), Some(fields)) = (&how.blocked, mark.as_object_mut()) {
        fields.insert("blocked".to_owned(), blocked.clone());
    }

    with_state(ctx, |_ctx, state| {
        let current = workspace(state, ws)?;

        if current.contains_key("iceboxed") {
            return Err(Failure::say(format!("{ws} is already iceboxed")));
        }
        current.insert("iceboxed".to_owned(), mark);

        Ok(())
    })?;

    if ctx.mux.in_session() {
        let _closed = ctx.mux.close_tab(ws);
    }

    Ok(path)
}

/// `overbridge icebox`.
pub(crate) fn run(ctx: &mut Ctx<'_>, words: &[&str]) -> Result<(), Failure> {
    if words
        .iter()
        .any(|word| matches!(*word, "--prune" | "--drop-worktree"))
    {
        return Err(Failure::Fallback);
    }
    let parsed = parse(words, &[], &[])?;
    let [asked] = parsed.positionals.as_slice() else {
        return Err(Failure::say(USAGE));
    };
    let ws = require_ws(ctx, Some(asked))?;
    let record = read_workspace(ctx, &ws)?;
    let next = format!("`overbridge thaw {ws}` was run; check each PR and branch, then carry on");
    let path = freeze(
        ctx,
        &ws,
        &record,
        &Freezing {
            reason: "frozen",
            blocked: None,
            next: &next,
        },
    )?;

    writeln!(ctx.out, "iceboxed {ws}; handoff at {path}").map_err(|_closed| Failure::Fallback)
}
