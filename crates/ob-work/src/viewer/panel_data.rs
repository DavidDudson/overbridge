//! What the targeted diff panel shows, read from the recorded edit or the turn ring (`src/diff-panel-data.ts`). An edit shows only its own
//! hunk (from the hook's record); a turn shows its start tree against its end tree (the worktree while it still runs), whatever later
//! turns did. The files come back as the viewer's own `LoadedFile`s, so the panel draws with the same rows as the diff.

use std::path::Path;

use ob_diff::{FocusOptions, analyze, parse_diff};
use ob_turn::ring;
use serde_json::Value;

use crate::diff_panel::Target;
use crate::diff_show::Settings;

use super::data::{Deps, Loaded, LoadedFile, Target as Side, load_targets, same_ms, viewer_file};

/// Context lines kept round an edit's change: all the tool gave.
const EDIT_CONTEXT: u32 = 99;

#[derive(Debug, Clone, Default)]
pub(super) struct PanelDoc {
    /// The header's words: what the panel shows.
    pub(super) title: String,
    pub(super) loaded: Loaded,
}

fn lost(title: String, why: &str) -> PanelDoc {
    PanelDoc {
        title,
        loaded: Loaded {
            files: Vec::new(),
            failed: vec![why.to_owned()],
        },
    }
}

/// One recorded turn as diff targets: each repo's start tree against its end tree (the worktree while the turn has no end yet).
/// A repo whose tree cannot be read comes back as a failure, so it never reads as no changes.
fn turn_targets(deps: &Deps<'_>, turn: &ring::Turn) -> (Vec<Side>, Vec<String>) {
    let find = |trees: &[(String, String)], repo: &str| {
        trees
            .iter()
            .find(|(name, _)| name == repo)
            .map(|(_, tree)| tree.clone())
    };
    let (mut targets, mut failed) = (Vec::new(), Vec::new());

    for (repo, base) in &turn.start {
        let dir = deps.repo_dir(repo);
        let against = turn
            .end
            .as_ref()
            .map_or_else(|| deps.git.tree(&dir), |end| find(end, repo));

        match against {
            Some(against) => targets.push(Side {
                repo: repo.clone(),
                dir,
                base: base.clone(),
                against: Some(against),
            }),
            None => failed.push(format!("{repo}: the end of the turn could not be read")),
        }
    }

    (targets, failed)
}

/// The files of the turn that began at `at`.
fn load_turn(deps: &Deps<'_>, at: i64) -> PanelDoc {
    let title = format!("turn {}", (deps.clock)(at));
    let rings = ring::read(&deps.meta(), deps.ws);
    // the turn that began exactly then: a nearby later start is another turn
    let Some(turn) = rings.iter().find(|turn| same_ms(turn.at, at)) else {
        return lost(
            title,
            "that turn is no longer recorded (the last 20 are kept)",
        );
    };
    let (targets, unread) = turn_targets(deps, turn);
    let mut loaded = load_targets(deps, &targets, true);

    loaded.failed.extend(unread);

    PanelDoc { title, loaded }
}

/// The recorded patch of one edit as a viewer file.
fn edit_file(path: &str, text: &str) -> Option<LoadedFile> {
    let parsed = parse_diff(text).ok()?;
    let file = analyze(&parsed, &FocusOptions::default())
        .ok()?
        .into_iter()
        .next()?;

    let dir = Path::new(path).parent().map_or_default(Path::to_path_buf);

    Some(LoadedFile {
        entry: viewer_file(&file, &file.path, &[]),
        file,
        dir: dir.clone(),
        settings: Settings {
            generated: Vec::new(),
            context: EDIT_CONTEXT,
            relaxed: EDIT_CONTEXT,
        },
        marks: Vec::new(),
        ignore_comments: false,
        target: Side {
            repo: String::new(),
            dir,
            base: "HEAD".to_owned(),
            against: None,
        },
    })
}

/// The edit recorded under `id`, newest wins; None when it was never recorded or has been cut.
fn read_edit(meta: &Path, ws: &str, id: &str) -> Option<(String, String)> {
    let raw =
        std::fs::read_to_string(meta.join("diff-panel").join(format!("{ws}.edits.jsonl"))).ok()?;

    for line in raw.lines().rev().filter(|line| !line.is_empty()) {
        let Ok(Value::Object(record)) = serde_json::from_str::<Value>(line) else {
            continue;
        };

        if record.get("id").and_then(Value::as_str) == Some(id) {
            let text = |key: &str| {
                record
                    .get(key)
                    .and_then(Value::as_str)
                    .filter(|text| !text.is_empty())
                    .map(str::to_owned)
            };

            return Some((text("path")?, text("patch")?));
        }
    }

    None
}

/// One edit's hunk; when the hook never recorded it (a shell command wrote the file) that file's change in the turn the click came from.
fn load_edit(deps: &Deps<'_>, id: &str, path: &str, turn_at: Option<i64>) -> PanelDoc {
    let shown = Path::new(path)
        .strip_prefix(deps.env.root.join(deps.ws))
        .map_or_else(
            |_| path.to_owned(),
            |rel| rel.to_string_lossy().into_owned(),
        );
    let title = format!("edit \u{b7} {shown}");

    if let Some(file) = read_edit(&deps.meta(), deps.ws, id)
        .and_then(|(recorded, patch)| edit_file(&recorded, &patch))
    {
        return PanelDoc {
            title,
            loaded: Loaded {
                files: vec![file],
                failed: Vec::new(),
            },
        };
    }
    let Some(at) = turn_at else {
        return lost(title, "no record of that edit");
    };
    let turn = load_turn(deps, at);
    let files = turn
        .loaded
        .files
        .into_iter()
        .filter(|loaded| loaded.absolute() == path)
        .collect();

    PanelDoc {
        title,
        loaded: Loaded {
            files,
            failed: turn.loaded.failed,
        },
    }
}

pub(super) fn load_panel(deps: &Deps<'_>, target: &Target) -> PanelDoc {
    match target {
        Target::Turn { at } => load_turn(deps, *at),
        Target::Edit { id, path, turn_at } => load_edit(deps, id, path, *turn_at),
    }
}
