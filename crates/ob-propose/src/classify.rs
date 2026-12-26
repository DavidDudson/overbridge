//! Which edits go through `overbridge propose`: rules, docs, markdown and comments.

use std::sync::LazyLock;

use ob_comments::{added_comments, is_agent_file, is_code_path, is_docs_path};
use regex::Regex;
use serde::Serialize;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    Rules,
    Docs,
    Markdown,
    Comments,
    Code,
    Other,
    Reply,
}

impl Kind {
    #[must_use]
    pub const fn word(self) -> &'static str {
        match self {
            Self::Rules => "rules",
            Self::Docs => "docs",
            Self::Markdown => "markdown",
            Self::Comments => "comments",
            Self::Code => "code",
            Self::Other => "other",
            Self::Reply => "reply",
        }
    }

    #[must_use]
    pub fn parse_word(word: &str) -> Option<Self> {
        [
            Self::Rules,
            Self::Docs,
            Self::Markdown,
            Self::Comments,
            Self::Code,
            Self::Other,
            Self::Reply,
        ]
        .into_iter()
        .find(|kind| kind.word() == word)
    }
}

/// A pattern that did not compile would match nothing; the golden tests fail on it.
struct Pattern(Option<Regex>);

impl Pattern {
    fn new(source: &str) -> Self {
        Self(Regex::new(source).ok())
    }

    fn is_match(&self, text: &str) -> bool {
        self.0.as_ref().is_some_and(|found| found.is_match(text))
    }

    fn captures<'text>(&self, text: &'text str) -> Option<regex::Captures<'text>> {
        self.0.as_ref().and_then(|found| found.captures(text))
    }
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("{0}")]
pub struct PatchError(String);

impl PatchError {
    fn new(message: impl Into<String>) -> Self {
        Self(message.into())
    }
}

static HUNK: LazyLock<Pattern> =
    LazyLock::new(|| Pattern::new(r"^@@ -(\d+)(?:,\d+)? \+(\d+)(?:,\d+)? @@"));
static HUNK_SIDES: LazyLock<Pattern> =
    LazyLock::new(|| Pattern::new(r"^@@ -(\d+(?:,\d+)?) \+(\d+(?:,\d+)?) @@(.*)$"));

/// `line` is the number in the new file for a context or added line, in the old file for a removed one.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct PatchLine {
    pub sign: String,
    pub text: String,
    pub line: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ParsedPatch {
    pub file: String,
    pub created: bool,
    pub lines: Vec<PatchLine>,
    /// First changed line in the new file: where an editor lands.
    #[serde(rename = "firstChange")]
    pub first_change: u64,
}

fn is_plain_header(raw: &str) -> bool {
    raw.starts_with("index ") || raw == "new file mode 100644" || raw == "deleted file mode 100644"
}

fn has_extension(path: &str, wanted: &[&str]) -> bool {
    path.rsplit_once('.')
        .is_some_and(|(_, found)| wanted.iter().any(|one| found.eq_ignore_ascii_case(one)))
}

fn strip(path: &str) -> String {
    let head = path.split('\t').next().unwrap_or_default();

    head.strip_prefix("a/")
        .or_else(|| head.strip_prefix("b/"))
        .unwrap_or(head)
        .to_owned()
}

fn cut(raw: &str) -> String {
    raw.chars().take(40).collect()
}

#[derive(Default)]
struct Scan {
    lines: Vec<PatchLine>,
    from: Option<String>,
    to: Option<String>,
    in_hunk: bool,
    old_no: u64,
    new_no: u64,
    files: u32,
}

fn starts_another_file(rows: &[&str], at: usize) -> bool {
    let raw = rows.get(at).copied().unwrap_or_default();
    let next = rows.get(at.saturating_add(1)).copied().unwrap_or_default();
    let after = rows.get(at.saturating_add(2)).copied().unwrap_or_default();

    raw.starts_with("diff --git ")
        || (raw.starts_with("--- ") && next.starts_with("+++ ") && HUNK.is_match(after))
}

