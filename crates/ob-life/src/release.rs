//! `release [repo] [--ws name] [--cleanup --reason why [--items a,b]]`: detach a workspace's worktrees and free their claims.

use std::path::Path;
use std::process::{Command, Stdio};
use std::time::Duration;

use serde_json::{Value, json};

use crate::Ctx;
use crate::args::parse;
use crate::cleanup_mark::set_mark;
use crate::failure::Failure;
use crate::state::{repo_names, require_ws, with_state, workspace};

/// How long `git switch` may run before it is killed; TypeScript's default for `run`.
const SWITCH_LIMIT: Duration = Duration::from_secs(30);

/// Detach HEAD in place: the files stay, the branch is free for another worktree. A failure is ignored, as TypeScript does.
fn detach(worktree: &Path) {
    let child = Command::new("git")
        .arg("-C")
        .arg(worktree)
        .args(["switch", "--quiet", "--detach"])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn();

    if let Ok(mut running) = child {
        match ob_spawn::wait_within(&mut running, SWITCH_LIMIT) {
            Some(_) | None => {}
        }
    }
}

/// `overbridge release`.
pub(crate) fn run(ctx: &mut Ctx<'_>, words: &[&str]) -> Result<(), Failure> {
    let parsed = parse(words, &["ws", "reason", "items"], &["cleanup"])?;
    let cleanup = parsed.flag("cleanup");

    if !cleanup && (parsed.value("reason").is_some() || parsed.value("items").is_some()) {
        return Err(Failure::say("--reason and --items go with --cleanup"));
    }
    let name = require_ws(ctx, parsed.value("ws"))?;

    if cleanup
        && parsed
            .value("reason")
            .is_none_or(|reason| reason.trim().is_empty())
    {
        return Err(Failure::say(
            "release --cleanup needs --reason \"<why this workspace can go>\"",
        ));
    }
    let only = parsed.positionals.first().cloned();

    with_state(ctx, |ctx, state| {
        let record = workspace(state, &name)?;
        let repos = match only {
            Some(repo) => vec![repo],
            None => repo_names(record)?,
        };

        // a workspace that gave up its topic's claim is no longer the one working on it; a topic is `<kind>:<repo>:<what>`
        let owner = record
            .get("topic")
            .and_then(Value::as_str)
            .and_then(|topic| topic.split(':').nth(1));

        if repos.iter().any(|repo| Some(repo.as_str()) == owner) {
            record.remove("topic");
        }

        for repo in repos {
            let claims = record
                .get_mut("repos")
                .and_then(Value::as_object_mut)
                .ok_or(Failure::Fallback)?;

            if !claims.contains_key(&repo) {
                return Err(Failure::say(format!("{repo} is not in {name}")));
            }
            detach(&ctx.env.root.join(&name).join(&repo));
            claims.insert(repo.clone(), json!({}));
            drop(writeln!(ctx.err, "released {name}/{repo}"));
        }

        if cleanup {
            set_mark(
                ctx,
                record,
                &name,
                parsed.value("reason"),
                parsed.value("items"),
            )?;
            drop(writeln!(ctx.err, "{name} marked ready for cleanup"));
        }

        Ok(())
    })
}
