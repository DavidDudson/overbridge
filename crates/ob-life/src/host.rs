//! The multiplexer a command drives: the tmux session `$OVERBRIDGE_SESSION` names, else `workspaces`.

use ob_mux::Mux as _;
use ob_mux::exec::System;
use ob_mux::tmux::{Client, Options};

/// The tmux session `$OVERBRIDGE_SESSION` names, else `workspaces`.
#[must_use]
pub(crate) fn session_name(var: &dyn Fn(&str) -> Option<String>) -> String {
    var("OVERBRIDGE_SESSION").unwrap_or_else(|| "workspaces".to_owned())
}

/// Whether a process can add tabs to the session: it runs in one, or it may act from `outside` and the session
/// `exists`. The daemon has no pane of its own, so it always may.
fn reaches_session(
    var: &dyn Fn(&str) -> Option<String>,
    outside: bool,
    exists: &dyn Fn() -> bool,
) -> bool {
    var("TMUX").is_some_and(|value| !value.is_empty())
        || ((outside || var("OVERBRIDGE_CALLER").is_some_and(|caller| caller == "daemon"))
            && exists())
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
    options.in_session = reaches_session(var, outside, &|| {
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
