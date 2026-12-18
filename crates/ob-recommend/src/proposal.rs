//! The proposals file, the cap per file, the numbered rows and the table: `src/comment-recommend.ts` and `readProposals`.

use std::collections::BTreeMap;
use std::path::Path;

use serde::Serialize;
use serde_json::Value;

use crate::failure::Failure;
use crate::family::{Family, family_of, is_docs_path};
use crate::text::js_trim;

/// Comments proposed for one file at most: a recommendation, not a documentation pass.
pub(crate) const MAX_PER_FILE: usize = 3;

/// One proposed comment. `line` is none when the file gave a number that is not a whole one.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Proposal {
    pub(crate) file: String,
    pub(crate) line: Option<i64>,
    pub(crate) text: String,
    pub(crate) why: String,
}

/// A proposal that survived the cap, with its 1-based number.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Row {
    pub(crate) proposal: Proposal,
    pub(crate) id: usize,
}

/// A row as the command prints it: the proposal's keys, then `id`.
#[derive(Debug, Serialize)]
pub(crate) struct RowOut<'row> {
    file: &'row str,
    line: i64,
    text: &'row str,
    why: &'row str,
    id: usize,
}

impl Row {
    pub(crate) fn out(&self) -> RowOut<'_> {
        RowOut {
            file: &self.proposal.file,
            line: self.proposal.line.unwrap_or_default(),
            text: &self.proposal.text,
            why: &self.proposal.why,
            id: self.id,
        }
    }
}

fn whole(value: &Value) -> Option<i64> {
    let number = value.as_number()?;

    if let Some(int) = number.as_i64() {
        return Some(int);
    }

    let float = number
        .as_f64()
        .filter(|float| float.is_finite() && float.fract().abs().to_bits() == 0)?;

    float.to_string().parse().ok()
}

fn proposal_of(item: &Value) -> Option<Proposal> {
    Some(Proposal {
        file: item.get("file")?.as_str()?.to_owned(),
        line: {
            let value = item.get("line")?;

            value.is_number().then_some(())?;
            whole(value)
        },
        text: item.get("text")?.as_str()?.to_owned(),
        why: item.get("why")?.as_str()?.to_owned(),
    })
}

/// The proposals in a JSON file: an array of `{file, line, text, why}`. The error is the message the command prints.
pub(crate) fn read_proposals(path: &Path) -> Result<Vec<Proposal>, Failure> {
    let shown = path.display();
    let raw = std::fs::read_to_string(path)
        .map_err(|err| format!("{shown}: cannot read the proposals ({err})"))?;
    let parsed: Value = serde_json::from_str(&raw)
        .map_err(|err| format!("{shown}: cannot read the proposals ({err})"))?;
    let Some(items) = parsed.as_array() else {
        return Err(format!("{shown}: expected a JSON array of {{file, line, text, why}}").into());
    };

    items
        .iter()
        .enumerate()
        .map(|(index, item)| {
            proposal_of(item).ok_or_else(|| {
                Failure::from(format!(
                    "{shown}: item {} needs a string file, a number line, a string text and a string why",
                    index.saturating_add(1)
                ))
            })
        })
        .collect()
}

fn escapes_repo(file: &str) -> bool {
    file.is_empty() || file.starts_with('/') || file.split('/').any(|part| part == "..")
}

/// Why a proposal cannot be applied, or none when it can.
pub(crate) fn problem_with(proposal: &Proposal) -> Option<String> {
    let file = proposal.file.as_str();
    let text = proposal.text.as_str();

    if escapes_repo(file) {
        let shown = if file.is_empty() { "(no file)" } else { file };

        return Some(format!("{shown}: the path must be relative to the repo"));
    }

    if is_docs_path(file) {
        return Some(format!(
            "{file}: a README or docs file takes no comment in this mode"
        ));
    }

    let family = family_of(file);

    if family.is_none() || is_mixed(file) {
        return Some(format!(
            "{file}: no comment syntax known for this file type"
        ));
    }

    let Some(line) = proposal.line.filter(|line| *line >= 1) else {
        return Some(format!("{file}: line must be a whole number of at least 1"));
    };

    text_problem(file, line, text, family)
}

