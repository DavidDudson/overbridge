//! What the diff viewer shows, read from git: each claimed repo's changed files as the focused analysis sees them, and the lines
//! to draw for them (`src/diff-viewer-data.ts` and the readers of `src/panes.ts` it uses). The layout of rows is in `rows` and `step`.

use std::path::{Path, PathBuf};

use ob_cli::Env;
use ob_diff::{
    AnalyzedFile, FocusOptions, MAX_WHOLE_FILE_LINES, changes, count_changed_lines, parse_diff,
    render_stats, show_file, side_rows, stats_of,
};
use ob_turn::diffcache::MIN_CONTEXT;
use ob_turn::ring;
use ob_turn::snapshot::read_start;
use serde_json::Value;

use crate::diff_git::DiffGit;
use crate::diff_show::{Settings, branch_base, facts_of, read_raw, repos_of, settings_in};

use super::marks::{self, Mark};
use super::rows::{inline_rows, pair_rows};
use super::step::{Layout, ViewerFile};
use super::term::{BOLD, DIM, RESET, sgr_only};
use super::view::DiffView;

/// Everything a read of git needs.
pub(super) struct Deps<'a> {
    pub(super) env: &'a Env,
    pub(super) git: &'a dyn DiffGit,
    pub(super) ws: &'a str,
    pub(super) layers: Option<&'a ob_config::RootLayers>,
    /// The time of day of a time in milliseconds (`HH:MM`, local).
    pub(super) clock: &'a dyn Fn(i64) -> String,
}

impl Deps<'_> {
    pub(super) fn meta(&self) -> PathBuf {
        self.env.meta()
    }

    pub(super) fn repo_dir(&self, repo: &str) -> PathBuf {
        self.env.root.join(self.ws).join(repo)
    }

    fn settings(&self, dir: &Path, repo: &str) -> Settings {
        settings_in(self.layers, dir, repo).unwrap_or_else(Settings::defaults)
    }
}

/// One repo's two sides of a diff: `base` against `target`, or against the worktree when there is no target.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Target {
    pub(super) repo: String,
    pub(super) dir: PathBuf,
    pub(super) base: String,
    /// The tree it is compared with; the worktree when none.
    pub(super) against: Option<String>,
}

#[derive(Debug, Clone)]
pub(super) struct LoadedFile {
    pub(super) file: AnalyzedFile,
    /// The repo's worktree; the file's path is under it.
    pub(super) dir: PathBuf,
    pub(super) settings: Settings,
    pub(super) entry: ViewerFile,
    /// The review feedback held for this workspace's PR.
    pub(super) marks: Vec<Mark>,
    /// The full mode leaves comment-only changes out (zero-comments mode, no comment up for review).
    pub(super) ignore_comments: bool,
    /// What this file's diff compares, so the full mode shows the same comparison.
    pub(super) target: Target,
}

impl LoadedFile {
    pub(super) fn absolute(&self) -> String {
        self.dir
            .join(&self.file.path)
            .to_string_lossy()
            .into_owned()
    }
}

#[derive(Debug, Clone, Default)]
pub(super) struct Loaded {
    pub(super) files: Vec<LoadedFile>,
    /// Repos whose diff git could not produce, each with its reason, so a failure never reads as no changes.
    pub(super) failed: Vec<String>,
}

pub(super) fn same_ms(at: f64, ms: i64) -> bool {
    at.to_string() == ms.to_string()
}

