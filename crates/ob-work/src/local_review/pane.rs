//! The local review pane's controller: the list, the review of one workspace and what each key asks of the world. The world is behind `Host` and runs between two frames.

use std::collections::{BTreeMap, HashMap};

use ob_diffview::{SHIP_PROMPT, change_request};
use ob_proto::gui::ReviewRow;
use ob_termtext::plural;

use super::list::{self, Fault, ListView};
use super::step::{Act, Ctx, Frame, Head, Item, Ui, body_height, notes_in, screen, step};
use crate::tty::input::Input;

/// What the pane asks of the world.
pub(super) trait Host {
    /// The rows of the list now, or why `state.json` cannot be read.
    fn rows(&self) -> Result<Vec<ReviewRow>, Fault>;
    /// The heads and the time of the workspace's mark.
    fn mark(&self, ws: &str) -> Option<(BTreeMap<String, String>, String)>;
    /// The chunks of the branch diff of a workspace.
    fn load(&self, ws: &str) -> Vec<Item>;
    /// Runs one job; the empty string when it worked, else `error: ...`.
    fn run(&self, job: &Job) -> String;
    /// The time now, in milliseconds.
    fn now_ms(&self) -> i64;
}

/// What the loop runs between two frames.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum Job {
    /// `thaw <ws>`.
    Thaw(String),
    /// Record the approval, so every list drops the review.
    Approved { ws: String, since: String },
    /// Take the workspace's local-review mark back.
    Clear(String),
    /// Type `text` into the workspace, or thaw it with `text` as the prompt when it is iceboxed.
    Deliver {
        ws: String,
        text: String,
        iceboxed: bool,
        after: After,
    },
}

/// What a delivery that worked changes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum After {
    Approve { at: Option<String> },
    Send { keys: Vec<String> },
}

struct Review {
    row: ReviewRow,
    heads: Option<BTreeMap<String, String>>,
    items: Vec<Item>,
    ui: Ui,
    notice: String,
}

pub(super) struct Pane<H: Host> {
    host: H,
    rows: Vec<ReviewRow>,
    selected: usize,
    offset: usize,
    notice: String,
    fault: String,
    review: Option<Review>,
    height: usize,
    job: Option<Job>,
    kept: HashMap<String, BTreeMap<String, String>>,
    approved: HashMap<String, String>,
}

impl<H: Host> Pane<H> {
    pub(super) fn new(host: H) -> Self {
        Self {
            host,
            rows: Vec::new(),
            selected: 0,
            offset: 0,
            notice: String::new(),
            fault: String::new(),
            review: None,
            height: 24,
            job: None,
            kept: HashMap::new(),
            approved: HashMap::new(),
        }
    }

    pub(super) fn reload(&mut self) {
        let chosen = self.rows.get(self.selected).map(|row| row.ws.clone());

        match self.host.rows() {
            Err(fault) => self.fault = fault.to_string(),
            Ok(rows) => {
                self.fault.clear();
                self.rows = rows
                    .into_iter()
                    .filter(|row| self.approved.get(&row.ws).is_none_or(|at| *at != row.since))
                    .collect();

                if let Some(moved) =
                    chosen.and_then(|ws| self.rows.iter().position(|row| row.ws == ws))
                {
                    self.selected = moved;
                }
            }
        }
    }

    /// Whether a key asked for a job; the loop draws first, so its notice shows while it runs.
    pub(super) const fn take_job_pending(&self) -> bool {
        self.job.is_some()
    }

    fn open(&mut self, row: &ReviewRow) {
        let items = self.host.load(&row.ws);
        let heads = self.host.mark(&row.ws).map(|(heads, _)| heads);

        self.review = Some(Review {
            row: row.clone(),
            heads,
            items,
            ui: Ui::new(self.kept.get(&row.ws).cloned().unwrap_or_default()),
            notice: String::new(),
        });
    }

    fn leave(&mut self) {
        if let Some(review) = self.review.take() {
            self.kept.insert(review.row.ws, review.ui.notes);
        }
    }

    fn still_current(&self, review: &Review) -> bool {
        let now = self.host.mark(&review.row.ws).map(|(heads, _)| heads);

        self.rows.iter().any(|row| row.ws == review.row.ws)
            && now.is_some()
            && review.heads.is_some()
            && now == review.heads
    }

    fn deliver(&mut self, text: String, after: After) {
        let Some(review) = self.review.as_mut() else {
            return;
        };

        review.notice = format!("sending to {}…", review.row.ws);
        self.job = Some(Job::Deliver {
            ws: review.row.ws.clone(),
            text,
            iceboxed: review.row.iceboxed,
            after,
        });
    }

    fn approve(&mut self) {
        self.reload();

        let Some(review) = self.review.as_ref() else {
            return;
        };
        let ws = review.row.ws.clone();

        if !self.still_current(review) {
            if let Some(open) = self.review.as_mut() {
                open.notice = format!(
                    "{ws} changed since this review opened (a commit, PR or cleared mark). Press r to refresh the diff"
                );
            }

            return;
        }

        let at = self.host.mark(&ws).map(|(_, at)| at);

        self.deliver(SHIP_PROMPT.to_owned(), After::Approve { at });
    }

    fn send(&mut self) {
        let Some(review) = self.review.as_ref() else {
            return;
        };
        let notes = notes_in(&review.ui, &review.items);
        let keys = notes.iter().map(|ask| ask.chunk.key()).collect();

        self.deliver(change_request(&notes), After::Send { keys });
    }

