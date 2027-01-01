//! `release [repo] [--ws name] [--cleanup --reason why [--items a,b]]`: detach a workspace's worktrees and free their claims.

use std::path::Path;
use std::time::Duration;

use serde_json::{Map, Value, json};

use crate::Ctx;
use crate::args::parse;
use crate::cleanup_mark::set_mark;
use crate::failure::Failure;
use crate::state::{git_hooks, repo_names, require_ws, with_state, workspace};

/// How long `git switch` may run before it is killed.
const SWITCH_LIMIT: Duration = Duration::from_secs(30);

/// Detach HEAD in place: the files stay, the branch is free for another worktree. A failure is ignored.
fn detach(worktree: &Path, hooks: ob_git::Hooks) {
    let args: Vec<&str> = hooks
        .args()
        .iter()
        .copied()
        .chain(["switch", "--quiet", "--detach"])
        .collect();
    drop(ob_git::run_git(Some(worktree), &args, SWITCH_LIMIT));
}

/// Drop the claim on the topic, keeping what the workspace was for: a titled name cannot say it.
fn give_up_topic(record: &mut Map<String, Value>) {
    if let Some(topic) = record.remove("topic") {
        record.insert("releasedTopic".to_owned(), topic);
    }
}

/// The topic the workspace holds, else the one it released.
pub(crate) fn known_topic(record: &Map<String, Value>) -> Option<&str> {
    record
        .get("topic")
        .or_else(|| record.get("releasedTopic"))
        .and_then(Value::as_str)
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
        let hooks = git_hooks(record);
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
            give_up_topic(record);
        }

        for repo in repos {
            let claims = record
                .get_mut("repos")
                .and_then(Value::as_object_mut)
                .ok_or(Failure::Fallback)?;

            if !claims.contains_key(&repo) {
                return Err(Failure::say(format!("{repo} is not in {name}")));
            }
            detach(&ctx.env.root.join(&name).join(&repo), hooks);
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

#[cfg(test)]
mod tests {
    use rstest::rstest;
    use serde_json::{Value, json};

    use super::{give_up_topic, known_topic};

    #[rstest]
    #[case::released(json!({"topic": "item:app:ENG-5"}), Some("item:app:ENG-5"))]
    #[case::never_had_one(json!({}), None)]
    fn cleanup_still_knows_a_released_topic(#[case] record: Value, #[case] want: Option<&str>) {
        let mut fields = record.as_object().cloned().unwrap_or_default();

        give_up_topic(&mut fields);

        assert_eq!(fields.get("topic"), None);
        assert_eq!(known_topic(&fields), want);
    }
}
