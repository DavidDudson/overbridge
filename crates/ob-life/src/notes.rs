//! `--notes` of `send` and `thaw`: the review comments the user wrote in the window, stored as findings before the agent reads them.

use std::io::Write as _;
use std::path::{Component, Path};

use ob_findings::human::{Note, record_notes};
use ob_git::git_text;
use serde::Deserialize;

use crate::Ctx;
use crate::add::GIT_LIMIT;

#[derive(Debug, Deserialize)]
struct Asked {
    /// The repo folder in the workspace; empty when it holds one.
    #[serde(default)]
    repo: String,
    file: String,
    #[serde(default)]
    line: u64,
    note: String,
    /// A removed line: HEAD's numbering does not hold it.
    #[serde(default)]
    left: bool,
}

fn one_folder(name: &str) -> bool {
    matches!(
        Path::new(name).components().collect::<Vec<_>>().as_slice(),
        [Component::Normal(_)]
    )
}

/// The named folder, else the only one with a worktree.
fn folder_of(ws: &Path, asked: &str) -> Option<String> {
    if !asked.is_empty() {
        return one_folder(asked).then(|| asked.to_owned());
    }
    let mut worktrees = std::fs::read_dir(ws)
        .ok()?
        .filter_map(Result::ok)
        .filter(|entry| entry.path().join(".git").exists())
        .filter_map(|entry| entry.file_name().into_string().ok());

    worktrees.next().filter(|_| worktrees.next().is_none())
}

/// `message` with the ids of the findings `notes` were stored as; a failure warns and leaves it as it is, so it is still delivered.
pub(crate) fn recorded(ctx: &mut Ctx<'_>, workspace: &str, notes: &str, message: &str) -> String {
    stored(ctx, workspace, notes, message).unwrap_or_else(|why| {
        drop(writeln!(ctx.err, "overbridge: {why}"));

        message.to_owned()
    })
}

fn stored(ctx: &Ctx<'_>, workspace: &str, notes: &str, message: &str) -> Result<String, String> {
    let asked: Vec<Asked> = serde_json::from_str(notes)
        .map_err(|error| format!("--notes is not a list of comments: {error}"))?;
    let dir = ctx.env.root.join(workspace);
    let notes: Vec<Note> = asked
        .into_iter()
        .map(|asked| {
            let repo = folder_of(&dir, &asked.repo);
            let sha = repo
                .as_deref()
                .filter(|_| !asked.left)
                .and_then(|repo| git_text(&dir.join(repo), &["rev-parse", "HEAD"], GIT_LIMIT));

            Note {
                file: asked.file,
                line: asked.line,
                body: asked.note,
                sha,
                repo,
                pr: None,
            }
        })
        .collect();
    let ids = record_notes(&ctx.env.meta(), workspace, ctx.now_ms, &notes)
        .map_err(|why| format!("the comments were not recorded: {why}"))?;
    let numbered: Vec<String> = ids
        .iter()
        .enumerate()
        .map(|(at, id)| format!("({}) {id}", at.saturating_add(1)))
        .collect();

    Ok(format!(
        "{message} Finding ids: {}. Record what became of each with findings dispose.",
        numbered.join(" ")
    ))
}
