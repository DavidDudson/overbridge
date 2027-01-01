//! `GET /view/finished-diff/<ws>`: what each layer of a removed workspace changed. Its worktrees are gone, so a PR is read
//! from its host and a branch with no PR from the bare clone.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use ob_action::{DiffView, RepoDiff};
use ob_git::GitCall;
use ob_provider_github_run::pr_diff;
use ob_view::finished_diff::{Layer, Source, layers};
use tokio::task::JoinSet;

use crate::diff_notes::notes_of;
use crate::handler::Reply;
use crate::pr_diff_run::{PrDiffHandle, settings_of};
use crate::watch_stacks::repo_slugs;

pub(crate) const PREFIX: &str = "/view/finished-diff/";

const GIT_LIMIT: Duration = Duration::from_secs(20);

struct Read {
    label: String,
    /// What the diff settings are looked up by.
    named: String,
    diff: Result<String, String>,
}

fn recorded(root: &Path, ws: &str) -> Result<Vec<Layer>, String> {
    let record = ob_fs::outcome::read(&crate::files::meta_dir(root), ws)
        .map_err(|error| error.to_string())?
        .ok_or("Nothing was recorded of this workspace")?;

    Ok(layers(&record))
}

/// The diff text one reply carries, shared by the layers, so it stays under what the window reads.
const DIFF_BUDGET: usize = 3 * 1024 * 1024;

/// What `branch` added to the default branch.
fn branch_diff(root: &Path, repo: &str, branch: &str) -> Result<String, String> {
    let clone = ob_git::bare_path(root, repo);
    let gone = || format!("No pull request, and branch {branch} is gone");
    let exists = |name: &String| {
        ob_git::bare_git(
            root,
            repo,
            &["rev-parse", "--verify", "--quiet", name],
            GIT_LIMIT,
        )
        .is_ok()
    };
    let refs = |name: &str| {
        [
            format!("refs/heads/{name}"),
            format!("refs/remotes/origin/{name}"),
        ]
    };
    // the local branch holds what was never pushed
    let head = refs(branch).into_iter().find(exists).ok_or_else(gone)?;
    let base = ob_fs::bare_head_branch(&clone)
        .and_then(|name| refs(&name).into_iter().rev().find(exists))
        .ok_or_else(|| format!("No default branch of {repo} to compare {branch} with"))?;
    let range = format!("{base}...{head}");
    let done = GitCall::new()
        .args([
            "diff",
            "--no-color",
            "--no-ext-diff",
            "--no-textconv",
            "--src-prefix=a/",
            "--dst-prefix=b/",
            &range,
            "--",
        ])
        .current_dir(&clone)
        .run(GIT_LIMIT)
        .map_err(|error| error.to_string())?;

    if done.ok {
        Ok(done.stdout)
    } else {
        Err(done.stderr.trim().to_owned())
    }
}

async fn read(
    handle: PrDiffHandle,
    layer: Layer,
    slugs: Arc<BTreeMap<String, Option<String>>>,
) -> Read {
    let label = layer.label();
    let (named, diff) = match layer.source {
        Source::Pr { number, slug } => {
            let slug = slug.or_else(|| slugs.get(&layer.repo).cloned().flatten());
            match slug {
                Some(slug) => {
                    let diff = pr_diff(handle.gh(), handle.cache(), &slug, number, false)
                        .await
                        .map_err(|error| error.to_string());
                    (slug, diff)
                }
                None => (
                    layer.repo,
                    Err("The pull request's repository was not recorded".to_owned()),
                ),
            }
        }
        Source::Branch(branch) => {
            let (root, repo) = (handle.root().to_path_buf(), layer.repo.clone());
            let diff = tokio::task::spawn_blocking(move || branch_diff(&root, &repo, &branch))
                .await
                .unwrap_or_else(|error| Err(error.to_string()));
            (layer.repo, diff)
        }
        Source::Unrecorded => (
            layer.repo,
            Err("No pull request or branch was recorded".to_owned()),
        ),
    };

    Read { label, named, diff }
}

/// The longest diff sent: what the small layers leave of the budget goes to the large ones.
fn longest_sent(reads: &[Read]) -> usize {
    let mut sizes: Vec<usize> = reads
        .iter()
        .map(|read| read.diff.as_ref().map_or(0, String::len))
        .collect();
    sizes.sort_unstable();
    let count = sizes.len();
    let over = sizes
        .into_iter()
        .enumerate()
        .try_fold(DIFF_BUDGET, |left, (at, size)| {
            let share = left
                .checked_div(count.saturating_sub(at))
                .unwrap_or_default();
            if size > share {
                return Err(share);
            }

            Ok(left.saturating_sub(size))
        });

    over.err().unwrap_or(DIFF_BUDGET)
}

