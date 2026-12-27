use std::collections::BTreeMap;

use ob_gui_api::{Key, KeyOutcome, Modifiers, Token};
use ob_proto::gui::{
    EnvStatus, FindingSeverity, HeldCheck, HeldFinding, HeldFindings, HeldReview, ReviewAsk,
};

use crate::call::{ActionCall, review_ask_call, review_toggle_call};
use crate::fetch::Fetch;
use crate::finish::{Finish, Sending};
use crate::key::ViewKey;
use crate::lines::ViewLine;
use crate::slot::Slot;

/// The call in flight, if any.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Sent {
    #[default]
    Nothing,
    Other,
    /// Its success clears the ask box.
    Question,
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
    finish: Option<Finish>,
    /// The question being typed.
    draft: Option<String>,
    place: Option<(String, Option<u64>)>,
    in_flight: BTreeMap<String, Sending>,
}

impl HeldPane {
    pub fn want(&mut self, ws: Option<&str>) -> Option<ViewKey> {
        if self.ws.as_deref() != ws {
            *self = Self {
                ws: ws.map(str::to_owned),
                stale: true,
                in_flight: std::mem::take(&mut self.in_flight),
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
        self.cursor = self.cursor.min(self.findings().len().saturating_sub(1));

        changed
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
            if sent == Sent::Question && result.is_ok() {
                self.draft = None;
            }
            self.refused = result.as_ref().err().cloned();
            self.stale = true;
        }
    }

    pub fn finished(&mut self, ws: &str, result: &Result<String, String>) {
        self.in_flight.remove(ws);
        if self.ws.as_deref() == Some(ws)
            && let Some(finish) = &mut self.finish
        {
            finish.posted(result);
            self.stale = true;
        }
    }

    fn held(&self) -> Option<&HeldFindings> {
        self.review.model()?.held.as_ref()
    }

    fn findings(&self) -> &[HeldFinding] {
        self.held().map_or(&[], |held| held.findings.as_slice())
    }

    fn toggle(&mut self, all: bool) {
        if self.sent != Sent::Nothing {
            return;
        }
        let (Some(ws), Some(held)) = (&self.ws, self.held()) else {
            return;
        };
        let (id, keep) = if all {
            let every = held.findings.iter().all(|found| found.send);
            ("all".to_owned(), !every)
        } else if let Some(found) = held.findings.get(self.cursor) {
            (found.id.to_string(), !found.send)
        } else {
            return;
        };
        self.call = Some(review_toggle_call(ws, &id, keep, &held.at));
        self.sent = Sent::Other;
        self.refused = None;
    }

    /// The file and line of the diff in view, which a question is asked about.
    pub fn look_at(&mut self, place: Option<(String, Option<u64>)>) {
        self.place = place;
    }

    /// Whether the ask box has the keyboard.
    #[must_use]
    pub const fn asking(&self) -> bool {
        self.draft.is_some()
    }

    /// Opens the ask box. Returns false with no review to ask about.
    pub fn ask(&mut self) -> bool {
        let open = self.finish.is_none() && self.review.model().is_some();
        if open {
            self.draft.get_or_insert_default();
        }

        open
    }

    /// A key while the ask box has the keyboard; `typed` is the character it types.
    pub fn write(&mut self, name: &str, typed: Option<&str>) {
        let Some(draft) = &mut self.draft else {
            return;
        };
        if self.sent != Sent::Nothing && name != "escape" {
            return;
        }
        match name {
            "escape" => self.draft = None,
            "backspace" => {
                draft.pop();
            }
            "enter" => {
                let question = draft.trim();
                if let Some(ws) = &self.ws
                    && !question.is_empty()
                {
                    let place = self
                        .place
                        .as_ref()
                        .map(|(file, line)| (file.as_str(), *line));
                    self.call = Some(review_ask_call(ws, question, place));
                    self.sent = Sent::Question;
                    self.refused = None;
                }
            }
            _other => draft.extend(
                typed
                    .into_iter()
                    .flat_map(str::chars)
                    .filter(|ch| !ch.is_control()),
            ),
        }
    }

    /// The ask box; none with no review to ask about.
    #[must_use]
    pub fn ask_line(&self) -> Option<ViewLine> {
        self.review.model()?;
        let Some(draft) = &self.draft else {
            return Some(ViewLine::plain("Ask about this change", Token::InkMuted));
        };

        Some(ViewLine::plain(
            format!("> {draft}\u{2588}"),
            Token::InkBright,
        ))
    }

    /// What the question will be about, while it is typed.
    #[must_use]
    pub fn ask_place(&self) -> Option<String> {
        self.draft.as_ref()?;
        let (file, line) = self.place.as_ref()?;
        let at = line.map_or_else(String::new, |line| format!(":{line}"));

        Some(clean(&format!("About {file}{at}")))
    }

    pub fn key(&mut self, key: &Key) -> KeyOutcome {
        if key.modifiers == Modifiers::NONE && key.name == "/" && self.ask() {
            return KeyOutcome::Consumed;
        }
        let opens = key.modifiers == Modifiers::SHIFT && key.name == "f";
        if opens
            && self.finish.is_none()
            && self.sent == Sent::Nothing
            && self.review.model().is_some()
        {
            let busy = self.ws.as_ref().and_then(|ws| self.in_flight.get(ws));
            self.finish =
                Some(busy.map_or_else(Finish::default, |sending| Finish::waiting(*sending)));
            return KeyOutcome::Consumed;
        }
        if key.modifiers != Modifiers::NONE {
            return KeyOutcome::Ignored;
        }
        if let (Some(finish), Some(review)) = (&mut self.finish, self.review.model()) {
            if !finish.key(&key.name, review, &mut self.call) {
                self.finish = None;
            }
            if self.call.is_some()
                && let Some(ws) = &self.ws
                && let Some(sending) = self.finish.as_ref().and_then(Finish::sending)
            {
                self.in_flight.insert(ws.clone(), sending);
            }
            return KeyOutcome::Consumed;
        }
        let count = self.findings().len();
        if count == 0 {
            return KeyOutcome::Ignored;
        }
        match key.name.as_str() {
            "f" => self.focused = !self.focused,
            _ if !self.focused => return KeyOutcome::Ignored,
            "escape" => self.focused = false,
            "j" | "down" => {
                self.cursor = self.cursor.saturating_add(1).min(count.saturating_sub(1));
            }
            "k" | "up" => self.cursor = self.cursor.saturating_sub(1),
            "space" => self.toggle(false),
            "a" => self.toggle(true),
            _other => return KeyOutcome::Ignored,
        }

        KeyOutcome::Consumed
    }

    #[must_use]
    pub fn view(&self) -> Vec<ViewLine> {
        if self.ws.is_none() {
            return Vec::new();
        }
        let mut lines = Vec::new();
        if let (Some(finish), Some(review)) = (&self.finish, self.review.model()) {
            return finish.lines(review);
        }
        if let Some(review) = self.review.model() {
            self.review_lines(review, &mut lines);
        } else if self.review.error().is_none() {
            lines.push(ViewLine::plain(
                "Reading the review\u{2026}",
                Token::InkMuted,
            ));
        }
        for failure in self
            .review
            .error()
            .into_iter()
            .chain(self.refused.as_deref())
        {
            lines.push(ViewLine::fault(failure));
        }

        lines
    }

    fn review_lines(&self, review: &HeldReview, lines: &mut Vec<ViewLine>) {
        let reading = matches!(review.status, EnvStatus::Queued | EnvStatus::Preparing)
            || (review.status == EnvStatus::Ready && review.held.is_none());
        if let Some(progress) = review.progress {
            lines.push(ViewLine::plain(
                format!(
                    "The agent is still reading this PR: {} of {} reviewers done",
                    progress.done, progress.total
                ),
                Token::InkBright,
            ));
        } else if reading {
            lines.push(ViewLine::plain(
                "The agent is still reading this PR",
                Token::InkBright,
            ));
        }
        ask_lines(&review.asks, lines);
        match &review.held {
            Some(held) => self.held_lines(held, review.new_commits == Some(true), lines),
            None if !reading => {
                lines.push(ViewLine::plain("Nothing is held yet", Token::InkMuted));
            }
            None => {}
        }
    }

    fn held_lines(&self, held: &HeldFindings, moved: bool, lines: &mut Vec<ViewLine>) {
        if moved {
            lines.push(ViewLine::plain(
                "New commits since the agent read it",
                Token::StatusAttention,
            ));
        }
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
            lines.extend(held.checked.iter().map(check_line));
        }
        if !held.skim.is_empty() {
            lines.push(ViewLine::plain("Safe to skim", Token::InkBright));
            lines.push(ViewLine::plain(clean(&held.skim), Token::InkMuted));
        }
        if held.findings.is_empty() {
            lines.push(ViewLine::plain("Nothing found", Token::InkMuted));
        } else {
            self.finding_lines(&held.findings, lines);
        }
    }

