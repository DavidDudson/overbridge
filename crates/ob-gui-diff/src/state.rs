//! Viewport and cursor over an `ob-diffview` layout.

use ob_diff::FileDiff;
use ob_diffview::{Folds, Layout, Mode, Row};

/// A step of a number of rows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Move {
    Down(usize),
    Up(usize),
}

/// The files of a diff, how they are laid out, the first row of the window and the cursor row.
#[derive(Debug, Clone)]
pub struct DiffState {
    files: Vec<FileDiff>,
    mode: Mode,
    layout: Layout,
    top: usize,
    cursor: usize,
}

impl DiffState {
    #[must_use]
    pub fn new(files: Vec<FileDiff>, mode: Mode) -> Self {
        let layout = Layout::build(&files, mode, &Folds::new());
        Self {
            files,
            mode,
            layout,
            top: 0,
            cursor: 0,
        }
    }

    #[must_use]
    pub fn files(&self) -> &[FileDiff] {
        &self.files
    }

    #[must_use]
    pub const fn layout(&self) -> &Layout {
        &self.layout
    }

    #[must_use]
    pub const fn mode(&self) -> Mode {
        self.mode
    }

    /// The first row of the window.
    #[must_use]
    pub const fn top(&self) -> usize {
        self.top
    }

    #[must_use]
    pub const fn cursor(&self) -> usize {
        self.cursor
    }

    /// The rows a window of `height` rows draws.
    #[must_use]
    pub fn visible(&self, height: usize) -> &[Row] {
        self.layout.window(self.top, height)
    }

    /// Moves the cursor; the window follows only when the cursor leaves it.
    pub fn move_cursor(&mut self, step: Move, height: usize) {
        self.cursor = shifted(self.cursor, step, self.last_row());
        self.reveal(height);
    }

    /// Scrolls the window; the cursor stays in it.
    pub fn scroll(&mut self, step: Move, height: usize) {
        let height = height.max(1);
        self.top = shifted(self.top, step, self.max_top(height));
        let bottom = self
            .top
            .saturating_add(height.saturating_sub(1))
            .min(self.last_row());
        self.cursor = self.cursor.clamp(self.top, bottom);
    }

    /// Moves the cursor a page: the window height less one row of overlap.
    pub fn page(&mut self, step: Move, height: usize) {
        let rows = height.saturating_sub(1).max(1);
        let paged = match step {
            Move::Down(pages) => Move::Down(rows.saturating_mul(pages)),
            Move::Up(pages) => Move::Up(rows.saturating_mul(pages)),
        };
        self.move_cursor(paged, height);
    }

    /// Puts the cursor on the next hunk header after it. False when there is none.
    pub fn next_hunk(&mut self, height: usize) -> bool {
        let found = (self.cursor.saturating_add(1)..self.layout.len())
            .find(|&ix| matches!(self.layout.row(ix), Some(Row::Hunk { .. })));
        self.jump(found, height)
    }

    /// Puts the cursor on the closest hunk header before it. False when there is none.
    pub fn prev_hunk(&mut self, height: usize) -> bool {
        let found = (0..self.cursor)
            .rev()
            .find(|&ix| matches!(self.layout.row(ix), Some(Row::Hunk { .. })));
        self.jump(found, height)
    }

    /// Puts the cursor on a file's header, as a file tree does. False for a file that is not there.
    pub fn goto_file(&mut self, file: usize, height: usize) -> bool {
        self.jump(self.layout.file_row(file), height)
    }

    /// The file the cursor is in.
    #[must_use]
    pub fn current_file(&self) -> Option<usize> {
        match self.layout.row(self.cursor)? {
            Row::File { file } => Some(*file),
            Row::Hunk { id, .. }
            | Row::Context { id, .. }
            | Row::Removed { id, .. }
            | Row::Added { id, .. }
            | Row::Pair { id, .. } => Some(id.file),
        }
    }

    /// Puts the cursor on the next file's header. False on the last file.
    pub fn next_file(&mut self, height: usize) -> bool {
        let next = self.current_file().map(|file| file.saturating_add(1));
        next.is_some_and(|file| self.goto_file(file, height))
    }

    /// Puts the cursor on the header of the file it is in, or of the one before when it is already there.
    pub fn prev_file(&mut self, height: usize) -> bool {
        let Some(file) = self.current_file() else {
            return false;
        };
        let start = self.layout.file_row(file);
        let target = if start == Some(self.cursor) {
            file.checked_sub(1)
        } else {
            Some(file)
        };
        target.is_some_and(|prev| self.goto_file(prev, height))
    }

