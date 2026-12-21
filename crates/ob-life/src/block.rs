//! `overbridge block <name> --on <workspace> | --on-pr <owner/name#n|PR url>`: freeze a workspace until another merges, or until a PR
//! merges, its CI fails or it conflicts (the deleted `runBlock`, `block` and `blockOnPr` of the TypeScript CLI).
//!
//! The workspace block records the blocker's single claimed branch, whose PR the merged-PR sweep watches. The PR block reads the PR once
//! with `gh api graphql` (the items query of `overbridge gh`, outside the server's cache) and records the failed CI or conflict already
//! on its head as seen, so only a change wakes the workspace. A state that hand edits made odd is read as JavaScript read it: a
//! truthy value counts, and one the TypeScript crashed on is refused in words.

use std::process::Command;

use ob_gh::{GhItem, build_items_query, parse_items};
use ob_proto::state::PrBlocker;
use ob_watch::{WatchConfig, parse_pr_blocker, pr_blocked_next, seen_of};
use serde_json::{Map, Value, json};

use crate::Ctx;
use crate::args::parse;
use crate::caller::current_caller;
use crate::cleanup::root_limits;
use crate::failure::Failure;
use crate::icebox::{Freezing, Reclaim, freeze};
use crate::layout::ORCHESTRATION;
use crate::order::is_removing;
use crate::state::{read_state_value, read_workspace, require_ws, workspaces_of};

const USAGE: &str =
    "usage: overbridge block <name> --on <workspace> | --on-pr <owner/name#n|PR url>";

type Record = Map<String, Value>;

fn is_orchestration(name: &str) -> bool {
    ORCHESTRATION.iter().any(|(tab, _pane)| *tab == name)
}

/// Whether JavaScript counts `value` as true.
fn truthy(value: &Value) -> bool {
    match value {
        Value::Null => false,
        Value::Bool(flag) => *flag,
        Value::Number(number) => number.as_f64().is_some_and(|found| found != 0.0),
        Value::String(text) => !text.is_empty(),
        Value::Array(_) | Value::Object(_) => true,
    }
}

/// `value` as a template literal prints it.
fn js_text(value: &Value) -> String {
    match value {
        Value::Null => String::new(),
        Value::Bool(flag) => flag.to_string(),
        Value::Number(number) => match (number.as_i64(), number.as_u64(), number.as_f64()) {
            (Some(whole), _, _) => whole.to_string(),
            (_, Some(whole), _) => whole.to_string(),
            (_, _, Some(found)) if found.fract() == 0.0 && found.abs() < 1e21 => {
                format!("{found:.0}")
            }
            (_, _, Some(found)) => found.to_string(),
            _ => String::new(),
        },
        Value::String(text) => text.clone(),
        Value::Array(items) => items.iter().map(js_text).collect::<Vec<_>>().join(","),
        Value::Object(_) => "[object Object]".to_owned(),
    }
}

/// `value.key` as JavaScript reads it with `?.`: only a mapping has members here.
fn member<'value>(value: &'value Value, key: &str) -> Option<&'value Value> {
    value.as_object().and_then(|fields| fields.get(key))
}

/// The state `state.json` holds, an empty one when there is no file, as `readState` has it.
fn state_of(ctx: &Ctx<'_>) -> Result<Value, Failure> {
    Ok(read_state_value(ctx)?.unwrap_or_else(|| json!({"version": 1, "workspaces": {}})))
}

/// The workspace `record` waits on, as a value: none when it waits on a PR, on nothing, or on a workspace it names no way.
fn waits_on(record: Option<&Value>) -> Result<Option<Value>, Failure> {
    let blocked = record
        .and_then(|found| member(found, "iceboxed"))
        .and_then(|mark| member(mark, "blocked"))
        .filter(|found| truthy(found));
    let Some(blocked) = blocked else {
        return Ok(None);
    };
    let Some(fields) = blocked.as_object() else {
        return Err(Failure::say("state has a block that is not a mapping"));
    };

    if fields.contains_key("onPr") {
        return Ok(None);
    }
    let on = fields
        .get("on")
        .filter(|found| !found.is_null())
        .ok_or_else(|| Failure::say("state has a block that names no workspace"))?;

    Ok(member(on, "ws").cloned())
}

