use std::hash::{DefaultHasher, Hash as _, Hasher as _};
use std::io::{self, Write as _};

use ob_propose::{ReplyTarget, Status, parse_patch, read_batch};
use rustix::event::{PollFd, PollFlags, Timespec, poll};
use rustix::io::read;
use rustix::stdio::{stdin, stdout};
use rustix::termios::{OptionalActions, Termios, tcgetattr, tcgetwinsize, tcsetattr};

use crate::editor::open_editor;
use crate::error::DecideError;
use crate::input::{Input, Pending, feed, idle};
use crate::text::{ENTER_SCREEN, LEAVE_SCREEN, frame};
use crate::ui::{Action, Room, UiState, body_height, body_of, current_of, screen, settle, step};

/// How often the pane looks for a revision the agent sent.
const POLL_MS: i64 = 400;

pub struct Pane<'pane> {
    pub meta: &'pane std::path::Path,
    pub ws: &'pane str,
    /// Asks the daemon to decide the proposal at its revision; the error says why it did not.
    pub remote: &'pane dyn Fn(u64, u64, &Action) -> Result<(), DecideError>,
}

impl std::fmt::Debug for Pane<'_> {
    fn fmt(&self, file: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        file.debug_struct("Pane")
            .field("ws", &self.ws)
            .finish_non_exhaustive()
    }
}

struct Raw {
    original: Termios,
    raw: Termios,
}

impl Raw {
    fn enter() -> io::Result<Self> {
        let original = tcgetattr(stdin())?;
        let mut raw = original.clone();

        raw.make_raw();
        tcsetattr(stdin(), OptionalActions::Flush, &raw)?;

        Ok(Self { original, raw })
    }

    fn suspend(&self) {
        match tcsetattr(stdin(), OptionalActions::Flush, &self.original) {
            Ok(()) | Err(_) => {}
        }
    }

    fn resume(&self) {
        match tcsetattr(stdin(), OptionalActions::Flush, &self.raw) {
            Ok(()) | Err(_) => {}
        }
    }
}

impl Drop for Raw {
    fn drop(&mut self) {
        self.suspend();
    }
}

fn write_out(text: &str) -> bool {
    let mut out = io::stdout().lock();

    out.write_all(text.as_bytes())
        .and_then(|()| out.flush())
        .is_ok()
}

fn size() -> (usize, usize) {
    tcgetwinsize(stdout()).map_or((24, 80), |found| {
        (
            usize::from(found.ws_row)
                .max(1)
                .max(if found.ws_row == 0 { 24 } else { 1 }),
            if found.ws_col == 0 {
                80
            } else {
                usize::from(found.ws_col)
            },
        )
    })
}

enum Wait {
    Input(Vec<u8>),
    Tick,
    Gone,
}

fn wait_input() -> Wait {
    let timeout = Timespec {
        tv_sec: 0,
        tv_nsec: POLL_MS * 1_000_000,
    };
    let input = stdin();
    let mut fds = [PollFd::new(&input, PollFlags::IN)];

    match poll(&mut fds, Some(&timeout)) {
        Ok(0) | Err(rustix::io::Errno::INTR) => Wait::Tick,
        Ok(_) => {
            let mut buffer = [0_u8; 4096];

            match read(stdin(), &mut buffer) {
                Ok(0) | Err(_) => Wait::Gone,
                Ok(count) => Wait::Input(buffer.get(..count).unwrap_or_default().to_vec()),
            }
        }
        Err(_) => Wait::Gone,
    }
}

enum Flow {
    Stay,
    Close,
}

fn handle_all(
    pane: &Pane<'_>,
    open: &Editor<'_>,
    state: &mut UiState,
    last: &mut String,
    inputs: &[Input],
) -> Flow {
    for input in inputs {
        if matches!(handle(pane, open, state, input), Flow::Close) {
            return Flow::Close;
        }

        last.clear();
    }

    Flow::Stay
}

type Editor<'editor> = dyn Fn(&std::path::Path, u64) -> Option<String> + 'editor;

