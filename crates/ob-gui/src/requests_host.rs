//! No window types. A decision is a [`Job`] that the shell runs off the window's thread; its [`Done`] returns to
//! [`RequestsHost::finish`], which shows why obd refused it and takes in the requests read afterwards.

use std::collections::BTreeSet;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::{SystemTime, UNIX_EPOCH};

use jiff::Timestamp;
use jiff::tz::TimeZone;
use ob_gui_api::{Key, KeyOutcome, Pane as _};
use ob_gui_views::{
    ActionCall, FetchError, PromptReply, RequestScope, RequestSections, RequestsPane, ViewKey,
    ViewLine, read_labels,
};

use crate::actions::{Actions, run_off_thread};
use crate::daemon::Daemon;
use crate::proposals_host::is_text;
use crate::top_host::Prefetched;

/// Blocking: run it on a background thread. Posts the decision, if any, before the read.
pub(crate) struct Job {
    call: Option<Decision>,
    actions: Arc<Mutex<Actions>>,
    daemon: Option<Daemon>,
}

enum Decision {
    Action(ActionCall),
    Prompt(PromptReply),
}

pub(crate) struct Done {
    note: Option<String>,
    body: Result<String, FetchError>,
    approved: Option<String>,
}

impl Job {
    pub(crate) fn run(self) -> Done {
        let approved = match &self.call {
            Some(Decision::Action(call)) if call.action == ob_action::Action::RequestApprove => {
                call.args
                    .get("id")
                    .and_then(|id| id.as_str())
                    .map(str::to_owned)
            }
            _ => None,
        };
        let note = self.call.and_then(|call| match &call {
            // the lock is not held while obd runs it, so Stop can be sent during a long approval
            Decision::Action(call) => run_off_thread(&self.actions, call).err(),
            Decision::Prompt(reply) => self.actions.lock().map_or_else(
                |_| Some("Actions unavailable: action state lock failed".to_owned()),
                |actions| actions.answer_prompt(reply).err(),
            ),
        });
        let body = self.daemon.as_ref().map_or_else(
            || Err(FetchError::Unavailable("no server socket".to_owned())),
            |daemon| ob_gui_views::Fetch::get(daemon, &ViewKey::Requests.path()),
        );

        Done {
            note,
            body,
            approved,
        }
    }
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |since| {
            u64::try_from(since.as_millis()).unwrap_or(u64::MAX)
        })
}

pub(crate) fn wall_time(at_ms: u64, now_ms: u64, zone: &TimeZone) -> String {
    let zoned = |ms: u64| {
        let ms = i64::try_from(ms).ok()?;

        Some(
            Timestamp::from_millisecond(ms)
                .ok()?
                .to_zoned_datetime(zone.clone()),
        )
    };
    let (Some(at), Some(now)) = (zoned(at_ms), zoned(now_ms)) else {
        return String::new();
    };
    let format = if at.date() == now.date() {
        "%H:%M"
    } else {
        "%-d %b %H:%M"
    };

    at.strftime(format).to_string()
}

fn local_time(at_ms: u64, now_ms: u64) -> String {
    wall_time(at_ms, now_ms, &TimeZone::system())
}

pub(crate) struct RequestsHost {
    pane: RequestsPane,
    actions: Arc<Mutex<Actions>>,
    daemon: Option<Daemon>,
    note: Option<String>,
}

