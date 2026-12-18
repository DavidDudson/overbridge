//! Removing the workspace a failed `start` half made (a workspace that has no tab, agent or process yet).
//!
//! This is the one seam `rm` replaces: once `rm` is ported, call it from [`remove_new_workspace`] and delete the rest.

use std::path::Path;
use std::time::Duration;

use ob_git::remove_worktree;
use ob_stacks::worktree_path;
use serde_json::Value;

use crate::Ctx;
use crate::add::get_repo;
use crate::failure::Failure;
use crate::new::{agy_settings, claude_config, trusted};
use crate::opening::log;
use crate::state::{agent_of, read_workspace, repo_names, with_state};

/// How long a git call may run: `RUN_TIMEOUT_MS` of `src/util.ts`.
const GIT_LIMIT: Duration = Duration::from_mins(15);

/// The files under the meta folder a workspace's tab, agent and bar leave behind.
const META_FILES: [&str; 17] = [
    "top/@ws@.json",
    "agent/@ws@.json",
    "agent/@ws@.launcher.json",
    "agent/@ws@.relaunch.json",
    "agent/@ws@.shell",
    "agent/@ws@.zero-comments",
    "agent/@ws@.zero-comments.seen.json",
    "agent/@ws@.turn.json",
    "context/@ws@.json",
    "phase/@ws@.json",
    "progress/@ws@.json",
    "progress/@ws@.stage.json",
    "sidebars/@ws@",
    "workspaces/@ws@.settings.json",
    "pr-view/@ws@",
    "tmp/@ws@",
    "artifacts/@ws@",
];

/// Remove workspace `ws` and its worktrees, whatever they hold. Its tab and agent were never started, so none is stopped, and it holds no
/// scratch trees or sub-agent records.
pub(crate) fn remove_new_workspace(ctx: &mut Ctx<'_>, ws: &str) -> Result<(), Failure> {
    let record = read_workspace(ctx, ws)?;
    let repos = repo_names(&record)?;
    let agent = agent_of(&record)?;
    let root = ctx.env.root.clone();
    let config = claude_config(ctx);

    for repo in &repos {
        let tree = worktree_path(&root, ws, repo);

        let spec = get_repo(ctx, repo)?;

        remove_worktree(&root, &spec, &tree, true, GIT_LIMIT).map_err(|fault| {
            Failure::say(format!(
                "{ws}: removing the {repo} worktree failed: {fault}"
            ))
        })?;
        untrust(ctx, &config, &tree);
    }
    let folder = root.join(ws);

    untrust(ctx, &config, &folder);

    if agent == "agy" {
        let settings = agy_settings(ctx);

        if let Err(Failure::Message(fault)) = trusted(ctx, |warn| {
            ob_ws::agy_untrust(&settings, &root, &folder, warn)
        }) {
            log(
                ctx,
                &format!(
                    "warning: could not drop {} from agy's trusted folders: {fault}",
                    folder.display()
                ),
            );
        }
    }
    drop(std::fs::remove_dir_all(&folder));
    let meta = ctx.env.meta();

    for pattern in META_FILES {
        let path = meta.join(pattern.replace("@ws@", ws));

        drop(std::fs::remove_dir_all(&path));
        drop(std::fs::remove_file(&path));
    }
    drop(std::fs::remove_file(
        meta.join("propose").join(format!("{ws}.json")),
    ));
    with_state(ctx, |_ctx, state| {
        if let Some(workspaces) = state.get_mut("workspaces").and_then(Value::as_object_mut) {
            workspaces.shift_remove(ws);
        }

        Ok(())
    })?;
    log(ctx, &format!("removed {ws}"));

    Ok(())
}

/// Drop `dir` from Claude's trusted folders; a fault is reported, not fatal.
fn untrust(ctx: &mut Ctx<'_>, config: &Path, dir: &Path) {
    let root = ctx.env.root.clone();

    if let Err(Failure::Message(fault)) =
        trusted(ctx, |warn| ob_ws::claude_untrust(config, &root, dir, warn))
    {
        log(
            ctx,
            &format!(
                "warning: could not drop {} from Claude's trusted folders: {fault}",
                dir.display()
            ),
        );
    }
}