fn handle(pane: &Pane<'_>, open: &Editor<'_>, state: &mut UiState, input: &Input) -> Flow {
    let batch = read_batch(pane.meta, pane.ws);
    let Some(proposal) = current_of(state, &batch) else {
        // nothing pending: any key closes once everything is decided; while a revision is awaited only q does
        let closes = matches!(input, Input::Key(key) if key == "q" || key == "ctrl-c");

        return if batch.is_done() || closes {
            Flow::Close
        } else {
            Flow::Stay
        };
    };
    let (rows, cols) = size();
    let room = Room {
        body: body_of(&batch, Some(proposal), cols).len(),
        height: body_height(rows, Some(proposal), &batch),
    };
    let next = step(state, input, room);

    *state = next.state;

    if matches!(input, Input::Key(_)) {
        state.notice = None;
    }

    let action = match (&next.action, &proposal.reply) {
        (Action::Edit, Some(reply)) => edited_reply(pane, open, reply).unwrap_or_else(|why| {
            state.notice = Some(why);
            Action::None
        }),
        (action, _) => action.clone(),
    };

    match action {
        Action::Quit => return Flow::Close,
        Action::None => {}
        Action::Approve | Action::Deny | Action::Edit | Action::Change(_) | Action::Rewrite(_) => {
            // every decision is the daemon's; with no daemon the proposal stays pending
            let decided = (pane.remote)(proposal.id, proposal.rev, &action);

            // the daemon applied the diff; the pane only opens the editor, as it owns this terminal
            // an unanswered request may still have applied, so the batch decides
            let applied = decided.is_ok()
                || read_batch(pane.meta, pane.ws)
                    .proposals
                    .iter()
                    .any(|item| item.id == proposal.id && item.status == Status::Edited);

            if applied && matches!(action, Action::Edit) {
                let line = parse_patch(&proposal.diff).map_or(1, |parsed| parsed.first_change);

                drop(open(
                    &std::path::Path::new(&proposal.dir).join(&proposal.file),
                    line,
                ));
            }
            if let (Action::Rewrite(_), Some(reply), Ok(())) = (&action, &proposal.reply, &decided)
            {
                drop(std::fs::remove_file(draft_of(pane, reply)));
            }
            let after = read_batch(pane.meta, pane.ws);
            // a lost answer may still have decided it, so only an unchanged proposal is reported
            let unchanged = after.proposals.iter().any(|item| {
                item.id == proposal.id && item.rev == proposal.rev && item.status == Status::Pending
            });

            *state = settle(state.clone(), &after);
            state.notice = decided
                .err()
                .filter(|_| unchanged)
                .map(|why| why.to_string());
        }
    }

    Flow::Stay
}

fn draft_of(pane: &Pane<'_>, reply: &ReplyTarget) -> std::path::PathBuf {
    let mut written = DefaultHasher::new();

    reply.body.hash(&mut written);
    pane.meta.join("propose").join(format!(
        "{}.reply-{}-{:x}.md",
        pane.ws,
        reply.thread,
        written.finish()
    ))
}

fn edited_reply(pane: &Pane<'_>, open: &Editor<'_>, reply: &ReplyTarget) -> Result<Action, String> {
    let file = draft_of(pane, reply);

    if !file.exists() {
        std::fs::write(&file, &reply.body).map_err(|error| error.to_string())?;
    }
    if let Some(why) = open(&file, 1) {
        return Err(why);
    }
    let text = std::fs::read_to_string(&file).map_err(|error| error.to_string())?;

    match text.trim() {
        edited if edited.is_empty() || edited == reply.body => {
            drop(std::fs::remove_file(&file));

            Ok(Action::None)
        }
        edited => Ok(Action::Rewrite(edited.to_owned())),
    }
}

