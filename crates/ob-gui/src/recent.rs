//! The panes kept, in order of last use. Toolkit-free, so the eviction rule is tested without a window.

/// Ids, oldest first.
#[derive(Debug, Default)]
pub(crate) struct Recent(Vec<String>);

impl Recent {
    pub(crate) fn touch(&mut self, id: &str) {
        if self.0.last().is_some_and(|last| last == id) {
            return;
        }
        self.forget(id);
        self.0.push(id.to_owned());
    }

    pub(crate) fn newest(&self) -> Option<&str> {
        self.0.last().map(String::as_str)
    }

    pub(crate) fn forget(&mut self, id: &str) {
        self.0.retain(|kept| kept != id);
    }

    /// Takes out the oldest ids over `cap`. A pinned id stays and counts toward it; the newest always stays.
    pub(crate) fn evict(&mut self, cap: usize, pinned: impl Fn(&str) -> bool) -> Vec<String> {
        let mut over = self.0.len().saturating_sub(cap.max(1));
        let newest = self.0.last().cloned();
        let (gone, kept) = std::mem::take(&mut self.0).into_iter().partition(|id| {
            let take = over > 0 && Some(id) != newest.as_ref() && !pinned(id);
            over = over.saturating_sub(usize::from(take));
            take
        });
        self.0 = kept;

        gone
    }
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;

    use super::*;

    fn used(ids: &[&str]) -> Recent {
        let mut recent = Recent::default();
        for id in ids {
            recent.touch(id);
        }
        recent
    }

    #[test]
    fn the_least_recently_used_go_first_and_pinned_and_newest_stay() {
        let cases: [(&[&str], usize, &str, &[&str]); 5] = [
            (&["a", "b", "c"], 3, "", &[]),
            (&["a", "b", "c", "d"], 2, "", &["a", "b"]),
            (&["a", "b", "c", "a"], 2, "", &["b"]),
            (&["a", "b", "c", "d"], 2, "a", &["b", "c"]),
            (&["a", "b"], 0, "", &["a"]),
        ];
        for (ids, cap, pinned, gone) in cases {
            assert_eq!(
                used(ids).evict(cap, |id| id == pinned),
                gone,
                "{ids:?} {cap}"
            );
        }
    }

    #[test]
    fn what_was_evicted_or_forgotten_is_not_evicted_again() {
        let mut recent = used(&["a", "b", "c"]);
        recent.forget("b");

        let first = recent.evict(1, |_| false);
        let second = recent.evict(1, |_| false);

        assert_eq!((first, second), (vec!["a".to_owned()], Vec::new()));
    }
}
