use ob_shellview::Vocabulary;
use std::collections::BTreeMap;

use ob_gui_api::{Key, KeyOutcome, Modifiers, Token, key_name};
use ob_proto::gui::{
    EnvStatus, HeldChange, HeldCheck, HeldFinding, HeldFindings, HeldReview, ReviewAsk, ReviewDraft,
};
use serde_json::Value;

use crate::call::{
    ActionCall, review_ask_call, review_draft_call, review_summary_call, review_toggle_call,
};
use crate::check_icon::CheckIcon;
use crate::fetch::Fetch;
use crate::finish::{Finish, FinishAs, Sending};
use crate::key::ViewKey;
use crate::lines::{Mark, Span, ViewLine};
use crate::slot::Slot;

/// The call in flight, if any.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Sent {
    #[default]
    Nothing,
    Other,
    /// Its success clears the box.
    Text,
}

/// The line of the diff in view that a comment would be on.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Spot {
    pub file: String,
    pub line: u64,
    /// On the removed side.
    pub left: bool,
    /// The first line of the thread under the cursor, which a new comment starts by quoting.
    pub quote: Option<String>,
}

/// The code of the row the list's cursor is on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Picked<'a> {
    pub review: &'a HeldReview,
    pub file: &'a str,
    /// Counted on the held head.
    pub lines: Option<(u64, u64)>,
}

/// What the finish bar under the diff shows.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Bar {
    pub counts: String,
    /// The overall comment that would be sent.
    pub overall: Option<String>,
    pub status: Vec<ViewLine>,
    /// Whether "Send anyway" is ticked, where a send needs it.
    pub force: Option<bool>,
    /// The way picked by key, which Enter then submits.
    pub chosen: Option<FinishAs>,
    /// Each way to finish and whether it can be submitted now.
    pub choices: [(FinishAs, bool); 4],
}

/// A review the user is being asked to send.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Submission {
    ws: String,
    title: String,
    message: String,
    verdict: FinishAs,
    call: ActionCall,
}

impl Submission {
    #[must_use]
    pub fn title(&self) -> &str {
        &self.title
    }

    #[must_use]
    pub fn message(&self) -> &str {
        &self.message
    }
}

fn counted(count: usize, word: &str) -> String {
    let plural = if count == 1 { "" } else { "s" };
    format!("{count} {word}{plural}")
}

/// What the box is writing.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Writing {
    Question,
    /// The line, and the PR head of the diff it is on.
    Comment(Spot, Option<String>),
    /// The finding's id, and the time of the hold it was read from.
    FromFinding(u64, String),
    Edit(u64),
    Summary,
}

#[derive(Debug, Default)]
pub struct HeldPane {
    ws: Option<String>,
    review: Slot<HeldReview>,
    cursor: usize,
    focused: bool,
    stale: bool,
    call: Option<ActionCall>,
    sent: Sent,
    refused: Option<String>,
    finish: Finish,
    /// The text Finish screen is over the list.
    finishing: bool,
    /// What is being typed.
    typing: Option<(Writing, String)>,
    place: Option<(String, Option<u64>)>,
    spot: Option<Spot>,
    /// The comments of the pending GitHub review, which finishing submits too.
    pending: usize,
    in_flight: BTreeMap<String, Sending>,
}

impl HeldPane {
    pub fn want(&mut self, ws: Option<&str>) -> Option<ViewKey> {
        if self.ws.as_deref() != ws {
            let in_flight = std::mem::take(&mut self.in_flight);
            *self = Self {
                ws: ws.map(str::to_owned),
                stale: true,
                finish: ws
                    .and_then(|ws| in_flight.get(ws))
                    .map_or_else(Finish::default, |sending| Finish::waiting(*sending)),
                in_flight,
                ..Self::default()
            };
        }

        std::mem::take(&mut self.stale)
            .then(|| self.ws.clone().map(ViewKey::Held))
            .flatten()
    }

    pub const fn stale(&mut self) {
        self.stale = true;
    }

    pub fn changed(&mut self, ws: &str) -> bool {
        let shown = self.ws.as_deref() == Some(ws);
        self.stale |= shown;

        shown
    }

    pub fn apply(&mut self, ws: &str, fetch: &dyn Fetch) -> bool {
        if self.ws.as_deref() != Some(ws) {
            return false;
        }
        let changed = self.review.refresh(fetch, &ViewKey::Held(ws.to_owned()));
        // A failed send may be tried again once the review has been read since.
        let retried = self.review.error().is_none() && self.finish.reread();
        self.cursor = self.cursor.min(self.rows().saturating_sub(1));

        changed || retried
    }

    #[must_use]
    pub const fn model(&self) -> Option<&HeldReview> {
        self.review.model()
    }

    pub const fn take_call(&mut self) -> Option<ActionCall> {
        self.call.take()
    }

    pub fn posted(&mut self, result: &Result<String, String>) {
        let sent = std::mem::take(&mut self.sent);
        if sent != Sent::Nothing {
            if sent == Sent::Text && result.is_ok() {
                self.typing = None;
            }
            self.refused = result.as_ref().err().cloned();
            self.stale = true;
        }
    }

    pub fn finished(&mut self, ws: &str, result: &Result<String, String>) {
        self.in_flight.remove(ws);
        if self.ws.as_deref() == Some(ws) {
            self.finish.posted(result);
            self.stale = true;
        }
    }

    /// The finish bar under the diff; none until the review is read.
    #[must_use]
    pub fn bar(&self) -> Option<Bar> {
        let review = self.review.model()?;
        let held = review.held.as_ref();
        let replaced = |id| review.drafts.iter().any(|draft| draft.finding == Some(id));
        let sent = held.map(|held| {
            let kept = held
                .findings
                .iter()
                .filter(|found| found.send && !replaced(found.id));
            counted(kept.count(), "finding")
        });
        let counts = sent
            .into_iter()
            .chain(self.comment_counts(review))
            .collect::<Vec<_>>();
        let overall = review
            .summary
            .as_deref()
            .or_else(|| held.map(|held| held.summary.as_str()))
            .filter(|text| !text.is_empty())
            .map(clean);
        let status = self
            .finish
            .status(review)
            .into_iter()
            .chain(self.finishing.then(|| self.finish.hint(review)).flatten())
            .chain(review.summary_asked.then(|| {
                ViewLine::plain(
                    "The agent is writing the overall comment\u{2026}",
                    Token::InkMuted,
                )
            }))
            .chain(self.refused.as_deref().map(ViewLine::fault))
            .collect();

        Some(Bar {
            counts: if counts.is_empty() {
                "Nothing to send yet".to_owned()
            } else {
                format!("To send: {}", counts.join(", "))
            },
            overall,
            status,
            force: self.finish.force(review),
            chosen: self
                .finishing
                .then(|| self.finish.current(review))
                .flatten(),
            choices: FinishAs::ALL.map(|verdict| {
                let idle = self.sent == Sent::Nothing;
                (verdict, idle && self.finish.takes(verdict, review))
            }),
        })
    }