fn scan_header(scan: &mut Scan, raw: &str) -> Result<(), PatchError> {
    if raw.starts_with("diff --git ") {
        scan.files = scan.files.saturating_add(1);
    } else if let Some(rest) = raw.strip_prefix("--- ") {
        scan.from = Some(strip(rest));
    } else if let Some(rest) = raw.strip_prefix("+++ ") {
        scan.to = Some(strip(rest));
    } else if !raw.is_empty() && !is_plain_header(raw) {
        return Err(PatchError::new(format!(
            "unsupported line before the first hunk: {}",
            cut(raw)
        )));
    }

    Ok(())
}

fn scan_body(scan: &mut Scan, raw: &str) -> Result<(), PatchError> {
    let rest = raw.get(1..).unwrap_or_default().to_owned();

    match raw.chars().next() {
        Some('+') => {
            scan.lines.push(PatchLine {
                sign: "+".to_owned(),
                text: rest,
                line: scan.new_no,
            });
            scan.new_no = scan.new_no.saturating_add(1);
        }
        Some('-') => {
            scan.lines.push(PatchLine {
                sign: "-".to_owned(),
                text: rest,
                line: scan.old_no,
            });
            scan.old_no = scan.old_no.saturating_add(1);
        }
        Some(' ') | None => {
            scan.lines.push(PatchLine {
                sign: " ".to_owned(),
                text: rest,
                line: scan.new_no,
            });
            scan.new_no = scan.new_no.saturating_add(1);
            scan.old_no = scan.old_no.saturating_add(1);
        }
        Some('\\') => {}
        Some(_) => {
            return Err(PatchError::new(format!(
                "unexpected line in the diff: {}",
                cut(raw)
            )));
        }
    }

    Ok(())
}

fn first_change_of(lines: &[PatchLine]) -> u64 {
    let changed = lines.iter().find(|row| row.sign != " ");
    let new_side = lines
        .iter()
        .find(|row| row.sign == "+")
        .or_else(|| lines.iter().find(|row| row.sign == " "));
    let at = match changed {
        Some(row) if row.sign == "+" => row.line,
        _ => new_side.map_or(1, |row| row.line),
    };

    at.max(1)
}

fn finish(scan: Scan) -> Result<ParsedPatch, PatchError> {
    if scan.files > 1 {
        return Err(PatchError::new("the diff covers more than one file"));
    }

    let created = scan.from.as_deref() == Some("/dev/null");
    let file = if created {
        scan.to.clone()
    } else if scan.to.as_deref() == Some("/dev/null") {
        scan.from.clone()
    } else {
        scan.to.clone().or_else(|| scan.from.clone())
    };
    let file = file
        .filter(|name| !name.is_empty() && name != "/dev/null")
        .ok_or_else(|| PatchError::new("the diff names no file. It needs --- and +++ headers"))?;

    if file.starts_with('/') || file.split('/').any(|part| part == "..") {
        return Err(PatchError::new(format!(
            "{file}: the path must be inside the repo"
        )));
    }

    if !scan.lines.iter().any(|row| row.sign != " ") {
        return Err(PatchError::new("the diff changes nothing"));
    }

    let first_change = first_change_of(&scan.lines);

    Ok(ParsedPatch {
        file,
        created,
        lines: scan.lines,
        first_change,
    })
}

/// # Errors
/// The diff covers more than one file, names none, changes nothing or holds a line a diff cannot.
pub fn parse_patch(diff: &str) -> Result<ParsedPatch, PatchError> {
    let trimmed = diff
        .strip_suffix('\n')
        .map_or(diff, |text| text.strip_suffix('\r').unwrap_or(text));
    let rows: Vec<&str> = trimmed.split('\n').collect();
    let mut scan = Scan::default();

    for (at, raw) in rows.iter().enumerate() {
        if let Some(hunk) = HUNK.captures(raw) {
            scan.in_hunk = true;
            scan.old_no = hunk
                .get(1)
                .and_then(|found| found.as_str().parse().ok())
                .unwrap_or_default();
            scan.new_no = hunk
                .get(2)
                .and_then(|found| found.as_str().parse().ok())
                .unwrap_or_default();
        } else if !scan.in_hunk {
            scan_header(&mut scan, raw)?;
        } else if starts_another_file(&rows, at) {
            return Err(PatchError::new("the diff covers more than one file"));
        } else {
            scan_body(&mut scan, raw)?;
        }
    }

    finish(scan)
}

