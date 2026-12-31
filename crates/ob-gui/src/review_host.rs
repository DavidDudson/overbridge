//! No window types. An effect of the pane is a [`Job`] that the shell runs off the window's thread; its [`Done`] returns to
//! [`ReviewHost::finish`], which hands the result to the pane and returns the jobs queued next (an approval is two).

use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use ob_diff::parse_diff;
use ob_gui_api::{Key, KeyOutcome, Modifiers, Pane as _, Size, Token};
use ob_gui_diff::{
    Chunk, Effect, LineKind, Move, Outbound, ReviewPane, ReviewView, SHIP_PROMPT, chunks_of,
};
use ob_gui_views::{
    ActionCall, Fetch as _, FetchError, ViewKey, ViewLine, local_review_clear_call,
    review_approve_call, send_call, ship_request_call, thaw_call, thaw_prompt_call, with_notes,
};
use ob_proto::gui::{DiffView, Review};

use crate::actions::Actions;
use crate::daemon::Daemon;
use crate::viewed_file;

/// The overlay has no height of its own to measure.
const SIZE: Size = Size {
    width: 120,
    height: 40,
};

/// Run it on a background thread.
pub(crate) struct Job {
    effect: Effect,
    actions: Arc<Mutex<Actions>>,
    daemon: Option<Daemon>,
}

pub(crate) enum Done {
    List(Result<String, FetchError>),
    Diff {
        ws: String,
        chunks: Result<Vec<Chunk>, String>,
    },
    /// The daemon's answer to a prompt or mark, and the list read after it.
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
    "No server: cannot load the review".to_owned()
}

fn read_list(daemon: Option<&Daemon>) -> Result<String, FetchError> {
    daemon.map_or_else(
        || Err(FetchError::Unavailable("no server socket".to_owned())),
        |daemon| daemon.get(&ViewKey::Review.path()),
    )
}

/// Against the branch base, one chunk per hunk.
fn load_chunks(daemon: Option<&Daemon>, ws: &str) -> Result<Vec<Chunk>, String> {
    if ws.contains('/') {
        return Err(format!("{ws:?} is not a workspace name"));
    }
    let daemon = daemon.ok_or_else(no_obd)?;
    let body = daemon
        .get(&format!("/view/diff/{ws}?scope=committed"))
        .map_err(|error| error.to_string())?;
    let view: DiffView = serde_json::from_str(&body).map_err(|error| error.to_string())?;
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

fn call_of(out: Outbound) -> ActionCall {
    match out {
        Outbound::Type { ws, text, .. } if text == SHIP_PROMPT => ship_request_call(&ws),
        Outbound::Type { ws, text, notes } => with_notes(send_call(&ws, &text), notes.as_deref()),
        Outbound::Thaw { ws, prompt, notes } => {
            with_notes(thaw_prompt_call(&ws, &prompt), notes.as_deref())
        }
        Outbound::Approve { ws, since } => review_approve_call(&ws, &since),
        Outbound::Clear { ws, since } => local_review_clear_call(&ws, &since),
    }
}

impl Job {
    fn post(&self, call: &ActionCall) -> Result<(), String> {
        self.actions.lock().map_or_else(
            |_| Err("Actions unavailable: action state lock failed".to_owned()),
            |mut actions| actions.post(call),
        )
    }

    pub(crate) fn run(self) -> Done {
        let daemon = self.daemon.clone();
        match self.effect.clone() {
            // `ReviewHost::jobs` saves viewed marks itself
            Effect::Refresh | Effect::Viewed { .. } => Done::List(read_list(daemon.as_ref())),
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
                refused: self.post(&call_of(out)).err(),
                list: read_list(daemon.as_ref()),
            },
            Effect::Run(out) => {
                let result = self.post(&call_of(out));
                Done::Delivered {
                    result,
                    list: read_list(daemon.as_ref()),
                }
            }
        }
    }
}