    fn comment_counts(&self, review: &HeldReview) -> impl Iterator<Item = String> {
        let drafts = (!review.drafts.is_empty()).then(|| counted(review.drafts.len(), "comment"));
        let pending = (self.pending > 0).then(|| counted(self.pending, "pending comment"));

        drafts.into_iter().chain(pending)
    }

    /// What submitting `verdict` would send now, to hold while the user is asked.
    #[must_use]
    pub fn submission(&self, verdict: FinishAs) -> Option<Submission> {
        let ws = self.ws.clone().filter(|_| self.sent == Sent::Nothing)?;
        let review = self.review.model()?;
        let call = self.finish.call(verdict, review)?;
        let message = match verdict {
            FinishAs::Dismiss => "This removes the review workspace.".to_owned(),
            FinishAs::Approve => {
                let also = self.comment_counts(review).collect::<Vec<_>>();
                let also = (!also.is_empty()).then(|| format!(" Also sends {}.", also.join(", ")));
                format!(
                    "Sends it to GitHub as you. The findings are left out.{}",
                    also.unwrap_or_default()
                )
            }
            FinishAs::Comment | FinishAs::RequestChanges => {
                format!("Sends it to GitHub as you. {}.", self.bar()?.counts)
            }
        };

        Some(Submission {
            title: format!("{} {}#{}?", verdict.label(), clean(&review.slug), review.pr),
            message,
            ws,
            verdict,
            call,
        })
    }

    /// Sends what the user confirmed, unless that review is already being sent.
    pub fn send_submission(&mut self, submission: Submission) {
        let Submission {
            ws, verdict, call, ..
        } = submission;
        if self.sent != Sent::Nothing || self.in_flight.contains_key(&ws) {
            return;
        }
        if self.ws.as_ref() == Some(&ws) {
            self.finish.sent(verdict);
        }
        let sending = match verdict {
            FinishAs::Dismiss => Sending::Dismiss,
            FinishAs::Comment | FinishAs::Approve | FinishAs::RequestChanges => Sending::Review,
        };
        self.in_flight.insert(ws, sending);
        self.call = Some(call);
    }

    pub fn toggle_force(&mut self) {
        if let Some(review) = self.review.model() {
            self.finish.toggle_force(review);
        }
    }

    /// Opens the box on the overall comment.
    pub fn write_overall(&mut self) {
        if self.typing.is_none() {
            self.overall();
        }
    }

    pub fn write_it_for_me(&mut self) {
        self.ask_agent_to_write();
    }

    /// A send outlives the selection, so the review shows it when picked again.
    fn track_send(&mut self) {
        if self.call.is_some()
            && let Some(ws) = &self.ws
            && let Some(sending) = self.finish.sending()
        {
            self.in_flight.insert(ws.clone(), sending);
        }
    }

    fn held(&self) -> Option<&HeldFindings> {
        self.review.model()?.held.as_ref()
    }

    fn findings(&self) -> &[HeldFinding] {
        self.held().map_or(&[], |held| held.findings.as_slice())
    }

    fn drafts(&self) -> &[ReviewDraft] {
        self.review
            .model()
            .map_or(&[], |review| review.drafts.as_slice())
    }

    fn changes(&self) -> &[HeldChange] {
        self.held().map_or(&[], |held| held.changes.as_slice())
    }

    /// The key changes, the findings and then the user's comments, which one cursor walks.
    fn rows(&self) -> usize {
        self.changes()
            .len()
            .saturating_add(self.findings().len())
            .saturating_add(self.drafts().len())
    }

    /// Where the cursor is among the findings.
    fn finding_at(&self) -> Option<usize> {
        self.cursor.checked_sub(self.changes().len())
    }

    fn picked_finding(&self) -> Option<&HeldFinding> {
        self.finding_at()
            .and_then(|at| self.findings().get(at))
            .filter(|_| self.focused)
    }

    fn picked_draft(&self) -> Option<&ReviewDraft> {
        self.finding_at()
            .and_then(|at| at.checked_sub(self.findings().len()))
            .and_then(|at| self.drafts().get(at))
            .filter(|_| self.focused)
    }

    fn send(&mut self, call: ActionCall, sent: Sent) {
        self.call = Some(call);
        self.sent = sent;
        self.refused = None;
    }

    fn open(&mut self, writing: Writing, text: String) {
        self.typing = Some((writing, text));
    }

    /// A comment from the picked finding, else on the diff's line.
    fn comment(&mut self) -> bool {
        if let Some(id) = self.picked_finding().map(|found| found.id) {
            self.comment_from(id);
        } else if let Some(spot) = self.spot.clone() {
            let text = spot
                .quote
                .as_ref()
                .map_or_else(String::new, |quote| format!("> {quote}\n\n"));
            let head = self
                .review
                .model()
                .and_then(|review| review.current_head.clone());
            self.open(Writing::Comment(spot, head), text);
        } else {
            return false;
        }

        true
    }

    /// Edits the comment written in place of finding `id`, else starts one from its words.
    fn comment_from(&mut self, id: u64) {
        let written = self.drafts().iter().find(|draft| draft.finding == Some(id));
        if let Some((draft, body)) = written.map(|draft| (draft.id, draft.body.clone())) {
            self.open(Writing::Edit(draft), body);

            return;
        }
        let Some(held) = self.held() else {
            return;
        };
        let Some(found) = held.findings.iter().find(|found| found.id == id) else {
            return;
        };
        let text = [found.summary.as_str(), found.suggestion.as_str()]
            .into_iter()
            .filter(|part| !part.is_empty())
            .collect::<Vec<_>>()
            .join(". ");
        let at = held.at.clone();
        self.open(Writing::FromFinding(id, at), text);
    }