/// Why `ws` cannot be blocked on `on`. Follows the chain of blocks so two workspaces never wait on each other.
fn refusal(ctx: &Ctx<'_>, state: &Value, ws: &str, on: &str) -> Result<Option<String>, Failure> {
    if ws == on {
        return Ok(Some(format!("{ws} cannot be blocked on itself")));
    }
    if is_orchestration(ws) || is_orchestration(on) {
        return Ok(Some(
            "an orchestration tab can neither be blocked nor block".to_owned(),
        ));
    }
    let all = workspaces_of(state)?;
    let Some(blocker) = all.get(on).filter(|found| truthy(found)) else {
        return Ok(Some(format!("no workspace '{on}' to wait on")));
    };

    if blocker
        .as_object()
        .is_some_and(|record| is_removing(record, ctx.now_ms))
    {
        return Ok(Some(format!("{on} is being removed")));
    }
    let mut at = Some(Value::String(on.to_owned()));
    let mut hops = 0;

    while let Some(name) = at
        && hops <= all.len()
    {
        if name.as_str() == Some(ws) {
            return Ok(Some(format!(
                "{on} is itself waiting on {ws}: a cycle would never thaw"
            )));
        }
        at = waits_on(all.get(&js_text(&name)))?;
        hops = hops.saturating_add(1);
    }

    Ok(None)
}

/// The claims of a record's `repos` as `Object.entries` lists them.
fn claims_of(record: &Record) -> Result<Vec<(String, &Value)>, Failure> {
    match record.get("repos") {
        Some(Value::Object(repos)) => Ok(repos
            .iter()
            .map(|(repo, claim)| (repo.clone(), claim))
            .collect()),
        Some(Value::Array(claims)) => Ok(claims
            .iter()
            .enumerate()
            .map(|(index, claim)| (index.to_string(), claim))
            .collect()),
        Some(Value::String(_) | Value::Number(_) | Value::Bool(_)) => Ok(Vec::new()),
        Some(Value::Null) => Err(Failure::say("state record has repos as null")),
        None => Err(Failure::say("state record has no repos")),
    }
}

/// The blocker's claim to remember: its single claimed branch, whose PR the sweep watches; and how it is named.
fn blocker_of(record: &Record, on: &str) -> Result<(Value, String), Failure> {
    let mut branched = Vec::new();

    for (repo, claim) in claims_of(record)? {
        if claim.is_null() {
            return Err(Failure::say(format!(
                "state record has a null claim on {repo}"
            )));
        }
        if let Some(branch) = member(claim, "branch").filter(|found| truthy(found)) {
            branched.push((repo, branch, member(claim, "pr")));
        }
    }
    let [(repo, branch, pr)] = branched.as_slice() else {
        return Ok((json!({"ws": on}), on.to_owned()));
    };
    let mut blocker = json!({"ws": on, "repo": repo, "branch": branch});
    let mut label = format!("{on} (");

    if !repo.is_empty() {
        label.push_str(repo);
        label.push(':');
    }
    label.push_str(&js_text(branch));

    if let Some(number) = pr.filter(|found| truthy(found)) {
        if let Some(fields) = blocker.as_object_mut() {
            fields.insert("pr".to_owned(), (*number).clone());
        }
        label.push_str(" #");
        label.push_str(&js_text(number));
    }
    label.push(')');

    Ok((blocker, label))
}

/// Why `ws` is frozen already, in words, when it is.
fn already_frozen(record: &Record, ws: &str) -> Option<String> {
    let mark = record.get("iceboxed")?;
    let kind = if member(mark, "blocked").is_some_and(truthy) {
        "blocked"
    } else {
        "iceboxed"
    };

    Some(format!("{ws} is already {kind}"))
}