pub(crate) struct ReviewHost {
    pane: ReviewPane,
    actions: Arc<Mutex<Actions>>,
    daemon: Option<Daemon>,
    note: Option<String>,
    /// Wheel pixels short of a whole line.
    wheel: f32,
    /// The chunk's clip and its lines, as last painted.
    pub(crate) drawn: (gpui::ScrollHandle, gpui::ScrollHandle),
    /// Where the viewed marks are saved.
    kept: Option<PathBuf>,
}

/// A chunk in the parts the window lays out: the head and foot stay put, the body scrolls.
pub(crate) struct ChunkLines {
    pub head: Vec<ViewLine>,
    pub body: Vec<ViewLine>,
    pub foot: Vec<ViewLine>,
}

impl ReviewHost {
    pub(crate) fn new(root: PathBuf, daemon: Option<Daemon>) -> Self {
        let mut pane = ReviewPane::new();
        pane.resized(SIZE);

        Self {
            pane,
            actions: Arc::new(Mutex::new(Actions::new(root, daemon.clone()))),
            daemon,
            note: None,
            wheel: 0.0,
            drawn: Default::default(),
            kept: None,
        }
    }

    /// Keeps the viewed marks under `root`, starting from those already there.
    pub(crate) fn keeping(mut self, root: PathBuf) -> Self {
        self.pane.set_viewed(viewed_file::load(&root));
        self.kept = Some(root);
        self
    }

    /// Takes the window's height in text rows.
    pub(crate) fn resize(&mut self, rows: u32) {
        self.pane.resized(Size {
            height: rows,
            ..SIZE
        });
    }

    pub(crate) const fn shown(&mut self, lines: usize) {
        self.pane.set_shown(lines);
    }

    /// Positive `pixels` go toward the top.
    pub(crate) fn wheel(&mut self, pixels: f32, line: f32) {
        let line = line.max(1.0);
        self.wheel += pixels;
        let whole = (self.wheel / line).trunc();
        self.wheel = whole.mul_add(-line, self.wheel);
        let rows = format!("{:.0}", whole.abs()).parse().unwrap_or(0);
        self.pane.scroll(if whole > 0.0 {
            Move::Up(rows)
        } else {
            Move::Down(rows)
        });
    }

    /// `None` while the list is shown.
    pub(crate) fn chunk(&mut self) -> Option<ChunkLines> {
        let ReviewView::Chunk(chunk) = self.pane.view() else {
            return None;
        };
        let mut parts = chunk_lines(&chunk);
        parts.foot.extend(self.note.as_deref().map(ViewLine::fault));
        Some(parts)
    }

    fn job(&self, effect: Effect) -> Job {
        Job {
            effect,
            actions: Arc::clone(&self.actions),
            daemon: self.daemon.clone(),
        }
    }

    fn jobs(&mut self) -> Vec<Job> {
        let effects = self.pane.take_effects();
        effects
            .into_iter()
            .filter_map(|effect| self.unsaved(effect))
            .collect()
    }

    pub(crate) const fn reading(&self) -> bool {
        self.pane.reading()
    }

    pub(crate) fn noting(&self) -> bool {
        self.pane.noting()
    }

    /// Saves viewed marks here, in the order pressed; anything else is a job.
    fn unsaved(&self, effect: Effect) -> Option<Job> {
        let Effect::Viewed { review, seen } = effect else {
            return Some(self.job(effect));
        };
        if let Some(root) = &self.kept {
            viewed_file::keep(root, &review, seen);
        }
        None
    }

    /// For when the pane opens.
    pub(crate) fn reader(&self) -> Job {
        self.job(Effect::Refresh)
    }

    /// `text` is the typed character when printable: a note takes it, not the key's base letter.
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

    /// A `GET /view/review` body. Returns whether to redraw.
    pub(crate) fn apply(&mut self, body: Result<String, FetchError>) -> bool {
        self.take_list(body);

        true
    }

    /// Returns the jobs the pane queued.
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

    pub(crate) fn lines(&mut self) -> Vec<ViewLine> {
        let mut lines = match self.pane.view() {
            ReviewView::List {
                lines,
                selected,
                notice,
            } => list_lines(&lines, selected, &notice),
            ReviewView::Chunk(chunk) => {
                let parts = chunk_lines(&chunk);
                [parts.head, parts.body, parts.foot].concat()
            }
        };
        if let Some(note) = &self.note {
            lines.push(ViewLine::fault(note));
        }

        lines
    }
}