    /// Whether a write of the pane's, or a send of the shown review, is under way.
    fn busy(&self) -> bool {
        let sending = self
            .ws
            .as_ref()
            .is_some_and(|ws| self.in_flight.contains_key(ws));

        self.sent != Sent::Nothing || sending
    }

    /// A card's Comment button. What is being typed is never replaced.
    pub fn comment_finding(&mut self, id: u64) {
        if !self.finishing && self.typing.is_none() {
            self.comment_from(id);
        }
    }

    /// A card's Keep or Drop button.
    pub fn toggle_finding(&mut self, id: u64) {
        if self.finishing || self.busy() {
            return;
        }
        let (Some(ws), Some(held)) = (&self.ws, self.held()) else {
            return;
        };
        if let Some(found) = held.findings.iter().find(|found| found.id == id) {
            let call = review_toggle_call(ws, &id.to_string(), !found.send, &held.at);
            self.send(call, Sent::Other);
        }
    }

    /// A card's Edit button.
    pub fn edit_draft(&mut self, id: u64) {
        let found = self.drafts().iter().find(|draft| draft.id == id);
        if let Some(body) = found.map(|draft| draft.body.clone())
            && !self.finishing
            && self.typing.is_none()
        {
            self.open(Writing::Edit(id), body);
        }
    }

    /// A card's Discard button.
    pub fn discard_draft(&mut self, id: u64) {
        let editing = matches!(&self.typing, Some((Writing::Edit(edited), _)) if *edited == id);
        let Some(ws) = &self.ws else {
            return;
        };
        if !self.finishing
            && !editing
            && !self.busy()
            && self.drafts().iter().any(|draft| draft.id == id)
        {
            let call = review_draft_call(ws, [("id", id.into()), ("discard", Value::from(true))]);
            self.send(call, Sent::Other);
        }
    }

    fn overall(&mut self) -> bool {
        let Some(review) = self.review.model() else {
            return false;
        };
        let held = review.held.as_ref().map(|held| held.summary.clone());
        let Some(text) = review.summary.clone().or(held) else {
            return false;
        };
        self.open(Writing::Summary, text);

        true
    }

    fn ask_agent_to_write(&mut self) -> bool {
        let Some(ws) = self.ws.as_ref().filter(|_| self.review.model().is_some()) else {
            return false;
        };
        if self.sent == Sent::Nothing {
            self.send(review_summary_call(ws, None), Sent::Other);
        }

        true
    }

    fn discard(&mut self) -> bool {
        let Some(id) = self.picked_draft().map(|draft| draft.id) else {
            return false;
        };
        self.discard_draft(id);

        true
    }

    fn edit(&mut self) -> bool {
        let Some((id, body)) = self
            .picked_draft()
            .map(|draft| (draft.id, draft.body.clone()))
        else {
            return false;
        };
        self.open(Writing::Edit(id), body);

        true
    }

    /// A key that writes or drops the user's own words; false when it has nothing to act on.
    fn authoring(&mut self, name: &str) -> bool {
        if self.finishing {
            return false;
        }
        match name {
            "c" => self.comment(),
            // Taken while the list has the keys, so they never fall through to the reviews.
            "e" => self.edit() || self.focused,
            "d" => self.discard() || self.focused,
            "m" => self.overall(),
            "w" => self.ask_agent_to_write(),
            _ => false,
        }
    }

    fn toggle(&mut self, all: bool) {
        if self.busy() {
            return;
        }
        let (Some(ws), Some(held)) = (&self.ws, self.held()) else {
            return;
        };
        let (id, keep) = if all {
            let every = held.findings.iter().all(|found| found.send);
            ("all".to_owned(), !every)
        } else if let Some(found) = self.finding_at().and_then(|at| held.findings.get(at)) {
            (found.id.to_string(), !found.send)
        } else {
            return;
        };
        let call = review_toggle_call(ws, &id, keep, &held.at);
        self.send(call, Sent::Other);
    }

    /// The code of the row the cursor is on, while the findings have the keys.
    #[must_use]
    pub fn picked(&self) -> Option<Picked<'_>> {
        let review = self.review.model()?;
        let change = self.changes().get(self.cursor).filter(|_| self.focused);

