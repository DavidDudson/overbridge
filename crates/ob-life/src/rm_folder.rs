//! Deleting a workspace's folder and the files it keeps outside it.

use std::cell::RefCell;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::time::Duration;

use ob_cli::Env;

use crate::add::read_repos;
use crate::new::claude_config;
use crate::rm_types::{RemoveError, failed};

/// The per-workspace files under the metadata folder, which go with the workspace.
fn kept_files(ws: &str) -> Vec<String> {
    [
        format!("top/{ws}.json"),
        format!("agent/{ws}.json"),
        format!("agent/{ws}.launcher.json"),
        format!("agent/{ws}.owner"),
        format!("agent/{ws}.settled"),
        format!("agent/{ws}.interrupted.json"),
        format!("agent/{ws}.relaunch.json"),
        format!("agent/{ws}.shell"),
        format!("agent/{ws}.approvals"),
        format!("agent/{ws}.approvals.seen.json"),
        format!("agent/{ws}.turn.json"),
        format!("agent/{ws}.holds"),
        format!("agent/{ws}.markask"),
        format!("agent/{ws}.unanswered"),
        format!("context/{ws}.json"),
        format!("phase/{ws}.json"),
        format!("progress/{ws}.json"),
        format!("review-progress/{ws}.json"),
        format!("review-asks/{ws}.json"),
        format!("review-drafts/{ws}.json"),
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

/// What a report is written as; logs, sources and build output are not kept.
const REPORT_EXTENSIONS: [&str; 9] = [
    "md", "markdown", "html", "htm", "pdf", "csv", "tsv", "txt", "json",
];
const REPORT_BYTES: u64 = 50 * 1024 * 1024;
const SCRATCH_DEPTH: usize = 10;

/// The reports in a scratch folder, relative to it: its own files and those under any `scratchpad`. A clone in
/// there is someone else's files, so it is left out, as are links.
fn reports(
    dir: &Path,
    under: &Path,
    depth: usize,
    keep: bool,
    found: &mut Vec<PathBuf>,
) -> io::Result<()> {
    // a leftover process may delete its temp folder mid-walk; the rest is still saved
    let entries = match std::fs::read_dir(dir.join(under)) {
        Err(fault) if fault.kind() == io::ErrorKind::NotFound => return Ok(()),
        entries => entries?,
    };

    for entry in entries {
        let entry = entry?;
        let kind = entry.file_type()?;
        let name = entry.file_name();
        let path = under.join(&name);

        if kind.is_dir() {
            let skipped = name == "node_modules"
                || (name != "scratchpad" && entry.path().join(".git").exists());

            if !skipped && depth < SCRATCH_DEPTH {
                let keep = keep || name == "scratchpad";

                reports(dir, &path, depth.saturating_add(1), keep, found)?;
            }
        } else if kind.is_file()
            && (keep || depth == 0)
            && path
                .extension()
                .and_then(|end| end.to_str())
                .is_some_and(|end| REPORT_EXTENSIONS.contains(&end.to_ascii_lowercase().as_str()))
            && entry.metadata()?.len() <= REPORT_BYTES
        {
            found.push(path);
        }
    }

    Ok(())
}

/// Copy the scratch folder's reports to `<meta>/outputs/<ws>`: a run with no PR may have no other copy. Call it
/// before anything is removed: a report that cannot be saved ends the removal, unless `force`.
pub(crate) fn save_reports(
    meta: &Path,
    ws: &str,
    force: bool,
    err: &mut dyn Write,
) -> Result<(), RemoveError> {
    match copy_reports(meta, ws, err) {
        Err(fault) if !force => Err(failed(format!(
            "could not save the reports in {}: {fault}. No files were removed (use --force to remove anyway)",
            meta.join("tmp").join(ws).display()
        ))),
        Err(fault) => {
            drop(writeln!(
                err,
                "warning: could not save {ws}'s reports: {fault}"
            ));
            Ok(())
        }
        Ok(()) => Ok(()),
    }
}

fn copy_reports(meta: &Path, ws: &str, err: &mut dyn Write) -> io::Result<()> {
    let scratch = meta.join("tmp").join(ws);
    let kept = meta.join("outputs").join(ws);
    let mut found = Vec::new();

    reports(&scratch, Path::new(""), 0, false, &mut found)?;

    for path in &found {
        let to = kept.join(path);

        std::fs::create_dir_all(to.parent().unwrap_or(&kept))?;
        std::fs::copy(scratch.join(path), to)?;
    }

    if !found.is_empty() {
        drop(writeln!(
            err,
            "kept {} report file(s) from the scratch folder in {}",
            found.len(),
            kept.display()
        ));
    }

    Ok(())
}

/// `rm -rf`: a missing path is fine, a link is removed and not followed. Any other fault ends the removal.
fn remove_any(path: &Path) -> Result<(), RemoveError> {
    let stuck = |fault: io::Error| {
        failed(format!(
            "could not remove {}: {fault}. The workspace is partly removed",
            path.display()
        ))
    };
    let found = match std::fs::symlink_metadata(path) {
        Ok(found) => found,
        Err(fault) if fault.kind() == io::ErrorKind::NotFound => return Ok(()),
        Err(fault) => return Err(stuck(fault)),
    };
    let done = if found.is_dir() {
        std::fs::remove_dir_all(path)
    } else {
        std::fs::remove_file(path)
    };

    match done {
        Err(fault) if fault.kind() != io::ErrorKind::NotFound => Err(stuck(fault)),
        Ok(()) | Err(_) => Ok(()),
    }
}

/// What a folder removal runs against.
pub(crate) struct Folder<'site> {
    pub(crate) env: &'site Env,
    pub(crate) var: &'site dyn Fn(&str) -> Option<String>,
    pub(crate) ws: &'site str,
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
            "warning: could not unregister {} from the shared clone. Run git worktree prune there",
            stuck.join(", ")
        ));
    }
}

