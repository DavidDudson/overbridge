//! The top pane: the panel's buttons on a terminal, the keys and clicks that press them, and the timer that keeps them current.

use std::cell::Cell;
use std::collections::BTreeMap;

use ob_pane::{Flow, Input, Pane as TermPane, Size};
use ob_termtext::flat_line;

use crate::act::{Act, CLEANUP_ARM_MS, activate, open_target, press_cleanup};
use crate::buttons::{Action, Button, PrChange, apply_optimistic, buttons};
use crate::host::{Done, Due, Host, Job};
use crate::layout::{Frame, hit, layout_top, render_top, top_rows_needed};
use crate::model::{AppStatus, PrTarget, Snapshot};

/// How often the pane's timer runs, in ms.
pub const POLL_MS: i64 = 2_000;

/// The least rows the pane asks the multiplexer for.
const MIN_ROWS: usize = 3;

/// How the pane ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Exit {
    /// The back button: the caller shows its own view next.
    Back,
    Quit,
}

/// The top pane of a workspace, or of the explore tab's panel (`panel`, which never refreshes the PR cache).
#[derive(Debug)]
pub struct TopPane<H: Host> {
    host: H,
    ws: String,
    panel: bool,
    snap: Snapshot,
    cursor: usize,
    note: Option<String>,
    /// When Cleanup was first pressed, in ms.
    armed_at: Option<u64>,
    /// When Merge was first pressed, by PR number.
    merge_armed: BTreeMap<u64, u64>,
    /// A PR action is in flight: its answer repaints, so a reload now would put the old state over the optimistic paint.
    holds_reload: bool,
    pane_pressing: bool,
    /// A rebuild is running; what the message row shows once it ends (empty for nothing).
    refreshing: Option<String>,
    last_reload: u64,
    last_refresh: u64,
    wanted_rows: Option<usize>,
    size: Cell<Option<Size>>,
    exit: Exit,
    /// A key pressed from outside the pane asked to close it; the loop reads it through [`TermPane::done`].
    leaving: Option<Exit>,
}

fn moved(key: &str) -> Option<bool> {
    match key {
        "right" | "l" | "tab" => Some(true),
        "left" | "h" | "shift-tab" => Some(false),
        _ => None,
    }
}

impl<H: Host> TopPane<H> {
    /// A pane over `host`; `panel` is the explore tab's, which draws what the host reads and refreshes nothing.
    pub fn new(mut host: H, ws: &str, panel: bool, note: Option<String>) -> Self {
        let snap = host.read().sanitized();
        let now = host.now_ms();
        let mut pane = Self {
            host,
            ws: ws.to_owned(),
            panel,
            snap,
            cursor: 0,
            note: None,
            armed_at: None,
            merge_armed: BTreeMap::new(),
            holds_reload: false,
            pane_pressing: false,
            refreshing: None,
            last_reload: now,
            last_refresh: 0,
            wanted_rows: None,
            size: Cell::new(None),
            exit: Exit::Quit,
            leaving: None,
        };

        pane.refresh(note, false);

        pane
    }

    /// How the pane ended.
    #[must_use]
    pub const fn exit(&self) -> Exit {
        self.exit
    }

    fn shown(&self) -> Snapshot {
        let mut shown = self.snap.clone();

        if let Some(note) = &self.note {
            shown.message = Some(flat_line(note));
        }

        shown
    }

    fn frame(&self, size: Size) -> Frame {
        layout_top(&self.shown(), size.width, size.height)
    }

    fn reload(&mut self) {
        self.last_reload = self.host.now_ms();
        // a PR action is in flight: its answer repaints, and a read now would put the old state over the optimistic paint
        if self.holds_reload {
            return;
        }

        self.snap = self.host.read().sanitized();
        self.clamp();
    }

    fn clamp(&mut self) {
        let count = self
            .size
            .get()
            .map_or(0, |size| self.frame(size).placed.len());

        self.cursor = self.cursor.min(count.saturating_sub(1));
    }

    /// Rebuild the cache and read it; `keep` is a message (an action's result) to leave on the message row afterwards.
    fn refresh(&mut self, keep: Option<String>, force: bool) {
        self.last_refresh = self.host.now_ms();

        if self.panel {
            self.note = keep;
            self.reload();

            return;
        }

        self.note = Some(keep.clone().unwrap_or_else(|| "refreshing…".to_owned()));
        self.refreshing = Some(keep.unwrap_or_default());
        self.host.begin_refresh(force);
    }

    fn finish_refresh(&mut self) {
        let Some(result) = self.host.poll_refresh() else {
            return;
        };
        let keep = self.refreshing.take().filter(|text| !text.is_empty());

        self.note = match result {
            Ok(()) => keep,
            Err(failure) => Some(format!("refresh failed: {failure}")),
        };
        self.reload();
    }

    fn finish_job(&mut self) {
        let Some(done) = self.host.poll() else {
            return;
        };

        if matches!(done.job, Job::Pane(_)) {
            self.pane_pressing = false;

            if !done.ok {
                self.note = Some(done.message);
            }

            return;
        }

        self.finish(done);
    }