    fn finding_lines(&self, findings: &[HeldFinding], lines: &mut Vec<ViewLine>) {
        let sent = findings.iter().filter(|found| found.send).count();
        lines.push(ViewLine::plain(
            format!("{sent} of {} findings will be sent", findings.len()),
            Token::InkBright,
        ));
        for (at, found) in findings.iter().enumerate() {
            let current = self.focused && at == self.cursor;
            lines.push(finding_line(found, current));
            if current {
                lines.extend(notes(found));
            }
        }
    }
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

fn check_line(found: &HeldCheck) -> ViewLine {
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

    ViewLine::plain(format!("{mark} {}{result}", clean(&found.check)), token)
}

pub(crate) fn clean(text: &str) -> String {
    text.chars()
        .map(|ch| if ch.is_control() { ' ' } else { ch })
        .collect()
}

fn notes(found: &HeldFinding) -> impl Iterator<Item = ViewLine> {
    [&found.detail, &found.suggestion]
        .into_iter()
        .filter(|text| !text.is_empty())
        .map(|text| ViewLine::plain(format!("    {}", clean(text)), Token::InkMuted))
}

pub(crate) fn finding_line(found: &HeldFinding, current: bool) -> ViewLine {
    let (tier, token) = match found.severity {
        FindingSeverity::ChangeRequested => ("change", Token::StatusFailed),
        FindingSeverity::Nit => ("nit", Token::StatusAttention),
        FindingSeverity::Future | FindingSeverity::Unknown => ("future", Token::InkMuted),
    };
    let mark = if found.send { "x" } else { " " };
    let mut line = ViewLine::plain(
        format!(
            "[{mark}] {tier} {}:{} {}",
            clean(&found.file),
            found.line,
            clean(&found.summary)
        ),
        if found.send { token } else { Token::InkMuted },
    );
    line.selected = current;

    line
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;
    use rstest::rstest;
    use serde_json::{Value, json};

    use super::*;
    use crate::call::review_dismiss_call;
    use crate::fetch::FetchError;

    const HELD: &str = include_str!("../../../proto/fixtures/gui/gui-held.full.json");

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
        pane.view().iter().map(ViewLine::text).collect()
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
    #[case::the_one_under_the_cursor(&["f", "j", "space"], "1", true)]
    #[case::every_one_when_one_is_off(&["f", "a"], "all", true)]
    #[case::a_kept_one_off(&["f", "space"], "0", false)]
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
