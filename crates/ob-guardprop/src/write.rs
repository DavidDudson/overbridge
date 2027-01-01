//! `guard propose` and `guard draft`: the words that save a proposal and attach a patch to it.

use std::path::Path;

use crate::args::{Parsed, parse};
use crate::env::{Env, Reply, USAGE, find};
use crate::failure::Failure;
use crate::patch::try_patch;
use crate::source::refusal;
use crate::store::{Proposal, Status, create, read, read_config, read_text, write};

const REFUSED: i32 = 77;

fn refused(code: i32, command: &str, why: &str) -> Reply {
    Reply::said(code, &format!("overbridge guard {command}: {why}"))
}

fn conflict(parsed: &Parsed) -> Option<&'static str> {
    (parsed.patch.is_some() && parsed.diff.is_some())
        .then_some("give the patch once: --patch <file> or --diff <text>, not both")
}

/// `--diff` inline, or the `--patch` file.
fn patch_text(parsed: &Parsed) -> Result<String, Failure> {
    parsed.diff.as_ref().map_or_else(
        || read_text(Path::new(parsed.patch.as_deref().unwrap_or_default())),
        |diff| Ok(diff.clone()),
    )
}

/// Checks it against the current config first.
fn attach(env: &Env<'_>, found: &Proposal, patch: &str) -> Result<String, Failure> {
    let current = read_config(env.config_file)?;
    let diff = try_patch(&current, patch, env.vocabulary)?.diff;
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
    .map(|()| diff)
}

fn short(id: &str) -> &str {
    id.get(..8).unwrap_or(id)
}

pub(crate) fn propose(env: &Env<'_>, rest: &[String]) -> Reply {
    let parsed = match parse(rest, &["why", "patch", "diff"], false) {
        Ok(parsed) => parsed,
        Err(failure) => return Reply::thrown(&failure.text),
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
    let patch = if parsed.patch.is_some() || parsed.diff.is_some() {
        match patch_text(&parsed) {
            Ok(patch) => Some(patch),
            Err(problem) => return refused(1, "propose", &problem.text),
        }
    } else {
        None
    };

    if let Some(why) = refusal(env.config_file, patch.as_deref()) {
        return refused(1, "propose", &why);
    }
    // checked before anything is saved, so no proposal reaches the user that cannot apply
    if let Some(patch) = patch.as_deref()
        && let Err(problem) = read_config(env.config_file)
            .and_then(|current| try_patch(&current, patch, env.vocabulary))
    {
        return refused(
            1,
            "propose",
            &format!(
                "nothing was saved: {problem}. Read the root config.yml again and propose a fixed diff"
            ),
        );
    }
    let made = match create(
        env.meta,
        ws,
        parsed.why.as_deref().unwrap_or_default(),
        env.now_ms,
        env.new_id,
    ) {
        Ok(made) => made,
        Err(failure) => return refused(1, "propose", &failure.text),
    };

    if let Some(patch) = patch.as_deref()
        && let Err(problem) = attach(env, &made, patch)
    {
        return refused(1, "propose", &problem.text);
    }

    Reply::said(
        0,
        &format!(
            "proposal {}: {}",
            made.id,
            decide_hint(&made.id, ob_proc::next_major())
        ),
    )
}

/// How the user decides a proposal: the window is the only way from the next major release.
fn decide_hint(id: &str, next_major: bool) -> String {
    if next_major {
        return "the user decides in the window's Proposals pane (Alt-P)".to_owned();
    }

    format!(
        "the user decides with `overbridge guard apply {}`",
        short(id)
    )
}

pub(crate) fn draft(env: &Env<'_>, rest: &[String]) -> Reply {
    let parsed = match parse(rest, &["patch", "diff"], true) {
        Ok(parsed) => parsed,
        Err(failure) => return Reply::thrown(&failure.text),
    };
    let found = match find(env, parsed.words.first().map(String::as_str)) {
        Ok(found) => found,
        Err(failure) => return Reply::said(1, &failure.text),
    };
    let own = env.ws.is_some_and(|ws| found.ws == ws);

    if env.under_agent && !env.admin && !own {
        return refused(
            REFUSED,
            "draft",
            "an admin workspace, the user or the proposal's own workspace drafts a patch. Propose with --diff to attach one to your own proposal",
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

    let patch = match patch_text(&parsed) {
        Ok(patch) => patch,
        Err(problem) => return refused(1, "draft", &problem.text),
    };

    if let Some(why) = refusal(env.config_file, Some(&patch)) {
        return refused(1, "draft", &why);
    }

    match attach(env, &found, &patch) {
        Ok(_diff) => Reply::said(
            0,
            &format!(
                "patch saved on {}: the user reviews it with `overbridge guard show` and applies it",
                short(&found.id)
            ),
        ),
        Err(problem) => refused(1, "draft", &problem.text),
    }
}

#[cfg(test)]
mod tests {
    use rstest::rstest;

    use super::decide_hint;

    #[rstest]
    #[case::terminal(false, "the user decides with `overbridge guard apply 0123abcd`")]
    #[case::window_only(true, "the user decides in the window's Proposals pane (Alt-P)")]
    fn the_decision_hint_names_what_the_release_offers(
        #[case] next_major: bool,
        #[case] want: &str,
    ) {
        assert_eq!(decide_hint("0123abcd", next_major), want);
    }
}
