//! `guard propose` and `guard draft`: the words that save a proposal and attach a patch to it.

use std::path::Path;

use crate::args::{Parsed, parse};
use crate::env::{Env, Reply, USAGE, find};
use crate::failure::Failure;
use crate::patch::try_patch;
use crate::store::{Proposal, Status, create, read, read_config, read_text, write};

/// The exit code for a call an agent may not make.
const REFUSED: i32 = 77;

/// The reply for a command that stops before it changes anything.
fn refused(code: i32, command: &str, why: &str) -> Reply {
    Reply::said(code, &format!("overbridge guard {command}: {why}"))
}

/// Why `parsed` names its patch twice.
fn conflict(parsed: &Parsed) -> Option<&'static str> {
    (parsed.patch.is_some() && parsed.diff.is_some())
        .then_some("give the patch once: --patch <file> or --diff <text>, not both")
}

/// The patch text `parsed` names: `--diff` inline, or the `--patch` file.
fn patch_text(parsed: &Parsed) -> Result<String, Failure> {
    parsed.diff.as_ref().map_or_else(
        || read_text(Path::new(parsed.patch.as_deref().unwrap_or_default())),
        |diff| Ok(diff.clone()),
    )
}

/// Save `patch` on `found` after checking it against the current config.
fn attach(env: &Env<'_>, found: &Proposal, patch: &str) -> Result<(), Failure> {
    let current = read_config(env.config_file)?;

    try_patch(&current, patch)?;
    let latest = read(env.meta, &found.id).unwrap_or_else(|| found.clone());

    if !latest.status.is_open() {
        return Err(Failure::new(format!(
            "proposal {} was {} meanwhile",
            short(&found.id),
            latest.status.word()
        )));
    }

    write(
        env.meta,
        &Proposal {
            patch: Some(patch.to_owned()),
            status: Status::Drafted,
            drafted_by: Some(env.ws.unwrap_or("the user").to_owned()),
            ..latest
        },
    )
}

/// The first eight characters of an id.
fn short(id: &str) -> &str {
    id.get(..8).unwrap_or(id)
}

/// `guard propose`: save a proposal, and its patch when one is given.
pub(crate) fn propose(env: &Env<'_>, rest: &[String]) -> Reply {
    let parsed = match parse(rest, &["why", "patch", "diff"], false) {
        Ok(parsed) => parsed,
        Err(failure) => return Reply::thrown(&failure.0),
    };
    let Some(ws) = env.ws else {
        return refused(
            1,
            "propose",
            "run it from a workspace or the orchestrator tab",
        );
    };

    if let Some(problem) = conflict(&parsed) {
        return refused(1, "propose", problem);
    }
    let made = match create(
        env.meta,
        ws,
        parsed.why.as_deref().unwrap_or_default(),
        env.now_ms,
        env.new_id,
    ) {
        Ok(made) => made,
        Err(failure) => return refused(1, "propose", &failure.0),
    };

    if parsed.patch.is_some() || parsed.diff.is_some() {
        let saved = patch_text(&parsed).and_then(|patch| attach(env, &made, &patch));

        if let Err(problem) = saved {
            return Reply::said(
                1,
                &format!(
                    "proposal {} is saved without a patch: {problem}. Read the root config.yml again and attach a fixed diff with `overbridge guard draft {} --diff <text>` (tool guard_draft). Do not propose again",
                    made.id,
                    short(&made.id)
                ),
            );
        }
    }

    Reply::said(
        0,
        &format!(
            "proposal {}: the user decides with `overbridge guard apply {}`",
            made.id,
            short(&made.id)
        ),
    )
}

/// `guard draft`: attach a patch to a proposal.
pub(crate) fn draft(env: &Env<'_>, rest: &[String]) -> Reply {
    let parsed = match parse(rest, &["patch", "diff"], true) {
        Ok(parsed) => parsed,
        Err(failure) => return Reply::thrown(&failure.0),
    };
    let found = match find(env, parsed.words.first().map(String::as_str)) {
        Ok(found) => found,
        Err(failure) => return Reply::said(1, &failure.0),
    };
    let own = env.ws.is_some_and(|ws| found.ws == ws);

    if env.under_agent && !env.admin && !own {
        return refused(
            REFUSED,
            "draft",
            "an admin workspace, the user or the proposal's own workspace drafts a patch; propose with --diff to attach one to your own proposal",
        );
    }
    if !found.status.is_open() {
        return Reply::said(
            1,
            &format!(
                "proposal {} is already {}",
                short(&found.id),
                found.status.word()
            ),
        );
    }
    if parsed.patch.is_none() && parsed.diff.is_none() {
        return Reply::said(1, USAGE);
    }
    if let Some(problem) = conflict(&parsed) {
        return refused(1, "draft", problem);
    }

    match patch_text(&parsed).and_then(|patch| attach(env, &found, &patch)) {
        Ok(()) => Reply::said(
            0,
            &format!(
                "patch saved on {}: the user reviews it with `overbridge guard show` and applies it",
                short(&found.id)
            ),
        ),
        Err(problem) => refused(1, "draft", &problem.0),
    }
}