    /// A run ended: show what it said, and read the state it changed (a PR action is never answered from the cache).
    fn finish(&mut self, done: Done) {
        let pr_changed = matches!(done.job, Job::Ready { .. } | Job::Merge(_));

        self.holds_reload = false;

        if pr_changed {
            self.refresh(Some(done.message), true);
        } else {
            self.note = Some(done.message);
            self.reload();
        }
    }

    fn fit_rows(&mut self) {
        let Some(size) = self.size.get() else {
            return;
        };
        let needed = top_rows_needed(&self.shown(), size.width).max(MIN_ROWS);

        if self.panel || self.wanted_rows == Some(needed) {
            return;
        }

        // remembered only once it took, so a call that could not (no client attached yet) is made again by the next one
        if self.host.fit_rows(needed) {
            self.wanted_rows = Some(needed);
        }
    }

    fn show_now(&mut self, change: &PrChange) {
        self.snap = apply_optimistic(&self.snap, change);
    }

    fn start(&mut self, job: &Job) {
        if let Err(failure) = self.host.begin(job, &self.snap) {
            self.note = Some(failure.to_string());
            self.holds_reload = false;
        }
    }

    /// Ask the daemon to act on the PR; the message row shows the answer, and the refetch that follows corrects the optimistic paint.
    fn act_on_pr(&mut self, pr: &PrTarget, ready: Option<bool>) -> String {
        let number = pr.number;
        let (change, job, said) = match ready {
            Some(true) => (
                PrChange::Ready {
                    pr: pr.clone(),
                    ready: true,
                },
                Job::Ready {
                    pr: pr.clone(),
                    ready: true,
                },
                format!("marking PR #{number} ready…"),
            ),
            Some(false) => (
                PrChange::Ready {
                    pr: pr.clone(),
                    ready: false,
                },
                Job::Ready {
                    pr: pr.clone(),
                    ready: false,
                },
                format!("moving PR #{number} back to draft…"),
            ),
            None => (
                PrChange::Merge { pr: pr.clone() },
                Job::Merge(pr.clone()),
                format!("merging PR #{number}…"),
            ),
        };

        self.show_now(&change);
        self.holds_reload = true;
        self.start(&job);

        said
    }

    fn press_merge(&mut self, pr: &PrTarget) -> (String, Flow) {
        // the daemon merges one PR; a stack merges in order from its bottom, which a press on one layer must not start
        if pr.stack.len() > 1 {
            return (
                "a stacked PR: merge it from gh stack, the panel merges single PRs only".to_owned(),
                Flow::Stay,
            );
        }

        let press = press_cleanup(
            self.merge_armed.get(&pr.number).copied(),
            self.host.now_ms(),
        );

        match press.armed_at {
            Some(at) => self.merge_armed.insert(pr.number, at),
            None => self.merge_armed.remove(&pr.number),
        };

        if press.confirmed {
            (self.act_on_pr(pr, None), Flow::Stay)
        } else {
            // keys pasted after the arming one must not answer it
            (
                format!(
                    "press Merge again within {}s to merge PR #{}",
                    CLEANUP_ARM_MS / 1_000,
                    pr.number
                ),
                Flow::DropRest,
            )
        }
    }

    fn press_cleanup(&mut self) -> (String, Flow) {
        let press = press_cleanup(self.armed_at, self.host.now_ms());

        self.armed_at = press.armed_at;

        if press.confirmed {
            let said = self
                .host
                .remove()
                .unwrap_or_else(|| format!("removing {}…", self.ws));

            (said, Flow::Stay)
        } else {
            (
                format!(
                    "press Cleanup again within {}s to wipe {}",
                    CLEANUP_ARM_MS / 1_000,
                    self.ws
                ),
                Flow::DropRest,
            )
        }
    }

    fn press_pane(&mut self, job: &Job) {
        // a second press while one is in flight would read the same panes and open or close twice
        if !self.pane_pressing {
            self.pane_pressing = true;
            self.start(job);
        }
    }

    /// Do what `act` says; the message for the message row, if it has one, and whether the rest of the chunk may go on.
    fn carry_out(&mut self, act: Act) -> Option<(String, Flow)> {
        match act {
            Act::Open(url) => self.host.open(&url),
            Act::Spawn(cmd) => {
                if !self.host.spawn(&cmd) {
                    return Some((
                        format!(
                            "{} is not installed",
                            cmd.first().map_or("", String::as_str)
                        ),
                        Flow::Stay,
                    ));
                }
            }
            Act::Start(at) => self.start(&Job::Start(at)),
            Act::Stop(at) => self.start(&Job::Stop(at)),
            Act::Run(at) => self.start(&Job::Run(at)),
            Act::Pane(_) if self.panel => {}
            Act::Pane(pane) => self.press_pane(&Job::Pane(pane)),
            Act::Cleanup => return Some(self.press_cleanup()),
            Act::Ready { pr, ready } => {
                return Some((self.act_on_pr(&pr, Some(ready)), Flow::Stay));
            }
            Act::Merge(pr) => return Some(self.press_merge(&pr)),
            Act::Back => self.exit = Exit::Back,
        }

        None
    }

