//! Why a `Read` of a missing file failed and where the file probably is: `src/missing-path.ts`. Pure over a `PathFs`. The cause is a fixed class, so
//! history can count causes without keeping a path.

use std::path::Path;

use crate::fspath::{basename, dirname, join, resolve};

/// Why the file was not found.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Cause {
    /// A relative path: the tool resolves it against its own cwd, which is not where the file is.
    Relative,
    /// An absolute path outside the workspace and its scratch folder.
    Outside,
    /// Some folder on the way does not exist.
    NoDir,
    /// A file with a close name exists in the folder, or the same tail exists under a repo worktree.
    Near,
    /// The folder exists and holds nothing close.
    Gone,
    /// Gone from the workspace's scratch folder: scratch files do not outlive a workspace or a cleanup.
    GoneScratch,
    /// Gone from a build output or dependency folder: the file is generated, so a build may not have run.
    GoneGenerated,
}

impl Cause {
    pub(crate) const fn as_str(self) -> &'static str {
        match self {
            Self::Relative => "relative",
            Self::Outside => "outside workspace",
            Self::NoDir => "no directory",
            Self::Near => "near name",
            Self::Gone => "gone",
            Self::GoneScratch => "gone (scratch)",
            Self::GoneGenerated => "gone (generated)",
        }
    }
}

/// The cause and one line for the agent.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Missing {
    pub(crate) cause: Cause,
    pub(crate) hint: String,
}

/// Where a path may be read from, and where a relative one may have been meant.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct PathScope {
    pub(crate) cwd: String,
    /// The workspace folder and its scratch folder: what the guard lets a read touch.
    pub(crate) roots: Vec<String>,
    /// The workspace's repo worktrees: a relative path is tried under each.
    pub(crate) repos: Vec<String>,
}

pub(crate) trait PathFs {
    fn exists(&self, path: &str) -> bool;
    /// Entry names of a folder; empty when it cannot be read.
    fn list(&self, path: &str) -> Vec<String>;
}

/// The real file system.
pub(crate) struct RealFs;

impl PathFs for RealFs {
    fn exists(&self, path: &str) -> bool {
        Path::new(path).exists()
    }

    fn list(&self, path: &str) -> Vec<String> {
        std::fs::read_dir(path).map_or_else(
            |_| Vec::new(),
            |entries| {
                entries
                    .filter_map(Result::ok)
                    .map(|entry| entry.file_name().to_string_lossy().into_owned())
                    .collect()
            },
        )
    }
}

/// The most names a hint lists.
const MAX_LISTED_NAMES: usize = 8;

/// The most folder entries compared for a close name, so a huge folder costs little.
const MAX_SCANNED: usize = 500;

/// The most trailing path segments tried under a repo.
const MAX_TAIL_SEGMENTS: usize = 6;

fn edit_distance(left: &[u16], right: &[u16]) -> usize {
    let mut prev: Vec<usize> = (0..=right.len()).collect();

    for (index, ca) in left.iter().enumerate() {
        let mut row = vec![index.saturating_add(1)];

        for (column, cb) in right.iter().enumerate() {
            let up = prev
                .get(column.saturating_add(1))
                .copied()
                .unwrap_or(0)
                .saturating_add(1);
            let left = row.get(column).copied().unwrap_or(0).saturating_add(1);
            let diag = prev
                .get(column)
                .copied()
                .unwrap_or(0)
                .saturating_add(usize::from(ca != cb));

            row.push(up.min(left).min(diag));
        }

        prev = row;
    }

    prev.get(right.len()).copied().unwrap_or(0)
}

fn units(text: &str) -> Vec<u16> {
    text.encode_utf16().collect()
}

/// The entry closest to `name` (case aside, or one edit per three letters), if any is close.
pub(crate) fn nearest<'a>(name: &str, entries: &'a [String]) -> Option<&'a str> {
    let lower = name.to_lowercase();
    let lower_units = units(&lower);
    let limit = 2.max(units(name).len() / 3);
    let mut best: Option<(&str, usize)> = None;

    for entry in entries {
        let entry_lower = entry.to_lowercase();
        let edits = if entry_lower == lower {
            0
        } else {
            edit_distance(&lower_units, &units(&entry_lower))
        };

        if edits <= limit && best.is_none_or(|(_, right)| edits < right) {
            best = Some((entry.as_str(), edits));
        }
    }

    best.map(|(entry, _)| entry)
}

fn inside(path: &str, dir: &str) -> bool {
    path == dir
        || path.starts_with(&if dir.ends_with('/') {
            dir.to_owned()
        } else {
            format!("{dir}/")
        })
}

/// The same trailing segments under a repo worktree: a path typed for the wrong checkout or with a stray prefix.
fn under_repos(abs: &str, repos: &[String], fs: &dyn PathFs) -> Option<String> {
    let parts: Vec<&str> = abs.split('/').filter(|part| !part.is_empty()).collect();

    for count in (2..=parts.len().min(MAX_TAIL_SEGMENTS)).rev() {
        let tail = parts
            .get(parts.len().saturating_sub(count)..)
            .unwrap_or(&[]);

        for repo in repos {
            let mut pieces: Vec<&str> = vec![repo.as_str()];

            pieces.extend(tail.iter().copied());

            let candidate = join(&pieces);

            if fs.exists(&candidate) {
                return Some(candidate);
            }
        }
    }

    None
}

/// A relative `path` that exists under a repo or root, with the hint to pass it absolute.
fn relative_hit(path: &str, scope: &PathScope, fs: &dyn PathFs) -> Option<Missing> {
    scope
        .repos
        .iter()
        .chain(&scope.roots)
        .map(|base| resolve(base, path))
        .find(|candidate| fs.exists(candidate))
        .map(|candidate| Missing {
            cause: Cause::Relative,
            hint: format!(
                "Relative path `{path}` is read from {}; it exists at {candidate}. Pass absolute paths.",
                scope.cwd
            ),
        })
}

