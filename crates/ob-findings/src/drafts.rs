//! The user's own review comments and overall comment, held until the review is sent (`<meta>/review-drafts/<ws>.json`).
//!
//! Kept apart from the held file, which every run of the review rewrites.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::held::Finding;

/// The finding a draft was made from, named by what it says: ids change when the review runs again.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Replaced {
    pub file: String,
    pub line: i64,
    pub summary: String,
}

impl Replaced {
    #[must_use]
    pub fn of(found: &Finding) -> Self {
        Self {
            file: found.file.clone(),
            line: found.line,
            summary: found.summary.clone(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Draft {
    pub id: u64,
    pub file: String,
    pub line: i64,
    /// A removed line: the old side of the diff.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub left: bool,
    /// The commit whose line numbers `line` counts.
    pub head: String,
    pub body: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub replaces: Option<Replaced>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Drafts {
    pub slug: String,
    pub pr: i64,
    /// Counts writes, so a send refuses text the user has not seen.
    #[serde(default)]
    pub rev: u64,
    #[serde(default)]
    pub drafts: Vec<Draft>,
    /// The overall comment; the panel's summary stands when absent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub summary: Option<String>,
    /// The agent was asked for the overall comment and has not answered.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub asked: bool,
}

impl Drafts {
    #[must_use]
    pub fn replaces(&self, found: &Finding) -> bool {
        let wanted = Replaced::of(found);

        self.drafts
            .iter()
            .any(|draft| draft.replaces.as_ref() == Some(&wanted))
    }

    /// With `draft` added under the next id.
    #[must_use]
    pub fn added(self, draft: Draft) -> (Self, u64) {
        let id = self
            .drafts
            .iter()
            .map(|found| found.id)
            .max()
            .unwrap_or(0)
            .saturating_add(1);
        let drafts = self
            .drafts
            .into_iter()
            .chain(std::iter::once(Draft { id, ..draft }))
            .collect();

        (Self { drafts, ..self }, id)
    }

    /// `None` when no draft has `id`.
    #[must_use]
    pub fn edited(mut self, id: u64, body: &str) -> Option<Self> {
        body.clone_into(&mut self.drafts.iter_mut().find(|found| found.id == id)?.body);

        Some(self)
    }

    /// With the draft of `draft`'s id swapped for it; `None` when no draft has that id.
    #[must_use]
    pub fn replaced(mut self, draft: Draft) -> Option<Self> {
        let id = draft.id;
        *self.drafts.iter_mut().find(|found| found.id == id)? = draft;

        Some(self)
    }

    /// `None` when no draft has `id`.
    #[must_use]
    pub fn discarded(mut self, id: u64) -> Option<Self> {
        let before = self.drafts.len();
        self.drafts.retain(|found| found.id != id);

        (self.drafts.len() < before).then_some(self)
    }

    /// Without what `sent` carried, so a later round does not send it again.
    #[must_use]
    pub fn without_sent(mut self, sent: &Self) -> Self {
        self.drafts.retain(|draft| !sent.drafts.contains(draft));
        if self.summary == sent.summary {
            self.summary = None;
        }
        self.asked = false;

        self
    }
}

#[must_use]
pub fn path(meta: &Path, ws: &str) -> PathBuf {
    meta.join("review-drafts").join(format!("{ws}.json"))
}

/// Empty with no file or one about another PR; `None` for one that cannot be read, so a writer never replaces it.
#[must_use]
pub fn read(meta: &Path, ws: &str, slug: &str, pr: i64) -> Option<Drafts> {
    let empty = || Drafts {
        slug: slug.to_owned(),
        pr,
        ..Drafts::default()
    };
    match std::fs::read_to_string(path(meta, ws)) {
        Ok(raw) => serde_json::from_str::<Drafts>(&raw).ok().map(|found| {
            if found.pr == pr && found.slug.eq_ignore_ascii_case(slug) {
                found
            } else {
                empty()
            }
        }),
        Err(error) => (error.kind() == std::io::ErrorKind::NotFound).then(empty),
    }
}

/// Atomic, readable by the user only; `rev` moves on.
#[must_use]
pub fn write(meta: &Path, ws: &str, drafts: Drafts) -> bool {
    let next = Drafts {
        rev: drafts.rev.saturating_add(1),
        ..drafts
    };
    let Ok(body) = serde_json::to_string_pretty(&next) else {
        return false;
    };

    std::fs::create_dir_all(meta.join("review-drafts")).is_ok()
        && ob_fs::write_atomic_mode(&path(meta, ws), format!("{body}\n").as_bytes(), 0o600).is_ok()
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;

    use super::*;

    fn draft(body: &str) -> Draft {
        Draft {
            id: 0,
            file: "a.rs".to_owned(),
            line: 3,
            left: false,
            head: "abc".to_owned(),
            body: body.to_owned(),
            replaces: None,
        }
    }

    #[test]
    fn drafts_survive_a_reload_and_belong_to_one_pr() {
        let meta = tempfile::tempdir().expect("meta");
        let (drafts, id) = read(meta.path(), "w", "o/r", 7)
            .expect("empty")
            .added(draft("why?"));
        assert!(write(meta.path(), "w", drafts));

        let kept = read(meta.path(), "w", "O/R", 7).expect("read");
        let other = read(meta.path(), "w", "o/r", 8).expect("read");

        assert_eq!(
            (id, kept.rev, kept.drafts.len(), other.drafts.len()),
            (1, 1, 1, 0)
        );
    }

    #[test]
    fn sending_keeps_what_was_written_meanwhile() {
        let (sent, _) = Drafts::default().added(draft("one"));
        let (later, _) = sent.clone().added(draft("two"));
        let later = Drafts {
            summary: Some("new".to_owned()),
            ..later
        };

        let left = later.without_sent(&sent);

        assert_eq!(
            (
                left.drafts
                    .iter()
                    .map(|draft| draft.body.as_str())
                    .collect::<Vec<_>>(),
                left.summary
            ),
            (vec!["two"], Some("new".to_owned()))
        );
    }
}