impl RequestsHost {
    /// `refused`: the pane takes no decision (`chords::requests_refused`).
    pub(crate) fn new(root: PathBuf, daemon: Option<Daemon>, refused: bool) -> Self {
        let mut pane = RequestsPane::new(refused);
        pane.set_clock(local_time);

        Self {
            pane,
            actions: Arc::new(Mutex::new(Actions::new(root, daemon.clone()))),
            daemon,
            note: None,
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

    /// For when the pane opens.
    pub(crate) fn reader(&self) -> Job {
        Job {
            call: None,
            actions: Arc::clone(&self.actions),
            daemon: self.daemon.clone(),
        }
    }

    /// Gives `key` to the pane; the job to run when the key confirmed a decision.
    pub(crate) fn key(&mut self, key: &Key, text: Option<&str>) -> (KeyOutcome, Option<Job>) {
        self.pane.set_now(now_ms());
        let outcome = if self.pane.writing() && is_text(key, text) {
            self.pane.insert(text.unwrap_or_default());
            KeyOutcome::Consumed
        } else {
            self.pane.key(key)
        };
        let decided = self
            .pane
            .take_call()
            .map(Decision::Action)
            .or_else(|| self.pane.take_reply().map(Decision::Prompt));
        let job = decided.map(|call| Job {
            call: Some(call),
            actions: Arc::clone(&self.actions),
            daemon: self.daemon.clone(),
        });

        (outcome, job)
    }

    pub(crate) const fn take_link(&mut self) -> Option<String> {
        self.pane.take_link()
    }

    pub(crate) const fn writing(&self) -> bool {
        self.pane.writing()
    }

    /// True when the scope changed.
    pub(crate) fn show(&mut self, scope: RequestScope) -> bool {
        self.pane.show(scope)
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

    pub(crate) const fn cursor(&self) -> usize {
        self.pane.cursor()
    }

    pub(crate) const fn set_whole(&mut self, whole: bool) {
        self.pane.set_whole(whole);
    }

    /// Returns whether to redraw.
    pub(crate) fn apply(&mut self, body: Result<String, FetchError>) -> bool {
        let fetch = Prefetched {
            path: ViewKey::Requests.path(),
            body,
        };

        self.pane.refresh(&fetch)
    }

    /// Names the workspaces by their titles. Returns whether to redraw.
    pub(crate) fn label(&mut self, body: &str) -> bool {
        read_labels(body).is_some_and(|labels| self.pane.set_labels(labels))
    }

    pub(crate) fn finish(&mut self, done: Done) {
        self.apply(done.body);
        // a handed command that stopped or failed exits non-zero, which its card already says
        self.note = done
            .note
            .filter(|_| !done.approved.is_some_and(|id| self.pane.handed_ran(&id)));
    }

    /// Brings the clock the card's expiry is read against up to date.
    pub(crate) fn tick(&mut self) {
        self.pane.set_now(now_ms());
    }

    pub(crate) fn sections(&self) -> RequestSections {
        let mut sections = self.pane.sections();
        if let Some(note) = &self.note {
            sections.prompt.push(ViewLine::fault(note));
        }

        sections
    }
}

#[cfg(test)]
mod tests {

    use ob_action::HUMAN_TOKEN_FILE;
    use ob_gui_api::Modifiers;
    use pretty_assertions::assert_eq;
    use serde_json::Value;

    use super::*;
    use crate::test_obd::fake_obd;

    const REQUESTS: &str = r#"{"rows":[{"id":"abcdef123456","ws":"ws1","argv":["rm","x"],"cwd":"/work","why":"clean","tainted":false,"taint":[],"createdAt":0,"expiresAt":99999999999999,"status":"pending","digest":"d1","shown":{"heading":"command","argv":["[0] rm","[1] x"],"line":"rm x","cwd":"/work","ws":"ws1","origin":["clean turn"],"why":"clean"}}]}"#;
    const OK: &str = r#"{"id":"act-1","status":"ok"}"#;

    fn press(host: &mut RequestsHost, names: &[&str]) -> Option<Job> {
        names
            .iter()
            .filter_map(|name| {
                let key = Key {
                    name: (*name).to_owned(),
                    modifiers: Modifiers::NONE,
                };

                host.key(&key, None).1
            })
            .last()
    }

    #[test]
    fn only_a_handed_command_that_ran_hides_its_exit_fault() {
        let cases = [
            (r#""handed":{"whyYou":"sign-in"},"#, "failed", false),
            (r#""handed":{"whyYou":"sign-in"},"#, "pending", true),
            ("", "failed", true),
        ];

        for (handed, status, faulted) in cases {
            let body = REQUESTS
                .replace(r#""status":"pending""#, &format!(r#""status":"{status}""#))
                .replace(
                    r#""why":"clean"}}"#,
                    &format!(r#"{handed}"why":"clean"}}}}"#),
                );
            let mut host = RequestsHost::new(PathBuf::from("/tmp"), None, false);

            host.finish(Done {
                note: Some("exit 1".to_owned()),
                body: Ok(body),
                approved: Some("abcdef123456".to_owned()),
            });

            assert_eq!(host.note.is_some(), faulted, "{status} {handed}");
        }
    }

    #[test]
    fn a_confirmed_approval_is_posted_with_the_token_and_the_list_is_read_again() {
        let dir = PathBuf::from("/tmp").join(format!("obg-req-host-{}", std::process::id()));
        let (daemon, posted) = fake_obd(&dir, OK, REQUESTS);
        std::fs::create_dir_all(dir.join(".overbridge")).expect("meta");
        std::fs::write(dir.join(".overbridge").join(HUMAN_TOKEN_FILE), "s3cret\n").expect("token");
        let mut host = RequestsHost::new(dir.clone(), Some(daemon), false);
        host.finish(host.reader().run());
        host.set_whole(true);

        let job = press(&mut host, &["a", "y"]).expect("a confirmed decision is a job");
        host.finish(job.run());

        let sent = posted.lock().expect("lock").clone();
        std::fs::remove_dir_all(&dir).unwrap_or_default();
        assert_eq!(
            sent.iter()
                .map(|body| (
                    body["action"].clone(),
                    body["args"]["id"].clone(),
                    body["args"]["digest"].clone(),
                    body["humanToken"].clone()
                ))
                .collect::<Vec<_>>(),
            vec![(
                Value::from("request-approve"),
                Value::from("abcdef123456"),
                Value::from("d1"),
                Value::from("s3cret")
            )]
        );
        assert_eq!(
            host.sections().card.first().map(ViewLine::text).as_deref(),
            Some("command")
        );
    }

    #[test]
    fn a_decision_time_is_dated_only_when_it_is_not_today() {
        let noon_on_2_jan = 129_600_000;

        assert_eq!(
            [
                wall_time(122_400_000, noon_on_2_jan, &TimeZone::UTC),
                wall_time(36_000_000, noon_on_2_jan, &TimeZone::UTC),
            ],
            ["10:00", "1 Jan 10:00"]
        );
    }

    #[test]
    fn a_decision_obd_refuses_is_shown_under_the_list() {
        let dir = PathBuf::from("/tmp").join(format!("obg-req-host-no-{}", std::process::id()));
        let (daemon, _posted) = fake_obd(
            &dir,
            r#"{"id":"act-1","status":"failed","error":"request is gone"}"#,
            REQUESTS,
        );
        std::fs::create_dir_all(dir.join(".overbridge")).expect("meta");
        std::fs::write(dir.join(".overbridge").join(HUMAN_TOKEN_FILE), "s3cret").expect("token");
        let mut host = RequestsHost::new(dir.clone(), Some(daemon), false);
        host.finish(host.reader().run());
        host.set_whole(true);

        let job = press(&mut host, &["d", "y"]).expect("a job");
        host.finish(job.run());

        let shown = host.sections().prompt.last().map(ViewLine::text);
        std::fs::remove_dir_all(&dir).unwrap_or_default();
        assert_eq!(shown.as_deref(), Some("! request is gone"));
    }
}