/// `block --on`: freeze `ws` until the workspace `on` merges.
fn on_workspace(ctx: &mut Ctx<'_>, ws: &str, on: &str) -> Result<(), Failure> {
    let on = require_ws(ctx, Some(on))?;
    let state = state_of(ctx)?;

    if let Some(why) = refusal(ctx, &state, ws, &on)? {
        return Err(Failure::say(why));
    }
    let record = read_workspace(ctx, ws)?;

    if let Some(why) = already_frozen(&record, ws) {
        return Err(Failure::say(why));
    }
    let (blocker, label) = blocker_of(&read_workspace(ctx, &on)?, &on)?;
    let next = format!(
        "You are blocked on {label}; overbridge thaws you when it merges. If you were thawed by hand, check whether it has, then carry on"
    );
    let path = freeze(
        ctx,
        ws,
        &record,
        &Freezing {
            reason: "blocked",
            blocked: Some(json!({"on": blocker})),
            next: &next,
            reclaim: Reclaim::default(),
            keeps_commits: false,
            for_checks: false,
        },
    )?;

    drop(writeln!(
        ctx.out,
        "blocked {ws} on {on}; handoff at {path}; it thaws when {on} merges"
    ));

    Ok(())
}

/// Why `ws` cannot be blocked on a PR.
fn pr_refusal(ctx: &Ctx<'_>, state: &Value, ws: &str) -> Result<Option<String>, Failure> {
    let Some(found) = workspaces_of(state)?
        .get(ws)
        .filter(|record| truthy(record))
    else {
        return Ok(Some(format!("no workspace '{ws}'")));
    };

    if is_orchestration(ws) {
        return Ok(Some(
            "an orchestration tab can neither be blocked nor block".to_owned(),
        ));
    }
    if let Some(record) = found.as_object() {
        if let Some(why) = already_frozen(record, ws) {
            return Ok(Some(why));
        }
        if is_removing(record, ctx.now_ms) {
            return Ok(Some(format!("{ws} is being removed")));
        }
    }

    Ok(None)
}

/// What one read of a PR found.
enum Read {
    /// The read failed.
    Unread,
    /// GitHub has no such PR.
    Missing,
    Item(Box<GhItem>),
}

/// Read the PRs `numbers` of `slug` in one `gh api graphql` call: `None` for a number GitHub has none of, and `None` overall when the read failed.
pub(crate) fn read_prs(
    ctx: &Ctx<'_>,
    slug: &str,
    numbers: &[u64],
) -> Option<Vec<(u64, Option<GhItem>)>> {
    let (owner, name) = slug.split_once('/')?;
    let mut gh = Command::new("gh");

    gh.args(["api", "graphql", "-f"])
        .arg(format!("query={}", build_items_query(numbers)))
        .arg("-f")
        .arg(format!("owner={owner}"))
        .arg("-f")
        .arg(format!("name={name}"))
        .current_dir(&ctx.env.root);

    if let Some(path) = (ctx.var)("PATH") {
        gh.env("PATH", path);
    }
    let done = ob_spawn::capture(&mut gh, root_limits(&ctx.env.root).gh).ok()?;
    let reply = serde_json::from_str::<Value>(&done.stdout).ok()?;

    parse_items(&reply, slug, numbers)
        .ok()
        .map(|parsed| parsed.value)
}

/// Read PR `number` of `slug` once, with `gh api graphql`.
fn read_pr(ctx: &Ctx<'_>, slug: &str, number: u64) -> Read {
    match read_prs(ctx, slug, &[number])
        .and_then(|read| read.into_iter().find(|(asked, _item)| *asked == number))
    {
        Some((_asked, Some(item))) => Read::Item(Box::new(item)),
        Some((_asked, None)) => Read::Missing,
        None => Read::Unread,
    }
}