        change
            .map(|change| Picked {
                review,
                file: &change.file,
                lines: change.lines,
            })
            .or_else(|| {
                self.picked_finding().map(|found| Picked {
                    review,
                    file: &found.file,
                    lines: (found.line > 0).then_some((found.line, found.line)),
                })
            })
            .or_else(|| {
                self.picked_draft().map(|draft| Picked {
                    review,
                    file: &draft.file,
                    // a removed line has no number on the side the diff selects
                    lines: (!draft.left && !draft.stale).then_some((draft.line, draft.line)),
                })
            })
    }

    /// The file and line of the diff in view, which a question is asked about.
    pub fn look_at(&mut self, place: Option<(String, Option<u64>)>) {
        self.place = place;
    }

    /// The diff's line in view, which a new comment goes on.
    pub fn comment_at(&mut self, spot: Option<Spot>) {
        self.spot = spot;
    }

    pub const fn pending_comments(&mut self, count: usize) {
        self.pending = count;
    }

    /// Whether finishing or the findings have the keys, ahead of anything drawn over them.
    #[must_use]
    pub const fn holds_keys(&self) -> bool {
        self.finishing || self.focused
    }

    /// Whether the box has the keyboard.
    #[must_use]
    pub const fn asking(&self) -> bool {
        self.typing.is_some()
    }

    /// Opens the ask box. Returns false with no review to ask about.
    pub fn ask(&mut self) -> bool {
        let open = !self.finishing && self.review.model().is_some();
        if open {
            self.typing
                .get_or_insert_with(|| (Writing::Question, String::new()));
        }

        open
    }

    /// A key while the box has the keyboard; `typed` is the character it types.
    pub fn write(&mut self, name: &str, typed: Option<&str>) {
        let Some((_, draft)) = &mut self.typing else {
            return;
        };
        if self.sent != Sent::Nothing && name != "escape" {
            return;
        }
        match name {
            "escape" => self.typing = None,
            "backspace" => {
                draft.pop();
            }
            "enter" => self.submit(),
            _other => draft.extend(
                typed
                    .into_iter()
                    .flat_map(str::chars)
                    .filter(|ch| !ch.is_control()),
            ),
        }
    }

    fn submit(&mut self) {
        let (Some(ws), Some((writing, text))) = (&self.ws, &self.typing) else {
            return;
        };
        let text = text.trim();
        // An empty overall comment restores the panel's summary.
        if text.is_empty() && *writing != Writing::Summary {
            return;
        }
        // A thread's quote alone says nothing of the user's.
        if matches!(writing, Writing::Comment(..)) && text.lines().all(|line| line.starts_with('>'))
        {
            return;
        }
        // The panel's own summary left as it was must not outlive the hold it belongs to.
        let panel = self.review.model().is_some_and(|review| {
            let held = review.held.as_ref();
            review.summary.is_none() && held.is_some_and(|held| held.summary.trim() == text)
        });
        let body = ("body", Value::from(text));
        let call = match writing {
            Writing::Question => {
                let place = self
                    .place
                    .as_ref()
                    .map(|(file, line)| (file.as_str(), *line));
                review_ask_call(ws, text, place)
            }
            Writing::Comment(spot, head) => {
                let mut call = review_draft_call(
                    ws,
                    [
                        ("file", spot.file.as_str().into()),
                        ("line", spot.line.into()),
                        ("left", spot.left.into()),
                        body,
                    ],
                );
                call.args
                    .extend(head.clone().map(|head| ("head".to_owned(), head.into())));
                call
            }
            Writing::FromFinding(id, at) => review_draft_call(
                ws,
                [("finding", (*id).into()), ("at", at.as_str().into()), body],
            ),
            Writing::Edit(id) => review_draft_call(ws, [("id", (*id).into()), body]),
            Writing::Summary => review_summary_call(ws, Some(if panel { "" } else { text })),
        };
        self.send(call, Sent::Text);
    }

    /// The ask box; none with no review to ask about.
    #[must_use]
    pub fn ask_line(&self) -> Option<ViewLine> {
        self.review.model()?;
        let Some((_, draft)) = &self.typing else {
            return Some(ViewLine::plain("Ask about this change", Token::InkMuted));
        };

        Some(ViewLine::plain(
            format!("> {}\u{2588}", clean(draft)),
            Token::InkBright,
        ))
    }

    /// What is being written and about which line, while it is typed.
    #[must_use]
    pub fn ask_place(&self) -> Option<String> {
        let (writing, _) = self.typing.as_ref()?;
        let said = match writing {
            Writing::Question => {
                let (file, line) = self.place.as_ref()?;
                let at = line.map_or_else(String::new, |line| format!(":{line}"));

                format!("About {file}{at}")
            }
            Writing::Comment(spot, _) => format!("Comment on {}:{}", spot.file, spot.line),
            Writing::FromFinding(..) => "Your comment, sent instead of the finding".to_owned(),
            Writing::Edit(_) => "Editing your comment".to_owned(),
            Writing::Summary => "Overall comment".to_owned(),
        };

        Some(clean(&said))
    }

    pub fn key(&mut self, key: &Key) -> KeyOutcome {
        if key.modifiers == Modifiers::NONE && key.name == "/" && self.ask() {
            return KeyOutcome::Consumed;
        }
        let opens = key.modifiers == Modifiers::SHIFT && key.name == "f";
        if opens && !self.finishing && self.sent == Sent::Nothing && self.review.model().is_some() {
            let busy = self.ws.as_ref().and_then(|ws| self.in_flight.get(ws));
            self.finish = busy.map_or_else(Finish::default, |sending| Finish::waiting(*sending));
            self.finishing = true;
            return KeyOutcome::Consumed;
        }
        let name = key_name(key);
        if key.modifiers != Modifiers::NONE && name != "G" {
            return KeyOutcome::Ignored;
        }
        if self.authoring(&key.name) {
            return KeyOutcome::Consumed;
        }
        if let (true, Some(review)) = (self.finishing, self.review.model()) {
            self.finishing = self.finish.key(&key.name, review, &mut self.call);
            self.track_send();
            return KeyOutcome::Consumed;
        }
        let count = self.rows();
        if count == 0 {
            return KeyOutcome::Ignored;
        }
        match name.as_str() {
            "f" => self.focused = !self.focused,
            _ if !self.focused => return KeyOutcome::Ignored,
            "escape" => self.focused = false,
            "j" | "down" => {
                self.cursor = self.cursor.saturating_add(1).min(count.saturating_sub(1));
            }
            "k" | "up" => self.cursor = self.cursor.saturating_sub(1),
            "g" => self.cursor = 0,
            "G" => self.cursor = count.saturating_sub(1),
            " " => self.toggle(false),
            "a" => self.toggle(true),
            _other => return KeyOutcome::Ignored,
        }

        KeyOutcome::Consumed
    }

    /// What stands over the diff; none with no review selected.
    #[must_use]
    pub fn brief(&self, vocabulary: Vocabulary) -> Option<Brief> {
        self.ws.as_ref()?;
        let faults = self.review.error().map(ViewLine::fault);
        let Some(review) = self.review.model() else {
            let status = if faults.is_none() {
                "Reading the review\u{2026}"
            } else {
                "Review"
            };

            return Some(Brief {
                status: status.to_owned(),
                lines: faults.into_iter().collect(),
                changes: Vec::new(),
            });
        };
        let reading = matches!(review.status, EnvStatus::Queued | EnvStatus::Preparing)
            || (review.status == EnvStatus::Ready && review.held.is_none());
        let status = match (review.progress, &review.held) {
            (Some(progress), _) => format!(
                "The agent is still reading this PR: {} of {} reviewers done",
                progress.done, progress.total
            ),
            (None, _) if reading => "The agent is still reading this PR".to_owned(),
            (None, None) => "Nothing is held yet".to_owned(),
            (None, Some(held)) if held.findings.is_empty() => "Nothing found".to_owned(),
            (None, Some(held)) => format!(
                "{} of {} findings will be sent",
                held.findings.iter().filter(|found| found.send).count(),
                held.findings.len()
            ),
        };
        let mut lines = Vec::new();
        if review.new_commits == Some(true) {
            lines.push(ViewLine::plain(
                "New commits since the agent read it",
                Token::StatusAttention,
            ));
        }
        ask_lines(&review.asks, &mut lines);
        if let Some(held) = &review.held {
            held_lines(held, &mut lines, vocabulary);
        }
        lines.extend(faults);

        Some(Brief {
            status,
            lines,
            changes: self.change_lines(),
        })
    }

    fn change_lines(&self) -> Vec<ViewLine> {
        self.changes()
            .iter()
            .enumerate()
            .map(|(at, change)| change_line(change, self.focused && at == self.cursor))
            .collect()
    }

    /// A press on key change `at`: the cursor goes there, and the diff follows it.
    pub fn pick_change(&mut self, at: usize) {
        if !self.finishing && at < self.changes().len() {
            self.cursor = at;
            self.focused = true;
        }
    }

    /// The findings and comments as text, for when no diff is there to hold their cards.
    #[must_use]
    pub fn listed(&self) -> Vec<Listed> {
        let (finding, draft) = self.marked();
        let findings = self.findings().iter().map(|found| {
            let head = format!("{}:{} {}", found.file, found.line, found.summary);
            let mut head = ViewLine::plain(clean(&head), Token::Ink);
            head.selected = finding == Some(found.id);
            let detail = [&found.detail, &found.suggestion]
                .into_iter()
                .filter(|text| !text.is_empty())
                .map(|text| ViewLine::plain(format!("    {}", clean(text)), Token::InkMuted));
            Listed {
                id: found.id,
                draft: false,
                send: found.send,
                lines: std::iter::once(head).chain(detail).collect(),
            }
        });
        let drafts = self.drafts().iter().map(|own| {
            let text = format!("{}:{} Your comment: {}", own.file, own.line, own.body);
            let mut line = ViewLine::plain(clean(&text), Token::InkBright);
            line.selected = draft == Some(own.id);
            Listed {
                id: own.id,
                draft: true,
                send: true,
                lines: vec![line],
            }
        });

        findings.chain(drafts).collect()
    }

    /// The finding and the comment the cursor is on, whose card is marked.
    #[must_use]
    pub fn marked(&self) -> (Option<u64>, Option<u64>) {
        (
            self.picked_finding().map(|found| found.id),
            self.picked_draft().map(|draft| draft.id),
        )
    }
}

