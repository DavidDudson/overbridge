//! What waits on the user, with the two-step approval.
//!
//! A confirmed decision is an [`ActionCall`] (`take_call`) the shell posts to obd with the human token. The shell says whether an
//! agent runs this process and what time it is, so the pane reads no clock.

use ob_gui_api::{Key, KeyOutcome, Pane, Token, key_name};
use ob_proto::gui::{RequestRow, Requests};

use crate::call::ActionCall;
use crate::fetch::Fetch;
use crate::key::ViewKey;
use crate::lines::{Span, ViewLine, error_line, step};
use crate::requests::{Choice, Inbox, Refusal, detail, lines, waits};
use crate::slot::Slot;

const DENY_NOTE_MAX_CHARS: usize = 1000;
const DENY_NOTE_ROW_CHARS: usize = 60;

fn note_rows(text: &str) -> Vec<ViewLine> {
    let typed: Vec<char> = text.chars().chain(['█']).collect();
    let mut rows: Vec<ViewLine> = typed
        .chunks(DENY_NOTE_ROW_CHARS)
        .enumerate()
        .map(|(row, chars)| {
            let lead = if row == 0 { "deny> " } else { "      " };
            let part: String = chars.iter().collect();

            ViewLine::plain(format!("{lead}{part}"), Token::InkBright)
        })
        .collect();

    rows.push(ViewLine::plain(
        "enter denies with this note, esc goes back",
        Token::InkMuted,
    ));
    rows
}

const fn prompt_text(pending: Option<Choice>) -> &'static str {
    match pending {
        None => "a approve  w approve for the workspace  d deny  N deny with a note  esc cancel",
        Some(Choice::Approve { workspace: false }) => "approve? y confirms, esc cancels",
        Some(Choice::Approve { workspace: true }) => {
            "approve and let the workspace run it again? y confirms, esc cancels"
        }
        Some(Choice::Deny) => "deny? y confirms, esc cancels",
    }
}
#[derive(Debug)]
pub struct RequestsPane {
    slot: Slot<Requests>,
    cursor: usize,
    inbox: Inbox,
    noting: Option<String>,
    under_agent: bool,
    now_ms: u64,
    call: Option<ActionCall>,
    note: Option<&'static str>,
    wanted: Option<String>,
}

const fn refusal_text(refusal: Refusal) -> &'static str {
    match refusal {
        Refusal::UnderAgent => "an agent runs this window: requests are for the user",
        Refusal::NotAsked => "pick a request and a choice first",
        Refusal::Stale => "the request changed or is gone: read it again",
        Refusal::Expired => "the request expired",
    }
}

impl RequestsPane {
    /// `under_agent`: an agent runs this process.
    #[must_use]
    pub fn new(under_agent: bool) -> Self {
        Self {
            slot: Slot::new(),
            cursor: 0,
            inbox: Inbox::default(),
            noting: None,
            under_agent,
            now_ms: 0,
            call: None,
            note: None,
            wanted: None,
        }
    }

    #[must_use]
    pub const fn view_key() -> ViewKey {
        ViewKey::Requests
    }

    /// Returns whether to redraw.
    pub fn refresh(&mut self, fetch: &dyn Fetch) -> bool {
        let before = self.shown_id();
        let changed = self.slot.refresh(fetch, &Self::view_key());
        let followed = before
            .as_deref()
            .and_then(|id| self.slot.model()?.rows.iter().position(|row| row.id == id));
        if let Some(index) = followed {
            self.cursor = index;
        } else {
            let len = self.slot.model().map_or(0, |model| model.rows.len());
            self.cursor = step(self.cursor, 0, len);
            self.inbox.cancel();
            self.noting = None;
        }
        self.land();

        changed
    }

    pub fn select_workspace(&mut self, ws: &str) {
        self.wanted = Some(ws.to_owned());
        self.land();
    }

    fn land(&mut self) {
        if self.noting.is_some() {
            self.wanted = None;
            return;
        }
        let Some(model) = self.slot.model() else {
            return;
        };
        let Some(ws) = self.wanted.take() else {
            return;
        };
        let of_ws = |row: &RequestRow| row.ws == ws;
        let found = model
            .rows
            .iter()
            .position(|row| of_ws(row) && waits(row))
            .or_else(|| model.rows.iter().position(of_ws));
        if let Some(index) = found.filter(|index| *index != self.cursor) {
            self.cursor = index;
            self.inbox.cancel();
        }
    }

    #[must_use]
    pub fn waiting_in(&self, ws: &str) -> usize {
        self.slot.model().map_or(0, |model| {
            model
                .rows
                .iter()
                .filter(|row| row.ws == ws && waits(row))
                .count()
        })
    }