    fn jump(&mut self, row: Option<usize>, height: usize) -> bool {
        let Some(row) = row else {
            return false;
        };
        self.cursor = row;
        self.top = row.min(self.max_top(height.max(1)));
        true
    }

    fn reveal(&mut self, height: usize) {
        let height = height.max(1);
        if self.cursor < self.top {
            self.top = self.cursor;
        } else if self.cursor >= self.top.saturating_add(height) {
            self.top = self.cursor.saturating_add(1).saturating_sub(height);
        }
    }

    const fn last_row(&self) -> usize {
        self.layout.len().saturating_sub(1)
    }

    const fn max_top(&self, height: usize) -> usize {
        self.layout.len().saturating_sub(height)
    }
}

fn shifted(from: usize, step: Move, max: usize) -> usize {
    match step {
        Move::Down(rows) => from.saturating_add(rows).min(max),
        Move::Up(rows) => from.saturating_sub(rows).min(max),
    }
}

#[cfg(test)]
mod tests {
    use ob_diff::parse_diff;
    use pretty_assertions::assert_eq;

    use super::*;

    // Split rows: 0 file, 1 hunk, 2 context, 3-5 pairs, 6 context, 7 hunk, 8 pair, 9 context, 10 file, 11 hunk, 12 pair, 13 context.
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
-x
+y
 z
diff --git a/b.rs b/b.rs
--- a/b.rs
+++ b/b.rs
@@ -1,2 +1,1 @@
-gone
 keep
";

    fn state() -> DiffState {
        DiffState::new(parse_diff(DIFF).unwrap_or_default(), Mode::Split)
    }

    /// `(top, cursor)` after one move.
    fn after(step: Move, height: usize) -> (usize, usize) {
        let mut diff = state();
        diff.move_cursor(step, height);
        (diff.top(), diff.cursor())
    }

    #[test]
    fn rows_of_the_fixture() {
        assert_eq!(state().layout().len(), 14);
    }

    #[test]
    fn cursor_moves_clamp_and_window_follows() {
        let cases = [
            (Move::Down(3), 5, (0, 3)),
            (Move::Down(5), 5, (1, 5)),
            (Move::Down(99), 5, (9, 13)),
            (Move::Up(4), 5, (0, 0)),
        ];
        for (step, height, want) in cases {
            assert_eq!(after(step, height), want, "{step:?} in {height}");
        }
    }

    #[test]
    fn scroll_keeps_cursor_in_window_and_stops_at_end() {
        let mut diff = state();
        diff.scroll(Move::Down(4), 5);
        assert_eq!((diff.top(), diff.cursor()), (4, 4));
        diff.scroll(Move::Down(99), 5);
        assert_eq!((diff.top(), diff.cursor()), (9, 9));
        diff.scroll(Move::Up(99), 5);
        assert_eq!((diff.top(), diff.cursor()), (0, 4));
    }

    #[test]
    fn page_overlaps_one_row() {
        let mut diff = state();
        diff.page(Move::Down(1), 5);
        assert_eq!(diff.cursor(), 4);
        diff.page(Move::Down(1), 5);
        assert_eq!((diff.top(), diff.cursor()), (4, 8));
        diff.page(Move::Up(2), 5);
        assert_eq!(diff.cursor(), 0);
    }

    #[test]
    fn hunk_jumps_stop_at_the_ends() {
        let mut diff = state();
        let mut seen = Vec::new();
        while diff.next_hunk(5) {
            seen.push(diff.cursor());
        }
        assert_eq!(seen, vec![1, 7, 11]);
        let mut back = Vec::new();
        while diff.prev_hunk(5) {
            back.push(diff.cursor());
        }
        assert_eq!(back, vec![7, 1]);
    }

    #[test]
    fn file_jumps_and_current_file() {
        let mut diff = state();
        assert!(diff.next_file(5));
        assert_eq!((diff.cursor(), diff.current_file()), (10, Some(1)));
        assert!(!diff.next_file(5));
        diff.move_cursor(Move::Down(2), 5);
        assert!(diff.prev_file(5));
        assert_eq!(diff.cursor(), 10);
        assert!(diff.prev_file(5));
        assert_eq!(diff.cursor(), 0);
        assert!(!diff.prev_file(5));
        assert!(!diff.goto_file(7, 5));
    }

    #[test]
    fn empty_diff_never_moves() {
        let mut diff = DiffState::new(Vec::new(), Mode::Split);
        diff.move_cursor(Move::Down(3), 5);
        diff.scroll(Move::Down(3), 5);
        assert!(!diff.next_hunk(5) && !diff.next_file(5));
        assert_eq!(
            (diff.top(), diff.cursor(), diff.current_file()),
            (0, 0, None)
        );
    }
}