/// One finding or comment of `HeldPane::listed`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Listed {
    pub id: u64,
    /// The user's own comment, not a finding.
    pub draft: bool,
    /// Whether it goes out with the review.
    pub send: bool,
    pub lines: Vec<ViewLine>,
}

/// The agent's account of the change, over the diff.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Brief {
    /// Where the review stands, shown while folded too.
    pub status: String,
    pub lines: Vec<ViewLine>,
    /// The key changes, in the order `pick_change` counts them.
    pub changes: Vec<ViewLine>,
}

impl Brief {
    /// The status alone, and any failure, which only a drawn line reports.
    #[must_use]
    pub fn folded(self) -> Self {
        Self {
            status: self.status,
            lines: self
                .lines
                .into_iter()
                .filter(|line| line.failure().is_some())
                .collect(),
            changes: Vec::new(),
        }
    }
}

fn held_lines(held: &HeldFindings, lines: &mut Vec<ViewLine>, vocabulary: Vocabulary) {
    if let Some(when) = read_at(&held.at) {
        lines.push(ViewLine::plain(format!("Read {when}"), Token::InkMuted));
    }
    if !held.does.is_empty() {
        lines.push(ViewLine::plain("Change", Token::InkBright));
        lines.push(ViewLine::plain(clean(&held.does), Token::Ink));
    }
    if !held.summary.is_empty() {
        lines.push(ViewLine::plain("Panel summary", Token::InkBright));
        lines.push(ViewLine::plain(clean(&held.summary), Token::Ink));
    }
    if !held.checked.is_empty() {
        lines.push(ViewLine::plain("Agent checks", Token::InkBright));
        lines.extend(
            held.checked
                .iter()
                .map(|check| check_line(check, vocabulary)),
        );
    }
    if !held.skim.is_empty() {
        lines.push(ViewLine::plain("Safe to skim", Token::InkBright));
        lines.push(ViewLine::plain(clean(&held.skim), Token::InkMuted));
    }
}

fn change_line(change: &HeldChange, current: bool) -> ViewLine {
    let range = change.lines.map_or_else(String::new, |(start, end)| {
        if start == end {
            format!(":{start}")
        } else {
            format!(":{start}-{end}")
        }
    });
    let text = format!("{}{range} {}", change.file, change.why);
    let mut line = ViewLine::plain(clean(&text), Token::Ink);
    line.selected = current;

    line
}

/// The newest first, so the latest answer is on top.
fn ask_lines(asks: &[ReviewAsk], lines: &mut Vec<ViewLine>) {
    if asks.is_empty() {
        return;
    }
    lines.push(ViewLine::plain("Your questions", Token::InkBright));
    for ask in asks.iter().rev() {
        lines.push(ViewLine::plain(
            clean(&format!("{} ({})", ask.question, ask.about)),
            Token::Ink,
        ));
        let Some(answer) = &ask.answer else {
            lines.push(ViewLine::plain(
                "    Waiting for the agent\u{2026}",
                Token::InkMuted,
            ));
            continue;
        };
        lines.extend(
            answer
                .lines()
                .map(|line| ViewLine::plain(format!("    {}", clean(line)), Token::InkBright)),
        );
    }
}

fn read_at(iso: &str) -> Option<String> {
    let day = iso.get(..10)?;
    let minute = iso.get(11..16)?;

    Some(clean(&format!("{day} {minute} UTC")))
}

fn check_line(found: &HeldCheck, vocabulary: Vocabulary) -> ViewLine {
    let (mark, token) = if found.ok {
        ("\u{2713}", Token::Ink)
    } else {
        ("!", Token::StatusAttention)
    };
    let result = if found.result.is_empty() {
        String::new()
    } else {
        format!(": {}", clean(&found.result))
    };

    let line = ViewLine::plain(format!("{mark} {}{result}", clean(&found.check)), token);
    let Some(command) = &found.command else {
        return line;
    };
    let icon_token = if found.ok {
        Token::StatusDone
    } else {
        Token::StatusAttention
    };
    let icon = Span::mark(Mark::Check(CheckIcon::of(command, vocabulary)), icon_token);

    ViewLine {
        spans: std::iter::once(icon).chain(line.spans).collect(),
        ..line
    }
}

pub(crate) fn clean(text: &str) -> String {
    text.chars()
        .map(|ch| if ch.is_control() { ' ' } else { ch })
        .collect()
}