fn view(root: &Path, reads: Vec<Read>) -> DiffView {
    let longest = longest_sent(&reads);
    let repos = reads
        .into_iter()
        .map(|read| {
            let (diff, error) = match read.diff {
                Ok(diff) if diff.len() > longest => {
                    (String::new(), Some("Too large to show here".to_owned()))
                }
                Ok(diff) => (diff, None),
                Err(error) => (String::new(), Some(error)),
            };

            RepoDiff {
                notes: notes_of(&diff, &settings_of(root, &read.named)),
                repo: read.label,
                diff,
                base: None,
                index: None,
                error,
            }
        })
        .collect();

    DiffView {
        repos,
        ..DiffView::default()
    }
}

fn noted(note: String) -> DiffView {
    DiffView {
        note: Some(note),
        ..DiffView::default()
    }
}

async fn found(handle: &PrDiffHandle, root: PathBuf, ws: String) -> Result<DiffView, String> {
    let held = root.clone();
    let (layers, slugs) = tokio::task::spawn_blocking(move || {
        recorded(&held, &ws).map(|layers| (layers, repo_slugs(&held).unwrap_or_default()))
    })
    .await
    .map_err(|error| error.to_string())??;
    if layers.is_empty() {
        return Err("No pull request or branch was recorded".to_owned());
    }
    // together, so a deep stack takes as long as its slowest layer
    let slugs = Arc::new(slugs);
    let mut calls = JoinSet::new();
    for (at, layer) in layers.into_iter().enumerate() {
        let call = read(handle.clone(), layer, Arc::clone(&slugs));
        calls.spawn(async move { (at, call.await) });
    }
    let mut reads = calls.join_all().await;
    reads.sort_by_key(|(at, _)| *at);
    let reads = reads.into_iter().map(|(_, read)| read).collect();

    tokio::task::spawn_blocking(move || view(&root, reads))
        .await
        .map_err(|error| error.to_string())
}

pub(crate) async fn answer(handle: &PrDiffHandle, ws: &str) -> Reply {
    if ws.parse::<ob_ids::WorkspaceName>().is_err() {
        return Reply::json(400, &serde_json::json!({ "error": "not a workspace name" }));
    }
    let view = found(handle, handle.root().to_path_buf(), ws.to_owned())
        .await
        .unwrap_or_else(noted);

    Reply::json(200, &serde_json::to_value(view).unwrap_or_default())
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;

    use super::*;

    fn git(dir: &Path, args: &[&str]) {
        let done = GitCall::new()
            .args(["-c", "user.name=t", "-c", "user.email=t@t"])
            .args(args)
            .current_dir(dir)
            .run(GIT_LIMIT)
            .expect("git runs");
        assert!(done.ok, "{}", done.stderr);
    }

    #[test]
    fn a_layer_over_its_share_of_the_reply_says_so_instead_of_sending_it() {
        let root = tempfile::tempdir().expect("a folder");
        let read = |diff: String| Read {
            label: "app #1".to_owned(),
            named: "app".to_owned(),
            diff: Ok(diff),
        };

        let shown = view(
            root.path(),
            vec![
                read("x".repeat(4 * 1024 * 1024)),
                read("x".repeat(1280 * 1024)),
                read(String::new()),
            ],
        );

        let sent: Vec<(usize, Option<&str>)> = shown
            .repos
            .iter()
            .map(|repo| (repo.diff.len(), repo.error.as_deref()))
            .collect();
        assert_eq!(
            sent,
            [
                (0, Some("Too large to show here")),
                (1280 * 1024, None),
                (0, None)
            ]
        );
    }

    #[test]
    fn a_kept_branch_is_read_from_the_clone_once_its_worktree_is_gone() {
        let root = tempfile::tempdir().expect("a folder");
        let bare = ob_git::bare_path(root.path(), "app");
        let work = root.path().join("work");
        std::fs::create_dir_all(&work).expect("a folder");
        git(&work, &["init", "--quiet", "--initial-branch=main"]);
        std::fs::write(work.join("a.txt"), "one\n").expect("written");
        git(&work, &["add", "a.txt"]);
        git(&work, &["commit", "--quiet", "-m", "one"]);
        git(&work, &["switch", "--quiet", "-c", "kept"]);
        std::fs::write(work.join("a.txt"), "two\n").expect("written");
        git(&work, &["commit", "--quiet", "-am", "two"]);
        git(&work, &["switch", "--quiet", "main"]);
        git(
            root.path(),
            &[
                "clone",
                "--quiet",
                "--bare",
                "work",
                &bare.to_string_lossy(),
            ],
        );
        std::fs::remove_dir_all(&work).expect("removed");

        let kept = branch_diff(root.path(), "app", "kept").expect("a diff");
        let gone = branch_diff(root.path(), "app", "lost");

        assert!(kept.contains("-one\n+two\n"), "{kept}");
        assert_eq!(
            gone,
            Err("No pull request, and branch lost is gone".to_owned())
        );
    }
}
