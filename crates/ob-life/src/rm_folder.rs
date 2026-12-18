//! Deleting a workspace's folder and the files it keeps outside it (`removeFolder` of `src/commands.ts`).

use std::cell::RefCell;
use std::io::Write;
use std::path::Path;
use std::time::Duration;

use ob_cli::Env;

use crate::add::read_repos;
use crate::new::{agy_settings, claude_config};
use crate::rm_types::{RemoveError, failed};

/// The per-workspace files under the metadata folder, which go with the workspace.
fn kept_files(ws: &str) -> Vec<String> {
    [
        format!("top/{ws}.json"),
        format!("agent/{ws}.json"),
        format!("agent/{ws}.launcher.json"),
        format!("agent/{ws}.relaunch.json"),
        format!("agent/{ws}.shell"),
        format!("agent/{ws}.zero-comments"),
        format!("agent/{ws}.zero-comments.seen.json"),
        format!("agent/{ws}.turn.json"),
        format!("context/{ws}.json"),
        format!("phase/{ws}.json"),
        format!("progress/{ws}.json"),
        format!("progress/{ws}.stage.json"),
        format!("sidebars/{ws}"),
        format!("workspaces/{ws}.settings.json"),
        format!("pr-view/{ws}"),
        format!("tmp/{ws}"),
        format!("artifacts/{ws}"),
        format!("propose/{ws}.json"),
    ]
    .into()
}

/// `rm -rf`: a missing path is fine, a link is removed and not followed.
fn remove_any(path: &Path) {
    let Ok(found) = std::fs::symlink_metadata(path) else {
        return;
    };

    if found.is_dir() {
        drop(std::fs::remove_dir_all(path));
    } else {
        drop(std::fs::remove_file(path));
    }
}

/// What a folder removal runs against.
pub(crate) struct Folder<'site> {
    pub(crate) env: &'site Env,
    pub(crate) var: &'site dyn Fn(&str) -> Option<String>,
    pub(crate) ws: &'site str,
    /// Whether agy's trusted folders hold it: a workspace that runs agy, or an orphan, which has no record to say.
    pub(crate) agy: bool,
    pub(crate) git_limit: Duration,
}

/// Drop `dir` from Claude's trusted folders, printing what the change warned about.
pub(crate) fn untrust_claude(
    env: &Env,
    var: &dyn Fn(&str) -> Option<String>,
    err: &mut dyn Write,
    dir: &Path,
) -> Result<(), RemoveError> {
    let warned = RefCell::new(Vec::new());
    let done = ob_ws::claude_untrust(&claude_config(var), &env.root, dir, &|text| {
        warned.borrow_mut().push(text.to_owned());
    });

    for line in warned.take() {
        drop(writeln!(err, "{line}"));
    }

    done.map_err(|fault| failed(fault.to_string()))
}

/// Drop `dir` from agy's trusted folders; a fault in that optional file only warns.
fn untrust_agy(folder: &Folder<'_>, err: &mut dyn Write, dir: &Path) {
    let warned = RefCell::new(Vec::new());
    let done = ob_ws::agy_untrust(&agy_settings(folder.var), &folder.env.root, dir, &|text| {
        warned.borrow_mut().push(text.to_owned());
    });

    for line in warned.take() {
        drop(writeln!(err, "{line}"));
    }

    if let Err(fault) = done {
        drop(writeln!(
            err,
            "warning: could not drop {} from agy's trusted folders: {fault}",
            dir.display()
        ));
    }
}

/// Unregister the scratch trees, which live in the shared clones, before their folder goes.
fn drop_scratch(folder: &Folder<'_>, err: &mut dyn Write) {
    let repos = match read_repos(&folder.env.root) {
        Ok(specs) => specs.into_iter().map(|spec| spec.name).collect::<Vec<_>>(),
        Err(fault) => {
            drop(writeln!(
                err,
                "warning: could not remove {}'s scratch trees: {}",
                folder.ws, fault
            ));
            return;
        }
    };
    let stuck = ob_git::drop_scratch_trees(
        &folder.env.root,
        &folder.env.meta(),
        &repos,
        folder.ws,
        folder.git_limit,
    );

    if !stuck.is_empty() {
        drop(writeln!(
            err,
            "warning: could not unregister {} from the shared clone; run git worktree prune there",
            stuck.join(", ")
        ));
    }
}

/// Delete the workspace's folder and its files outside it: top cache, PR views, agent state, phase, progress facts, sidebar pane.
pub(crate) fn remove_folder(folder: &Folder<'_>, err: &mut dyn Write) -> Result<(), RemoveError> {
    let dir = folder.env.root.join(folder.ws);
    let meta = folder.env.meta();

    untrust_claude(folder.env, folder.var, err, &dir)?;

    if folder.agy {
        untrust_agy(folder, err, &dir);
    }
    remove_any(&dir);
    drop_scratch(folder, err);
    remove_any(&meta.join("agent").join(format!("{}.sub", folder.ws)));

    for file in kept_files(folder.ws) {
        remove_any(&meta.join(file));
    }

    Ok(())
}