    fn act(&mut self, button: &Button) -> Flow {
        self.holds_reload = false;

        let Some(act) = activate(button, &self.snap) else {
            return Flow::Stay;
        };
        let leaving = act == Act::Back;
        let flow = self.carry_out(act).map_or(Flow::Stay, |(note, said)| {
            self.note = Some(note);

            said
        });

        if leaving {
            self.leaving = Some(self.exit);

            return Flow::Quit;
        }

        if !self.holds_reload {
            self.reload();
        }

        flow
    }

    fn open_current(&mut self, current: Option<&Button>) {
        match current.and_then(|button| open_target(button, &self.snap)) {
            Some(url) => self.host.open(&url),
            None => self.note = Some("select a running app to open it".to_owned()),
        }
    }

    fn show_log(&mut self, current: Option<&Button>) {
        let app = current.and_then(|button| match button.action {
            Action::App(at) => self
                .snap
                .apps
                .get(at)
                .filter(|app| app.status != AppStatus::Stopped),
            Action::Link(_)
            | Action::Editor { .. }
            | Action::Pane(_)
            | Action::Ready(_)
            | Action::Merge(_)
            | Action::Cleanup
            | Action::Back
            | Action::Custom(_) => None,
        });
        let app = app.cloned();

        self.note = Some(match app {
            Some(found) => self.host.last_log(&found),
            None => "select an app to see its log".to_owned(),
        });
    }

    /// The keys pressed from outside the pane, until one closes it or arms a confirmation.
    fn press_all(&mut self, size: Size) {
        for key in self.host.presses() {
            if matches!(self.press(&key, size), Flow::Quit | Flow::DropRest) {
                break;
            }
        }
    }

    /// One key, from the terminal or pressed from outside the pane.
    fn press(&mut self, key: &str, size: Size) -> Flow {
        self.note = None;

        if key == "q" || key == "ctrl-c" {
            self.leaving = Some(Exit::Quit);

            return Flow::Quit;
        }

        let list = buttons(&self.snap);
        let frame = self.frame(size);
        let by_key = frame.placed.iter().position(|item| {
            list.get(item.button)
                .and_then(|button| button.key)
                .is_some_and(|letter| key.chars().eq(std::iter::once(letter)))
        });
        let current = |at: usize| frame.placed.get(at).and_then(|item| list.get(item.button));

        if let Some(at) = by_key {
            self.cursor = at;

            return current(at).map_or(Flow::Stay, |button| self.act(button));
        }

        if let Some(forward) = moved(key) {
            let count = frame.placed.len();

            self.cursor = if count == 0 {
                0
            } else if forward {
                self.cursor
                    .saturating_add(1)
                    .checked_rem(count)
                    .unwrap_or(0)
            } else {
                self.cursor
                    .saturating_add(count)
                    .saturating_sub(1)
                    .checked_rem(count)
                    .unwrap_or(0)
            };

            return Flow::Stay;
        }

        match key {
            "enter" | " " => current(self.cursor).map_or(Flow::Stay, |button| self.act(button)),
            "r" => {
                self.refresh(None, true);

                Flow::Stay
            }
            "o" => {
                self.open_current(current(self.cursor));

                Flow::Stay
            }
            "L" => {
                self.show_log(current(self.cursor));

                Flow::Stay
            }
            _ => Flow::Stay,
        }
    }
}

impl<H: Host> TermPane for TopPane<H> {
    fn render(&self, size: Size) -> Vec<String> {
        self.size.set(Some(size));

        let list = buttons(&self.shown());

        render_top(&self.frame(size), &list, self.cursor)
    }

    fn on_input(&mut self, input: &Input, size: Size) -> Flow {
        self.size.set(Some(size));

        let flow = match input {
            Input::Key(key) => self.press(key, size),
            Input::Click { col, row } => {
                let frame = self.frame(size);
                let list = buttons(&self.snap);
                let at = i64::try_from(*col)
                    .ok()
                    .and_then(|column| hit(&frame, column, *row));

                match at.and_then(|found| frame.placed.get(found).map(|item| (found, item.button)))
                {
                    Some((found, index)) => {
                        self.cursor = found;

                        list.get(index)
                            .map_or(Flow::Stay, |button| self.act(button))
                    }
                    None => Flow::Stay,
                }
            }
        };

        self.fit_rows();

        flow
    }

    fn work(&mut self) {}

    fn tick(&mut self) {
        self.finish_refresh();
        self.finish_job();

        // keys pressed from outside wait for the first draw, which says how big the pane is
        if let Some(size) = self.size.get() {
            self.press_all(size);
        }

        match self.host.due(self.last_reload, self.last_refresh) {
            Due::Refresh if !self.panel && self.refreshing.is_none() => self.refresh(None, false),
            Due::Refresh | Due::Reload => self.reload(),
            Due::Idle => {}
        }

        self.fit_rows();
    }

    fn woken(&mut self) {
        self.reload();
        self.tick();
    }

    fn done(&self) -> bool {
        self.leaving.is_some()
    }
}
