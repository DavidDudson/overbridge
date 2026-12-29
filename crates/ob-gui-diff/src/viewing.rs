//! Which hunks of the drawn diff are viewed. A host that keeps no marks leaves this empty, and nothing is viewed.

use std::collections::BTreeSet;

use ob_diff::FileDiff;
use ob_diffview::{Seen, Viewed, chunks_of, seen_of};

#[derive(Debug, Clone, Default)]
pub(crate) struct Viewing {
    /// The review each file belongs to, by file index.
    reviews: Vec<String>,
    /// Per file, a mark per hunk, or one for a file without hunks; `None` cannot be marked.
    marks: Vec<Vec<Option<Seen>>>,
    viewed: Viewed,
    /// Viewed chunks that were opened again, so a re-read leaves them open.
    opened: BTreeSet<(String, Seen)>,
}

impl Viewing {
    pub(crate) fn new(files: &[FileDiff], reviews: Vec<String>, viewed: Viewed) -> Self {
        let marks = files
            .iter()
            .map(|file| seen_of(&chunks_of("", std::slice::from_ref(file))))
            .collect();
        Self {
            reviews,
            marks,
            viewed,
            opened: BTreeSet::new(),
        }
    }

    pub(crate) fn carrying(opened: BTreeSet<(String, Seen)>) -> Self {
        Self {
            opened,
            ..Self::default()
        }
    }

    pub(crate) const fn opened(&self) -> &BTreeSet<(String, Seen)> {
        &self.opened
    }

    pub(crate) fn key(&self, file: usize, chunk: usize) -> Option<(String, Seen)> {
        let seen = self.marks.get(file)?.get(chunk)?.clone()?;
        Some((self.reviews.get(file)?.clone(), seen))
    }

    pub(crate) const fn kept(&self) -> bool {
        !self.reviews.is_empty()
    }

    pub(crate) fn is_viewed(&self, file: usize, chunk: usize) -> bool {
        let found = || {
            let seen = self.marks.get(file)?.get(chunk)?.as_ref()?;
            Some(self.viewed.get(self.reviews.get(file)?)?.contains(seen))
        };
        found().unwrap_or(false)
    }

    /// `hunks` with no line kept in a viewed one, unless `held` names it.
    pub(crate) fn masked(
        &self,
        file: usize,
        held: &BTreeSet<usize>,
        hunks: Vec<Vec<bool>>,
    ) -> Vec<Vec<bool>> {
        hunks
            .into_iter()
            .enumerate()
            .map(|(hunk, lines)| {
                if self.is_viewed(file, hunk) && !held.contains(&hunk) {
                    vec![false; lines.len()]
                } else {
                    lines
                }
            })
            .collect()
    }

    /// True when every chunk of the file is viewed.
    pub(crate) fn all_viewed(&self, file: usize) -> bool {
        let chunks = self.marks.get(file).map_or(0, Vec::len);
        chunks > 0 && (0..chunks).all(|chunk| self.is_viewed(file, chunk))
    }

    pub(crate) fn count(&self) -> usize {
        self.marks
            .iter()
            .enumerate()
            .flat_map(|(file, marks)| (0..marks.len()).map(move |chunk| (file, chunk)))
            .filter(|&(file, chunk)| self.is_viewed(file, chunk))
            .count()
    }

    /// Marks the chunks of `file` that `only` names, or all of them; marked already, they are unmarked. Returns the
    /// review, its marks and whether they are now viewed; `None` when none of them can be marked.
    pub(crate) fn toggle(
        &mut self,
        file: usize,
        only: Option<usize>,
    ) -> Option<(String, BTreeSet<Seen>, bool)> {
        let marks = self.marks.get(file)?;
        let picked: Vec<Seen> = only.map_or_else(
            || marks.iter().flatten().cloned().collect(),
            |chunk| marks.get(chunk).cloned().flatten().into_iter().collect(),
        );
        let review = self.reviews.get(file)?;
        if picked.is_empty() {
            return None;
        }
        let kept = self.viewed.entry(review.clone()).or_default();
        let now = !picked.iter().all(|seen| kept.contains(seen));
        for seen in picked {
            if now {
                kept.insert(seen);
            } else {
                kept.remove(&seen);
            }
        }
        Some((review.clone(), kept.clone(), now))
    }
}
