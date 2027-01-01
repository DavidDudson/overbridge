//! No window types. A decision is a [`Job`] that the shell runs off the window's thread; its [`Done`] returns to
//! [`ProposalsHost::finish`], which shows why obd refused it and takes in the proposals read afterwards.

use std::collections::{BTreeSet, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use ob_gui_api::{Key, KeyOutcome, Pane as _};
use ob_gui_views::{
    ActionCall, DiffPlace, EditTarget, FetchError, PaneButton, ProposalShown, ProposalsPane,
    RequestScope, ViewKey, ViewLine,
};
use serde_json::Value;

use crate::actions::Actions;
use crate::daemon::Daemon;
use crate::terminals::editor_ready;
use crate::top_host::Prefetched;

/// Blocking: run it on a background thread. Posts the decision, if any, before the read.
pub(crate) struct Job {
    calls: Vec<ActionCall>,
    actions: Arc<Mutex<Actions>>,
    daemon: Option<Daemon>,
    edit: Option<Edit>,
    /// Reads the changes of the root config too.
    rules: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Edit {
    pub(crate) ws: String,
    pub(crate) path: PathBuf,
    pub(crate) line: u32,
}

impl Edit {
    fn of(target: EditTarget) -> Result<Self, String> {
        let dir = target
            .dir
            .ok_or("the server names no folder for this proposal")?;

        Ok(Self {
            ws: target.ws,
            path: Path::new(&dir).join(target.file),
            line: changed_line(&target.diff),
        })
    }
}

fn changed_line(diff: &str) -> u32 {
    let mut lines = diff.lines().skip_while(|line| !line.starts_with("@@"));
    let start = lines
        .next()
        .and_then(|header| header.split_once('+'))
        .and_then(|(_, new)| new.split([',', ' ']).next()?.parse::<u32>().ok())
        .unwrap_or(1);
    if !lines.clone().any(|line| line.starts_with('+')) {
        return start.max(1);
    }
    let context = lines.take_while(|line| line.starts_with(' ')).count();

    start
        .saturating_add(u32::try_from(context).unwrap_or(0))
        .max(1)
}

pub(crate) struct Done {
    edit: Option<Edit>,
    decided: bool,
    note: Option<String>,
    /// The workspace, id and revision of each decision obd did not take.
    refused: Vec<Decision>,
    body: Result<String, FetchError>,
    rules: Option<Result<String, FetchError>>,
}

impl Job {
    pub(crate) fn run(self) -> Done {
        let decided = !self.calls.is_empty();
        let call = self.calls.first().cloned();
        let (note, refused) = if decided {
            post(&self.actions, &self.calls)
        } else {
            (None, Vec::new())
        };
        let read = |key: &ViewKey| {
            self.daemon.as_ref().map_or_else(
                || Err(FetchError::Unavailable("no server socket".to_owned())),
                |daemon| ob_gui_views::Fetch::get(daemon, &key.path()),
            )
        };
        let body = read(&ViewKey::Proposals);
        let rules = self.rules.then(|| read(&ViewKey::Requests));

        let applied = note.is_none()
            || call
                .zip(body.as_ref().ok())
                .is_some_and(|(call, body)| no_longer_open(body, &call));

        Done {
            edit: self.edit.filter(|_| applied),
            decided,
            note,
            refused,
            body,
            rules,
        }
    }
}

fn no_longer_open(body: &str, call: &ActionCall) -> bool {
    let Ok(view) = serde_json::from_str::<Value>(body) else {
        return false;
    };

    view.get("rows")
        .and_then(Value::as_array)
        .is_some_and(|rows| {
            !rows.iter().any(|row| {
                row.get("ws") == call.args.get("workspace") && row.get("id") == call.args.get("id")
            })
        })
}

type Decision = (String, u64, u64);

fn decision_of(call: &ActionCall) -> Option<Decision> {
    Some((
        call.args.get("workspace")?.as_str()?.to_owned(),
        call.args.get("id")?.as_u64()?,
        call.args.get("rev")?.as_u64()?,
    ))
}

fn post(actions: &Mutex<Actions>, calls: &[ActionCall]) -> (Option<String>, Vec<Decision>) {
    let Ok(mut actions) = actions.lock() else {
        return (
            Some("Actions unavailable: action state lock failed".to_owned()),
            calls.iter().filter_map(decision_of).collect(),
        );
    };
    let many = calls.len() > 1;
    let (whys, refused): (Vec<String>, Vec<Option<Decision>>) = calls
        .iter()
        .filter_map(|call| {
            let why = actions.post(call).err()?;
            let why = match call.args.get("id") {
                Some(id) if many => format!("Skipped #{id}: {why}"),
                _ => why,
            };
            Some((why, decision_of(call)))
        })
        .unzip();

    (
        (!whys.is_empty()).then(|| whys.join("; ")),
        refused.into_iter().flatten().collect(),
    )
}
pub(crate) struct ProposalsHost {
    pane: ProposalsPane,
    actions: Arc<Mutex<Actions>>,
    daemon: Option<Daemon>,
    note: Option<String>,
    editor: fn(&Path) -> Result<(), String>,
    root: PathBuf,
    editable: HashSet<String>,
}

impl ProposalsHost {
    /// `refused`: the pane takes no decision (`chords::requests_refused`).
    pub(crate) fn new(root: PathBuf, daemon: Option<Daemon>, refused: bool) -> Self {
        Self {
            pane: ProposalsPane::new(refused),
            actions: Arc::new(Mutex::new(Actions::new(root.clone(), daemon.clone()))),
            daemon,
            note: None,
            editor: editor_ready,
            root,
            editable: HashSet::new(),
        }
    }

    pub(crate) fn on_stub<T>(self, stub: Option<&T>) -> Self {
        if stub.is_some()
            && let Ok(mut actions) = self.actions.lock()
        {
            actions.use_stub();
        }
        self
    }

    fn job(&self, calls: Vec<ActionCall>) -> Job {
        Job {
            rules: calls.is_empty() || calls.iter().any(|call| decision_of(call).is_none()),
            calls,
            actions: Arc::clone(&self.actions),
            daemon: self.daemon.clone(),
            edit: None,
        }
    }

    /// A read of the proposals with no decision, for when the pane opens.
    pub(crate) fn reader(&mut self) -> Job {
        self.note = None;
        self.job(Vec::new())
    }

    pub(crate) fn set_editable(&mut self, workspaces: HashSet<String>) {
        self.editable = workspaces;
    }

    fn open_to_edit(&self, target: EditTarget) -> Result<Edit, String> {
        (self.editor)(&self.root)?;
        if !self.editable.contains(&target.ws) {
            return Err(format!(
                "no editor can open in {}: close the one open there first",
                target.ws
            ));
        }

        Edit::of(target)
    }

    /// Returns a job when the key confirmed a decision.
    pub(crate) fn key(&mut self, key: &Key, text: Option<&str>) -> (KeyOutcome, Option<Job>) {
        let outcome = if self.pane.writing() && is_text(key, text) {
            self.pane.insert(text.unwrap_or_default());
            KeyOutcome::Consumed
        } else {
            self.pane.key(key)
        };
        if outcome == KeyOutcome::Consumed {
            self.note = None;
        }
        let calls = self.pane.take_call();
        let target = self.pane.take_edit();
        let checked = target.map(|found| self.open_to_edit(found));
        let job = match checked {
            Some(Err(why)) => {
                self.note = Some(why);
                None
            }
            accepted => (!calls.is_empty()).then(|| Job {
                edit: accepted.and_then(Result::ok),
                ..self.job(calls)
            }),
        };
        (outcome, job)
    }

    pub(crate) fn buttons(&self) -> Vec<PaneButton> {
        self.pane.buttons()
    }

    pub(crate) fn note_at(&mut self, place: DiffPlace) {
        self.note = None;
        self.pane.note_at(place);
    }

    pub(crate) fn shown(&self) -> Option<ProposalShown<'_>> {
        self.pane.shown()
    }

    pub(crate) fn place(&self) -> Option<DiffPlace> {
        self.pane.place()
    }

    pub(crate) fn point(&mut self, place: Option<DiffPlace>) {
        self.pane.point(place);
    }

    pub(crate) const fn set_in_view(&mut self, in_view: bool) {
        self.pane.set_in_view(in_view);
    }

    pub(crate) fn mark_read(&mut self) {
        self.pane.mark_read();
    }

    pub(crate) const fn writing(&self) -> bool {
        self.pane.writing()
    }

    pub(crate) fn show(&mut self, scope: RequestScope) {
        self.pane.show(scope);
    }

    pub(crate) fn reland(&mut self) {
        self.pane.reland();
    }

    pub(crate) fn pending(&self, scope: &RequestScope) -> BTreeSet<String> {
        self.pane.pending(scope)
    }

    pub(crate) fn waiting(&self, scope: &RequestScope) -> usize {
        self.pane.waiting(scope)
    }

    pub(crate) const fn wants_escape(&self) -> bool {
        self.pane.wants_escape()
    }

    /// Returns whether to redraw.
    pub(crate) fn apply(&mut self, body: Result<String, FetchError>) -> bool {
        let fetch = Prefetched {
            path: ViewKey::Proposals.path(),
            body,
        };

        self.pane.refresh(&fetch)
    }

    /// Takes the changes of the root config from a read of the requests. Returns whether to redraw.
    pub(crate) fn apply_rules(&mut self, body: Result<String, FetchError>) -> bool {
        let fetch = Prefetched {
            path: ViewKey::Requests.path(),
            body,
        };

        self.pane.refresh_rules(&fetch)
    }

    pub(crate) fn finish(&mut self, done: Done) -> Option<Edit> {
        if done.decided {
            self.note = done.note;
        }
        // Before the read, so line notes that did not arrive are counted if the read drops them.
        self.pane.refused(&done.refused);
        self.apply(done.body);
        if let Some(rules) = done.rules {
            self.apply_rules(rules);
        }

        done.edit
    }

    pub(crate) fn head(&self) -> Vec<ViewLine> {
        self.pane.head()
    }

    pub(crate) fn foot(&self) -> Vec<ViewLine> {
        let mut lines = self.pane.foot();
        if let Some(note) = &self.note {
            lines.push(ViewLine::fault(note));
        }

        lines
    }

    #[cfg(test)]
    fn lines(&self) -> Vec<ViewLine> {
        [self.head(), self.foot()].concat()
    }
}

/// Whether `key` typed printable text, which a note takes whole.
pub(crate) fn is_text(key: &Key, text: Option<&str>) -> bool {
    let plain = key.name != "enter" && key.name != "escape" && key.name != "backspace";

    plain && text.is_some_and(|typed| !typed.is_empty() && typed.chars().all(|ch| !ch.is_control()))
}

#[cfg(test)]
mod tests {
    use ob_action::HUMAN_TOKEN_FILE;
    use ob_gui_api::Modifiers;
    use pretty_assertions::assert_eq;
    use serde_json::json;

    use super::*;
    use crate::test_obd::fake_obd;

    const PROPOSALS: &str = r#"{"rows":[{"ws":"ws1","id":3,"rev":2,"file":"README.md","kind":"docs","why":"document it","diff":"@@ -1 +1 @@\n+b","status":"pending"}]}"#;
    const OK: &str = r#"{"id":"act-1","status":"ok"}"#;

    fn press(host: &mut ProposalsHost, steps: &[(&str, Option<&str>)]) -> Option<Job> {
        steps
            .iter()
            .filter_map(|(name, text)| {
                host.key(
                    &Key {
                        name: (*name).to_owned(),
                        modifiers: Modifiers::NONE,
                    },
                    *text,
                )
                .1
            })
            .last()
    }

    fn read_all(host: &mut ProposalsHost) {
        host.set_in_view(true);
        for step in ["]", "["] {
            host.mark_read();
            press(host, &[(step, None)]);
        }
    }

    fn host_in(dir: &Path, post: &'static str) -> (ProposalsHost, Arc<Mutex<Vec<Value>>>) {
        let (daemon, posted) = fake_obd(dir, post, PROPOSALS);
        std::fs::create_dir_all(dir.join(".overbridge")).expect("meta");
        std::fs::write(dir.join(".overbridge").join(HUMAN_TOKEN_FILE), "s3cret\n").expect("token");
        let mut host = ProposalsHost::new(dir.to_owned(), Some(daemon), false);
        let first = host.reader().run();
        host.finish(first);
        read_all(&mut host);

        (host, posted)
    }

    #[test]
    fn a_confirmed_approval_is_posted_with_the_token_and_the_revision_shown() {
        let dir = PathBuf::from("/tmp").join(format!("obg-prop-host-{}", std::process::id()));
        let (mut host, posted) = host_in(&dir, OK);

        let job = press(
            &mut host,
            &[("enter", None), ("a", Some("a")), ("y", Some("y"))],
        )
        .expect("a confirmed decision is a job");
        host.finish(job.run());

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
            vec![(
                Value::from("proposal-decide"),
                json!({"workspace": "ws1", "id": 3, "rev": 2, "verdict": "approve"}),
                Value::from("s3cret")
            )]
        );
    }

    #[test]
    fn the_text_of_a_change_request_reaches_the_note_and_the_call() {
        let dir = PathBuf::from("/tmp").join(format!("obg-prop-host-note-{}", std::process::id()));
        let (mut host, posted) = host_in(&dir, OK);

        let job = press(
            &mut host,
            &[
                ("enter", None),
                ("c", Some("c")),
                ("s", Some("s")),
                ("1", Some("!")),
                ("enter", None),
            ],
        )
        .expect("the note is sent on enter");
        host.finish(job.run());

        let sent = posted.lock().expect("lock").clone();
        std::fs::remove_dir_all(&dir).unwrap_or_default();
        assert_eq!(
            sent.first().map(|body| body["args"].clone()),
            Some(json!({"workspace": "ws1", "id": 3, "rev": 2, "verdict": "change", "note": "s!"}))
        );
    }

    #[test]
    fn every_refused_approval_of_a_batch_is_named() {
        let dir = PathBuf::from("/tmp").join(format!("obg-prop-host-all-{}", std::process::id()));
        let (mut host, posted) = host_in(
            &dir,
            r#"{"id":"act-1","status":"failed","error":"proposal changed"}"#,
        );
        host.apply(Ok(PROPOSALS.replace(
            "]}",
            r#",{"ws":"ws1","id":4,"rev":1,"file":"a.md","kind":"docs","why":"w","diff":"+a","status":"pending"}]}"#,
        )));
        read_all(&mut host);

        let job = press(
            &mut host,
            &[("enter", None), ("Y", Some("Y")), ("y", Some("y"))],
        )
        .expect("a job");
        host.finish(job.run());

        host.finish(
            Job {
                calls: Vec::new(),
                actions: Arc::clone(&host.actions),
                daemon: None,
                edit: None,
                rules: false,
            }
            .run(),
        );

        let sent = posted.lock().expect("lock").len();
        let shown = host.lines().last().map(ViewLine::text);
        std::fs::remove_dir_all(&dir).unwrap_or_default();
        assert_eq!(sent, 2);
        assert_eq!(
            shown.as_deref(),
            Some("! Skipped #3: proposal changed; Skipped #4: proposal changed")
        );
    }

    #[test]
    fn an_edit_opens_the_changed_line_only_once_obd_accepts_it() {
        type Case = (
            &'static str,
            &'static str,
            fn(&Path) -> Result<(), String>,
            usize,
            Option<u32>,
            Option<&'static str>,
        );
        let cases: [Case; 3] = [
            ("accepted", OK, |_| Ok(()), 1, Some(12), None),
            (
                "refused",
                r#"{"id":"act-1","status":"failed","error":"proposal is gone"}"#,
                |_| Ok(()),
                1,
                None,
                Some("! proposal is gone"),
            ),
            (
                "no-editor",
                OK,
                |_| Err("no editor".to_owned()),
                0,
                None,
                Some("! no editor"),
            ),
        ];

        for (name, reply, editor, posts, line, note) in cases {
            let dir =
                PathBuf::from("/tmp").join(format!("obg-prop-edit-{}-{name}", std::process::id()));
            let (mut host, posted) = host_in(&dir, reply);
            host.editor = editor;
            host.set_editable(HashSet::from(["ws1".to_owned()]));
            host.apply(Ok(PROPOSALS.replace(
                r#""diff":"@@ -1 +1 @@\n+b""#,
                r#""dir":"/w/repo","diff":"--- a/README.md\n+++ b/README.md\n@@ -11,2 +11,3 @@\n a\n+b\n c""#,
            )));
            read_all(&mut host);

            let job = press(
                &mut host,
                &[("enter", None), ("e", Some("e")), ("y", Some("y"))],
            );
            let opened = job.and_then(|job| host.finish(job.run()));

            let sent = posted.lock().expect("lock").clone();
            let shown = host.lines().last().map(ViewLine::text);
            std::fs::remove_dir_all(&dir).unwrap_or_default();
            assert_eq!(sent.len(), posts, "{name}");
            assert!(sent.iter().all(|body| body["args"]["verdict"] == "edit"));
            let expected = line.map(|line| Edit {
                ws: "ws1".to_owned(),
                path: PathBuf::from("/w/repo/README.md"),
                line,
            });
            assert_eq!(opened, expected, "{name}");
            if let Some(note) = note {
                assert_eq!(shown.as_deref(), Some(note), "{name}");
            }
        }
    }

    #[test]
    fn an_edit_stays_pending_while_the_workspace_cannot_take_an_editor() {
        let dir = PathBuf::from("/tmp").join(format!("obg-prop-busy-{}", std::process::id()));
        let (mut host, posted) = host_in(&dir, OK);
        host.editor = |_| Ok(());

        let job = press(
            &mut host,
            &[("enter", None), ("e", Some("e")), ("y", Some("y"))],
        );

        let sent = posted.lock().expect("lock").len();
        let shown = host.lines().last().map(ViewLine::text);
        std::fs::remove_dir_all(&dir).unwrap_or_default();
        assert!(job.is_none());
        assert_eq!(sent, 0);
        assert_eq!(
            shown.as_deref(),
            Some("! no editor can open in ws1: close the one open there first")
        );
    }

    #[test]
    fn the_changed_line_is_the_first_added_or_else_where_the_hunk_starts() {
        let cases = [
            ("@@ -11,2 +11,3 @@\n a\n+b\n c", 12),
            ("@@ -3,3 +3,2 @@\n a\n-b\n c", 3),
            ("@@ -5,2 +5,2 @@\n a\n-b\n+c", 6),
            ("@@ -0,0 +1 @@\n+a", 1),
        ];

        for (diff, line) in cases {
            assert_eq!(changed_line(diff), line, "{diff}");
        }
    }

    #[test]
    fn a_failed_edit_counts_as_applied_only_once_the_proposal_is_gone() {
        let call = ActionCall {
            action: ob_action::Action::ProposalDecide,
            args: [("workspace", Value::from("ws1")), ("id", Value::from(3))]
                .into_iter()
                .map(|(name, value)| (name.to_owned(), value))
                .collect(),
        };
        let cases = [
            (PROPOSALS, false),
            (r#"{"rows":[]}"#, true),
            (r#"{"rows":[{"ws":"ws1","id":4}]}"#, true),
            ("not json", false),
        ];

        for (body, gone) in cases {
            assert_eq!(no_longer_open(body, &call), gone, "{body}");
        }
    }

    #[test]
    fn a_decision_obd_refuses_is_shown_under_the_list() {
        let dir = PathBuf::from("/tmp").join(format!("obg-prop-host-no-{}", std::process::id()));
        let (mut host, _posted) = host_in(
            &dir,
            r#"{"id":"act-1","status":"failed","error":"proposal is gone"}"#,
        );

        let job = press(
            &mut host,
            &[("enter", None), ("d", Some("d")), ("y", Some("y"))],
        )
        .expect("a job");
        host.finish(job.run());

        let shown = host.lines().last().map(ViewLine::text);
        std::fs::remove_dir_all(&dir).unwrap_or_default();
        assert_eq!(shown.as_deref(), Some("! proposal is gone"));
    }
}
