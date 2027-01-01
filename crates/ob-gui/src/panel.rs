use std::collections::HashMap;
use std::time::{Duration, Instant};

use ob_diff::{FileDiff, parse_diff};
use ob_gui_api::Theme;
use ob_gui_diff::{FileFocus, RepoSection};
use ob_gui_diff_gpui::DiffPane;
use ob_proto::gui::{DiffPanel, RepoDiff};

use crate::diffs::{focus_of, pane_config};

pub(crate) const IDLE: Duration = Duration::from_secs(30);
pub(crate) const TICK: Duration = Duration::from_millis(250);
const TOUCH: Duration = Duration::from_secs(2);

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Open {
    pub(crate) ws: String,
    pub(crate) title: String,
    pub(crate) note: Option<String>,
    pub(crate) added: usize,
    pub(crate) removed: usize,
    pub(crate) seq: u64,
    idle_from: Instant,
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Change {
    None,
    Reread,
    Opened,
    Retargeted,
    Closed(Open),
}

#[derive(Debug, Default)]
pub(crate) struct PanelState {
    open: Option<Open>,
    dismissed: HashMap<String, u64>,
    unsent: bool,
    sent_at: Option<Instant>,
}

fn changed_lines(repos: &[RepoDiff]) -> (usize, usize) {
    let mut counts = (0_usize, 0_usize);
    for repo in repos {
        let mut inside = false;
        for line in repo.diff.lines() {
            if line.starts_with("diff --git ") {
                inside = false;
            } else if line.starts_with("@@") {
                inside = true;
            } else if inside && line.starts_with('+') {
                counts.0 = counts.0.saturating_add(1);
            } else if inside && line.starts_with('-') {
                counts.1 = counts.1.saturating_add(1);
            }
        }
    }

    counts
}

impl PanelState {
    pub(crate) fn open(&self, ws: &str) -> Option<&Open> {
        self.open.as_ref().filter(|open| open.ws == ws)
    }

    pub(crate) const fn current(&self) -> Option<&Open> {
        self.open.as_ref()
    }

    pub(crate) fn apply(&mut self, ws: &str, panel: &DiffPanel, now: Instant) -> Change {
        if !panel.open {
            return if self.open(ws).is_some() {
                self.open.take().map_or(Change::None, Change::Closed)
            } else {
                Change::None
            };
        }
        if self.dismissed.get(ws).is_some_and(|seq| panel.seq <= *seq) {
            return Change::None;
        }
        let before = self.open(ws);
        let kept = before.filter(|open| open.seq == panel.seq);
        let change = match before {
            None => Change::Opened,
            Some(open) if open.seq == panel.seq => Change::Reread,
            Some(_) => Change::Retargeted,
        };
        let fresh = kept.is_none();
        let idle_from = kept.map_or(now, |open| open.idle_from);
        if fresh {
            self.unsent = false;
            self.sent_at = None;
        }
        let (added, removed) = changed_lines(&panel.repos);
        self.open = Some(Open {
            ws: ws.to_owned(),
            title: panel.title.clone(),
            note: panel.note.clone(),
            added,
            removed,
            seq: panel.seq,
            idle_from,
        });

        change
    }

    pub(crate) fn dismiss(&mut self) -> Option<Open> {
        let open = self.open.take()?;
        self.dismissed.insert(open.ws.clone(), open.seq);

        Some(open)
    }

    pub(crate) const fn touch(&mut self, now: Instant) {
        if let Some(open) = &mut self.open {
            open.idle_from = now;
            self.unsent = true;
        }
    }

    pub(crate) fn due_touch(&mut self, now: Instant) -> Option<(String, u64)> {
        let waiting = self
            .sent_at
            .is_some_and(|at| now.saturating_duration_since(at) < TOUCH);
        if !self.unsent || waiting {
            return None;
        }
        let open = self.open.as_ref()?;
        self.unsent = false;
        self.sent_at = Some(now);

        Some((open.ws.clone(), open.seq))
    }

    pub(crate) fn restore(&mut self, ws: &str, seq: u64) {
        if self.dismissed.get(ws) == Some(&seq) {
            self.dismissed.remove(ws);
        }
    }

    pub(crate) fn left(&self, now: Instant) -> f32 {
        self.open.as_ref().map_or(0.0, |open| {
            let idle = now.saturating_duration_since(open.idle_from);
            IDLE.saturating_sub(idle).as_secs_f32() / IDLE.as_secs_f32()
        })
    }

    pub(crate) fn expired(&self, now: Instant) -> bool {
        self.open
            .as_ref()
            .is_some_and(|open| now.saturating_duration_since(open.idle_from) >= IDLE)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Keyboard {
    Take,
    Return,
}

/// Draws `repos` in a pane that can only be read, making it on the first read.
pub(crate) fn fill_read_only(pane: &mut Option<DiffPane>, read: &[RepoDiff], theme: &Theme) {
    let mut files: Vec<FileDiff> = Vec::new();
    let mut focus: Vec<Option<FileFocus>> = Vec::new();
    let mut repos = Vec::new();
    for repo in read {
        let (parsed, error) = match parse_diff(&repo.diff) {
            Ok(parsed) => (parsed, repo.error.clone()),
            Err(error) => (Vec::new(), Some(error.to_string())),
        };
        focus.extend(focus_of(&parsed, repo.notes.clone()));
        repos.push(RepoSection {
            name: repo.repo.clone(),
            error,
            files: parsed.len(),
            head: None,
            index: None,
        });
        files.extend(parsed);
    }
    let pane = pane
        .get_or_insert_with(|| DiffPane::new(Vec::new(), theme.clone(), pane_config()).read_only());
    pane.expect_repos(&repos);
    pane.refresh_in_place(files, focus);
    pane.set_repos(repos);
}

#[derive(Default)]
pub(crate) struct Panel {
    pub(crate) state: PanelState,
    pub(crate) pane: Option<DiffPane>,
    pub(crate) keyboard: Option<Keyboard>,
    pub(crate) ticking: Option<gpui::Task<()>>,
    pub(crate) last: Option<DiffPanel>,
}

impl Panel {
    /// Reloads the pane it holds, which keeps the reader's place; `clear` first for another panel.
    /// False when the pane already shows this read.
    pub(crate) fn fill(&mut self, read: &DiffPanel, theme: &Theme) -> bool {
        if self.pane.is_some() && self.last.as_ref() == Some(read) {
            return false;
        }
        self.last = Some(read.clone());
        fill_read_only(&mut self.pane, &read.repos, theme);
        true
    }

    pub(crate) fn clear(&mut self) {
        self.pane = None;
        self.ticking = None;
    }
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;

    use ob_gui_api::{Key, Modifiers, Pane as _};

    use super::*;

    fn panel(seq: u64, open: bool) -> DiffPanel {
        DiffPanel {
            seq,
            open,
            title: format!("t{seq}"),
            ..DiffPanel::default()
        }
    }

    fn after(start: Instant, secs: u64) -> Instant {
        start
            .checked_add(Duration::from_secs(secs))
            .expect("in range")
    }

    fn diffs(paths: &[&str]) -> DiffPanel {
        let hunks = "@@ -1 +1 @@\n-a\n+b\n@@ -9 +9 @@\n-c\n+d\n";
        let diff = paths.iter().fold(String::new(), |diff, path| {
            diff + &format!("diff --git a/{path} b/{path}\n--- a/{path}\n+++ b/{path}\n{hunks}")
        });
        DiffPanel {
            repos: vec![RepoDiff {
                repo: "app".to_owned(),
                diff,
                base: None,
                notes: None,
                index: None,
                error: None,
            }],
            ..panel(1, true)
        }
    }

    #[test]
    fn a_re_read_keeps_the_readers_place_and_layout() {
        let mut shown = Panel::default();
        shown.fill(&diffs(&["b.rs"]), &Theme::darcula());
        let pane = shown.pane.as_mut().expect("a pane");
        for name in ["n", "m"] {
            pane.key(&Key {
                name: name.to_owned(),
                modifiers: Modifiers::NONE,
            });
        }
        let place = |pane: &DiffPane| {
            let state = pane.state();
            let path = state
                .current_file()
                .and_then(|at| state.files().get(at))
                .map(|file| file.path.clone());
            (path, state.cursor_hunk_patch(), state.mode())
        };
        let before = place(pane);

        shown.fill(&diffs(&["a.rs", "b.rs"]), &Theme::darcula());

        let pane = shown.pane.as_ref().expect("a pane");
        assert_eq!((pane.state().files().len(), place(pane)), (2, before));
    }

    #[test]
    fn only_a_changed_read_redraws() {
        let mut shown = Panel::default();

        let drawn = [&["b.rs"][..], &["b.rs"], &["a.rs"]]
            .map(|paths| shown.fill(&diffs(paths), &Theme::darcula()));

        assert_eq!(drawn, [true, false, true]);
    }

    #[test]
    fn a_panel_opens_retargets_and_closes_with_the_server() {
        let start = Instant::now();
        let mut state = PanelState::default();

        let seen = [
            panel(1, true),
            panel(1, true),
            panel(2, true),
            panel(3, false),
        ]
        .map(|read| match state.apply("w", &read, start) {
            Change::None => "none",
            Change::Reread => "reread",
            Change::Opened => "opened",
            Change::Retargeted => "retargeted",
            Change::Closed(_) => "closed",
        });

        assert_eq!(seen, ["opened", "reread", "retargeted", "closed"]);
    }

    #[test]
    fn thirty_idle_seconds_expire_it_and_a_key_starts_them_again() {
        let start = Instant::now();
        let mut state = PanelState::default();
        state.apply("w", &panel(1, true), start);

        let before = (
            state.expired(after(start, 29)),
            state.left(after(start, 15)),
        );
        state.touch(after(start, 29));

        assert_eq!(
            (
                before,
                state.expired(after(start, 58)),
                state.expired(after(start, 59))
            ),
            ((false, 0.5), false, true)
        );
    }

    #[test]
    fn a_dismissed_panel_stays_shut_until_the_next_press() {
        let start = Instant::now();
        let mut state = PanelState::default();
        state.apply("w", &panel(1, true), start);
        state.dismiss();

        let again = state.apply("w", &panel(1, true), start);
        let next = state.apply("w", &panel(3, true), start);

        assert_eq!((again, next), (Change::None, Change::Opened));
    }

    #[test]
    fn input_is_reported_once_per_interval_and_a_failed_close_can_reopen() {
        let start = Instant::now();
        let mut state = PanelState::default();
        state.apply("w", &panel(1, true), start);

        let quiet = state.due_touch(start);
        state.touch(start);
        let first = state.due_touch(start);
        state.touch(after(start, 1));
        let early = state.due_touch(after(start, 1));
        let later = state.due_touch(after(start, 2));
        state.dismiss();
        state.restore("w", 1);

        let sent = Some(("w".to_owned(), 1));
        assert_eq!(
            (quiet, first, early, later),
            (None, sent.clone(), None, sent)
        );
        assert_eq!(state.apply("w", &panel(1, true), start), Change::Opened);
    }

    #[test]
    fn only_hunk_lines_are_counted() {
        let repo = RepoDiff {
            repo: "r".to_owned(),
            diff: "diff --git a/a b/a\n--- a/a\n+++ b/a\n@@ -1 +1,2 @@\n-x\n+y\n+z\n".to_owned(),
            base: None,
            notes: None,
            index: None,
            error: None,
        };

        assert_eq!(changed_lines(&[repo]), (2, 1));
    }
}
