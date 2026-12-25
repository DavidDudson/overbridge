//! The local-review pane as the shell holds it: the pane, and what each of its effects needs to reach obd.
//!
//! No window type here. An effect of the pane is a [`Job`] the shell runs off the window's thread; its [`Done`] comes back to
//! [`ReviewHost::finish`], which hands the result to the pane and returns the jobs the pane queued next (an approval is two).

use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use ob_diff::parse_diff;
use ob_gui_api::{Key, KeyOutcome, Modifiers, Pane as _, Size, Token};
use ob_gui_diff::{
    Chunk, Effect, LineKind, Outbound, ReviewPane, ReviewView, SHIP_PROMPT, chunks_of,
};
use ob_gui_views::{
    ActionCall, Fetch as _, FetchError, ViewKey, ViewLine, review_approve_call, send_call,
    ship_request_call, thaw_call, thaw_prompt_call,
};
use ob_proto::gui::{Diff, Review};

use crate::actions::Actions;
use crate::daemon::Daemon;

/// The size the pane lays its chunk out for: the overlay has no height of its own to measure.
const SIZE: Size = Size {
    width: 120,
    height: 40,
};

/// One effect of the pane, run on a background thread.
pub(crate) struct Job {
    effect: Effect,
    actions: Arc<Mutex<Actions>>,
    daemon: Option<Daemon>,
}

/// What a [`Job`] came to.
pub(crate) enum Done {
    /// The review list, read again.
    List(Result<String, FetchError>),
    /// The branch diff of a workspace, as chunks.
    Diff {
        ws: String,
        chunks: Result<Vec<Chunk>, String>,
    },
    /// What the daemon did with a prompt or a mark, and the list read after it.
    Delivered {
        result: Result<(), String>,
        list: Result<String, FetchError>,
    },
    /// A wake, or a drop the daemon cannot do: why it was refused, and the list read after it.
    Noted {
        refused: Option<String>,
        list: Result<String, FetchError>,
    },
}

fn no_obd() -> String {
    "no obd socket: the review is served by obd".to_owned()
}

fn read_list(daemon: Option<&Daemon>) -> Result<String, FetchError> {
    daemon.map_or_else(
        || Err(FetchError::Unavailable("no obd socket".to_owned())),
        |daemon| daemon.get(&ViewKey::Review.path()),
    )
}

/// The committed changes of workspace `ws` against its branch base, one chunk per hunk.
fn load_chunks(daemon: Option<&Daemon>, ws: &str) -> Result<Vec<Chunk>, String> {
    if ws.contains('/') {
        return Err(format!("{ws:?} is not a workspace name"));
    }
    let daemon = daemon.ok_or_else(no_obd)?;
    let body = daemon
        .get(&format!("/view/diff/{ws}?scope=committed"))
        .map_err(|error| error.to_string())?;
    let view: Diff = serde_json::from_str(&body).map_err(|error| error.to_string())?;
    let mut chunks = Vec::new();
    for repo in view.repos {
        if let Some(error) = repo.error {
            return Err(format!("{}: {error}", repo.repo));
        }
        let files = parse_diff(&repo.diff).map_err(|error| error.to_string())?;
        chunks.extend(chunks_of(&repo.repo, &files));
    }

    Ok(chunks)
}

/// The action a prompt, wake or mark stands for. A mark is cleared from a terminal: obd has no action for it.
fn call_of(out: Outbound) -> Result<ActionCall, String> {
    match out {
        Outbound::Type { ws, text } if text == SHIP_PROMPT => Ok(ship_request_call(&ws)),
        Outbound::Type { ws, text } => Ok(send_call(&ws, &text)),
        Outbound::Thaw { ws, prompt } => Ok(thaw_prompt_call(&ws, &prompt)),
        Outbound::Approve { ws, since } => Ok(review_approve_call(&ws, &since)),
        Outbound::Clear { ws } => Err(format!(
            "a mark is cleared from a terminal: overbridge local-review clear {ws}"
        )),
    }
}

