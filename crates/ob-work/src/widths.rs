//! `overbridge widths`: bring every tab's panes back to the layout's widths and heights, which the tmux hooks run when the client resizes.
//!
//! It prints nothing. The work is `ob-mux`'s `fit_widths`, ported from `fitWidths` of `src/mux.ts`. A run that asks for the render-stats meter, or names the session through the legacy `WS_SESSION`, stays with TypeScript, which wraps the exec or words a warning.

use ob_mux::{Exec, SystemExec, TabLayout as _, TmuxMux, TmuxOptions};

use crate::Exit;

/// The session `$OVERBRIDGE_SESSION` names, else `workspaces`; None when TypeScript must run (the meter, the legacy name).
fn session(var: &dyn Fn(&str) -> Option<String>) -> Option<String> {
    if var("OVERBRIDGE_RENDER_STATS").is_some() {
        return None;
    }

    match (var("OVERBRIDGE_SESSION"), var("WS_SESSION")) {
        (Some(item), _) => Some(item),
        (None, None) => Some("workspaces".to_owned()),
        (None, Some(_)) => None,
    }
}

/// Fit the widths of the session `opts` names through `exec`, pausing between passes as `ob-mux` does.
fn fit(exec: impl Exec, opts: TmuxOptions) {
    TmuxMux::new(exec, opts).fit_widths();
}

/// Run `widths` with `args` (none are taken), reading the process environment through `var`.
pub(crate) fn run(var: &dyn Fn(&str) -> Option<String>, args: &[&str]) -> Exit {
    let Some(session) = session(var).filter(|_| args.is_empty()) else {
        return Exit::Fallback;
    };
    let opts = TmuxOptions {
        session,
        in_session: var("TMUX").is_some(),
        own_pane: var("TMUX_PANE"),
        conf: None,
    };

    fit(SystemExec::default(), opts);

    Exit::Code(0)
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;

    use ob_mux::ExecResult;
    use pretty_assertions::assert_eq;
    use rstest::rstest;

    use super::*;

    /// Answers the two reads of a session with one client of 200 columns and one tab whose sidebar is too wide.
    struct Tmux(RefCell<Vec<String>>);

    impl Exec for &Tmux {
        fn run(&self, cmd: &[String]) -> ExecResult {
            self.0.borrow_mut().push(cmd.join(" "));

            match cmd.get(1).map(String::as_str) {
                Some("list-clients") => ExecResult::success("200\n"),
                Some("list-panes") => ExecResult::success(concat!(
                    "%1|||@1|||200|||sidebar|||0|||100|||1|||50|||50|||\n",
                    "%2|||@1|||200|||w1 · claude|||101|||49|||1|||50|||50|||\n",
                    "%3|||@1|||200|||w1 · diff|||151|||49|||1|||50|||50|||\n",
                )),
                _ => ExecResult::success(""),
            }
        }
    }

    fn vars<'a>(set: &'a [(&'a str, &'a str)]) -> impl Fn(&str) -> Option<String> + 'a {
        move |name| {
            set.iter()
                .find(|(key, _)| *key == name)
                .map(|(_, val)| (*val).to_owned())
        }
    }

    #[rstest]
    #[case::default(&[], Some("workspaces"))]
    #[case::named(&[("OVERBRIDGE_SESSION", "dev")], Some("dev"))]
    #[case::named_and_legacy(&[("OVERBRIDGE_SESSION", "dev"), ("WS_SESSION", "old")], Some("dev"))]
    #[case::legacy_only(&[("WS_SESSION", "old")], None)]
    #[case::render_stats(&[("OVERBRIDGE_RENDER_STATS", "1")], None)]
    fn the_session_is_the_one_typescript_names(
        #[case] set: &[(&str, &str)],
        #[case] want: Option<&str>,
    ) {
        assert_eq!(session(&vars(set)).as_deref(), want);
    }

    #[test]
    fn a_wide_sidebar_is_resized_in_the_named_session() {
        let tmux = Tmux(RefCell::new(Vec::new()));

        TmuxMux::new(
            &tmux,
            TmuxOptions {
                session: "dev".to_owned(),
                in_session: true,
                ..TmuxOptions::default()
            },
        )
        .with_pause(|_| ())
        .fit_widths();
        let calls = tmux.0.borrow();

        assert_eq!(
            calls.first().map(String::as_str),
            Some("tmux list-clients -t =dev -F #{client_width}")
        );
        assert!(
            calls
                .iter()
                .any(|ch| ch.starts_with("tmux resize-pane -t %1 -x")),
            "{calls:?}"
        );
    }

    #[test]
    fn a_word_after_the_command_or_a_legacy_name_is_left_to_typescript() {
        assert_eq!(run(&vars(&[]), &["now"]), Exit::Fallback);
        assert_eq!(run(&vars(&[("WS_SESSION", "x")]), &[]), Exit::Fallback);
    }
}
