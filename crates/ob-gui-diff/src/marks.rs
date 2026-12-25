//! Gutter bars and minimap markers: what a row or a stretch of rows changed.

use ob_diffview::{Layout, Row};

/// What changed on a row.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Mark {
    #[default]
    None,
    Added,
    Removed,
    /// Lines both removed and added.
    Changed,
}

impl Mark {
    /// The mark of two rows taken together.
    #[must_use]
    pub const fn merge(self, other: Self) -> Self {
        match (self, other) {
            (Self::None, mark) | (mark, Self::None) => mark,
            (Self::Added, Self::Added) => Self::Added,
            (Self::Removed, Self::Removed) => Self::Removed,
            _ => Self::Changed,
        }
    }
}

/// The gutter bar of a row.
#[must_use]
pub const fn gutter(row: &Row) -> Mark {
    match row {
        Row::File { .. }
        | Row::Note { .. }
        | Row::Loose { .. }
        | Row::Hidden { .. }
        | Row::Hunk { .. }
        | Row::Context { .. }
        | Row::Gap { .. } => Mark::None,
        Row::Added { .. } => Mark::Added,
        Row::Removed { .. } => Mark::Removed,
        Row::Pair { removed, added, .. } => match (removed.is_some(), added.is_some()) {
            (true, true) => Mark::Changed,
            (false, true) => Mark::Added,
            (true, false) => Mark::Removed,
            (false, false) => Mark::None,
        },
    }
}

/// The whole diff squeezed into `buckets` markers, each the merge of the rows it stands for: the strip beside the
/// scrollbar. Fewer rows than buckets give one marker per row.
#[must_use]
pub fn minimap(layout: &Layout, buckets: usize) -> Vec<Mark> {
    let rows = layout.len();
    let count = buckets.min(rows);
    (0..count)
        .map(|bucket| {
            let start = bucket.saturating_mul(rows).checked_div(count).unwrap_or(0);
            let end = bucket
                .saturating_add(1)
                .saturating_mul(rows)
                .checked_div(count)
                .unwrap_or(rows);
            layout
                .window(start, end.saturating_sub(start))
                .iter()
                .fold(Mark::None, |mark, row| mark.merge(gutter(row)))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use ob_diff::parse_diff;
    use ob_diffview::{Folds, HunkId, Mode};
    use pretty_assertions::assert_eq;

    use super::Mark::{Added, Changed, None, Removed};
    use super::*;

    const DIFF: &str = "diff --git a/a.rs b/a.rs
--- a/a.rs
+++ b/a.rs
@@ -1,5 +1,6 @@
 one
-two
-three
+TWO
+THREE
+extra
 four
@@ -20,2 +21,2 @@
 keep
+new
 end
";

    fn layout(mode: Mode) -> Layout {
        Layout::build(&parse_diff(DIFF).unwrap_or_default(), mode, &Folds::new())
    }

    #[test]
    fn gutter_per_row_in_split_mode() {
        let marks: Vec<Mark> = layout(Mode::Split)
            .window(0, 99)
            .iter()
            .map(gutter)
            .collect();
        // file, hunk, ctx, two pairs, added-only pair, ctx, hunk, ctx, added, ctx
        assert_eq!(
            marks,
            vec![
                None, None, None, Changed, Changed, Added, None, None, None, Added, None
            ]
        );
    }

    #[test]
    fn minimap_merges_rows_into_buckets() {
        let layout = layout(Mode::Split);
        assert_eq!(layout.len(), 11);
        assert_eq!(minimap(&layout, 2), vec![Changed, Added]);
        assert_eq!(
            minimap(&layout, 5),
            vec![None, Changed, Changed, None, Added]
        );
        assert_eq!(minimap(&layout, 99).len(), 11);
        assert_eq!(minimap(&Layout::default(), 4), Vec::<Mark>::new());
    }

    #[test]
    fn gutter_of_removed_only_rows() {
        let at = HunkId { file: 0, hunk: 0 };
        let pair = Row::Pair {
            id: at,
            removed: Some(0),
            added: Option::None,
        };
        assert_eq!(gutter(&pair), Removed);
        assert_eq!(gutter(&Row::Removed { id: at, line: 0 }), Removed);
        assert_eq!(gutter(&Row::Added { id: at, line: 0 }), Added);
    }

    #[test]
    fn merge_of_removed_and_added_is_changed() {
        assert_eq!(Removed.merge(Added), Changed);
        assert_eq!(None.merge(Removed), Removed);
    }
}