#[cfg(test)]
mod tests {
    const WORDS: Vocabulary = ob_provider_all::PROVIDERS.vocabulary();

    use pretty_assertions::assert_eq;
    use rstest::rstest;
    use serde_json::{Value, json};

    use super::*;
    use crate::call::review_dismiss_call;
    use crate::check_icon::{CheckKind, CheckScope};
    use crate::fetch::FetchError;

    const HELD: &str = include_str!("../../../proto/fixtures/gui/gui-held.full.json");

    const WS: &str = "app-review-7";

    struct Served(String);

    impl Fetch for Served {
        fn get(&self, _path: &str) -> Result<String, FetchError> {
            Ok(self.0.clone())
        }
    }

    fn press(pane: &mut HeldPane, name: &str) -> KeyOutcome {
        pane.key(&Key {
            name: name.to_owned(),
            modifiers: Modifiers::NONE,
        })
    }

    fn shown(body: &str) -> HeldPane {
        let mut pane = HeldPane::default();
        pane.want(Some("app-review-7"));
        pane.apply("app-review-7", &Served(body.to_owned()));
        pane
    }

    fn edited(edit: fn(&mut Value)) -> String {
        let mut body: Value = serde_json::from_str(HELD).expect("fixture");
        edit(&mut body);
        body.to_string()
    }

    fn text(pane: &HeldPane) -> Vec<String> {
        let brief = pane.brief(WORDS).into_iter().flat_map(|brief| {
            std::iter::once(brief.status)
                .chain(brief.lines.iter().map(ViewLine::text))
                .chain(brief.changes.iter().map(ViewLine::text))
                .collect::<Vec<_>>()
        });
        let bar = pane.bar().into_iter().flat_map(|bar| bar.status);

        brief.chain(bar.map(|line| line.text())).collect()
    }

    #[test]
    fn the_cursor_walks_the_key_changes_ahead_of_the_findings() {
        let mut pane = shown(&edited(|body| {
            body["held"]["changes"] =
                json!([{"file": "src/core.ts", "lines": [2, 5], "why": "the core"}]);
        }));
        let at = |pane: &HeldPane| pane.picked().map(|row| (row.file.to_owned(), row.lines));

        press(&mut pane, "f");
        let first = at(&pane);
        press(&mut pane, "j");
        let second = at(&pane).map(|(file, _)| file);

        assert_eq!(first, Some(("src/core.ts".to_owned(), Some((2, 5)))));
        assert_eq!(
            second,
            shown(HELD)
                .model()
                .and_then(|review| review.held.as_ref())
                .map(|held| held.findings[0].file.clone())
        );
        let listed = pane.brief(WORDS).map(|brief| brief.changes.len());
        assert_eq!(listed, Some(1));
    }

    #[rstest]
    #[case::from_finding(&["f", "j", "c", "enter"], review_draft_call(WS, [("finding", 1.into()), ("at", "2026-01-04T00:00:00.000Z".into()), ("body", "name".into())]))]
    #[case::commented_finding(&["f", "c", "!", "enter"], review_draft_call(WS, [("id", 1.into()), ("body", "Read the last row too.!".into())]))]
    #[case::edit(&["f", "j", "j", "e", "!", "enter"], review_draft_call(WS, [("id", 1.into()), ("body", "Read the last row too.!".into())]))]
    #[case::discard(&["f", "j", "j", "j", "d"], review_draft_call(WS, [("id", 2.into()), ("discard", true.into())]))]
    #[case::discard_the_last_row(&["f", "G", "d"], review_draft_call(WS, [("id", 2.into()), ("discard", true.into())]))]
    #[case::overall(&["m", "!", "enter"], review_summary_call(WS, Some("Fix the loop before merging.!")))]
    #[case::ask_agent(&["w"], review_summary_call(WS, None))]
    fn a_key_writes_or_drops_the_users_own_words(#[case] keys: &[&str], #[case] want: ActionCall) {
        let mut pane = shown(HELD);

        for name in keys {
            if pane.asking() {
                pane.write(name, Some(name).filter(|name| name.len() == 1).copied());
            } else {
                press(&mut pane, name);
            }
        }

        assert_eq!(pane.take_call(), Some(want));
    }

    #[test]
    fn what_the_diff_would_hold_is_listed_and_a_fold_keeps_the_failure() {
        let mut pane = shown(HELD);
        press(&mut pane, "f");
        let listed = pane.listed();
        let marked = listed
            .iter()
            .flat_map(|item| &item.lines)
            .filter(|line| line.selected)
            .count();
        let mut unread = HeldPane::default();
        unread.want(Some(WS));
        unread.apply(WS, &Served("not a review".to_owned()));
        let folded = unread.brief(WORDS).expect("brief").folded();

        assert_eq!(listed.iter().filter(|item| item.draft).count(), 2);
        assert_eq!(marked, 1);
        assert_eq!(folded.lines.len(), 1);
    }

    #[test]
    fn the_cursor_marks_the_card_it_is_on() {
        let mut pane = shown(HELD);
        let unfocused = pane.marked();
        press(&mut pane, "f");
        let finding = pane.marked();
        for name in ["j", "j"] {
            press(&mut pane, name);
        }

        assert_eq!(
            (unfocused, finding, pane.marked()),
            ((None, None), (Some(0), None), (None, Some(1)))
        );
        assert_eq!(pane.picked().map(|row| row.file), Some("src/a.ts"));
    }

    #[test]
    fn a_cards_buttons_act_on_their_own_row_wherever_the_cursor_is() {
        let at = shown(HELD)
            .model()
            .and_then(|review| review.held.as_ref())
            .map_or_else(String::new, |held| held.at.clone());
        let act = |press: fn(&mut HeldPane)| {
            let mut pane = shown(HELD);
            press(&mut pane);
            (pane.take_call(), pane.ask_place())
        };

        assert_eq!(
            [
                act(|pane| pane.toggle_finding(1)),
                act(|pane| pane.discard_draft(2)),
                act(|pane| pane.comment_finding(1)),
                act(|pane| pane.comment_finding(0)),
                act(|pane| pane.edit_draft(2)),
                act(|pane| pane.toggle_finding(99)),
            ],
            [
                (Some(review_toggle_call(WS, "1", true, &at)), None),
                (
                    Some(review_draft_call(
                        WS,
                        [("id", 2.into()), ("discard", Value::from(true))]
                    )),
                    None
                ),
                (
                    None,
                    Some("Your comment, sent instead of the finding".to_owned())
                ),
                // finding 0 already has one written in its place
                (None, Some("Editing your comment".to_owned())),
                (None, Some("Editing your comment".to_owned())),
                (None, None),
            ]
        );
    }