/// The hint for a path that is gone with no near match: the nearest folder that exists and what it holds.
fn nearest_folder_missing(
    abs: &str,
    forced: Option<Cause>,
    scope: &PathScope,
    fs: &dyn PathFs,
) -> Missing {
    // walk up to the folder that exists
    let mut dir = dirname(abs);

    while dir != dirname(&dir) && !fs.exists(&dir) {
        dir = dirname(&dir);
    }

    let entries = fs.list(&dir);
    let listed: Vec<&str> = entries
        .iter()
        .take(MAX_LISTED_NAMES)
        .map(String::as_str)
        .collect();
    let mut shown = listed.join(", ");

    if entries.len() > MAX_LISTED_NAMES {
        shown.push_str(", ...");
    }

    let shown_or_nothing = if shown.is_empty() {
        "nothing"
    } else {
        shown.as_str()
    };

    if dir != dirname(abs) {
        let (shape, advice) = gone_shape(abs, scope);
        let cause = if shape == Cause::Gone {
            Cause::NoDir
        } else {
            shape
        };

        return Missing {
            cause: forced.unwrap_or(cause),
            hint: format!(
                "Not found; nearest folder that does is {dir} (holds: {shown_or_nothing}).{advice}"
            ),
        };
    }

    let scanned: Vec<String> = entries.iter().take(MAX_SCANNED).cloned().collect();

    if let Some(close) = nearest(&basename(abs), &scanned) {
        return Missing {
            cause: forced.unwrap_or(Cause::Near),
            hint: format!("Not found; did you mean {}?", join(&[&dir, close])),
        };
    }

    let (cause, advice) = gone_shape(abs, scope);

    Missing {
        cause: forced.unwrap_or(cause),
        hint: format!("Not found; {dir} holds: {shown_or_nothing}.{advice}"),
    }
}

/// Folders whose contents a build writes: a missing file there was never generated or was cleaned.
const GENERATED_DIRS: [&str; 2] = ["target", "node_modules"];

/// The class of a path that is gone with no near match, and the advice that fits it. The class never keeps the path.
fn gone_shape(abs: &str, scope: &PathScope) -> (Cause, &'static str) {
    if scope
        .roots
        .get(1)
        .is_some_and(|scratch| inside(abs, scratch))
    {
        return (
            Cause::GoneScratch,
            " Scratch files do not outlive a cleanup: regenerate it or search with Glob instead of retrying.",
        );
    }

    if abs.split('/').any(|part| GENERATED_DIRS.contains(&part)) {
        return (
            Cause::GoneGenerated,
            " It is build output: run the build, or search the source with Grep instead of retrying.",
        );
    }

    (Cause::Gone, "")
}

/// The cause and a hint for a missing `path`, or `None` when it exists.
pub(crate) fn missing_path(path: &str, scope: &PathScope, fs: &dyn PathFs) -> Option<Missing> {
    let absolute = path.starts_with('/');
    let typed = if absolute {
        path.to_owned()
    } else {
        resolve(&scope.cwd, path)
    };

    if path.is_empty() || fs.exists(&typed) {
        return None;
    }

    if !absolute && let Some(hit) = relative_hit(path, scope, fs) {
        return Some(hit);
    }

    let abs = resolve(&scope.cwd, path);
    let found = under_repos(&abs, &scope.repos, fs);
    let outside = !scope.roots.iter().any(|root| inside(&abs, root));
    // a relative or outside path keeps that cause even when a nearer match is found
    let forced = match (absolute, outside) {
        (false, _) => Some(Cause::Relative),
        (true, true) => Some(Cause::Outside),
        (true, false) => None,
    };

    if let Some(found) = found {
        return Some(Missing {
            cause: forced.unwrap_or(Cause::Near),
            hint: format!("Not found; {found} exists."),
        });
    }

    // the guard refuses reads here: do not list a folder the agent may not read
    if outside {
        return Some(Missing {
            cause: forced.unwrap_or(Cause::Outside),
            hint: format!(
                "{abs} does not exist and is outside the workspace ({}); reads there are refused. Use a path inside the workspace.",
                scope.roots.first().map_or("", String::as_str)
            ),
        });
    }

    Some(nearest_folder_missing(&abs, forced, scope, fs))
}

/// The scope of workspace `ws` under `root`, with `cwd` as the call's working folder (the workspace folder when Claude sent none).
pub(crate) fn scope_for(root: &str, ws: &str, cwd: Option<&str>, fs: &dyn PathFs) -> PathScope {
    let dir = join(&[root, ws]);
    let repos = fs
        .list(&dir)
        .into_iter()
        .filter(|name| !name.starts_with('.') && fs.exists(&join(&[&dir, name, ".git"])))
        .map(|number| join(&[&dir, &number]))
        .collect();

    PathScope {
        cwd: cwd
            .filter(|text| !text.is_empty())
            .map_or_else(|| dir.clone(), str::to_owned),
        roots: vec![dir, join(&[root, ".overbridge", "tmp", ws])],
        repos,
    }
}

/// The missing file of a failed `Read` call, or `None` for any other call or a file that is there.
pub(crate) fn missing_read(
    tool: Option<&str>,
    file_path: Option<&str>,
    scope: &dyn Fn() -> PathScope,
    fs: &dyn PathFs,
) -> Option<Missing> {
    let path = file_path.filter(|_| tool == Some("Read"))?;

    missing_path(path, &scope(), fs)
}
