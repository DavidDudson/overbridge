//! Removing an orphan: a workspace folder state does not list (`removeOrphan` of `src/commands.ts`).

use std::io::Write;

use ob_git::{Git, GitRead as _, RepoSpec};

use crate::cleanup::{stray_files, worktrees_in};
use crate::rm_folder::{Folder, remove_folder, untrust_claude};
use crate::rm_stop::{report_leftover, stop_leftover};
use crate::rm_types::{Plan, RemoveError, failed};

/// Remove the orphan `plan.ws`: its registered worktrees are removed from their bare repos and pruned, then the folder goes.
/// Without `force` it refuses when a worktree holds uncommitted changes or commits on no remote branch, or the folder holds files
/// that are neither a worktree nor generated.
pub(crate) fn remove_orphan(
    plan: &Plan<'_>,
    specs: &[RepoSpec],
    err: &mut dyn Write,
) -> Result<(), RemoveError> {
    let name = plan.ws;
    let root = &plan.env.root;
    let worktrees = worktrees_in(root, specs, name, plan.git_limit);

    // before any process is stopped: a folder that cannot be listed refuses the removal
    if !plan.force {
        refuse_unsaved(plan, &worktrees)?;
    }
    report_leftover(err, name, &stop_leftover(root, name, plan.grace));

    for (repo, path) in &worktrees {
        let Some(spec) = specs.iter().find(|spec| spec.name == *repo) else {
            continue;
        };
        ob_git::remove_worktree(root, spec, path, plan.force, plan.git_limit)
            .map_err(|fault| failed(fault.to_string()))?;
        untrust_claude(plan.env, plan.var, err, path)?;
    }
    remove_folder(
        &Folder {
            env: plan.env,
            var: plan.var,
            ws: name,
            agy: true,
            git_limit: plan.git_limit,
        },
        err,
    )?;
    let repos: Vec<&str> = worktrees
        .iter()
        .map(|(repo, _path)| repo.as_str())
        .collect();
    let listed = if repos.is_empty() {
        String::new()
    } else {
        format!(" (worktrees: {})", repos.join(", "))
    };
    drop(writeln!(err, "removed orphan {name}{listed}"));

    Ok(())
}

/// The refusals of a removal without `--force`.
fn refuse_unsaved(
    plan: &Plan<'_>,
    worktrees: &[(String, std::path::PathBuf)],
) -> Result<(), RemoveError> {
    let name = plan.ws;
    let git = Git::default();
    let unsaved: Vec<&str> = worktrees
        .iter()
        .filter(|(_repo, path)| git.is_dirty(path) || git.has_unpushed(path))
        .map(|(repo, _path)| repo.as_str())
        .collect();

    if !unsaved.is_empty() {
        return Err(failed(format!(
            "orphan {name} has uncommitted changes or unpushed commits in: {}; nothing was removed (use --force to discard)",
            unsaved.join(", ")
        )));
    }
    let kept: Vec<String> = worktrees
        .iter()
        .filter_map(|(_repo, path)| path.file_name())
        .map(|base| base.to_string_lossy().into_owned())
        .collect();
    let stray =
        stray_files(&plan.env.root.join(name), &kept).map_err(|fault| failed(fault.to_string()))?;

    if stray.is_empty() {
        Ok(())
    } else {
        Err(failed(format!(
            "orphan {name} holds files outside its worktrees: {}; nothing was removed (move them, or use --force to discard)",
            stray.join(", ")
        )))
    }
}
