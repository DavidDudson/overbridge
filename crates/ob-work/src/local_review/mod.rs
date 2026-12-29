//! `overbridge local-review-pane`: the @local-review tab, listing workspaces marked ready and reviewing them
//! chunk by chunk.
//!
//! `list` and `step` are pure and replay `tests/golden/local-review.json`; `pane` is the controller over a
//! `Host`, `session` the terminal loop.
mod list;
mod pane;
mod session;
mod step;

#[cfg(test)]
mod golden_tests;
#[cfg(test)]
mod pane_tests;

use std::collections::BTreeMap;
use std::path::Path;
use std::process::Command;
use std::time::{Duration, Instant};

use ob_cli::Env;
use ob_diffview::{SHIP_PROMPT, chunks_of};
use ob_fs::SystemPace;
use ob_proto::gui::ReviewRow;
use ob_stacks::{stack_branches, worktree_path};
use ob_termtext::{PASTE_OFF, PASTE_ON};
use serde_json::Value;

use self::pane::{Host, Job, Pane};
use self::step::Item;
use crate::diff_git::Proc;
use crate::diff_show::default_branch;
use crate::git::run_out_within;
use crate::tty::Terminal as _;
use crate::tty::raw::Screen;
use crate::{Exit, Io};

/// A branch diff that takes longer than this fails the repo's chunks.
const DIFF_LIMIT: Duration = Duration::from_secs(20);
/// A `thaw` or `send` child that takes longer than this fails the delivery.
const CHILD_LIMIT: Duration = Duration::from_secs(60);

fn state_of(meta: &Path) -> Option<Value> {
    serde_json::from_str(&std::fs::read_to_string(meta.join("state.json")).ok()?).ok()
}

/// The ref a branch is compared with: the layer below it in its stack, else `origin/<default>`.
fn branch_base(env: &Env, dir: &Path, repo: &str) -> String {
    let branch = crate::git::run(dir, &["branch", "--show-current"]).unwrap_or_default();
    let layers = if branch.is_empty() {
        Vec::new()
    } else {
        stack_branches(&env.root, repo, &branch)
    };
    let below = layers
        .iter()
        .position(|layer| *layer == branch)
        .and_then(|at| at.checked_sub(1))
        .and_then(|at| layers.get(at).cloned());

    below.unwrap_or_else(|| {
        format!(
            "origin/{}",
            default_branch(env, &Proc, repo).unwrap_or_else(|| "main".to_owned())
        )
    })
}

/// The chunks of each repo of `ws`, in repo order.
fn load_chunks(env: &Env, ws: &str) -> Vec<Item> {
    let Some(state) = state_of(&env.meta()) else {
        return vec![Item::failed(
            "",
            &format!("could not load the branch diff of {ws}: no state"),
        )];
    };
    let Some(repos) = state
        .get("workspaces")
        .and_then(|all| all.get(ws))
        .and_then(|record| record.get("repos"))
        .and_then(Value::as_object)
    else {
        return vec![Item::failed(
            "",
            &format!("could not load the branch diff of {ws}: no workspace {ws}"),
        )];
    };
    let mut names: Vec<&String> = repos.keys().collect();

    names.sort();

    names
        .into_iter()
        .flat_map(|repo| {
            let dir = worktree_path(&env.root, ws, repo);
            let base = branch_base(env, &dir, repo);
            let out = run_out_within(
                &dir,
                &[
                    "diff",
                    "--no-color",
                    "--no-ext-diff",
                    &format!("{base}...HEAD"),
                ],
                DIFF_LIMIT,
            );

            if !out.ok {
                let why = out.stderr.trim();

                return vec![Item::failed(
                    repo,
                    &format!(
                        "could not diff {repo} against {base}: {}",
                        if why.is_empty() { "git failed" } else { why }
                    ),
                )];
            }

            ob_diff::parse_diff(&out.stdout).map_or_else(
                |fault| {
                    vec![Item::failed(
                        repo,
                        &format!("could not diff {repo} against {base}: {fault}"),
                    )]
                },
                |files| {
                    chunks_of(repo, &files)
                        .into_iter()
                        .map(Item::hunk)
                        .collect()
                },
            )
        })
        .collect()
}

