//! `overbridge view <sidebar|requests|worklist|prs [reviews]|agent <ws>|top <ws>|turns <ws>>`: the `GET
//! /view/<path>` GUI models as one JSON line, built by `ob-view` over the files the panes read.
//!
//! The requests view is the user's inbox, never an agent tool.

use ob_cli::Env;
use ob_cli::git::Cli;
use ob_fs::liveness::pid_alive;
use ob_prlist::Bots;
use ob_proto::gui::WorkRow;
use ob_provider::Registry;
use ob_view::read::{Probe, Settings, view_with};

use crate::{Exit, Io, Server, held_lists, held_worklist, worklist_facts};

const USAGE: &str = "usage: overbridge view sidebar|requests|worklist|prs [reviews]|agent <workspace>|top <workspace>|turns <workspace>";

pub(crate) fn run(
    env: &Env,
    (bots, providers): (Bots, Registry),
    server: &dyn Server,
    args: &[&str],
    io: &mut Io<'_>,
) -> Exit {
    if args.is_empty() || args.len() > 2 {
        drop(writeln!(io.err, "overbridge: {USAGE}"));

        return Exit::Code(1);
    }

    let probe = Probe {
        now_ms: io.now_ms,
        alive: &pid_alive,
    };

    let config = ob_config::read_root_text(&env.root.join("config.yml"))
        .ok()
        .and_then(|text| ob_config::parse_yaml(&text, "config.yml").ok())
        .unwrap_or(serde_json::Value::Null);

    let mut settings = Settings::of(&config, providers.vocabulary());
    if settings.working_hours.is_some() {
        settings.offset_min = ob_history_native::local_offset_min();
    }
    settings.worklist = held_worklist(server).map(std::sync::Arc::new);

    settings.lists = held_lists(server);

    let facts = |rows: &[WorkRow]| worklist_facts(env, &Cli, rows);

    match view_with(
        &env.meta(),
        &args.join("/"),
        (probe, bots),
        &settings,
        &facts,
    ) {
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
            vocabulary: ob_provider_all::PROVIDERS.vocabulary(),
        };
        let (mut out, mut err) = (Vec::new(), Vec::new());
        let exit = run(
            &env,
            (crate::testkit_bots::BOTS, ob_provider::registry![]),
            &crate::NoServer,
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
    #[case::empty_sidebar(&["sidebar"], 0, concat!("{\"workspaces\":[],\"serverVersion\":\"", env!("CARGO_PKG_VERSION"), "\"}\n"), "")]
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