    #[must_use]
    pub const fn wants_escape(&self) -> bool {
        self.inbox.reviewing() || self.noting.is_some()
    }

    #[must_use]
    pub const fn cursor(&self) -> usize {
        self.cursor
    }

    #[must_use]
    pub fn anchor(&self) -> usize {
        let above = usize::from(self.slot.error().is_some());
        let rows = self.slot.model().map_or(0, |model| model.rows.len());

        above.saturating_add(if self.inbox.reviewing() {
            rows.saturating_add(1)
        } else {
            self.cursor
        })
    }

    /// Milliseconds since the epoch, for request expiry.
    pub const fn set_now(&mut self, now_ms: u64) {
        self.now_ms = now_ms;
    }

    /// The confirmed decision, returned once.
    pub const fn take_call(&mut self) -> Option<ActionCall> {
        self.call.take()
    }

    #[must_use]
    pub const fn writing(&self) -> bool {
        self.noting.is_some()
    }

    pub fn insert(&mut self, text: &str) {
        if let Some(note) = &mut self.noting {
            let room = DENY_NOTE_MAX_CHARS.saturating_sub(note.chars().count());

            note.extend(text.chars().filter(|ch| !ch.is_control()).take(room));
        }
    }

    fn start_note(&mut self) {
        if self.inbox.reviewing() && self.inbox.pending().is_none() {
            self.note = None;
            self.noting = Some(String::new());
        }
    }

    fn finish_note(&mut self) {
        let Some(text) = self.noting.take() else {
            return;
        };
        if text.trim().is_empty() {
            self.note = Some("write why you deny it first");
            self.noting = Some(text);
            return;
        }
        self.inbox.choose(Choice::Deny);
        self.confirm();
        if let Some(call) = &mut self.call {
            call.args.insert("note".to_owned(), text.into());
        }
    }
    fn shown_id(&self) -> Option<String> {
        self.slot
            .model()?
            .rows
            .get(self.cursor)
            .map(|row| row.id.clone())
    }

    fn move_cursor(&mut self, delta: isize) {
        let len = self.slot.model().map_or(0, |model| model.rows.len());
        self.cursor = step(self.cursor, delta, len);
        self.inbox.cancel();
    }

    fn review(&mut self) {
        if let Some(row) = self
            .slot
            .model()
            .and_then(|model| model.rows.get(self.cursor))
        {
            self.inbox.review(row);
        }
    }

    fn confirm(&mut self) {
        let Some(model) = self.slot.model() else {
            return;
        };
        match self.inbox.confirm(model, self.now_ms, self.under_agent) {
            Ok(call) => {
                self.call = Some(call);
                self.note = None;
            }
            Err(refusal) => self.note = Some(refusal_text(refusal)),
        }
    }

    #[must_use]
    pub fn lines(&self) -> Vec<ViewLine> {
        let mut out: Vec<ViewLine> = self.slot.error().map(error_line).into_iter().collect();
        let Some(model) = self.slot.model() else {
            if out.is_empty() {
                out.push(ViewLine::plain("no requests read yet", Token::InkMuted));
            }
            return out;
        };
        if model.rows.is_empty() {
            out.push(ViewLine::plain("nothing waits on you", Token::InkMuted));
        }
        for (index, line) in lines(model).iter().enumerate() {
            let token = if line.actionable {
                Token::Ink
            } else {
                Token::InkMuted
            };
            out.push(ViewLine {
                spans: vec![
                    Span::new(format!("{} ", line.short_id), Token::InkMuted),
                    Span::new(format!("{}  ", line.request.ws), Token::InkBright),
                    Span::new(line.command.clone(), token),
                ],
                selected: index == self.cursor,
            });
        }
        if self.inbox.reviewing()
            && let Some(row) = model.rows.get(self.cursor)
        {
            let shown = detail(row);
            out.push(ViewLine::plain("", Token::Ink));
            out.push(ViewLine::plain(
                format!("run   {}", shown.command),
                Token::Ink,
            ));
            out.push(ViewLine::plain(
                format!("in    {}", shown.cwd),
                Token::InkMuted,
            ));
            out.push(ViewLine::plain(
                format!("why   {}", shown.why),
                Token::InkMuted,
            ));
            out.extend(
                shown
                    .taint
                    .iter()
                    .map(|text| ViewLine::plain(format!("taint {text}"), Token::StatusAttention)),
            );
            if let Some(text) = &self.noting {
                out.extend(note_rows(text));
            } else {
                out.push(ViewLine::plain(
                    prompt_text(self.inbox.pending()),
                    Token::InkBright,
                ));
            }
        }
        if let Some(note) = self.note {
            out.push(ViewLine::plain(format!("! {note}"), Token::StatusFailed));
        }

        out
    }
}