    #[test]
    fn a_card_changes_nothing_under_the_finish_panel_or_its_own_edit_box() {
        let mut finishing = shown(HELD);
        finishing.key(&Key {
            name: "f".to_owned(),
            modifiers: Modifiers::SHIFT,
        });
        finishing.toggle_finding(1);
        finishing.discard_draft(2);
        finishing.comment_finding(1);
        finishing.edit_draft(2);
        let mut editing = shown(HELD);
        editing.edit_draft(2);
        editing.discard_draft(2);

        assert_eq!(
            (
                finishing.take_call(),
                finishing.asking(),
                editing.take_call()
            ),
            (None, false, None)
        );
    }

    #[test]
    fn the_bar_submits_once_and_only_a_stale_review_needs_force() {
        let mut pane = shown(HELD);
        let can = |pane: &HeldPane| {
            pane.bar()
                .map(|bar| (bar.force, bar.choices.map(|(_, on)| on)))
        };

        let stale = can(&pane);
        let refused = pane.submission(FinishAs::Approve);
        pane.toggle_force();
        let forced = can(&pane);
        let asked = pane.submission(FinishAs::Approve).expect("forced");
        pane.send_submission(asked.clone());
        let sent = pane.take_call().is_some();
        pane.send_submission(asked);

        assert_eq!(
            (stale, refused, forced, sent, pane.take_call()),
            (
                Some((Some(false), [false, false, false, true])),
                None,
                Some((Some(true), [true, true, true, true])),
                true,
                None
            )
        );
    }