impl Job {
    fn post(&self, call: &ActionCall) -> Result<(), String> {
        self.actions.lock().map_or_else(
            |_| Err("actions are unavailable".to_owned()),
            |mut actions| actions.post(call),
        )
    }

    pub(crate) fn run(self) -> Done {
        let daemon = self.daemon.clone();
        match self.effect.clone() {
            Effect::Refresh => Done::List(read_list(daemon.as_ref())),
            Effect::LoadDiff { ws } => {
                let chunks = load_chunks(daemon.as_ref(), &ws);
                Done::Diff { ws, chunks }
            }
            Effect::Thaw { ws } => {
                let refused = self.post(&thaw_call(&ws)).err();
                Done::Noted {
                    refused,
                    list: read_list(daemon.as_ref()),
                }
            }
            Effect::Run(out @ Outbound::Clear { .. }) => Done::Noted {
                refused: call_of(out).err(),
                list: read_list(daemon.as_ref()),
            },
            Effect::Run(out) => {
                let result = call_of(out).and_then(|call| self.post(&call));
                Done::Delivered {
                    result,
                    list: read_list(daemon.as_ref()),
                }
            }
        }
    }
}

/// The review pane and the line the shell adds under it.
pub(crate) struct ReviewHost {
    pane: ReviewPane,
    actions: Arc<Mutex<Actions>>,
    daemon: Option<Daemon>,
    note: Option<String>,
}

impl ReviewHost {
    /// A pane that posts through `daemon`.
    pub(crate) fn new(root: PathBuf, daemon: Option<Daemon>) -> Self {
        let mut pane = ReviewPane::new();
        pane.resized(SIZE);

        Self {
            pane,
            actions: Arc::new(Mutex::new(Actions::new(root, daemon.clone()))),
            daemon,
            note: None,
        }
    }

    fn job(&self, effect: Effect) -> Job {
        Job {
            effect,
            actions: Arc::clone(&self.actions),
            daemon: self.daemon.clone(),
        }
    }

    fn jobs(&mut self) -> Vec<Job> {
        self.pane
            .take_effects()
            .into_iter()
            .map(|effect| self.job(effect))
            .collect()
    }

    pub(crate) const fn reading(&self) -> bool {
        self.pane.reading()
    }

    pub(crate) fn noting(&self) -> bool {
        self.pane.noting()
    }

    /// A read of the list with no other effect, for when the pane opens.
    pub(crate) fn reader(&self) -> Job {
        self.job(Effect::Refresh)
    }

    /// Gives `key` to the pane, typed as `text` when it was printable: a note takes what was typed, not the key's base letter.
    /// The jobs to run for what the key asked.
    pub(crate) fn key(&mut self, key: &Key, text: Option<&str>) -> (KeyOutcome, Vec<Job>) {
        self.note = None;
        let plain =
            !key.modifiers.contains(Modifiers::CTRL) && !key.modifiers.contains(Modifiers::ALT);
        let typed = text.filter(|typed| {
            plain && typed.chars().count() == 1 && !typed.chars().any(char::is_control)
        });
        let outcome = match typed {
            Some(typed) => self.pane.key(&Key {
                name: typed.to_owned(),
                modifiers: Modifiers::NONE,
            }),
            None => self.pane.key(key),
        };

        (outcome, self.jobs())
    }

    fn take_list(&mut self, list: Result<String, FetchError>) {
        match list.map_err(|error| error.to_string()).and_then(|body| {
            serde_json::from_str::<Review>(&body).map_err(|error| error.to_string())
        }) {
            Ok(review) => self.pane.set_rows(review.rows),
            Err(why) => self.note = Some(why),
        }
    }

    /// Takes in a read of `GET /view/review`. Returns whether to redraw.
    pub(crate) fn apply(&mut self, body: Result<String, FetchError>) -> bool {
        self.take_list(body);

        true
    }

