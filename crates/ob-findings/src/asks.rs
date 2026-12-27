//! Questions the user asked a review workspace's agent, and its answers (`<meta>/review-asks/<ws>.json`).

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

const KEPT: usize = 20;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Ask {
    pub id: u64,
    pub at: String,
    pub slug: String,
    pub pr: u64,
    pub about: String,
    pub question: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub answer: Option<String>,
}

#[derive(Default, Serialize, Deserialize)]
struct File {
    asks: Vec<Ask>,
}

#[must_use]
pub fn path(meta: &Path, ws: &str) -> PathBuf {
    meta.join("review-asks").join(format!("{ws}.json"))
}

/// Empty with no file; `None` for one that cannot be read, so a writer never replaces it.
#[must_use]
pub fn read(meta: &Path, ws: &str) -> Option<Vec<Ask>> {
    match std::fs::read_to_string(path(meta, ws)) {
        Ok(raw) => serde_json::from_str::<File>(&raw)
            .ok()
            .map(|file| file.asks),
        Err(error) => (error.kind() == std::io::ErrorKind::NotFound).then(Vec::new),
    }
}

/// Atomic, readable by the user only.
#[must_use]
pub fn write(meta: &Path, ws: &str, asks: Vec<Ask>) -> bool {
    let Ok(body) = serde_json::to_string_pretty(&File { asks }) else {
        return false;
    };

    std::fs::create_dir_all(meta.join("review-asks")).is_ok()
        && ob_fs::write_atomic_mode(&path(meta, ws), format!("{body}\n").as_bytes(), 0o600).is_ok()
}

/// The newest [`KEPT`] with `ask` last, numbered after the ones before it.
#[must_use]
pub fn asked(mut asks: Vec<Ask>, ask: Ask) -> (Vec<Ask>, u64) {
    let id = asks
        .iter()
        .map(|found| found.id)
        .max()
        .unwrap_or(0)
        .saturating_add(1);
    asks.push(Ask { id, ..ask });
    let dropped = asks.len().saturating_sub(KEPT);

    (asks.split_off(dropped), id)
}

/// `None` when no question has `id`.
#[must_use]
pub fn answered(mut asks: Vec<Ask>, id: u64, answer: &str) -> Option<Vec<Ask>> {
    asks.iter_mut().find(|found| found.id == id)?.answer = Some(answer.to_owned());

    Some(asks)
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;

    use super::*;

    fn ask(question: &str) -> Ask {
        Ask {
            id: 0,
            at: "2026-01-01T00:00:00Z".to_owned(),
            slug: "o/r".to_owned(),
            pr: 7,
            about: "o/r#7".to_owned(),
            question: question.to_owned(),
            answer: None,
        }
    }

    #[test]
    fn only_the_newest_questions_stay_and_ids_never_repeat() {
        let asks = (0..25).fold(Vec::new(), |asks, _| asked(asks, ask("why")).0);

        assert_eq!(
            (
                asks.len(),
                asks.first().map(|found| found.id),
                asked(asks.clone(), ask("x")).1
            ),
            (20, Some(6), 26)
        );
    }

    #[test]
    fn an_answer_lands_on_its_question_and_survives_the_file() {
        let meta = tempfile::tempdir().expect("meta");
        let (asks, id) = asked(Vec::new(), ask("why"));
        let asks = answered(asks, id, "because").expect("asked");

        assert!(write(meta.path(), "rv", asks.clone()));
        assert_eq!(
            (read(meta.path(), "rv"), answered(asks, 9, "no")),
            (
                Some(vec![Ask {
                    id: 1,
                    answer: Some("because".to_owned()),
                    ..ask("why")
                }]),
                None
            )
        );
    }
}