/// Returns at once when there is no terminal.
pub fn review_pane(pane: &Pane<'_>) {
    let Ok(raw) = Raw::enter() else { return };

    write_out(ENTER_SCREEN);

    let mut state = settle(UiState::initial(), &read_batch(pane.meta, pane.ws));
    let mut last = String::new();
    let mut pending = Pending::default();
    let draw = |state: &UiState, last: &mut String| -> bool {
        let (rows, cols) = size();
        let painted = frame(
            &screen(state, &read_batch(pane.meta, pane.ws), rows, cols),
            rows,
            cols,
        );

        if painted == *last {
            return true;
        }

        let shown = write_out(&painted);

        *last = painted;

        shown
    };
    let edit = |abs: &std::path::Path, line: u64| {
        raw.suspend();
        write_out(LEAVE_SCREEN);

        let result = open_editor(abs, line);

        write_out(ENTER_SCREEN);
        raw.resume();

        result
    };
    draw(&state, &mut last);

    loop {
        match wait_input() {
            Wait::Gone => break,
            Wait::Tick => {
                let (inputs, next) = idle(pending);

                pending = next;
                state = settle(state, &read_batch(pane.meta, pane.ws));
                if matches!(
                    handle_all(pane, &edit, &mut state, &mut last, &inputs),
                    Flow::Close
                ) {
                    break;
                }
            }
            Wait::Input(bytes) => {
                let (inputs, next) = feed(&pending, &bytes);

                pending = next;
                if matches!(
                    handle_all(pane, &edit, &mut state, &mut last, &inputs),
                    Flow::Close
                ) {
                    break;
                }
            }
        }

        if !draw(&state, &mut last) {
            break;
        }
    }

    write_out(LEAVE_SCREEN);
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;
    use std::path::{Path, PathBuf};

    use ob_propose::{Kind, ModelError, NewProposal, add, update_batch};
    use pretty_assertions::assert_eq;
    use rstest::rstest;

    use super::*;

    const DIFF: &str = "--- a/a.md\n+++ b/a.md\n@@ -3 +3 @@\n-x\n+y\n";

    fn seed(meta: &Path) {
        let item = NewProposal {
            dir: "/repo".to_owned(),
            file: "a.md".to_owned(),
            kind: Kind::Docs,
            why: "why".to_owned(),
            diff: DIFF.to_owned(),
            applied: false,
        };

        drop(update_batch::<ModelError>(meta, "w1", |batch| {
            Ok(add(&batch, vec![item]).0)
        }));
    }

    type Outcome = (Vec<String>, Vec<(PathBuf, u64)>, Status);

    fn press(key: &str, daemon_up: bool) -> Outcome {
        let dir = tempfile::tempdir().expect("tempdir");
        let asked = RefCell::new(Vec::new());
        let opened = RefCell::new(Vec::new());
        let remote = |id: u64, rev: u64, action: &Action| {
            asked.borrow_mut().push(format!("{id} {rev} {action:?}"));

            if daemon_up {
                Ok(())
            } else {
                Err(DecideError::Unreachable)
            }
        };
        let editor = |file: &Path, line: u64| {
            opened.borrow_mut().push((file.to_path_buf(), line));

            None
        };
        let pane = Pane {
            meta: dir.path(),
            ws: "w1",
            remote: &remote,
        };

        seed(dir.path());

        let mut state = settle(UiState::initial(), &read_batch(dir.path(), "w1"));

        assert!(matches!(
            handle(&pane, &editor, &mut state, &Input::Key(key.to_owned())),
            Flow::Stay
        ));

        let status = read_batch(dir.path(), "w1").proposals[0].status;

        (asked.into_inner(), opened.into_inner(), status)
    }

    #[test]
    fn a_decision_is_the_daemons_and_the_pane_changes_nothing() {
        assert_eq!(
            [press("y", true), press("n", true), press("y", false)],
            [
                (vec!["1 0 Approve".to_owned()], vec![], Status::Pending),
                (vec!["1 0 Deny".to_owned()], vec![], Status::Pending),
                (vec!["1 0 Approve".to_owned()], vec![], Status::Pending),
            ]
        );
    }

    /// What the daemon was asked after these reads reach the pane.
    fn asked_after(reads: &[&[u8]]) -> Vec<Action> {
        let dir = tempfile::tempdir().expect("tempdir");
        let asked = RefCell::new(Vec::new());
        let remote = |_: u64, _: u64, action: &Action| {
            asked.borrow_mut().push(action.clone());
            Ok(())
        };
        let pane = Pane {
            meta: dir.path(),
            ws: "w1",
            remote: &remote,
        };

        seed(dir.path());

        let mut state = settle(UiState::initial(), &read_batch(dir.path(), "w1"));
        let (mut last, mut pending) = (String::new(), Pending::default());

        for bytes in reads {
            let (inputs, next) = feed(&pending, bytes);

            pending = next;
            assert!(matches!(
                handle_all(&pane, &|_, _| None, &mut state, &mut last, &inputs),
                Flow::Stay
            ));
        }

        asked.into_inner()
    }

    #[rstest]
    #[case::in_review_mode(&[b"\x1b[200~one\ry\nn e q\x1b[201~".as_slice()], &[])]
    #[case::cut_between_reads(&[b"\x1b[200~one\r".as_slice(), b"y\r\x1b[20".as_slice(), b"1~".as_slice()], &[])]
    #[case::start_marker_cut(&[b"\x1b[20".as_slice(), b"0~\ry\x1b[201~".as_slice()], &[])]
    #[case::a_key_after_the_paste(
        &[b"\x1b[200~n\x1b[201~y".as_slice()],
        &[Action::Approve]
    )]
    #[case::start_marker_cut_early(
        &[b"\x1b".as_slice(), b"[200~y\x1b[201~".as_slice()],
        &[]
    )]
    #[case::start_marker_cut_after_the_bracket(
        &[b"\x1b[".as_slice(), b"200~y\x1b[201~".as_slice()],
        &[]
    )]
    #[case::line_breaks_at_the_ends_and_bidi(
        &[b"c\x1b[200~\nfoo\xe2\x80\xae\n\x1b[201~bar\r".as_slice()],
        &[Action::Change("foo bar".to_owned())]
    )]
    #[case::into_a_note(
        &[b"c\x1b[200~first\r\ny\tn".as_slice(), b"\x1b[201~".as_slice(), b"\r".as_slice()],
        &[Action::Change("first y n".to_owned())]
    )]
    fn a_paste_is_only_ever_note_text(#[case] reads: &[&[u8]], #[case] asked: &[Action]) {
        assert_eq!(asked_after(reads), asked);
    }

    #[test]
    fn a_refused_decision_says_why_until_the_next_key() {
        let dir = tempfile::tempdir().expect("tempdir");
        let remote = |_: u64, _: u64, _: &Action| {
            Err(DecideError::Refused("needs the human token".to_owned()))
        };
        let pane = Pane {
            meta: dir.path(),
            ws: "w1",
            remote: &remote,
        };

        seed(dir.path());

        let mut state = settle(UiState::initial(), &read_batch(dir.path(), "w1"));
        let mut after = |key: &str| {
            let input = Input::Key(key.to_owned());
            assert!(matches!(
                handle(&pane, &|_, _| None, &mut state, &input),
                Flow::Stay
            ));

            state.notice.clone()
        };

        assert_eq!(
            [after("y"), after("j")],
            [Some("needs the human token".to_owned()), None]
        );
    }

    #[test]
    fn a_lost_answer_for_an_applied_decision_reports_nothing() {
        let dir = tempfile::tempdir().expect("tempdir");
        let meta = dir.path();
        let remote = |_: u64, _: u64, _: &Action| {
            drop(update_batch::<ModelError>(meta, "w1", |mut batch| {
                batch.proposals[0].status = Status::Approved;
                Ok(batch)
            }));

            Err(DecideError::Indeterminate("no answer".to_owned()))
        };
        let pane = Pane {
            meta,
            ws: "w1",
            remote: &remote,
        };

        seed(meta);

        let mut state = settle(UiState::initial(), &read_batch(meta, "w1"));
        let input = Input::Key("y".to_owned());

        assert!(matches!(
            handle(&pane, &|_, _| None, &mut state, &input),
            Flow::Stay
        ));
        assert_eq!(state.notice, None);
    }

    #[test]
    fn an_edit_opens_the_editor_only_once_the_daemon_applied_the_diff() {
        assert_eq!(
            [press("e", true), press("e", false)],
            [
                (
                    vec!["1 0 Edit".to_owned()],
                    vec![(PathBuf::from("/repo/a.md"), 3)],
                    Status::Pending
                ),
                (vec!["1 0 Edit".to_owned()], vec![], Status::Pending),
            ]
        );
    }
}