/// What each claimed repo's diff compares: the merge base and the worktree, or in the turn scope the tree recorded when the last
/// prompt began and the tree now (the pinned turn's trees when the view names one). A repo with no recorded turn start is left out.
pub(super) fn diff_targets(deps: &Deps<'_>, view: &DiffView) -> Vec<Target> {
    let meta = deps.meta();
    let pinned = view.at.filter(|_| view.turn).and_then(|at| {
        ring::read(&meta, deps.ws)
            .into_iter()
            .find(|turn| same_ms(turn.at, at))
    });
    let snapshot = (view.turn && view.at.is_none())
        .then(|| read_start(&meta, deps.ws))
        .flatten();
    let trees = |trees: &[(String, String)], repo: &str| {
        trees
            .iter()
            .find(|(name, _)| name == repo)
            .map(|(_, tree)| tree.clone())
    };

    repos_of(deps.env, deps.ws)
        .unwrap_or_default()
        .into_iter()
        .filter_map(|repo| {
            let dir = deps.repo_dir(&repo);

            if !view.turn {
                let base = branch_base(deps.env, deps.git, &dir, &repo);

                return Some(Target {
                    repo,
                    dir,
                    base,
                    against: None,
                });
            }
            let base = match (&pinned, &snapshot) {
                (Some(turn), _) => trees(&turn.start, &repo),
                (None, Some((_, start))) => trees(start, &repo),
                (None, None) => None,
            }?;
            let target = match &pinned {
                Some(turn) if turn.end.is_some() => {
                    turn.end.as_deref().and_then(|end| trees(end, &repo))
                }
                _ => deps.git.tree(&dir),
            }?;

            Some(Target {
                repo,
                dir,
                base,
                against: Some(target),
            })
        })
        .collect()
}

/// What an empty diff says, by view: a turn view with no recorded turn is told apart from a turn that changed nothing.
pub(super) fn empty_message(deps: &Deps<'_>, view: &DiffView) -> String {
    let meta = deps.meta();

    if !view.turn {
        return "no changes".to_owned();
    }

    if let Some(at) = view.at {
        return if ring::read(&meta, deps.ws)
            .iter()
            .any(|turn| same_ms(turn.at, at))
        {
            "no changes in this turn"
        } else {
            "this turn is no longer kept"
        }
        .to_owned();
    }

    if read_start(&meta, deps.ws).is_some() {
        "no changes in the last turn".to_owned()
    } else {
        "no turn recorded yet: send a prompt first".to_owned()
    }
}

/// Whether a comment proposal is waiting for the user: the review shows comments, so the diff must too.
fn proposing_comments(meta: &Path, ws: &str) -> bool {
    let Some(Value::Object(batch)) =
        std::fs::read_to_string(meta.join("propose").join(format!("{ws}.json")))
            .ok()
            .and_then(|raw| serde_json::from_str::<Value>(&raw).ok())
    else {
        return false;
    };

    batch.get("v") == Some(&Value::from(1))
        && batch
            .get("proposals")
            .and_then(Value::as_array)
            .is_some_and(|list| {
                list.iter().any(|proposal| {
                    proposal.get("kind").and_then(Value::as_str) == Some("comments")
                        && matches!(
                            proposal.get("status").and_then(Value::as_str),
                            Some("pending" | "changed")
                        )
                })
            })
}

/// Whether the full diffs leave comment-only changes out: zero-comments mode, unless a comment is up for review.
pub(super) fn ignores_comments(meta: &Path, ws: &str) -> bool {
    meta.join("agent")
        .join(format!("{ws}.zero-comments"))
        .exists()
        && !proposing_comments(meta, ws)
}

/// The file of a diff as the viewer lists it.
pub(super) fn viewer_file(file: &AnalyzedFile, label: &str, marks: &[Mark]) -> ViewerFile {
    let (added, removed) = count_changed_lines(changes(file));

    ViewerFile {
        label: sgr_only(&marks::label(label, marks, &file.path)),
        status: file.status,
        added,
        removed,
        noise: file
            .noise
            .map(|kind| kind.as_str().to_owned())
            .or_else(|| (!show_file(file)).then(|| "noise".to_owned())),
    }
}