/// Whether the root config leaves the watch on, which is what reads a PR block and thaws it.
pub(crate) fn watch_enabled(ctx: &Ctx<'_>) -> Result<bool, Failure> {
    let layers = ob_cli::load_root_layers(&ctx.env.root.join("config.yml"))
        .map_err(|error| Failure::say(error.to_string()))?;
    let settings = layers.to_json();

    Ok(WatchConfig::from_json(settings.get("watch").unwrap_or(&Value::Null)).enabled)
}

/// The PR `on` names, read once; a failure says why it cannot be waited for.
fn open_pr(ctx: &Ctx<'_>, on: &PrBlocker) -> Result<GhItem, Failure> {
    let name = format!("{}#{}", on.slug, on.pr);
    let item = match read_pr(ctx, &on.slug, on.pr) {
        Read::Item(item) => *item,
        Read::Missing => {
            return Err(Failure::say(format!(
                "{name} does not exist; check the reference and try again"
            )));
        }
        Read::Unread => {
            return Err(Failure::say(format!(
                "{name} could not be read from GitHub; check the reference and try again"
            )));
        }
    };

    if item.state != "OPEN" {
        return Err(Failure::say(format!(
            "{name} is {}, so there is nothing to wait for",
            item.state.to_lowercase()
        )));
    }

    Ok(item)
}

/// `block --on-pr`: freeze `ws` until the PR `reference` names merges, its CI fails or it conflicts.
fn on_pr(ctx: &mut Ctx<'_>, ws: &str, reference: &str) -> Result<(), Failure> {
    let Some(on) = parse_pr_blocker(reference) else {
        return Err(Failure::say(format!(
            "not a PR: '{reference}'; pass owner/name#number or a GitHub PR URL"
        )));
    };

    if !watch_enabled(ctx)? {
        return Err(Failure::say(
            "the watch is off (`watch.enabled` in the root config.yml), so nothing would read the PR or thaw the workspace; turn it on, or wait on the PR by hand",
        ));
    }
    let state = state_of(ctx)?;

    if let Some(why) = pr_refusal(ctx, &state, ws)? {
        return Err(Failure::say(why));
    }
    let item = open_pr(ctx, &on)?;
    let record = read_workspace(ctx, ws)?;
    let blocked = json!({
        "onPr": {"slug": on.slug, "pr": on.pr},
        "seen": serde_json::to_value(seen_of(&item)).map_err(|odd| Failure::say(odd.to_string()))?,
    });
    let path = freeze(
        ctx,
        ws,
        &record,
        &Freezing {
            reason: "blocked",
            blocked: Some(blocked),
            next: &pr_blocked_next(&on),
            reclaim: Reclaim::default(),
            keeps_commits: false,
            for_checks: false,
        },
    )?;

    drop(writeln!(
        ctx.out,
        "blocked {ws} on {reference}; handoff at {path}; the watch thaws it when that PR merges, or its CI fails or it conflicts"
    ));

    Ok(())
}

/// `overbridge block`.
pub(crate) fn run(ctx: &mut Ctx<'_>, words: &[&str]) -> Result<(), Failure> {
    let parsed = parse(words, &["on", "on-pr"], &[])?;
    let (on, reference) = (parsed.value("on"), parsed.value("on-pr"));
    let [asked] = parsed.positionals.as_slice() else {
        return Err(Failure::say(USAGE));
    };

    if on.is_some() == reference.is_some() {
        return Err(Failure::say(USAGE));
    }
    let ws = require_ws(ctx, Some(asked))?;
    let caller = current_caller(ctx)?;

    if caller.agent && caller.ws.as_deref() != Some(ws.as_str()) && !caller.is_orchestrator() {
        return Err(Failure::say("an agent can block only its own workspace"));
    }

    match (on, reference) {
        (Some(on), None) => on_workspace(ctx, &ws, on),
        (None, Some(reference)) => on_pr(ctx, &ws, reference),
        (Some(_), Some(_)) | (None, None) => Err(Failure::say(USAGE)),
    }
}