/// Delete the workspace's folder and its files outside it: top cache, PR views, agent state, phase, progress facts, sidebar pane.
pub(crate) fn remove_folder(folder: &Folder<'_>, err: &mut dyn Write) -> Result<(), RemoveError> {
    let dir = folder.env.root.join(folder.ws);
    let meta = folder.env.meta();

    untrust_claude(folder.env, folder.var, err, &dir)?;

    remove_any(&dir)?;
    drop_scratch(folder, err);
    remove_any(&meta.join("agent").join(format!("{}.sub", folder.ws)))?;
    remove_any(&meta.join("agent").join(format!("{}.calls", folder.ws)))?;
    remove_any(&meta.join("agent").join(format!("{}.paused", folder.ws)))?;
    remove_any(&meta.join("agent").join(format!("{}.bg", folder.ws)))?;

    for file in kept_files(folder.ws) {
        remove_any(&meta.join(file))?;
    }

    Ok(())
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;

    use super::*;

    #[test]
    fn a_missing_path_is_fine_and_a_link_goes_without_its_target() {
        let dir = tempfile::tempdir().expect("tmp");
        let target = dir.path().join("target");
        let link = dir.path().join("link");

        std::fs::create_dir_all(&target).expect("dir");
        std::fs::write(target.join("keep"), "x").expect("file");
        std::os::unix::fs::symlink(&target, &link).expect("link");

        assert_eq!(remove_any(&dir.path().join("gone")), Ok(()));
        assert_eq!(remove_any(&link), Ok(()));
        assert_eq!(
            (
                link.symlink_metadata().is_err(),
                target.join("keep").exists()
            ),
            (true, true)
        );
        assert_eq!(remove_any(&target), Ok(()));
        assert!(!target.exists());
    }

    #[test]
    fn the_reports_in_a_scratch_folder_outlive_it() {
        let meta = tempfile::tempdir().expect("tmp");
        let scratch = meta.path().join("tmp/w");
        let pad = scratch.join("claude-1/s/9/scratchpad");

        for file in [
            "notes.md",
            "claude-1/s/9/scratchpad/audit.MD",
            "claude-1/s/9/scratchpad/run.log",
            "claude-1/s/9/scratchpad/clone/.git/HEAD",
            "claude-1/s/9/scratchpad/clone/README.md",
            "nix-shell.x/LICENSE.md",
        ] {
            let path = scratch.join(file);

            std::fs::create_dir_all(path.parent().expect("parent")).expect("dir");
            std::fs::write(path, "x").expect("file");
        }
        std::os::unix::fs::symlink(scratch.join("notes.md"), pad.join("link.md")).expect("link");

        let mut said = Vec::new();

        assert_eq!(save_reports(meta.path(), "w", false, &mut said), Ok(()));
        assert_eq!(save_reports(meta.path(), "none", false, &mut said), Ok(()));

        let mut kept = Vec::new();

        reports(
            &meta.path().join("outputs/w"),
            Path::new(""),
            0,
            true,
            &mut kept,
        )
        .expect("kept");
        kept.sort();
        assert_eq!(
            kept,
            [
                PathBuf::from("claude-1/s/9/scratchpad/audit.MD"),
                PathBuf::from("notes.md"),
            ]
        );
        assert!(String::from_utf8_lossy(&said).starts_with("kept 2 report file(s)"));
    }

    #[test]
    fn a_report_that_cannot_be_saved_stops_only_an_unforced_removal() {
        let meta = tempfile::tempdir().expect("tmp");

        std::fs::create_dir_all(meta.path().join("tmp/w")).expect("dir");
        std::fs::write(meta.path().join("tmp/w/notes.md"), "x").expect("file");
        std::fs::write(meta.path().join("outputs"), "in the way").expect("file");

        let save = |force| save_reports(meta.path(), "w", force, &mut Vec::new());

        assert!(matches!(save(false), Err(RemoveError::Failed(text)) if text.contains("--force")));
        assert_eq!(save(true), Ok(()));
    }

    #[test]
    fn a_path_that_cannot_be_removed_is_a_failure() {
        use std::os::unix::fs::PermissionsExt as _;

        let dir = tempfile::tempdir().expect("tmp");
        let locked = dir.path().join("locked");
        let file = locked.join("a");

        std::fs::create_dir_all(&locked).expect("dir");
        std::fs::write(&file, "x").expect("file");
        std::fs::set_permissions(&locked, std::fs::Permissions::from_mode(0o555)).expect("chmod");
        let root = std::fs::write(locked.join("probe"), "").is_ok();
        let got = remove_any(&file);
        std::fs::set_permissions(&locked, std::fs::Permissions::from_mode(0o755)).expect("chmod");

        // root removes from any folder, so there is nothing to refuse
        if root {
            return;
        }
        assert!(
            matches!(got, Err(RemoveError::Failed(text)) if text.starts_with("could not remove "))
        );
        assert!(file.exists());
    }
}