    /// Takes in what a job came to; the jobs the pane queued because of it.
    pub(crate) fn finish(&mut self, done: Done) -> Vec<Job> {
        match done {
            Done::List(list) => self.take_list(list),
            Done::Diff { ws, chunks } => self.pane.loaded(&ws, chunks),
            Done::Delivered { result, list } => {
                self.pane.delivered(result);
                self.take_list(list);
            }
            Done::Noted { refused, list } => {
                self.note = refused;
                self.take_list(list);
            }
        }

        self.jobs()
    }

    /// What to draw.
    pub(crate) fn lines(&mut self) -> Vec<ViewLine> {
        let mut lines = match self.pane.view() {
            ReviewView::List {
                lines,
                selected,
                notice,
            } => list_lines(&lines, selected, &notice),
            ReviewView::Chunk(chunk) => chunk_lines(&chunk),
        };
        if let Some(note) = &self.note {
            lines.push(ViewLine::plain(format!("! {note}"), Token::StatusFailed));
        }

        lines
    }
}

fn list_lines(rows: &[ob_gui_diff::ListLine], selected: usize, notice: &str) -> Vec<ViewLine> {
    let mut lines = vec![ViewLine::plain("local review", Token::InkBright)];
    if rows.is_empty() {
        lines.push(ViewLine::plain("nothing waits for review", Token::InkMuted));
    }
    for (at, row) in rows.iter().enumerate() {
        let ice = if row.iceboxed { " · iceboxed" } else { "" };
        let risks = if row.risks == 0 {
            String::new()
        } else {
            format!(" · {} risky", row.risks)
        };
        let mut line = ViewLine::plain(
            format!("{} {}{ice}{risks}  {}", row.ws, row.since, row.summary),
            Token::Ink,
        );
        line.selected = at == selected;
        lines.push(line);
    }
    if !notice.is_empty() {
        lines.push(ViewLine::plain(notice, Token::InkBright));
    }
    lines.push(ViewLine::plain(
        "enter open · z thaw · d drop mark · r refresh · q close",
        Token::InkMuted,
    ));

    lines
}

