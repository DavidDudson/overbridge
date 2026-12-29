//! The multiplexer a command drives: the tmux session `$OVERBRIDGE_SESSION` names, else `workspaces`.

use ob_mux::Mux as _;
use ob_mux::exec::System;
use ob_mux::tmux::{Client, Options};

/// The tmux session `$OVERBRIDGE_SESSION` names, else `workspaces`.
#[must_use]
pub(crate) fn session_name(var: &dyn Fn(&str) -> Option<String>) -> String {
    var("OVERBRIDGE_SESSION").unwrap_or_else(|| "workspaces".to_owned())
}

/// Whether a process can add tabs to the session: it runs in a pane, or the daemon started it and the session
/// `exists`. A command that acts from `outside` needs only that the session `exists`.
fn reaches_session(
    var: &dyn Fn(&str) -> Option<String>,
    outside: bool,
    exists: &dyn Fn() -> bool,
) -> bool {
    let in_pane = || var("TMUX").is_some_and(|value| !value.is_empty());
    let daemon = || var("OVERBRIDGE_CALLER").is_some_and(|caller| caller == "daemon");

    if outside {
        exists()
    } else {
        in_pane() || (daemon() && exists())
    }
}

/// The tmux client for the process whose variables `var` reads.
///
/// `conf` is the server config a new session starts with. `words` is the command being run: `start` opens its
/// tab in a running session from any terminal.
#[must_use]
pub fn tmux(
    var: &dyn Fn(&str) -> Option<String>,
    conf: Option<&std::path::Path>,
    words: &[String],
) -> Client<System> {
    let session = session_name(var);

    let mut options = Options {
        session,
        in_session: false,
        own_pane: var("TMUX_PANE"),
        conf: conf.map(|path| path.to_string_lossy().into_owned()),
    };
    let outside = words.first().is_some_and(|word| word == "start");
    // from the next major release no command looks for a session
    options.in_session = !ob_proc::next_major()
        && reaches_session(var, outside, &|| {
            Client::new(System::default(), options.clone()).session_exists(&options.session)
        });

    Client::new(System::default(), options)
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;
    use rstest::rstest;

    use super::*;

    #[rstest]
    #[case::in_a_pane(&[("TMUX", "/s,1,0")], false, false, true)]
    #[case::daemon_with_a_session(&[("OVERBRIDGE_CALLER", "daemon")], false, true, true)]
    #[case::daemon_without_one(&[("OVERBRIDGE_CALLER", "daemon")], false, false, false)]
    #[case::plain_terminal(&[], false, true, false)]
    #[case::from_outside_with_a_session(&[], true, true, true)]
    #[case::from_outside_without_one(&[], true, false, false)]
    #[case::from_another_tmux_without_one(&[("TMUX", "/s,1,0")], true, false, false)]
    fn a_session_is_reached_from_a_pane_or_by_the_daemon(
        #[case] env: &[(&str, &str)],
        #[case] outside: bool,
        #[case] exists: bool,
        #[case] reaches: bool,
    ) {
        let var = |name: &str| {
            env.iter()
                .find(|(set, _)| *set == name)
                .map(|(_, value)| (*value).to_owned())
        };

        assert_eq!(reaches_session(&var, outside, &|| exists), reaches);
    }
}
