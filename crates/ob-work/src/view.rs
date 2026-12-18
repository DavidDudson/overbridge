//! `overbridge view <sidebar|requests|worklist|prs [reviews]|agent <ws>|top <ws>|turns <ws>>`: the GUI view models of `GET /view/<path>` as one line of JSON,
//! built by `ob-view` over the files the panes read. The requests view is the user's inbox, never an agent tool.

use std::process::{Command, Stdio};

use ob_cli::Env;
use ob_view::read::{Probe, view};

use crate::{Exit, Io};

const USAGE: &str = "usage: overbridge view sidebar|requests|worklist|prs [reviews]|agent <workspace>|top <workspace>|turns <workspace>";

/// Whether `pid` is a live, non-zombie process: `/proc` where there is one, else one `kill -0`. Pid 0 is never a process.
fn pid_alive(pid: u32) -> bool {
    if pid == 0 {
        return false;
    }

    let stat = std::path::Path::new("/proc")
        .join(pid.to_string())
        .join("stat");

    if let Ok(text) = std::fs::read_to_string(&stat) {
        // the state letter follows the parenthesised command name, which may itself hold parentheses
        return text
            .rsplit_once(')')
            .and_then(|(_, rest)| rest.trim_start().chars().next())
            .is_some_and(|state| state != 'Z');
    }

    if std::path::Path::new("/proc/self").exists() {
        return false;
    }

    Command::new("kill")
        .args(["-0", &pid.to_string()])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .is_ok_and(|status| status.success())
}

pub(crate) fn run(env: &Env, args: &[&str], io: &mut Io<'_>) -> Exit {
    if args.is_empty() || args.len() > 2 {
        drop(writeln!(io.err, "overbridge: {USAGE}"));

        return Exit::Code(1);
    }

    let probe = Probe {
        now_ms: io.now_ms,
        alive: &pid_alive,
    };

    match view(&env.meta(), &args.join("/"), probe) {
        Ok(model) => match writeln!(io.out, "{model}") {
            Ok(()) => Exit::Code(0),
            Err(_) => Exit::Code(1),
        },
        Err(err) => {
            drop(writeln!(io.err, "overbridge: {err}"));

            Exit::Code(1)
        }
    }
}

#[cfg(test)]
mod tests {
    use ob_cli::Env;
    use pretty_assertions::assert_eq;
    use rstest::rstest;

    use super::run;
    use crate::{Exit, Io};

    fn answer(words: &[&str]) -> (Exit, String, String) {
        let dir = tempfile::tempdir().expect("tmp");
        let root = dir.path().canonicalize().expect("root");
        let env = Env {
            cwd: root.clone(),
            root,
            name: None,
        };
        let (mut out, mut err) = (Vec::new(), Vec::new());
        let exit = run(
            &env,
            words,
            &mut Io {
                now_ms: 0,
                out: &mut out,
                err: &mut err,
            },
        );

        (
            exit,
            String::from_utf8(out).expect("utf8"),
            String::from_utf8(err).expect("utf8"),
        )
    }

    #[rstest]
    #[case::empty_sidebar(&["sidebar"], 0, "{\"workspaces\":[]}\n", "")]
    #[case::no_requests(&["requests"], 0, "{\"rows\":[]}\n", "")]
    #[case::empty_worklist(&["worklist"], 0, "{\"at\":0,\"rows\":[],\"notes\":[]}\n", "")]
    #[case::unknown_top_workspace(&["top", "nope"], 1, "", "overbridge: no workspace nope\n")]
    #[case::unknown_workspace(&["turns", "nope"], 1, "", "overbridge: no workspace nope\n")]
    #[case::unknown_view(&["review"], 1, "", "overbridge: no view review\n")]
    #[case::no_words(&[], 1, "", "overbridge: usage: overbridge view sidebar|requests|worklist|prs [reviews]|agent <workspace>|top <workspace>|turns <workspace>\n")]
    fn a_view_prints_one_line_of_json_or_says_why_not(
        #[case] words: &[&str],
        #[case] code: i32,
        #[case] out: &str,
        #[case] err: &str,
    ) {
        assert_eq!(
            answer(words),
            (Exit::Code(code), out.to_owned(), err.to_owned())
        );
    }
}