/// This binary run with `args`; the empty string when it worked, else `error: ...`.
fn child(args: &[&str]) -> String {
    let what = format!("overbridge {}", args.join(" "));
    let Ok(exe) = std::env::current_exe() else {
        return format!("error: could not run {what}");
    };

    match ob_spawn::capture(Command::new(exe).args(args), CHILD_LIMIT) {
        Ok(done) if done.success => String::new(),
        Ok(done) => {
            let why = done.stderr.split_whitespace().collect::<Vec<_>>().join(" ");

            format!(
                "error: {what} failed: {}",
                if why.is_empty() { "no output" } else { &why }
            )
        }
        Err(fault) => format!("error: could not run {what}: {fault}"),
    }
}

struct Real<'a> {
    env: &'a Env,
    start_ms: u64,
    started: Instant,
}

impl Real<'_> {
    /// The launch time plus the time the pane has run.
    fn now(&self) -> u64 {
        self.start_ms
            .saturating_add(u64::try_from(self.started.elapsed().as_millis()).unwrap_or(u64::MAX))
    }
}

impl Host for Real<'_> {
    fn rows(&self) -> Result<Vec<ReviewRow>, list::Fault> {
        list::read_rows(&self.env.meta(), self.now()).map(|(rows, _)| rows)
    }

    fn mark(&self, ws: &str) -> Option<(BTreeMap<String, String>, String)> {
        let state = state_of(&self.env.meta())?;
        let mark = state.get("workspaces")?.get(ws)?.get("localReview")?;
        let heads = mark
            .get("heads")?
            .as_object()?
            .iter()
            .filter_map(|(repo, sha)| Some((repo.clone(), sha.as_str()?.to_owned())))
            .collect();

        Some((
            heads,
            mark.get("at")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_owned(),
        ))
    }

    fn load(&self, ws: &str) -> Vec<Item> {
        load_chunks(self.env, ws)
    }

    fn run(&self, job: &Job) -> String {
        match job {
            Job::Thaw(ws) => child(&["thaw", ws]),
            Job::Approved { ws, since } => child(&["review", "approve", ws, since]),
            Job::Clear(ws) => {
                let reply = clear_mark(self.env, self.now(), &["--ws", ws]);

                if reply.code == 0 {
                    String::new()
                } else {
                    format!("error: {}", reply.stderr.trim())
                }
            }
            Job::Deliver {
                ws,
                text,
                iceboxed: true,
                ..
            } => child(&["thaw", ws, "--prompt", text]),
            Job::Deliver {
                ws,
                text,
                iceboxed: false,
                ..
            } if text == SHIP_PROMPT => {
                // signed here, not through `send`: that command is open to agents
                if ob_inbox::push_typed(&self.env.meta(), ws, text, &SystemPace) {
                    String::new()
                } else {
                    format!("could not write {ws}'s inbox")
                }
            }
            Job::Deliver {
                ws,
                text,
                iceboxed: false,
                ..
            } => child(&["send", ws, text]),
        }
    }

    fn now_ms(&self) -> i64 {
        i64::try_from(self.now()).unwrap_or(i64::MAX)
    }
}

fn clear_mark(env: &Env, now_ms: u64, flags: &[&str]) -> ob_localreview::Reply {
    let argv: Vec<String> = ["local-review", "clear"]
        .iter()
        .chain(flags)
        .map(|word| (*word).to_owned())
        .collect();

    ob_localreview::run(
        &argv,
        &ob_localreview::Env {
            root: &env.root,
            meta: &env.meta(),
            name: env.name.as_deref(),
            now_ms,
            alive: ob_fs::liveness::pid_alive,
        },
    )
}

/// Run `local-review clear`, which the GUI's drop control starts.
pub(crate) fn clear(env: &Env, flags: &[&str], io: &mut Io<'_>) -> Exit {
    let reply = clear_mark(env, io.now_ms, flags);
    drop(io.out.write_all(reply.stdout.as_bytes()));
    drop(io.err.write_all(reply.stderr.as_bytes()));

    Exit::Code(reply.code)
}

/// Run `local-review-pane`.
pub(crate) fn run(env: &Env, args: &[&str], io: &mut Io<'_>) -> Exit {
    if !args.is_empty() {
        drop(writeln!(
            io.err,
            "overbridge: local-review-pane takes no arguments"
        ));

        return Exit::Code(1);
    }

    let Ok(mut screen) = Screen::enter() else {
        drop(writeln!(
            io.err,
            "overbridge: local-review-pane needs a terminal"
        ));

        return Exit::Code(1);
    };

    screen.write(PASTE_ON);
    session::run(
        &mut Pane::new(Real {
            env,
            start_ms: io.now_ms,
            started: Instant::now(),
        }),
        &mut screen,
    );
    screen.write(PASTE_OFF);

    Exit::Code(0)
}