/// Swaps + and - and the hunk headers' sides.
fn reversed(diff: &str) -> String {
    diff.split('\n')
        .map(|line| {
            if let Some(hunk) = HUNK_SIDES.captures(line) {
                let side = |number: usize| hunk.get(number).map_or("", |found| found.as_str());

                return format!("@@ -{} +{} @@{}", side(2), side(1), side(3));
            }

            match line.chars().next() {
                Some('+') => format!("-{}", line.get(1..).unwrap_or_default()),
                Some('-') => format!("+{}", line.get(1..).unwrap_or_default()),
                _ => line.to_owned(),
            }
        })
        .collect::<Vec<_>>()
        .join("\n")
}

/// Whether every non-blank line the diff adds or removes is a comment.
fn only_comments(file: &str, parsed: &ParsedPatch, diff: &str) -> bool {
    let kept = |sign: &str| -> Vec<u64> {
        parsed
            .lines
            .iter()
            .filter(|row| row.sign == sign && !row.text.trim().is_empty())
            .map(|row| row.line)
            .collect()
    };
    let (added, removed) = (kept("+"), kept("-"));

    if added.is_empty() && removed.is_empty() {
        return false;
    }

    let added_at: Vec<u64> = added_comments(file, diff)
        .comments
        .iter()
        .map(|comment| comment.line)
        .collect();
    let removed_at: Vec<u64> = added_comments(file, &reversed(diff))
        .comments
        .iter()
        .map(|comment| comment.line)
        .collect();

    added.iter().all(|number| added_at.contains(number))
        && removed.iter().all(|number| removed_at.contains(number))
}

#[must_use]
pub fn classify(file: &str, diff: &str) -> Kind {
    let code = is_code_path(file);

    if !code && is_agent_file(file) {
        return Kind::Rules;
    }

    if !code && (is_docs_path(file) || has_extension(file, &["rst", "adoc"])) {
        return Kind::Docs;
    }

    if has_extension(file, &["md", "mdx", "markdown"]) {
        return Kind::Markdown;
    }

    match parse_patch(diff) {
        Ok(parsed) if only_comments(file, &parsed, diff) => Kind::Comments,
        _ => Kind::Code,
    }
}

#[must_use]
pub fn code_refusal(file: &str) -> String {
    format!(
        "{file}: this change touches code, so it is not a proposal. Propose only rules (CLAUDE.md, AGENTS.md, skills), docs, markdown and comment-only changes. Make code edits directly. Keep their comments out of the same diff."
    )
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;

    use super::*;

    #[test]
    fn prose_and_markdown_go_by_extension_in_any_case() {
        let cases = [
            ("notes.rst", Kind::Docs),
            ("notes.ADOC", Kind::Docs),
            (".rst", Kind::Docs),
            ("x/notes.Md", Kind::Markdown),
            ("x/notes.mdx", Kind::Markdown),
            ("x/notes.MARKDOWN", Kind::Markdown),
            ("x/notes.rst.bak", Kind::Code),
            ("x/rst", Kind::Code),
        ];

        for (file, want) in cases {
            assert_eq!(classify(file, ""), want, "{file}");
        }
    }

    #[test]
    fn only_index_and_plain_mode_lines_may_precede_the_first_hunk() {
        let cases = [
            ("index 1..2 100644", true),
            ("new file mode 100644", true),
            ("deleted file mode 100644", true),
            ("new file mode 100755", false),
            ("new file mode 100644 ", false),
            ("old mode 100644", false),
            ("index", false),
            ("rename from a", false),
        ];

        for (header, accepted) in cases {
            let diff = format!("{header}\n--- a/f\n+++ b/f\n@@ -1 +1 @@\n-a\n+b\n");

            assert_eq!(parse_patch(&diff).is_ok(), accepted, "{header}");
        }
    }
}
