//! Inserting the chosen comments into a file's text: `insertComments` of `src/comment-recommend.ts`.

use std::collections::BTreeMap;

use crate::failure::Failure;
use crate::family::{Family, family_of};
use crate::proposal::{Row, is_css};
use crate::text::js_trim;

fn marker(file: &str, family: Family, text: &str) -> String {
    if is_css(file) {
        return format!("/* {text} */");
    }

    match family {
        Family::Slashes => format!("// {text}"),
        Family::Hash => format!("# {text}"),
        Family::Html => format!("<!-- {text} -->"),
        Family::Dashes => format!("-- {text}"),
    }
}

fn indent_of(line: &str) -> &str {
    let rest = line.trim_start();

    line.get(..line.len().saturating_sub(rest.len()))
        .unwrap_or_default()
}

pub(crate) fn line_of(row: &Row) -> usize {
    usize::try_from(row.proposal.line.unwrap_or_default()).unwrap_or_default()
}

fn refusal(source: &str, file: &str, mine: &[&Row]) -> Option<String> {
    let lines: Vec<&str> = source.split('\n').collect();
    let last = if source.ends_with('\n') {
        lines.len().saturating_sub(1)
    } else {
        lines.len()
    };

    if let Some(beyond) = mine.iter().find(|row| line_of(row) > last) {
        return Some(format!(
            "{file}:{}: the file has only {last} lines",
            beyond.proposal.line.unwrap_or_default()
        ));
    }

    let shebang = lines.first().is_some_and(|first| first.starts_with("#!"));

    (shebang && mine.iter().any(|row| line_of(row) == 1))
        .then(|| format!("{file}:1: a comment cannot go above the shebang line"))
}

/// `source` with each chosen row of `file` inserted as a comment line above its line, indented as that line is.
///
/// # Errors
///
/// A row past the last line of the file, or above a shebang line.
pub(crate) fn insert_comments(source: &str, file: &str, chosen: &[Row]) -> Result<String, Failure> {
    let mine: Vec<&Row> = chosen
        .iter()
        .filter(|row| row.proposal.file == file)
        .collect();
    let Some(family) = family_of(file).filter(|_| !mine.is_empty()) else {
        return Ok(source.to_owned());
    };

    if let Some(message) = refusal(source, file, &mine) {
        return Err(message.into());
    }

    let carriage_return = if source.contains("\r\n") { "\r" } else { "" };
    let lines: Vec<&str> = source.split('\n').collect();
    let mut above: BTreeMap<usize, Vec<String>> = BTreeMap::new();

    for row in &mine {
        let target = lines
            .get(line_of(row).saturating_sub(1))
            .copied()
            .unwrap_or_default();
        let text = marker(file, family, js_trim(&row.proposal.text));

        above
            .entry(line_of(row))
            .or_default()
            .push(format!("{}{text}{carriage_return}", indent_of(target)));
    }

    let mut out: Vec<String> = Vec::new();

    for (index, line) in lines.iter().enumerate() {
        out.extend(above.remove(&index.saturating_add(1)).unwrap_or_default());
        out.push((*line).to_owned());
    }

    Ok(out.join("\n"))
}