fn chunk_lines(chunk: &ob_gui_diff::ChunkView) -> Vec<ViewLine> {
    let mut lines = vec![
        ViewLine::plain(
            format!("{} · {}", chunk.ws, chunk.summary),
            Token::InkBright,
        ),
        ViewLine::plain(chunk.counts.clone(), Token::InkMuted),
        ViewLine::plain(chunk.place.clone(), Token::Focus),
    ];
    if let Some(risk) = &chunk.risk {
        lines.push(ViewLine::plain(
            format!("risk: {risk}"),
            Token::StatusAttention,
        ));
    }
    if let Some(note) = &chunk.note {
        lines.push(ViewLine::plain(format!("note: {note}"), Token::InkBright));
    }
    for line in &chunk.body {
        let token = match line.kind {
            LineKind::Added => Token::StatusDone,
            LineKind::Removed => Token::StatusFailed,
            LineKind::Context => Token::Ink,
        };
        lines.push(ViewLine::plain(line.text.clone(), token));
    }
    if let Some(typing) = &chunk.editing {
        lines.push(ViewLine::plain(format!("note> {typing}"), Token::InkBright));
    }
    if !chunk.notice.is_empty() {
        lines.push(ViewLine::plain(chunk.notice.clone(), Token::InkBright));
    }
    lines.push(ViewLine::plain(
        "] next · [ previous · } risky · j k scroll · c note · s send · y approve · r reload · q back",
        Token::InkMuted,
    ));

    lines
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use ob_action::HUMAN_TOKEN_FILE;
    use pretty_assertions::assert_eq;
    use serde_json::{Value, json};

    use super::*;
    use crate::test_obd::fake_obd;

    const REVIEW: &str = r#"{"rows":[{"ws":"ws1","summary":"did it","since":"2026-12-01T10:00:00Z","claims":[],"iceboxed":false,"risks":[]}]}"#;
    const OK: &str = r#"{"id":"act-1","status":"ok"}"#;

    fn press(host: &mut ReviewHost, steps: &[(&str, Option<&str>)]) -> Vec<Job> {
        steps
            .iter()
            .flat_map(|(name, text)| {
                host.key(
                    &Key {
                        name: (*name).to_owned(),
                        modifiers: Modifiers::NONE,
                    },
                    *text,
                )
                .1
            })
            .collect()
    }

    fn host_in(dir: &Path) -> (ReviewHost, Arc<Mutex<Vec<Value>>>) {
        let (daemon, posted) = fake_obd(dir, OK, REVIEW);
        std::fs::create_dir_all(dir.join(".overbridge")).expect("meta");
        std::fs::write(dir.join(".overbridge").join(HUMAN_TOKEN_FILE), "s3cret\n").expect("token");
        let mut host = ReviewHost::new(dir.to_owned(), Some(daemon));
        host.finish(host.reader().run());

        (host, posted)
    }

    #[test]
    fn an_approval_types_the_prompt_then_hides_the_row_with_the_token_and_the_mark_shown() {
        let dir = PathBuf::from("/tmp").join(format!("obg-rev-host-{}", std::process::id()));
        let (mut host, posted) = host_in(&dir);
        let mut chunks = press(&mut host, &[("enter", None)]);
        let load = chunks.pop().expect("the diff is read when a review opens");
        host.finish(Done::Diff {
            ws: "ws1".to_owned(),
            chunks: Ok(Vec::new()),
        });
        drop(load);

        let first = press(&mut host, &[("y", Some("y"))]);
        let second: Vec<Job> = first
            .into_iter()
            .flat_map(|job| host.finish(job.run()))
            .collect();
        for job in second {
            host.finish(job.run());
        }

        let sent = posted.lock().expect("lock").clone();
        std::fs::remove_dir_all(&dir).unwrap_or_default();
        assert_eq!(
            sent.iter()
                .map(|body| (
                    body["action"].clone(),
                    body["args"].clone(),
                    body["humanToken"].clone()
                ))
                .collect::<Vec<_>>(),
            vec![
                (
                    Value::from("ship-request"),
                    json!({"workspace": "ws1"}),
                    Value::from("s3cret")
                ),
                (
                    Value::from("review-approve"),
                    json!({"workspace": "ws1", "since": "2026-12-01T10:00:00Z"}),
                    Value::from("s3cret")
                ),
            ]
        );
    }

    #[test]
    fn a_repo_that_could_not_be_read_fails_the_whole_diff() {
        const DIFF: &str =
            r#"{"repos":[{"repo":"app","diff":""},{"repo":"web","diff":"","error":"boom"}]}"#;
        let dir = PathBuf::from("/tmp").join(format!("obg-rev-err-{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("dir");
        let (daemon, _posted) = fake_obd(&dir, OK, DIFF);
        let chunks = load_chunks(Some(&daemon), "ws1");
        std::fs::remove_dir_all(&dir).unwrap_or_default();

        assert_eq!(chunks.err(), Some("web: boom".to_owned()));
    }

    #[test]
    fn dropping_a_mark_says_it_is_done_from_a_terminal_and_posts_nothing() {
        let dir = PathBuf::from("/tmp").join(format!("obg-rev-host-drop-{}", std::process::id()));
        let (mut host, posted) = host_in(&dir);

        let jobs = press(&mut host, &[("d", Some("d"))]);
        for job in jobs {
            host.finish(job.run());
        }

        let sent = posted.lock().expect("lock").len();
        let shown: Vec<String> = host.lines().iter().map(ViewLine::text).collect();
        std::fs::remove_dir_all(&dir).unwrap_or_default();
        assert_eq!(sent, 0);
        assert!(
            shown
                .iter()
                .any(|line| line.contains("overbridge local-review clear ws1")),
            "{shown:?}"
        );
    }
}
