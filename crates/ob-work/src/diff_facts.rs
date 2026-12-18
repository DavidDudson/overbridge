//! What difftastic says about a diff, as `difftFacts` of `src/difft-facts.ts` reads it: `git diff` run with
//! `GIT_EXTERNAL_DIFF=difft` and `DFT_DISPLAY=json` prints one JSON object per file, and each gives the lines (1-based) that
//! really changed on each side, which of those are comment-only, and the changed tokens on them.

use std::collections::{HashMap, HashSet};

use ob_diff::{FileFacts, Token};
use serde_json::Value;

/// One side of a file's rows.
#[derive(Default)]
struct Side {
    changed: HashSet<usize>,
    comment: HashSet<usize>,
    tokens: HashMap<usize, Vec<Token>>,
}

/// One side of a row: the line is changed, and stays a comment line only while every changed token on it is one.
fn mark(side: &mut Side, row: &Value, key: &str) {
    let Some(at) = row.get(key).filter(|part| part.is_object()) else {
        return;
    };
    let Some(line) = at.get("line_number").and_then(Value::as_u64) else {
        return;
    };
    let Ok(line) = usize::try_from(line) else {
        return;
    };
    // difftastic counts from 0
    let number = line.saturating_add(1);
    let tokens: Vec<&Value> = at
        .get("changes")
        .and_then(Value::as_array)
        .map_or_else(Vec::new, |list| {
            list.iter().filter(|token| token.is_object()).collect()
        });
    let only_comments = !tokens.is_empty()
        && tokens
            .iter()
            .all(|token| token.get("highlight").and_then(Value::as_str) == Some("comment"));

    if !side.changed.contains(&number) {
        side.comment.insert(number);
    }
    side.tokens
        .entry(number)
        .or_default()
        .extend(tokens.iter().filter_map(|token| {
            Some(Token {
                text: token.get("content")?.as_str()?.to_owned(),
                kind: token.get("highlight")?.as_str()?.to_owned(),
            })
        }));
    side.changed.insert(number);

    if !only_comments {
        side.comment.remove(&number);
    }
}

/// The facts in one file's JSON, or None when difftastic fell back to plain text for it (no grammar, a parse error, too big).
fn parse_facts(file: &Value) -> Option<(String, FileFacts)> {
    let text = |key: &str| {
        file.get(key)
            .and_then(Value::as_str)
            .filter(|part| !part.is_empty())
    };
    let (path, language) = (text("path")?, text("language")?);

    if language.starts_with("Text") || !matches!(text("status"), Some("changed" | "unchanged")) {
        return None;
    }
    let (mut old, mut now) = (Side::default(), Side::default());

    for chunk in file
        .get("chunks")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
    {
        for row in chunk.as_array().into_iter().flatten() {
            if !row.is_object() {
                return None;
            }
            mark(&mut old, row, "lhs");
            mark(&mut now, row, "rhs");
        }
    }

    Some((
        path.to_owned(),
        FileFacts {
            old_changed: old.changed,
            new_changed: now.changed,
            old_comment: old.comment,
            new_comment: now.comment,
            old_tokens: Some(old.tokens),
            new_tokens: Some(now.tokens),
        },
    ))
}

/// Reads difftastic's JSON, one object per line; a line that is not JSON says nothing about any file.
pub(crate) fn parse_output(text: &str) -> HashMap<String, FileFacts> {
    text.split('\n')
        .filter(|line| line.starts_with('{'))
        .filter_map(|line| serde_json::from_str::<Value>(line).ok())
        .filter_map(|file| parse_facts(&file))
        .collect()
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;

    use super::*;

    const FILE: &str = r#"{"path":"a.rs","language":"Rust","status":"changed","chunks":[[{"lhs":{"line_number":0,"changes":[{"content":"// old","highlight":"comment"}]},"rhs":{"line_number":0,"changes":[{"content":"// new","highlight":"comment"}]}},{"rhs":{"line_number":4,"changes":[{"content":"let","highlight":"keyword"},{"content":"// x","highlight":"comment"}]}}]]}"#;

    fn sorted(set: &HashSet<usize>) -> Vec<usize> {
        let mut lines: Vec<usize> = set.iter().copied().collect();
        lines.sort_unstable();
        lines
    }

    #[test]
    fn lines_count_from_one_and_a_mixed_line_is_not_a_comment() {
        let facts = parse_output(&format!("noise\n{FILE}\n"));
        let one = facts.get("a.rs").expect("a.rs");

        assert_eq!(sorted(&one.old_changed), vec![1]);
        assert_eq!(sorted(&one.new_changed), vec![1, 5]);
        assert_eq!(sorted(&one.new_comment), vec![1]);
        assert_eq!(
            one.new_tokens
                .as_ref()
                .and_then(|map| map.get(&5))
                .map(Vec::len),
            Some(2)
        );
    }

    #[test]
    fn a_file_with_no_grammar_or_a_bad_row_is_left_out() {
        for line in [
            r#"{"path":"a.txt","language":"Text","status":"changed","chunks":[]}"#,
            r#"{"path":"a.rs","language":"Rust","status":"created","chunks":[]}"#,
            r#"{"path":"a.rs","language":"Rust","status":"changed","chunks":[[1]]}"#,
        ] {
            assert_eq!(parse_output(line).len(), 0, "{line}");
        }
    }
}
