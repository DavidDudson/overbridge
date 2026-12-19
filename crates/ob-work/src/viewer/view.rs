//! What the diff pane shows and how it is kept between renders (`src/diff-view.ts`): the scope (branch or the last turn), the mode
//! (focused or full), whether the context is relaxed, and the pinned turn. The file is `<meta>/diff-view/<ws>.json`.

use std::path::Path;

use serde_json::Value;

use super::term::{BOLD, DIM, GREEN, RED, RESET};

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(super) struct DiffView {
    pub(super) turn: bool,
    pub(super) full: bool,
    pub(super) relaxed: bool,
    /// The turn scope shows the turn that began at this time; unset follows the newest turn.
    pub(super) at: Option<i64>,
}

/// One of the switches a key flips.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Switch {
    Scope,
    Mode,
    Context,
}

impl DiffView {
    /// The view a file holds; a field it does not hold validly keeps its default.
    pub(super) fn parse(raw: &str) -> Self {
        let Ok(Value::Object(view)) = serde_json::from_str::<Value>(raw) else {
            return Self::default();
        };
        let text = |key: &str| view.get(key).and_then(Value::as_str);

        Self {
            turn: text("scope") == Some("turn"),
            full: text("mode") == Some("full"),
            relaxed: view.get("relaxed") == Some(&Value::Bool(true)),
            at: view.get("at").and_then(Value::as_i64),
        }
    }

    /// `JSON.stringify` of the view: `scope`, `mode`, `relaxed`, then `at` when pinned.
    pub(super) fn render(&self) -> String {
        format!(
            r#"{{"scope":"{}","mode":"{}","relaxed":{}{}}}"#,
            if self.turn { "turn" } else { "branch" },
            if self.full { "full" } else { "focused" },
            self.relaxed,
            self.at.map_or_default(|at| format!(r#","at":{at}"#))
        )
    }

    pub(super) const fn toggled(self, switch: Switch) -> Self {
        match switch {
            Switch::Scope => Self {
                turn: !self.turn,
                ..self
            },
            Switch::Mode => Self {
                full: !self.full,
                ..self
            },
            Switch::Context => Self {
                relaxed: !self.relaxed,
                ..self
            },
        }
    }

    /// Whether two views show the same thing.
    pub(super) fn same(&self, other: &Self) -> bool {
        self.turn == other.turn
            && self.full == other.full
            && self.relaxed == other.relaxed
            && (!self.turn || self.at == other.at)
    }
}

fn path(meta: &Path, ws: &str) -> std::path::PathBuf {
    meta.join("diff-view").join(format!("{ws}.json"))
}

/// The view the file holds; None when there is no file.
pub(super) fn read(meta: &Path, ws: &str) -> Option<DiffView> {
    std::fs::read_to_string(path(meta, ws))
        .ok()
        .map(|raw| DiffView::parse(&raw))
}

/// Whether the file's `at` pin is one this view keeps (a whole number): TypeScript also reads a fractional one, which Rust would drop on the next write.
pub(super) fn representable(meta: &Path, ws: &str) -> bool {
    let at = std::fs::read_to_string(path(meta, ws))
        .ok()
        .and_then(|raw| serde_json::from_str::<Value>(&raw).ok())
        .and_then(|view| view.get("at").cloned());

    at.is_none_or(|at| !at.is_number() || at.as_i64().is_some())
}

/// Writes the view (atomically); false when it cannot be written.
pub(super) fn write(meta: &Path, ws: &str, view: &DiffView) -> bool {
    std::fs::create_dir_all(meta.join("diff-view")).is_ok()
        && ob_fs::write_atomic(&path(meta, ws), view.render().as_bytes()).is_ok()
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(super) struct Numstat {
    pub(super) files: usize,
    pub(super) added: usize,
    pub(super) deleted: usize,
}

impl Numstat {
    pub(super) const fn plus(self, other: Self) -> Self {
        Self {
            files: self.files.saturating_add(other.files),
            added: self.added.saturating_add(other.added),
            deleted: self.deleted.saturating_add(other.deleted),
        }
    }
}

/// `3 files +68 −14`, additions green and deletions red.
fn stats_text(stat: Numstat) -> String {
    format!(
        "{} file{} {GREEN}+{}{RESET} {RED}\u{2212}{}{RESET}",
        stat.files,
        if stat.files == 1 { "" } else { "s" },
        stat.added,
        stat.deleted
    )
}

/// The header line every diff starts with: what is shown, how many files changed, and the lines added and deleted.
pub(super) fn header_line(
    view: &DiffView,
    stat: Numstat,
    repo: Option<&str>,
    clock: &dyn Fn(i64) -> String,
) -> String {
    let scope = match (view.turn, view.at) {
        (false, _) => "branch".to_owned(),
        (true, None) => "last turn".to_owned(),
        (true, Some(at)) => format!("turn {}", clock(at)),
    };
    let mode = if view.full { "full" } else { "focused" };
    let relaxed = if !view.full && view.relaxed {
        " \u{b7} relaxed"
    } else {
        ""
    };
    let name = repo.map_or_else(String::new, |name| format!("{name} \u{b7} "));

    format!(
        "{BOLD}{name}{scope} \u{b7} {mode}{relaxed}{RESET} \u{b7} {}{DIM}  (t: turn/branch, v: focused/full, c: relaxed){RESET}",
        stats_text(stat)
    )
}
