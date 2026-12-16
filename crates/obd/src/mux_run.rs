//! The real multiplexer for the daemon: one constructor for the session obd reaches, and `open_tab` with the retry
//! `openTab` in `src/tab.ts` has. The tmux command lines are all in `ob-mux`.

use std::path::Path;

use ob_mux::{Mux, MuxResult, SystemExec, TabFocus, TabLayout, TabSpec, TmuxMux, TmuxOptions};

use crate::usage_pass::live_session;

/// Pauses before each retry of a tab that did not open; a busy server usually clears within a second.
pub const TAB_RETRY_MS: [u64; 2] = [250, 500];

/// The tmux backend for the live session under `meta`; none when no session is recorded. The daemon runs outside
/// the session's panes, so `in_session` is true: it reaches the session by name.
#[must_use]
pub fn session_mux(meta: &Path) -> Option<TmuxMux<SystemExec>> {
    let session = live_session(meta)?;

    Some(TmuxMux::new(
        SystemExec::default(),
        TmuxOptions {
            session,
            in_session: true,
            ..TmuxOptions::default()
        },
    ))
}

/// Open `spec` as a tab of the session.
///
/// A failed open is retried after each pause; a tab that appeared despite the
/// failure counts as opened, so a retry never doubles it. Outside a session there is nothing to add to.
pub fn open_tab_with_retry(
    mux: &(impl Mux + TabLayout),
    spec: &TabSpec,
    focus: TabFocus,
    pause: &dyn Fn(u64),
) -> MuxResult {
    if !mux.in_session() {
        return MuxResult::OK;
    }

    let mut result = mux.open_tab(spec, focus);

    for delay in TAB_RETRY_MS {
        if result.ok {
            break;
        }

        pause(delay);

        if mux.tabs().contains(&spec.name) {
            return MuxResult::OK;
        }

        result = mux.open_tab(spec, focus);
    }

    result
}

#[cfg(test)]
mod tests {
    use super::*;
    use ob_mux::{Exec, ExecResult, PaneSpec};
    use pretty_assertions::assert_eq;
    use std::cell::RefCell;
    use std::collections::VecDeque;

    struct Scripted {
        calls: RefCell<Vec<String>>,
        answers: RefCell<VecDeque<ExecResult>>,
    }

    impl Exec for &Scripted {
        fn run(&self, cmd: &[String]) -> ExecResult {
            self.calls.borrow_mut().push(cmd.join(" "));
            self.answers
                .borrow_mut()
                .pop_front()
                .unwrap_or_else(|| ExecResult::success(""))
        }
    }

    fn scripted(answers: Vec<ExecResult>) -> Scripted {
        Scripted {
            calls: RefCell::default(),
            answers: RefCell::new(answers.into()),
        }
    }

    fn mux(exec: &Scripted, in_session: bool) -> TmuxMux<&Scripted> {
        TmuxMux::new(
            exec,
            TmuxOptions {
                session: "ob".to_owned(),
                in_session,
                ..TmuxOptions::default()
            },
        )
    }

    fn spec() -> TabSpec {
        let pane = |name: &str| PaneSpec {
            name: name.to_owned(),
            cwd: "/w".to_owned(),
            command: vec!["x".to_owned()],
            size: None,
            frame: false,
            percent: None,
        };

        TabSpec {
            name: "w".to_owned(),
            focus: true,
            sidebar: pane("sidebar"),
            top: None,
            main: pane("main"),
            side: None,
            turns: None,
        }
    }

    #[test]
    fn outside_a_session_nothing_is_opened() {
        let exec = scripted(vec![]);
        let result =
            open_tab_with_retry(&mux(&exec, false), &spec(), TabFocus::Background, &|_| {});

        assert_eq!((result, exec.calls.borrow().len()), (MuxResult::OK, 0));
    }

    #[test]
    fn a_tab_that_appeared_despite_the_failure_is_not_opened_twice() {
        let exec = scripted(vec![
            ExecResult::failure("busy"),
            ExecResult::success("@1|||w|||1\n"),
        ]);
        let log = RefCell::new(Vec::new());
        let result = open_tab_with_retry(&mux(&exec, true), &spec(), TabFocus::Background, &|ms| {
            log.borrow_mut().push(ms);
        });

        assert_eq!(result, MuxResult::OK);
        assert_eq!(*log.borrow(), vec![250]);
        assert_eq!(exec.calls.borrow().len(), 2);
    }

    #[test]
    fn a_failed_open_is_retried_then_reported() {
        let exec = scripted(vec![
            ExecResult::failure("busy"),
            ExecResult::success(""),
            ExecResult::failure("busy"),
            ExecResult::success(""),
            ExecResult::failure("still busy"),
        ]);
        let log = RefCell::new(Vec::new());
        let result = open_tab_with_retry(&mux(&exec, true), &spec(), TabFocus::Background, &|ms| {
            log.borrow_mut().push(ms);
        });

        assert_eq!(result.error.as_deref(), Some("still busy"));
        assert_eq!(*log.borrow(), vec![250, 500]);
    }
}