fn text_problem(file: &str, line: i64, text: &str, family: Option<Family>) -> Option<String> {
    let at = format!("{file}:{line}");

    if js_trim(text).is_empty() || text.contains(['\r', '\n']) {
        Some(format!("{at}: the comment must be one non-empty line"))
    } else if text.contains("-->") && family == Some(Family::Html) {
        Some(format!("{at}: the comment cannot contain -->"))
    } else if text.contains("*/") && is_css(file) {
        Some(format!("{at}: the comment cannot contain */"))
    } else {
        None
    }
}

fn has_extension(file: &str, ext: &str) -> bool {
    let suffix = format!(".{ext}");

    file.len() >= suffix.len()
        && file
            .get(file.len().saturating_sub(suffix.len())..)
            .is_some_and(|tail| tail.eq_ignore_ascii_case(&suffix))
}

pub(crate) fn is_css(file: &str) -> bool {
    has_extension(file, "css")
}

fn is_mixed(file: &str) -> bool {
    has_extension(file, "vue") || has_extension(file, "svelte")
}

/// The numbered rows that survive the cap, and how many proposals it dropped.
#[derive(Debug, PartialEq)]
pub(crate) struct Capped {
    pub(crate) rows: Vec<Row>,
    pub(crate) dropped: usize,
}

/// The first `max` proposals of each file, in the order given, numbered from 1.
pub(crate) fn rows_of(proposals: Vec<Proposal>, max: usize) -> Capped {
    let total = proposals.len();
    let mut per_file: BTreeMap<String, usize> = BTreeMap::new();
    let kept: Vec<Proposal> = proposals
        .into_iter()
        .filter(|proposal| {
            let seen = per_file.entry(proposal.file.clone()).or_default();

            *seen = seen.saturating_add(1);
            *seen <= max
        })
        .collect();
    let dropped = total.saturating_sub(kept.len());
    let rows = kept
        .into_iter()
        .enumerate()
        .map(|(index, proposal)| Row {
            proposal,
            id: index.saturating_add(1),
        })
        .collect();

    Capped { rows, dropped }
}

fn cell(text: &str) -> String {
    text.replace('|', "\\|")
}

/// The table the user chooses from.
pub(crate) fn render_table(rows: &[Row]) -> String {
    let mut lines = vec![
        "| # | file:line | comment | why |".to_owned(),
        "| - | --------- | ------- | --- |".to_owned(),
    ];

    lines.extend(rows.iter().map(|row| {
        let at = format!(
            "{}:{}",
            row.proposal.file,
            row.proposal.line.unwrap_or_default()
        );

        format!(
            "| {} | {} | {} | {} |",
            row.id,
            cell(&at),
            cell(&row.proposal.text),
            cell(&row.proposal.why)
        )
    }));

    lines.join("\n")
}

/// The rows with these ids, in table order; an id that is not in the table is an error, so nothing else is applied.
pub(crate) fn pick(rows: &[Row], chosen: &[i64]) -> Result<Vec<Row>, Failure> {
    let unknown: Vec<String> = chosen
        .iter()
        .filter(|id| {
            !rows
                .iter()
                .any(|row| i64::try_from(row.id).ok() == Some(**id))
        })
        .map(ToString::to_string)
        .collect();

    if !unknown.is_empty() {
        return Err(format!(
            "no such comment: {} (the table has 1 to {})",
            unknown.join(", "),
            rows.len()
        )
        .into());
    }

    Ok(rows
        .iter()
        .filter(|row| {
            chosen
                .iter()
                .any(|id| i64::try_from(row.id).ok() == Some(*id))
        })
        .cloned()
        .collect())
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;

    use super::*;

    #[test]
    fn a_suffix_counts_on_a_dotfile_and_in_any_case() {
        let table = [
            (".css", true, false),
            ("a/b.CSS", true, false),
            ("a.css.map", false, false),
            ("css", false, false),
            (".vue", false, true),
            ("a/App.Svelte", false, true),
            ("a.ts", false, false),
        ];

        for (file, css, mixed) in table {
            assert_eq!((is_css(file), is_mixed(file)), (css, mixed), "{file}");
        }
    }
}