    fn review_input(&mut self, input: &Input) {
        if self.job.is_some() {
            return;
        }

        let Some(review) = self.review.as_mut() else {
            return;
        };
        let height = body_height(
            &review.ui,
            &review.items,
            &review.row.risks,
            &Head {
                ws: &review.row.ws,
                summary: &review.row.summary,
            },
            self.height,
        );
        let ctx = Ctx {
            items: &review.items,
            risks: &review.row.risks,
            height,
        };
        let next = step(&review.ui, input, &ctx);

        review.ui = next.ui;
        review.notice = next.notice.unwrap_or_default();

        match next.act {
            Act::None => {}
            Act::Back => self.leave(),
            Act::Reload => {
                let row = review.row.clone();

                self.kept.insert(row.ws.clone(), review.ui.notes.clone());
                self.open(&row);
            }
            Act::Send => self.send(),
            Act::Approve => self.approve(),
        }
    }

    fn thaw(&mut self, chosen: Option<ReviewRow>) {
        let Some(row) = chosen else {
            return;
        };

        if row.iceboxed {
            self.notice = format!("thawing {}…", row.ws);
            self.job = Some(Job::Thaw(row.ws));
        } else {
            self.notice = format!("{} is not iceboxed. Its tab is open", row.ws);
        }
    }

    fn list_key(&mut self, key: &str) {
        if self.job.is_some() {
            return;
        }

        self.notice.clear();

        let last = self.rows.len().saturating_sub(1);
        let chosen = self.rows.get(self.selected).cloned();

        match key {
            "j" | "down" => self.selected = self.selected.saturating_add(1).min(last),
            "k" | "up" => self.selected = self.selected.saturating_sub(1),
            "g" => self.selected = 0,
            "G" => self.selected = last,
            "enter" => {
                if let Some(row) = chosen {
                    self.open(&row);
                }
            }
            "z" => self.thaw(chosen),
            "d" => {
                if let Some(row) = chosen {
                    self.job = Some(Job::Clear(row.ws));
                }
            }
            "r" => self.reload(),
            _ => {}
        }
    }

    /// Whether the key is the list's quit.
    pub(super) fn quits(&self, input: &Input) -> bool {
        self.review.is_none() && matches!(input, Input::Key(key) if key == "q" || key == "ctrl-c")
    }

    pub(super) fn input(&mut self, input: &Input) {
        if self.review.is_some() {
            self.review_input(input);

            return;
        }

        match input {
            Input::Key(key) => self.list_key(key),
            Input::Wheel(lines) => {
                let last = self.rows.len().saturating_sub(1);

                self.selected = if *lines > 0 {
                    self.selected.saturating_add(1).min(last)
                } else {
                    self.selected.saturating_sub(1)
                };
            }
            Input::Click { .. } | Input::Drag { .. } | Input::Release { .. } | Input::Paste(_) => {}
        }
    }

    /// Runs the job a key asked for and takes its result.
    pub(super) fn settle(&mut self) {
        let Some(job) = self.job.take() else {
            return;
        };
        let result = self.host.run(&job);

        match job {
            Job::Thaw(_) | Job::Approved { .. } => self.notice = result,
            Job::Clear(_) => {
                self.notice = result;
                self.reload();
            }
            Job::Deliver { ws, after, .. } => self.delivered(&ws, &after, &result),
        }

        self.reload();
    }

    fn delivered(&mut self, ws: &str, after: &After, error: &str) {
        let ok = error.is_empty();
        let done = match after {
            After::Approve { .. } => String::new(),
            After::Send { keys } => format!("sent {} to {ws}", plural(keys.len(), "note")),
        };

        if let Some(review) = self.review.as_mut() {
            review.notice = if ok { done } else { error.to_owned() };
        }

        if !ok {
            return;
        }

        match after {
            After::Approve { at } => {
                let since = at.clone().unwrap_or_default();
                let unhidden = self.host.run(&Job::Approved {
                    ws: ws.to_owned(),
                    since: since.clone(),
                });

                self.approved.insert(ws.to_owned(), since);
                self.notice = if unhidden.is_empty() {
                    format!("approved: {ws} runs {SHIP_PROMPT}")
                } else {
                    format!("approved, but the review still shows: {unhidden}")
                };
                self.review = None;
            }
            After::Send { keys } => {
                if let Some(review) = self.review.as_mut() {
                    review.ui.notes.retain(|key, _| !keys.contains(key));
                    review.row.iceboxed = false;
                    self.kept.insert(ws.to_owned(), review.ui.notes.clone());
                }
            }
        }
    }

    /// The screen, `width` columns by `height` rows.
    pub(super) fn lines(&mut self, height: usize, width: usize) -> Vec<String> {
        self.height = height;

        if let Some(review) = &self.review {
            return screen(
                &review.ui,
                &review.items,
                &review.row.risks,
                &Head {
                    ws: &review.row.ws,
                    summary: &review.row.summary,
                },
                &Frame {
                    size: (width, height),
                    notice: &review.notice,
                },
            );
        }

        self.selected = self.selected.min(self.rows.len().saturating_sub(1));
        let body = height.saturating_sub(list::CHROME).max(1);

        if self.selected < self.offset {
            self.offset = self.selected;
        }

        if self.selected >= self.offset.saturating_add(body) {
            self.offset = self.selected.saturating_add(1).saturating_sub(body);
        }

        let message = if self.job.is_none() && !self.fault.is_empty() {
            format!("error: {}", self.fault)
        } else {
            self.notice.clone()
        };

        list::render(
            &self.rows,
            &ListView {
                selected: self.selected,
                offset: self.offset,
                height,
                width,
                message: &message,
                now_ms: self.host.now_ms(),
            },
        )
    }
}
