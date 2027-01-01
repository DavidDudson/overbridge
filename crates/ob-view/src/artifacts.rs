//! The `artifacts` views: what the scan of `overbridge artifacts` found, safe to draw.

use ob_proto::gui::{ArtifactKind, ArtifactProblem, ArtifactRow, Artifacts, Figure};
use ob_termtext::strip_ansi;
use serde::Deserialize;

/// Bytes of one artifact's text the view carries.
const TEXT_LIMIT: usize = 512 * 1024;

#[derive(Debug, Clone, Deserialize)]
pub struct Input {
    pub artifacts: Vec<Found>,
}

/// One artifact as the scan found it.
#[derive(Debug, Clone, Deserialize)]
pub struct Found {
    pub id: String,
    pub ws: String,
    pub kind: ArtifactKind,
    pub title: String,
    pub source: String,
    #[serde(default)]
    pub path: Option<String>,
    pub at: f64,
    #[serde(default)]
    pub text: Option<String>,
    #[serde(default)]
    pub problems: Vec<ArtifactProblem>,
    #[serde(default)]
    pub url: Option<String>,
}

#[must_use]
pub fn artifacts(input: Input) -> Artifacts {
    Artifacts {
        artifacts: input.artifacts.into_iter().map(row).collect(),
    }
}

fn row(found: Found) -> ArtifactRow {
    ArtifactRow {
        id: found.id,
        ws: found.ws,
        kind: found.kind,
        title: drawable(&found.title),
        source: found.source,
        path: found.path,
        at: Figure::from(found.at),
        text: found.text.map(|text| cut(drawable(&text))),
        problems: found
            .problems
            .into_iter()
            .map(|problem| ArtifactProblem {
                repo: drawable(&problem.repo),
                path: drawable(&problem.path),
                line: problem.line,
                message: drawable(&problem.message),
            })
            .collect(),
        url: found.url,
    }
}

/// `text` without the escape sequences and control characters an agent's file may hold.
#[must_use]
pub fn drawable(text: &str) -> String {
    strip_ansi(text)
        .chars()
        .filter(|letter| !letter.is_control() || matches!(letter, '\n' | '\t'))
        .collect()
}

fn cut(mut text: String) -> String {
    if text.len() > TEXT_LIMIT {
        text.truncate(text.floor_char_boundary(TEXT_LIMIT));
        text.push_str("\n\n… (cut here; open the file to read the rest)");
    }

    text
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn colour_codes_leave_no_trace() {
        let escape = char::from(27);

        assert_eq!(drawable(&format!("{escape}[31mred{escape}[0m\n")), "red\n");
    }

    #[test]
    fn a_text_past_the_limit_is_cut_on_a_character_and_says_so() {
        let text = cut("é".repeat(TEXT_LIMIT));

        assert!(text.starts_with('é') && text.ends_with("read the rest)"));
        assert!(text.len() < TEXT_LIMIT + 64);
    }
}
