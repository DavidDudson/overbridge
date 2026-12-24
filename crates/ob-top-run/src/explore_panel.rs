//! `explore panel <repo>`: the top panel over the @explore checkout of `repo`, with its terminal button and the sync that keeps
//! the checkout current while its tab is focused.

use ob_cli::Env;
use ob_explore::{EXPLORE_TAB, Panes, explore_dir};
use ob_top_cmd::TopPane;
use std::io::BufRead as _;
use std::process::Command;
use std::sync::Arc;

use crate::host::{Machine, Parts, now_ms};
use crate::io::{RunIo, drive};
use crate::limits::Limits;
use crate::panel::{Panel, SYNC_LIMIT, Syncer, sync_message};
use crate::snapshot::{Claim, RepoAt, Scope};
use crate::top_run::without_via_ob;

fn default_branch(env: &Env, repo: &str, limits: Limits) -> Option<String> {
    ob_git::bare_git(
        &env.root,
        repo,
        &["symbolic-ref", "--short", "HEAD"],
        limits.git,
    )
    .ok()
    .map(|name| name.trim().to_owned())
    .filter(|name| !name.is_empty())
}

/// Show `text` until a line is entered, so a pane that closes on exit does not vanish before its error is read.
fn hold_error(io: &mut RunIo<'_>, text: &str) {
    // a closed stream cannot be reported anywhere
    writeln!(io.err, "{text}\npress enter to close").unwrap_or_default();
    drop(std::io::stdin().lock().read_line(&mut String::new()));
}

/// Run the explore panel of `repo` in this terminal: the exit code.
pub(crate) fn run(env: &Env, repo: &str, io: &mut RunIo<'_>) -> i32 {
    if !io.terminal {
        // a closed stderr cannot be reported anywhere
        writeln!(io.err, "overbridge explore panel needs a terminal").unwrap_or_default();

        return 1;
    }
    let panes = Panes {
        mux: io.mux,
        self_command: &io.own,
        root: &env.root,
    };
    let note = ob_explore::show_terminal(repo, &panes);
    let dir = explore_dir(&env.root, repo).to_string_lossy().into_owned();
    let scope = Scope {
        dir: dir.clone(),
        repos: vec![RepoAt {
            repo: repo.to_owned(),
            dir,
            claim: Claim {
                branch: default_branch(env, repo, Limits::load(&env.root.join("config.yml"))),
                pr: None,
            },
        }],
        panes: Some(vec!["terminal".to_owned()]),
    };
    let (own, name) = (io.own.clone(), repo.to_owned());
    let sync = Syncer::new(Arc::new(move || {
        let Some((program, lead)) = own.split_first() else {
            return "sync failed: no command".to_owned();
        };
        let mut command = Command::new(program);

        command.args(lead).args(["explore", "sync", &name]);
        without_via_ob(&mut command);

        sync_message(ob_spawn::capture(&mut command, SYNC_LIMIT))
    }));
    let now = now_ms();
    let machine = Machine::new(Parts {
        env,
        ws: EXPLORE_TAB.to_owned(),
        scope: Some(scope),
        mux: io.mux,
        own: io.own.clone(),
        serve: Arc::clone(&io.serve),
        remove: io.remove,
        cleanable: io.cleanable,
        panel: Some(Panel::new(repo, panes, sync, now)),
    });
    let mut pane = TopPane::new(machine, EXPLORE_TAB, true, note);

    match drive(&mut pane, None) {
        Ok(()) => 0,
        Err(fault) => {
            hold_error(
                io,
                &format!("overbridge explore panel: {repo}'s panel stopped: {fault}"),
            );

            1
        }
    }
}