/// Every changed file of `targets`; `turn` words a failed read as a turn start that may have been pruned.
pub(super) fn load_targets(deps: &Deps<'_>, targets: &[Target], turn: bool) -> Loaded {
    let mut loaded = Loaded::default();
    let meta = deps.meta();
    let marks = marks::held(&meta, deps.ws);
    let ignore_comments = ignores_comments(&meta, deps.ws);

    for target in targets {
        let settings = deps.settings(&target.dir, &target.repo);
        let context = MIN_CONTEXT.max(settings.context).max(settings.relaxed);
        let base = target.base.as_str();
        let at = target.against.as_deref();
        let Some(raw) = read_raw(deps.git, &meta, &target.dir, (base, at), context) else {
            loaded.failed.push(format!(
                "{}: git diff failed{}",
                target.repo,
                if turn {
                    " (the turn start may have been pruned)"
                } else {
                    ""
                }
            ));
            continue;
        };
        let options = FocusOptions {
            facts: facts_of(deps.git, &target.dir, base, at),
            generated: settings.generated.clone(),
            ..FocusOptions::default()
        };
        let Some(files) = parse_diff(&raw)
            .ok()
            .and_then(|parsed| ob_diff::analyze(&parsed, &options).ok())
        else {
            loaded
                .failed
                .push(format!("{}: the diff could not be read", target.repo));
            continue;
        };

        for file in files {
            let label = if targets.len() > 1 {
                format!("{}/{}", target.repo, file.path)
            } else {
                file.path.clone()
            };

            loaded.files.push(LoadedFile {
                entry: viewer_file(&file, &label, &marks),
                file,
                dir: target.dir.clone(),
                settings: settings.clone(),
                marks: marks.clone(),
                ignore_comments,
                target: target.clone(),
            });
        }
    }

    loaded
}

/// Every changed file of every claimed repo for the view's scope.
pub(super) fn load_files(deps: &Deps<'_>, view: &DiffView) -> Loaded {
    load_targets(deps, &diff_targets(deps, view), view.turn)
}

/// Focused mode drops files whose changes are all hidden: no name anywhere, only the hidden counts in `focused_summary`.
pub(super) fn visible_files(files: Vec<LoadedFile>, view: &DiffView) -> Vec<LoadedFile> {
    if view.full {
        return files;
    }

    files
        .into_iter()
        .filter(|loaded| show_file(&loaded.file))
        .collect()
}

/// The focused counts for the summary view: files and lines before and after, and what hid the rest.
pub(super) fn focused_summary(files: &[LoadedFile]) -> Vec<String> {
    if files.is_empty() {
        return Vec::new();
    }
    let all: Vec<AnalyzedFile> = files.iter().map(|loaded| loaded.file.clone()).collect();

    render_stats(&stats_of(&all))
        .split('\n')
        .map(str::to_owned)
        .collect()
}

/// The whole diff as lines, and the first line of each file.
#[derive(Debug, Clone, Default)]
pub(super) struct Doc {
    pub(super) lines: Vec<String>,
    pub(super) starts: Vec<usize>,
}

/// difftastic's side-by-side layout needs at least this many columns; narrower views get its inline display.
const DIFFT_SIDE_BY_SIDE_MIN_COLUMNS: usize = 100;

/// The most a full-mode render may take.
const RENDER_LIMIT: std::time::Duration = std::time::Duration::from_secs(60);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Tool {
    Difft,
    Delta,
    Git,
}

/// What a full-mode render is told: the width and layout, the files, and the options difftastic gets.
struct Render<'a> {
    columns: usize,
    side_by_side: bool,
    paths: &'a [String],
    context: u32,
    ignore_comments: bool,
}

fn diff_args(head: &[&str], base: &str, target: Option<&str>, paths: &[String]) -> Vec<String> {
    let mut args: Vec<String> = head.iter().map(|arg| (*arg).to_owned()).collect();

    args.push(base.to_owned());
    args.extend(target.map(str::to_owned));

    if !paths.is_empty() {
        args.push("--".to_owned());
        args.extend(paths.iter().cloned());
    }

    args
}