impl Pane<Vec<ViewLine>> for RequestsPane {
    fn title(&self) -> String {
        "requests".to_owned()
    }

    fn key(&mut self, key: &Key) -> KeyOutcome {
        let name = key_name(key);
        if let Some(note) = &mut self.noting {
            match name.as_str() {
                "enter" => self.finish_note(),
                "escape" => self.noting = None,
                "backspace" => {
                    note.pop();
                }
                _other => {}
            }
            return KeyOutcome::Consumed;
        }
        match name.as_str() {
            "j" | "down" => self.move_cursor(1),
            "k" | "up" => self.move_cursor(-1),
            "enter" => {
                self.note = None;
                self.review();
            }
            "a" => self.inbox.choose(Choice::Approve { workspace: false }),
            "w" => self.inbox.choose(Choice::Approve { workspace: true }),
            "d" => self.inbox.choose(Choice::Deny),
            "N" => self.start_note(),
            "y" => self.confirm(),
            "escape" => {
                self.note = None;
                self.inbox.cancel();
            }
            _other => return KeyOutcome::Ignored,
        }

        KeyOutcome::Consumed
    }

    fn view(&mut self) -> Vec<ViewLine> {
        self.lines()
    }
}

#[cfg(test)]
mod tests {
    use ob_gui_api::Modifiers;
    use ob_proto::gui::RequestStatus;
    use pretty_assertions::assert_eq;

    use super::*;
    use crate::call::{request_approve_call, request_deny_call};
    use crate::fetch::FetchError;

    struct Served(String);

    impl Fetch for Served {
        fn get(&self, _path: &str) -> Result<String, FetchError> {
            Ok(self.0.clone())
        }
    }

    fn row(id: &str, digest: &str) -> RequestRow {
        RequestRow {
            id: id.to_owned(),
            ws: "ws1".to_owned(),
            argv: vec!["rm".to_owned(), "x".to_owned()],
            cwd: "/work".to_owned(),
            why: "clean".to_owned(),
            tainted: false,
            taint: Vec::new(),
            created_at: 0,
            expires_at: 1000,
            timeout_ms: None,
            status: RequestStatus::Pending,
            digest: digest.to_owned(),
            kind: None,
        }
    }

    fn pane_with(rows: Vec<RequestRow>, under_agent: bool) -> RequestsPane {
        let mut pane = RequestsPane::new(under_agent);
        let body = serde_json::to_string(&Requests { rows }).unwrap_or_default();
        pane.refresh(&Served(body));
        pane
    }

    fn press(pane: &mut RequestsPane, names: &[&str]) {
        for name in names {
            pane.key(&Key {
                name: (*name).to_owned(),
                modifiers: Modifiers::NONE,
            });
        }
    }

    fn texts(pane: &RequestsPane) -> Vec<String> {
        pane.lines().iter().map(ViewLine::text).collect()
    }

    #[test]
    fn a_decision_is_a_call_only_after_pick_choice_and_confirm() {
        let mut pane = pane_with(vec![row("abcdef123456", "d1")], false);

        press(&mut pane, &["y"]);
        assert_eq!(pane.take_call(), None);
        press(&mut pane, &["enter", "w", "y"]);

        assert_eq!(
            pane.take_call(),
            Some(request_approve_call("abcdef123456", "d1", true))
        );
        assert_eq!(pane.take_call(), None);
    }

    #[test]
    fn selecting_a_workspace_moves_to_its_first_request_once_and_counts_it() {
        let mut other = row("aaaa", "d1");
        other.ws = "ws2".to_owned();
        let rows = vec![other, row("bbbb", "d2"), row("cccc", "d3")];
        let mut pane = RequestsPane::new(false);
        pane.select_workspace("ws1");
        pane.refresh(&Served(
            serde_json::to_string(&Requests { rows }).unwrap_or_default(),
        ));
        let selected = |pane: &RequestsPane| pane.lines().iter().position(|line| line.selected);

        assert_eq!(selected(&pane), Some(1));
        assert_eq!(pane.lines().len(), 3);
        assert_eq!(
            [
                pane.waiting_in("ws1"),
                pane.waiting_in("ws2"),
                pane.waiting_in("ws3")
            ],
            [2, 1, 0]
        );
        press(&mut pane, &["j"]);
        assert_eq!((selected(&pane), pane.anchor()), (Some(2), 2));
        press(&mut pane, &["enter"]);
        assert_eq!(pane.anchor(), 4);
        pane.select_workspace("ws2");
        press(&mut pane, &["y"]);

        assert_eq!(selected(&pane), Some(0));
        assert_eq!(pane.take_call(), None);
    }