fn list_lines(rows: &[ob_gui_diff::ListLine], selected: usize, notice: &str) -> Vec<ViewLine> {
    let mut lines = vec![ViewLine::plain("Local review", Token::InkBright)];
    if rows.is_empty() {
        lines.push(ViewLine::plain("Nothing waits for review", Token::InkMuted));
    }
    for (at, row) in rows.iter().enumerate() {
        let ice = if row.iceboxed { " · tab closed" } else { "" };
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

    lines
}

fn chunk_lines(chunk: &ob_gui_diff::ChunkView) -> ChunkLines {
    let top = [
        Some(ViewLine::plain(
            format!("{} · {}", chunk.ws, chunk.summary),
            Token::InkBright,
        )),
        Some(ViewLine::plain(chunk.counts.clone(), Token::InkMuted)),
        Some(ViewLine::plain(chunk.place.clone(), Token::Focus)),
        chunk
            .risk
            .as_ref()
            .map(|risk| ViewLine::plain(format!("risk: {risk}"), Token::StatusAttention)),
        chunk
            .note
            .as_ref()
            .map(|note| ViewLine::plain(format!("note: {note}"), Token::InkBright)),
    ];
    let body = chunk.body.iter().map(|line| {
        let token = match line.kind {
            LineKind::Added => Token::StatusDone,
            LineKind::Removed => Token::StatusFailed,
            LineKind::Context => Token::Ink,
        };
        ViewLine::plain(line.text.clone(), token)
    });
    let typing = chunk
        .editing
        .as_ref()
        .map(|typing| ViewLine::plain(format!("note> {typing}"), Token::InkBright));
    let notice =
        (!chunk.notice.is_empty()).then(|| ViewLine::plain(chunk.notice.clone(), Token::InkBright));

    ChunkLines {
        head: top.into_iter().flatten().collect(),
        body: body.collect(),
        foot: typing.into_iter().chain(notice).collect(),
    }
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
    fn a_typed_note_stays_in_the_foot_while_the_wheel_scrolls_the_body() {
        let dir = PathBuf::from("/tmp").join(format!("obg-rev-scroll-{}", std::process::id()));
        let (mut host, _posted) = host_in(&dir);
        drop(press(&mut host, &[("enter", None)]));
        let files = parse_diff(
            "diff --git a/a.rs b/a.rs\n--- a/a.rs\n+++ b/a.rs\n@@ -0,0 +1,3 @@\n+one\n+two\n+three\n",
        )
        .expect("parses");
        host.finish(Done::Diff {
            ws: "ws1".to_owned(),
            chunks: Ok(chunks_of("app", &files)),
        });
        host.resize(10);
        drop(press(&mut host, &[("c", Some("c")), ("h", Some("h"))]));

        host.wheel(-25.0, 20.0);
        let parts = host.chunk().expect("a chunk is open");

        std::fs::remove_dir_all(&dir).unwrap_or_default();
        let text = |lines: &[ViewLine]| lines.iter().map(ViewLine::text).collect::<Vec<_>>();
        assert_eq!(
            (text(&parts.body), text(&parts.foot)),
            (
                vec!["+two".to_owned(), "+three".to_owned()],
                vec!["note> h".to_owned()]
            )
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
    fn dropping_a_mark_posts_the_clear_action() {
        let dir = PathBuf::from("/tmp").join(format!("obg-rev-host-drop-{}", std::process::id()));
        let (mut host, posted) = host_in(&dir);

        let jobs = press(&mut host, &[("d", Some("d"))]);
        for job in jobs {
            host.finish(job.run());
        }

        let sent = posted.lock().expect("lock").clone();
        std::fs::remove_dir_all(&dir).unwrap_or_default();
        assert_eq!(sent.len(), 1);
        assert_eq!(sent[0]["action"], "local-review-clear");
        assert_eq!(sent[0]["args"]["workspace"], "ws1");
        assert!(sent[0]["args"]["since"].is_string());
    }
}