/// One repo's diff of `base` against `target` (the worktree when none) in the full mode; empty when nothing changed.
fn render_repo(deps: &Deps<'_>, at: &Target, tool: Tool, render: &Render<'_>) -> String {
    let (base, target) = (at.base.as_str(), at.against.as_deref());

    if tool == Tool::Difft {
        let args = diff_args(
            &["-c", "diff.external=difft", "diff", "--ext-diff"],
            base,
            target,
            render.paths,
        );
        let width = render.columns.to_string();
        let context = render.context.to_string();
        let display = if render.side_by_side && render.columns >= DIFFT_SIDE_BY_SIDE_MIN_COLUMNS {
            "side-by-side-show-both"
        } else {
            "inline"
        };
        let mut env = vec![
            ("DFT_COLOR", "always"),
            ("DFT_WIDTH", width.as_str()),
            ("DFT_DISPLAY", display),
            ("DFT_CONTEXT", context.as_str()),
        ];

        if render.ignore_comments {
            env.push(("DFT_IGNORE_COMMENTS", "true"));
        }

        if let Some(text) = deps.git.raw(&at.dir, &args, &env, RENDER_LIMIT) {
            return text;
        }

        // difft missing or crashed: an empty result would read as no changes, so show the plain diff instead
        return render_repo(
            deps,
            at,
            if deps.git.has_delta() {
                Tool::Delta
            } else {
                Tool::Git
            },
            render,
        );
    }
    let args = diff_args(
        &["diff", "-w", "--color=always"],
        base,
        target,
        render.paths,
    );
    let raw = deps
        .git
        .raw(&at.dir, &args, &[], RENDER_LIMIT)
        .unwrap_or_default();

    if raw.is_empty() || tool == Tool::Git {
        return raw;
    }

    // delta rejecting a flag (its options differ between versions) must not read as no changes
    deps.git
        .pipe_delta(&at.dir, &raw, render.columns, render.side_by_side)
        .unwrap_or(raw)
}

/// Below this many columns the two cells and the divider of a split row cannot all show, so the inline rows are used.
const MIN_SPLIT_WIDTH: usize = 5;

/// The whole diff as lines `width` columns wide. Focused: the mini diff's rows, `diff.context` lines (or the relaxed count) around each
/// change. Full: difftastic for each file (delta or git when it is missing). The split layout shows both sides side by side, the
/// inline one in a single column.
pub(super) fn build_doc(
    deps: &Deps<'_>,
    files: &[LoadedFile],
    view: &DiffView,
    width: usize,
    layout: Layout,
) -> Doc {
    let split = layout == Layout::Split;
    let tool = if deps.git.difft() {
        Tool::Difft
    } else if deps.git.has_delta() {
        Tool::Delta
    } else {
        Tool::Git
    };
    let mut doc = Doc::default();

    for loaded in files {
        let (file, entry) = (&loaded.file, &loaded.entry);

        doc.starts.push(doc.lines.len());
        doc.lines.push(format!(
            "{BOLD}\u{2500}\u{2500} {}{RESET}{DIM} ({}) +{} \u{2212}{}{RESET}",
            entry.label,
            file.status.as_str(),
            entry.added,
            entry.removed
        ));
        doc.lines
            .extend(marks::rows(&loaded.marks, &file.path, width));

        if view.full {
            let mut paths = vec![file.old_path.clone()];

            if file.path != file.old_path {
                paths.push(file.path.clone());
            }
            let at = &loaded.target;
            let render = Render {
                columns: width,
                side_by_side: split,
                paths: &paths,
                context: if view.relaxed {
                    loaded.settings.relaxed
                } else {
                    loaded.settings.context
                },
                ignore_comments: loaded.ignore_comments,
            };
            let text = render_repo(deps, at, tool, &render);
            let body = sgr_only(&text);

            if text.trim().is_empty() {
                doc.lines.push(format!("{DIM}(no content change){RESET}"));
            } else {
                doc.lines
                    .extend(body.trim_end_matches('\n').split('\n').map(str::to_owned));
            }
        } else {
            let context = usize::try_from(if view.relaxed {
                loaded.settings.relaxed
            } else {
                loaded.settings.context
            })
            .unwrap_or(1);
            let rows = side_rows(file, MAX_WHOLE_FILE_LINES, context).unwrap_or_default();

            doc.lines.extend(if split && width >= MIN_SPLIT_WIDTH {
                pair_rows(&rows, width)
            } else {
                inline_rows(&rows, width)
            });
        }
        doc.lines.push(String::new());
    }

    doc
}
