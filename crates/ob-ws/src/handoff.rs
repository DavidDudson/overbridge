//! The handoff a paused workspace leaves for `/read-handoff`: its text, its file name and where it is written.
//! The format is the one in `plugin/skills/read-handoff/HANDOFF-FORMAT.md`.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};

/// The first message of an agent that starts from a handoff (`thaw`, `relaunch`).
pub const THAW_PROMPT: &str = "/read-handoff";

/// Read the handoff, then carry out `prompt` in place of the handoff's Next line when one is given.
#[must_use]
pub fn thaw_first_message(prompt: Option<&str>) -> String {
    prompt.filter(|text| !text.is_empty()).map_or_else(
        || THAW_PROMPT.to_owned(),
        |text| format!("{THAW_PROMPT} --then {text}"),
    )
}

/// Why a handoff was written; it names the file.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Reason {
    Context,
    Manual,
    Icebox,
    Relaunch,
}

impl Reason {
    /// The word the file and its `Reason:` line use.
    #[must_use]
    pub const fn word(self) -> &'static str {
        match self {
            Self::Context => "context",
            Self::Manual => "manual",
            Self::Icebox => "icebox",
            Self::Relaunch => "relaunch",
        }
    }
}

/// One repo of the State table; an empty `branch` or `head` prints as `-`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Row {
    pub repo: String,
    pub branch: String,
    pub head: String,
    pub pr: Option<u64>,
}

/// What a handoff says.
#[derive(Clone, Copy, Debug)]
pub struct Handoff<'handoff> {
    pub ws: &'handoff str,
    pub reason: Reason,
    pub next: &'handoff str,
    pub rows: &'handoff [Row],
}

const fn dash(text: &str) -> &str {
    if text.is_empty() { "-" } else { text }
}

/// The handoff as `read-handoff` reads it.
#[must_use]
pub fn render(handoff: &Handoff<'_>) -> String {
    let mut lines = vec![
        format!("# Handoff: {} paused", handoff.ws),
        String::new(),
        format!("Next: {}", handoff.next),
        format!("Reason: {}", handoff.reason.word()),
        format!("Workspace: {}", handoff.ws),
        String::new(),
        "## State".to_owned(),
        String::new(),
        "| Repo | Branch | HEAD | Uncommitted |".to_owned(),
        "| --- | --- | --- | --- |".to_owned(),
    ];

    lines.extend(handoff.rows.iter().map(|row| {
        format!(
            "| {} | {} | {} | none |",
            row.repo,
            dash(&row.branch),
            dash(&row.head)
        )
    }));
    // a PR number of 0 is no PR
    let prs: Vec<String> = handoff
        .rows
        .iter()
        .filter_map(|row| {
            row.pr
                .filter(|number| *number != 0)
                .map(|number| format!("- {}: PR #{number} on `{}`", row.repo, row.branch))
        })
        .collect();

    if !prs.is_empty() {
        lines.extend([String::new(), "## In progress".to_owned(), String::new()]);
        lines.extend(prs);
    }
    lines.push(String::new());

    lines.join("\n")
}

/// `YYYYMMDD-HHMM` in UTC, so file names sort in time order.
#[must_use]
pub fn stamp(now_ms: u64) -> String {
    let iso = ob_gh::iso_text(now_ms);

    iso.get(..16)
        .unwrap_or_default()
        .replace(['-', ':'], "")
        .replace('T', "-")
}

/// Write the handoff under `<root>/<ws>/.overbridge/handoffs` and return its path.
///
/// # Errors
/// The folder or file cannot be written.
pub fn write(root: &Path, handoff: &Handoff<'_>, now_ms: u64) -> io::Result<PathBuf> {
    let dir = root.join(handoff.ws).join(".overbridge").join("handoffs");
    fs::create_dir_all(&dir)?;
    let file = dir.join(format!("{}-{}.md", stamp(now_ms), handoff.reason.word()));
    fs::write(&file, render(handoff))?;

    Ok(file)
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;

    use super::{Handoff, Reason, Row, render, stamp, thaw_first_message, write};

    fn row(repo: &str, branch: &str, head: &str, pr: Option<u64>) -> Row {
        Row {
            repo: repo.to_owned(),
            branch: branch.to_owned(),
            head: head.to_owned(),
            pr,
        }
    }

    // expected text recorded from `renderHandoff` in `src/handoff.ts`
    #[test]
    fn the_state_table_and_the_prs_in_progress_are_listed() {
        let rows = [
            row("app", "feat/1-x", "abc1234", Some(7)),
            row("lib", "", "", None),
            row("z", "b", "h", Some(0)),
        ];
        let text = render(&Handoff {
            ws: "w1",
            reason: Reason::Icebox,
            next: "carry on",
            rows: &rows,
        });

        assert_eq!(
            text,
            "# Handoff: w1 paused\n\nNext: carry on\nReason: icebox\nWorkspace: w1\n\n## State\n\n| Repo | Branch | HEAD | Uncommitted |\n| --- | --- | --- | --- |\n| app | feat/1-x | abc1234 | none |\n| lib | - | - | none |\n| z | b | h | none |\n\n## In progress\n\n- app: PR #7 on `feat/1-x`\n"
        );
    }

    #[test]
    fn no_rows_end_after_the_table_header() {
        let text = render(&Handoff {
            ws: "w2",
            reason: Reason::Manual,
            next: "n",
            rows: &[],
        });

        assert_eq!(
            text,
            "# Handoff: w2 paused\n\nNext: n\nReason: manual\nWorkspace: w2\n\n## State\n\n| Repo | Branch | HEAD | Uncommitted |\n| --- | --- | --- | --- |\n"
        );
    }

    #[test]
    fn the_stamp_and_the_first_message() {
        assert_eq!(stamp(1_797_330_615_000), "20261215-1030");
        assert_eq!(thaw_first_message(None), "/read-handoff");
        assert_eq!(thaw_first_message(Some("")), "/read-handoff");
        assert_eq!(
            thaw_first_message(Some("do x")),
            "/read-handoff --then do x"
        );
    }

    #[test]
    fn the_file_lands_under_the_workspaces_handoffs() {
        let root = tempfile::tempdir().unwrap();
        let handoff = Handoff {
            ws: "w1",
            reason: Reason::Relaunch,
            next: "n",
            rows: &[],
        };
        let file = write(root.path(), &handoff, 1_797_330_615_000).unwrap();

        assert_eq!(
            file,
            root.path()
                .join("w1/.overbridge/handoffs/20261215-1030-relaunch.md")
        );
        assert_eq!(std::fs::read_to_string(file).unwrap(), render(&handoff));
    }
}
