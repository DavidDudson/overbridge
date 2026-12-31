//! `cleanup mark --reason why [--items a,b]` and `cleanup unmark`: the agent's "nothing to ship" mark.

use serde_json::{Map, Value, json};

use crate::Ctx;
use crate::args::parse;
use crate::failure::Failure;
use crate::heads::read_head_sha;
use crate::state::{repo_names, require_ws, with_state, workspace};

const USAGE: &str = "usage: overbridge cleanup mark --reason <why> [--items a,b] | cleanup unmark";

/// Comma-separated item ids; blanks dropped.
fn parse_items(text: Option<&str>) -> Vec<String> {
    text.unwrap_or_default()
        .split(',')
        .map(str::trim)
        .filter(|item| !item.is_empty())
        .map(str::to_owned)
        .collect()
}

/// Record the mark on `record`: each repo's HEAD now, so a later commit, push or PR makes it stale.
pub(crate) fn set_mark(
    ctx: &Ctx<'_>,
    record: &mut Map<String, Value>,
    name: &str,
    reason: Option<&str>,
    items: Option<&str>,
) -> Result<(), Failure> {
    let reason = reason
        .map(str::trim)
        .filter(|text| !text.is_empty())
        .ok_or_else(|| {
            Failure::say("a cleanup mark needs --reason \"<why this workspace can go>\"")
        })?;
    let mut heads = Map::new();

    for repo in repo_names(record)? {
        if let Some(sha) = read_head_sha(&ctx.env.root.join(name).join(&repo)) {
            heads.insert(repo, Value::String(sha));
        }
    }

    if heads.is_empty() && !repo_names(record)?.is_empty() {
        return Err(Failure::say(format!(
            "{name} has no readable worktree to mark"
        )));
    }
    let at = i64::try_from(ctx.now_ms)
        .ok()
        .and_then(ob_refresh::prlist_rows::iso)
        .ok_or(Failure::Fallback)?;
    let mut mark = Map::new();
    mark.insert("reason".to_owned(), json!(reason));
    mark.insert("at".to_owned(), json!(at));
    mark.insert("heads".to_owned(), Value::Object(heads));
    let listed = parse_items(items);

    if !listed.is_empty() {
        mark.insert("items".to_owned(), json!(listed));
    }
    record.insert("cleanup".to_owned(), Value::Object(mark));

    Ok(())
}

/// `cleanup mark`.
pub(crate) fn mark(ctx: &mut Ctx<'_>, words: &[&str]) -> Result<(), Failure> {
    let parsed = parse(words, &["ws", "reason", "items"], &[])?;

    if !parsed.positionals.is_empty() {
        return Err(Failure::say(USAGE));
    }
    let name = require_ws(ctx, parsed.value("ws"))?;

    with_state(ctx, |ctx, state| {
        let record = workspace(state, &name)?;
        set_mark(
            ctx,
            record,
            &name,
            parsed.value("reason"),
            parsed.value("items"),
        )
    })?;
    drop(writeln!(
        ctx.err,
        "{name} marked ready for cleanup. It goes once it holds nothing unsaved (a commit, push or PR clears the mark)"
    ));

    Ok(())
}

/// `cleanup unmark`.
pub(crate) fn unmark(ctx: &mut Ctx<'_>, words: &[&str]) -> Result<(), Failure> {
    let parsed = parse(words, &["ws", "reason", "items"], &[])?;

    if !parsed.positionals.is_empty() {
        return Err(Failure::say(USAGE));
    }
    let name = require_ws(ctx, parsed.value("ws"))?;

    with_state(ctx, |_ctx, state| {
        workspace(state, &name)?.shift_remove("cleanup");
        Ok(())
    })?;
    drop(writeln!(ctx.err, "{name} is no longer marked for cleanup"));

    Ok(())
}