    #[test]
    fn deny_and_cancel() {
        let mut pane = pane_with(vec![row("abc", "d1")], false);

        press(&mut pane, &["enter", "d", "escape", "y"]);
        assert_eq!(pane.take_call(), None);
        press(&mut pane, &["enter", "d", "y"]);

        assert_eq!(pane.take_call(), Some(request_deny_call("abc", "d1")));
    }

    #[test]
    fn shift_n_denies_with_the_typed_note() {
        let mut pane = pane_with(vec![row("abc", "d1")], false);

        press(&mut pane, &["N"]);
        assert!(!pane.writing());
        press(&mut pane, &["enter", "N", "enter"]);
        assert_eq!(pane.take_call(), None);
        pane.insert("use rgx");
        press(&mut pane, &["backspace", "enter"]);

        let mut expected = request_deny_call("abc", "d1");
        expected.args.insert("note".to_owned(), "use rg".into());
        assert_eq!(pane.take_call(), Some(expected));
        assert!(!pane.writing());
    }

    #[test]
    fn a_long_note_wraps_so_its_end_stays_on_screen() {
        let mut pane = pane_with(vec![row("abc", "d1")], false);

        press(&mut pane, &["enter", "N"]);
        pane.insert(&"a".repeat(60));
        pane.insert("end");

        let shown = texts(&pane);
        assert_eq!(
            shown[shown.len() - 3..],
            [
                format!("deny> {}", "a".repeat(60)),
                "      end█".to_owned(),
                "enter denies with this note, esc goes back".to_owned(),
            ]
        );
    }

    #[test]
    fn escape_drops_the_note_and_keeps_the_review() {
        let mut pane = pane_with(vec![row("abc", "d1")], false);

        press(&mut pane, &["enter", "N"]);
        pane.insert("no");
        press(&mut pane, &["escape", "d", "y"]);

        assert_eq!(pane.take_call(), Some(request_deny_call("abc", "d1")));
    }

    #[test]
    fn an_agent_never_confirms_and_the_user_is_told_why() {
        let mut pane = pane_with(vec![row("abc", "d1")], true);

        press(&mut pane, &["enter", "a", "y"]);

        assert_eq!(pane.take_call(), None);
        assert_eq!(
            texts(&pane).last().map(String::as_str),
            Some("! an agent runs this window: requests are for the user")
        );
    }

    #[test]
    fn a_request_that_changed_under_the_cursor_is_refused() {
        let mut pane = pane_with(vec![row("abc", "d1")], false);
        press(&mut pane, &["enter", "a"]);
        let body = serde_json::to_string(&Requests {
            rows: vec![row("abc", "d2")],
        })
        .unwrap_or_default();
        pane.refresh(&Served(body));

        press(&mut pane, &["y"]);

        assert_eq!(pane.take_call(), None);
        assert_eq!(
            texts(&pane).last().map(String::as_str),
            Some("! the request changed or is gone: read it again")
        );
    }

    #[test]
    fn a_row_that_leaves_above_the_cursor_neither_moves_the_request_nor_keeps_a_stale_choice() {
        let mut pane = pane_with(
            vec![row("pppp", "d0"), row("aaaa", "d1"), row("bbbb", "d2")],
            false,
        );
        press(&mut pane, &["j", "enter", "a"]);
        let gone = serde_json::to_string(&Requests {
            rows: vec![row("aaaa", "d1"), row("bbbb", "d2")],
        })
        .unwrap_or_default();
        pane.refresh(&Served(gone));
        press(&mut pane, &["y"]);

        assert_eq!(
            pane.take_call(),
            Some(request_approve_call("aaaa", "d1", false))
        );

        press(&mut pane, &["enter", "a"]);
        let removed = serde_json::to_string(&Requests {
            rows: vec![row("bbbb", "d2")],
        })
        .unwrap_or_default();
        pane.refresh(&Served(removed));
        press(&mut pane, &["y"]);

        assert_eq!(pane.take_call(), None);
    }

    #[test]
    fn the_list_and_the_prompt_show_what_the_user_decides() {
        let mut pane = pane_with(
            vec![row("abcdef123456", "d1"), row("zzzzzzzzzzzz", "d2")],
            false,
        );
        press(&mut pane, &["j", "enter", "a"]);

        assert_eq!(
            texts(&pane),
            [
                "abcdef12 ws1  rm x",
                "zzzzzzzz ws1  rm x",
                "",
                "run   rm x",
                "in    /work",
                "why   clean",
                "approve? y confirms, esc cancels",
            ]
        );
        assert_eq!(
            pane.lines()
                .iter()
                .map(|line| line.selected)
                .collect::<Vec<_>>()[..2],
            [false, true]
        );
    }
}