    #[rstest]
    #[case::opened("x", None, "Finishing the review: no verdict picked yet")]
    #[case::comment("c", Some(FinishAs::Comment), "Comment: sends it to GitHub as you")]
    #[case::approve(
        "a",
        Some(FinishAs::Approve),
        "Approve: sends it to GitHub as you, leaving the findings out"
    )]
    fn a_way_picked_by_key_shows_in_the_bar_with_what_goes(
        #[case] key: &str,
        #[case] chosen: Option<FinishAs>,
        #[case] hint: &str,
    ) {
        let mut pane = shown(HELD);
        pane.key(&Key {
            name: "f".to_owned(),
            modifiers: Modifiers::SHIFT,
        });
        press(&mut pane, key);
        let bar = pane.bar().expect("bar");

        assert_eq!(
            (bar.chosen, bar.counts.as_str(), bar.overall.as_deref()),
            (
                chosen,
                "To send: 0 findings, 2 comments",
                Some("Fix the loop before merging.")
            )
        );
        assert!(bar.status.iter().any(|line| line.text() == hint));
    }

    #[test]
    fn nothing_is_submitted_over_a_write_and_a_failed_send_is_retried_after_a_read() {
        let mut pane = shown(HELD);
        pane.toggle_force();
        pane.toggle_finding(1);
        let while_writing = pane.submission(FinishAs::Approve);
        pane.posted(&Ok(String::new()));
        let asked = pane.submission(FinishAs::Approve).expect("forced");
        pane.send_submission(asked);
        pane.finished("app-review-7", &Err("no network".to_owned()));
        let spent = pane.submission(FinishAs::Approve);
        pane.apply("app-review-7", &Served(HELD.to_owned()));
        pane.toggle_force();

        assert_eq!(
            (
                while_writing,
                spent,
                pane.submission(FinishAs::Approve).is_some()
            ),
            (None, None, true)
        );
    }

    #[test]
    fn a_quote_alone_is_not_a_comment() {
        let mut pane = shown(HELD);
        pane.comment_at(Some(Spot {
            file: "src/a.ts".to_owned(),
            line: 3,
            left: false,
            quote: Some("why?".to_owned()),
        }));

        press(&mut pane, "c");
        pane.write("enter", None);

        assert_eq!(pane.take_call(), None);
    }

    #[test]
    fn a_line_takes_a_comment_while_the_agent_is_still_reading() {
        let mut pane = shown(&edited(|body| {
            body["status"] = json!("preparing");
            body.as_object_mut().expect("object").remove("held");
        }));
        pane.comment_at(Some(Spot {
            file: "src/a.ts".to_owned(),
            line: 3,
            left: false,
            quote: None,
        }));

        press(&mut pane, "c");
        pane.write("x", Some("x"));
        pane.write("enter", None);

        assert!(pane.take_call().is_some());
    }

    #[test]
    fn the_panels_summary_left_as_it_was_is_not_kept() {
        let body = edited(|review| review["summary"] = Value::Null);
        let mut pane = shown(&body);

        press(&mut pane, "m");
        pane.write("enter", None);

        assert_eq!(pane.take_call(), Some(review_summary_call(WS, Some(""))));
    }

    #[test]
    fn a_comment_on_a_thread_starts_by_quoting_it() {
        let mut pane = shown(HELD);
        pane.comment_at(Some(Spot {
            file: "src/a.ts".to_owned(),
            line: 3,
            left: true,
            quote: Some("why?".to_owned()),
        }));

        press(&mut pane, "c");
        pane.write("x", Some("x"));
        pane.write("enter", None);

        assert_eq!(
            pane.take_call(),
            Some(review_draft_call(
                WS,
                [
                    ("file", "src/a.ts".into()),
                    ("line", 3.into()),
                    ("left", true.into()),
                    ("body", "> why?\n\nx".into()),
                    ("head", "bbb222".into()),
                ],
            ))
        );
    }

    #[test]
    fn a_typed_question_is_sent_with_the_line_in_view_and_kept_until_it_is_accepted() {
        let mut pane = shown(HELD);
        pane.look_at(Some(("src/a.ts".to_owned(), Some(3))));

        press(&mut pane, "/");
        for typed in ["w", "h", "y", "x"] {
            pane.write(typed, Some(typed));
        }
        pane.write("backspace", None);
        pane.write("enter", None);
        let call = pane.take_call();
        pane.write("z", Some("z"));
        pane.posted(&Err("iceboxed".to_owned()));
        let kept = pane.asking();
        pane.write("enter", None);
        assert_eq!(pane.take_call(), call, "typing waits for the reply");
        pane.posted(&Ok(String::new()));

        assert_eq!(
            (call, kept, pane.asking()),
            (
                Some(review_ask_call(
                    "app-review-7",
                    "why",
                    Some(("src/a.ts", Some(3)))
                )),
                true,
                false
            )
        );
    }

    #[test]
    fn the_newest_question_and_its_answer_come_first() {
        let pane = shown(HELD);

        let lines = text(&pane);
        let at = lines
            .iter()
            .position(|line| line == "Your questions")
            .expect("asked");

        assert_eq!(
            lines[at + 1..at + 4],
            [
                "Is the last row read? (acme/app#7 src/a.ts:3)",
                "    Waiting for the agent\u{2026}",
                "Why a delay? (acme/app#7)",
            ]
        );
    }

    #[rstest]
    #[case::moved(|_: &mut Value| {}, "New commits since the agent read it")]
    #[case::preparing(|body: &mut Value| body["status"] = json!("preparing"), "The agent is still reading this PR")]
    #[case::reading(|body: &mut Value| { body["status"] = json!("ready"); body.as_object_mut().expect("object").remove("held"); }, "The agent is still reading this PR")]
    #[case::not_held(|body: &mut Value| { body["status"] = json!("posted"); body.as_object_mut().expect("object").remove("held"); }, "Nothing is held yet")]
    #[case::clean(|body: &mut Value| body["held"]["findings"] = json!([]), "Nothing found")]
    #[case::does(|_: &mut Value| {}, "Retries a rate limited fetch after the server's delay")]
    #[case::take(|_: &mut Value| {}, "one blocker")]
    #[case::read_when(|_: &mut Value| {}, "Read 2026-01-04 00:00 UTC")]
    #[case::checked(|_: &mut Value| {}, "\u{2713} Ran the tests: 41 passed")]
    #[case::failed_check(|_: &mut Value| {}, "! Covered a failed commit: no test does")]
    #[case::skim(|_: &mut Value| {}, "Six test updates and a lockfile")]
    #[case::progress(|body: &mut Value| body["progress"] = json!({"done": 3, "total": 8}), "The agent is still reading this PR: 3 of 8 reviewers done")]
    fn a_review_says_where_it_stands(#[case] edit: fn(&mut Value), #[case] want: &str) {
        let lines = text(&shown(&edited(edit)));

        assert!(lines.iter().any(|line| line == want), "{lines:?}");
    }

    #[rstest]
    #[case::passed(true, Token::StatusDone)]
    #[case::gap(false, Token::StatusAttention)]
    fn a_check_that_ran_a_command_leads_with_its_icon(#[case] ok: bool, #[case] token: Token) {
        let check = |command: Option<&str>| HeldCheck {
            check: "Ran the tests".to_owned(),
            result: String::new(),
            ok,
            command: command.map(str::to_owned),
        };
        let icon = CheckIcon {
            kind: CheckKind::Test,
            scope: CheckScope::Single,
        };

        assert_eq!(
            (
                check_line(&check(Some("cargo test -p app")), WORDS).spans[0].clone(),
                check_line(&check(None), WORDS).spans.len(),
            ),
            (Span::mark(Mark::Check(icon), token), 1)
        );
    }

    #[rstest]
    #[case::the_one_under_the_cursor(&["f", "j", "space"], "1", true)]
    #[case::every_one_when_one_is_off(&["f", "a"], "all", true)]
    #[case::a_kept_one_off(&["f", "space"], "0", false)]
    #[case::back_to_the_first(&["f", "G", "g", "space"], "0", false)]
    fn a_toggle_names_the_finding_the_wanted_state_and_the_hold(
        #[case] keys: &[&str],
        #[case] id: &str,
        #[case] keep: bool,
    ) {
        let mut pane = shown(HELD);
        for name in keys {
            press(&mut pane, name);
        }

        assert_eq!(
            pane.take_call(),
            Some(review_toggle_call(
                "app-review-7",
                id,
                keep,
                "2026-01-04T00:00:00.000Z"
            ))
        );
    }

    #[test]
    fn a_reply_for_a_review_left_behind_does_not_finish_the_one_shown() {
        let mut pane = shown(HELD);
        pane.want(Some("app-review-7"));
        pane.key(&Key {
            name: "f".to_owned(),
            modifiers: Modifiers::SHIFT,
        });
        press(&mut pane, "d");
        press(&mut pane, "enter");
        pane.take_call();
        pane.finished("app-review-8", &Ok("dismissed app-review-8".to_owned()));

        assert!(text(&pane).iter().any(|line| line == "sending\u{2026}"));
    }

    #[test]
    fn shift_f_opens_the_finish_panel_and_escape_leaves_it() {
        let mut pane = shown(HELD);
        pane.key(&Key {
            name: "f".to_owned(),
            modifiers: Modifiers::SHIFT,
        });
        press(&mut pane, "d");
        press(&mut pane, "enter");

        assert_eq!(pane.take_call(), Some(review_dismiss_call("app-review-7")));
        pane.finished("app-review-7", &Ok("dismissed app-review-7".to_owned()));
        assert!(
            text(&pane)
                .iter()
                .any(|line| line == "dismissed app-review-7")
        );
        press(&mut pane, "escape");
        assert_eq!(press(&mut pane, "j"), KeyOutcome::Ignored);
    }

    #[test]
    fn keys_are_left_to_the_list_until_f() {
        let mut pane = shown(HELD);

        assert_eq!(press(&mut pane, "j"), KeyOutcome::Ignored);
        assert_eq!(press(&mut pane, "space"), KeyOutcome::Ignored);
        assert_eq!(pane.take_call(), None);
    }

    #[test]
    fn a_second_press_waits_for_the_first_reply() {
        let mut pane = shown(HELD);
        press(&mut pane, "f");
        press(&mut pane, "space");
        pane.take_call();
        press(&mut pane, "space");

        assert_eq!(pane.take_call(), None);
    }

    #[test]
    fn a_review_is_read_when_selected_and_again_after_a_toggle() {
        let mut pane = shown(HELD);
        assert_eq!(pane.want(Some("app-review-7")), None);
        press(&mut pane, "f");
        press(&mut pane, "space");
        pane.posted(&Ok(String::new()));

        assert_eq!(
            pane.want(Some("app-review-7")),
            Some(ViewKey::Held("app-review-7".to_owned()))
        );
    }
}
