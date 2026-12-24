//! What a summary and a risk mark must look like before they are stored.

use serde_json::{Map, Value, json};

use crate::failure::Failure;

/// The longest summary or reason, in UTF-16 units as JavaScript counts them.
const TEXT_MAX: usize = 200;

/// The most risk marks one review takes.
const RISKS_MAX: usize = 12;

/// A risk mark as the caller named it.
#[derive(Debug, Default)]
pub(crate) struct RiskRequest<'text> {
    pub(crate) file: Option<&'text str>,
    pub(crate) lines: Option<&'text str>,
    pub(crate) why: Option<&'text str>,
    pub(crate) repo: Option<&'text str>,
}

/// JavaScript's `String.prototype.trim`: Unicode white space and the byte order mark, but not U+0085.
pub(crate) fn js_trim(text: &str) -> &str {
    text.trim_matches(|ch: char| ch == '\u{feff}' || (ch.is_whitespace() && ch != '\u{85}'))
}

const fn is_control(ch: char) -> bool {
    matches!(ch, '\u{0}'..='\u{1f}' | '\u{7f}'..='\u{9f}')
}

fn line_problem(name: &str, text: &str) -> Option<String> {
    if text.chars().any(|ch| ch != '\n' && is_control(ch)) {
        return Some(format!(
            "--{name} must be plain text, but it has control characters"
        ));
    }

    if text.contains('\n') {
        return Some(format!(
            "--{name} must be one line. It has {} lines",
            text.split('\n').count()
        ));
    }
    let length = text.encode_utf16().count();

    (length > TEXT_MAX).then(|| format!("--{name} is {length} characters. Keep it to {TEXT_MAX}"))
}

/// What is wrong with the summary of `ready`, if anything.
pub(crate) fn summary_problem(summary: Option<&str>) -> Option<String> {
    let text = js_trim(summary.unwrap_or_default());

    if text.is_empty() {
        return Some(
            "local-review ready needs --summary \"<what the work does, in one line>\"".to_owned(),
        );
    }

    line_problem("summary", text)
}

/// A new-file line or `a-b` range, both at least 1 and the end not before the start.
fn parse_lines(text: &str) -> Option<(u64, u64)> {
    let text = js_trim(text);
    let (first, last) = text
        .split_once('-')
        .map_or((text, None), |(from, to)| (from, Some(to)));
    let digits = |part: &str| !part.is_empty() && part.bytes().all(|byte| byte.is_ascii_digit());

    if !digits(first) || last.is_some_and(|part| !digits(part)) {
        return None;
    }
    let start = first.parse::<u64>().ok()?;
    let end = last.map_or(Some(start), |part| part.parse::<u64>().ok())?;

    (start >= 1 && end >= start).then_some((start, end))
}

fn field_problem(file: &str, why: &str) -> Option<String> {
    if file.is_empty() {
        return Some(
            "local-review risk needs --file <path in the repo>, such as --file src/app.ts"
                .to_owned(),
        );
    }

    if why.is_empty() {
        return Some(
            "local-review risk needs --why \"<what makes this chunk risky, in one line>\""
                .to_owned(),
        );
    }

    line_problem("why", why).or_else(|| line_problem("file", file))
}

/// The repo a mark names, or the only claimed one when it names none; none when that is not claimed.
fn pick_repo<'repo>(named: Option<&'repo str>, repos: &'repo [String]) -> Option<&'repo str> {
    let named = named.map(js_trim).filter(|text| !text.is_empty());
    let repo = named.or(match repos {
        [only] => Some(only.as_str()),
        _ => None,
    })?;

    repos.iter().any(|claimed| claimed == repo).then_some(repo)
}

/// A leading run of `./` taken off a path.
fn without_dot_slash(mut path: &str) -> &str {
    while let Some(rest) = path.strip_prefix("./") {
        path = rest;
    }

    path
}

/// The risk mark `request` makes, as the object stored in `state.json`.
pub(crate) fn parse_risk(
    request: &RiskRequest<'_>,
    repos: &[String],
    existing: usize,
) -> Result<Value, Failure> {
    let file = without_dot_slash(js_trim(request.file.unwrap_or_default()));
    let why = js_trim(request.why.unwrap_or_default());

    if let Some(problem) = field_problem(file, why) {
        return Err(problem.into());
    }
    let Some(repo) = pick_repo(request.repo, repos) else {
        return Err(format!(
            "local-review risk needs --repo, one of {}, got {}",
            if repos.is_empty() {
                "(no claimed repo)".to_owned()
            } else {
                repos.join(", ")
            },
            request.repo.unwrap_or("none")
        )
        .into());
    };
    let lines = request.lines.map(parse_lines);

    if let (Some(text), Some(None)) = (request.lines, lines) {
        return Err(format!(
            "--lines takes a new-file line or range such as 10 or 10-40; got {}",
            serde_json::to_string(text).unwrap_or_default()
        )
        .into());
    }

    if existing >= RISKS_MAX {
        return Err(format!(
            "this review already has {existing} risk marks, the maximum. Mark only the most important chunks."
        )
        .into());
    }
    let mut mark = Map::new();
    mark.insert("repo".to_owned(), json!(repo));
    mark.insert("file".to_owned(), json!(file));

    if let Some(Some((start, end))) = lines {
        mark.insert("lines".to_owned(), json!([start, end]));
    }
    mark.insert("why".to_owned(), json!(why));

    Ok(Value::Object(mark))
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;

    use super::*;

    #[test]
    fn a_summary_is_one_short_plain_line() {
        let long = "x".repeat(201);
        let table = [
            (Some("  adds the lane  "), None),
            (
                None,
                Some("local-review ready needs --summary \"<what the work does, in one line>\""),
            ),
            (
                Some(" \u{a0} "),
                Some("local-review ready needs --summary \"<what the work does, in one line>\""),
            ),
            (
                Some("a\nb"),
                Some("--summary must be one line. It has 2 lines"),
            ),
            (
                Some("a\u{7}b"),
                Some("--summary must be plain text, but it has control characters"),
            ),
            (
                Some(long.as_str()),
                Some("--summary is 201 characters. Keep it to 200"),
            ),
        ];

        for (input, want) in table {
            assert_eq!(summary_problem(input).as_deref(), want, "{input:?}");
        }
    }

    #[test]
    fn a_leading_dot_slash_is_dropped_from_the_file() {
        let repos = vec!["app".to_owned()];

        for (given, stored) in [
            ("./b.ts", "b.ts"),
            ("././b.ts", "b.ts"),
            ("src/./b.ts", "src/./b.ts"),
        ] {
            let request = RiskRequest {
                file: Some(given),
                lines: None,
                why: Some("core"),
                repo: None,
            };
            let risk = parse_risk(&request, &repos, 0).ok();

            assert_eq!(
                risk.as_ref()
                    .and_then(|value| value.get("file"))
                    .and_then(Value::as_str),
                Some(stored),
                "{given}"
            );
        }
    }

    #[test]
    fn lines_are_a_line_or_an_ordered_range() {
        let table = [
            ("10", Some((10, 10))),
            (" 3-9 ", Some((3, 9))),
            ("9-3", None),
            ("0", None),
            ("a-b", None),
            ("1-", None),
            ("", None),
        ];

        for (input, want) in table {
            assert_eq!(parse_lines(input), want, "{input:?}");
        }
    }
}
