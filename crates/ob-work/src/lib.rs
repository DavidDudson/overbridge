//! The work-item commands as native clients, each owning stdout, stderr and exit code.
//!
//! `run` answers or returns [`Exit::Fallback`] with nothing printed: a failure, usage error or unread input. A
//! native answer matches the TypeScript CLI byte for byte.

// Tier-2 lints (see the note in `[workspace.lints]`).
#![deny(clippy::as_conversions, clippy::wildcard_enum_match_arm)]

use ob_provider::Registry;
use std::io::Write;

use ob_cli::Env;
use ob_cli::GitCli;

mod ahead;
mod app;
mod artifacts;
mod audited;
mod browser;
mod ci;
pub mod config;
mod decor_text;
mod decorators;
mod decorators_list;
mod decorators_run;
mod diff;
mod diff_git;
mod diff_open;
mod diff_panel;
pub use diff_panel::{Target as PanelTarget, current as current_panel, recorded_edit};
mod diff_render;
mod diff_show;
mod diff_toggle;
mod diff_ws;
mod explore_sync;
mod gh;
mod gh_api;
mod git;
mod handoff;
mod inbox;
mod item;
mod local_review;
mod lsp;
mod media;
mod node_args;
mod phase;
mod plan_page;
mod pr_act;
mod pr_arm;
mod pr_automerge;
mod pr_body;
mod pr_checks;
mod pr_context;
mod pr_decor;
pub use pr_decor::pr_decor;
mod pr_receipts;
mod pr_request_reviews;
mod pr_stage;
mod pr_status;
mod pr_target;
mod pr_thread;
pub mod private;
mod prs_triage;
mod registry;
mod repo_unlock;
mod review;
mod scratch_tree;
mod ship;
mod shot;
mod silence;
pub mod skill;
mod skills;
mod stack_policy;
mod stack_verify;
mod sync_main;
mod task;
mod ticket_decor;
mod view;
mod viewer;
mod whip_plan;
mod whoami;
mod worklist_facts;

pub use artifacts::{Wanted as ArtifactsWanted, artifact_folders, artifact_roots, gui_artifacts};
pub use ci::failed_log;
pub use decorators_list::decorate_list;
pub use item::{ItemFacts, ItemNames, NameFault, TrackerWrite, branch_stamp, sync_tracker};
pub use ob_findings::{Undecided, refusal, undecided, undecided_anywhere};
pub use pr_thread::proposed::{QuotedThread, post_reply, reply_quote};
pub use skills::run as skills_lint;
pub use ticket_decor::{decorate_tickets, worklist_decor};
pub use worklist_facts::worklist_facts;

/// The commands served here, as the leading words `ob` routes on.
pub const ROUTES: &[&[&str]] = &[
    &["gh"],
    &["app"],
    &["artifacts"],
    &["browser"],
    &["decorators"],
    &["diff"],
    &["diff", "focus"],
    &["diff", "open"],
    &["diff", "panel"],
    &["local-review", "clear"],
    &["pr", "checks"],
    &["pr", "context"],
    &["pr", "status"],
    &["pr", "reply"],
    &["pr", "resolve"],
    &["pr", "receipts"],
    &["pr", "body"],
    &["pr", "request-reviews"],
    &["plan", "page"],
    &["shot"],
    &["whoami"],
    &["phase"],
    &["task"],
    &["inbox"],
    &["ahead"],
    &["handoff"],
    &["prereqs"],
    &["skill"],
    &["item", "view"],
    &["item", "from-branch"],
    &["item", "branch"],
    &["item", "assigned"],
    &["item", "brief"],
    &["item", "create"],
    &["item", "edit"],
    &["item", "close"],
    &["item", "comment"],
    &["item", "reopen"],
    &["ship", "prepare"],
    &["ci"],
    &["review"],
    &["review", "status"],
    &["review", "show"],
    &["review", "stats"],
    &["review", "outcome"],
    &["review", "plan"],
    &["review", "aggregate"],
    &["review", "coderabbit"],
    &["review", "toggle"],
    &["review", "ask"],
    &["review", "answer"],
    &["review", "draft"],
    &["review", "summary"],
    &["review", "hold"],
    &["review", "mark"],
    &["review", "post"],
    &["review", "approve"],
    &["stack", "verify"],
    &["stack", "policy"],
    &["silence"],
    &["init"],
    &["repo"],
    &["scratch-tree"],
    &["render"],
    &["frames"],
    &["prs", "act"],
    &["prs", "triage"],
    &["explore", "sync"],
    &["sync-main"],
    &["view"],
    &["whip", "plan"],
    &["lsp"],
];

/// How a command ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Exit {
    /// The exit status; the command printed what it prints.
    Code(i32),
    /// Nothing was printed or changed, and the command is not answered here.
    Fallback,
}

/// The process context a command runs in, apart from `Env`: the clock and the two output streams.
pub struct Io<'a> {
    pub now_ms: u64,
    pub out: &'a mut dyn Write,
    pub err: &'a mut dyn Write,
}

impl std::fmt::Debug for Io<'_> {
    fn fmt(&self, file: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        file.debug_struct("Io")
            .field("now_ms", &self.now_ms)
            .finish_non_exhaustive()
    }
}

/// The overbridge server, as far as a command asks it something. `ob` supplies the real one (`obd-client`, a layer above).
pub trait Server: Sync {
    /// `POST path` with a JSON body: the status and body of the answer, none when no server answers.
    fn post(&self, path: &str, body: &str) -> Option<(u16, String)>;

    /// `GET path`: the status and body of the answer, none when no server answers.
    fn get(&self, _path: &str) -> Option<(u16, String)> {
        None
    }
}

/// No server: every ask goes unanswered.
#[derive(Debug, Clone, Copy, Default)]
pub struct NoServer;

impl Server for NoServer {
    fn post(&self, _path: &str, _body: &str) -> Option<(u16, String)> {
        None
    }
}

pub(crate) fn held_worklist(server: &dyn Server) -> Option<serde_json::Value> {
    let (status, body) = server.get("/view/worklist/rows")?;

    serde_json::from_str(&body).ok().filter(|_| status == 200)
}

pub(crate) fn held_list(server: &dyn Server, kind: &str) -> Option<serde_json::Value> {
    let (status, body) = server.get(&format!("/view/prlist/{kind}"))?;

    serde_json::from_str(&body).ok().filter(|_| status == 200)
}

pub(crate) fn held_lists(server: &dyn Server) -> ob_prlist::Lists {
    let held = |kind| held_list(server, kind).map(std::sync::Arc::new);

    ob_prlist::Lists {
        prs: held("prs"),
        reviews: held("reviews"),
    }
}

/// A work item `item create` just filed, from the repo folder `dir`.
#[derive(Debug, Clone, Copy)]
pub struct Filed<'run> {
    pub dir: &'run std::path::Path,
    pub id: &'run str,
    pub title: &'run str,
    pub parent: Option<&'run str>,
}

/// Told each filed item; what it answers is printed with the item. `ob` supplies the real one
/// (`ob-life`, a layer above).
pub type OnFiled<'run> = dyn Fn(&Filed<'_>) -> Option<String> + 'run;

/// [`run_with`], telling `on_filed` of an item `item create` files.
pub fn run_filing(
    env: &Env,
    args: &[String],
    server: &dyn Server,
    (providers, on_filed): (Registry, &OnFiled<'_>),
    io: &mut Io<'_>,
) -> Exit {
    let words: Vec<&str> = args.iter().map(String::as_str).collect();

    match words.as_slice() {
        ["item", rest @ ..] if rest.first() == Some(&"create") => {
            let seams = item::Seams {
                on_filed: Some(on_filed),
                ..item::Seams::real(server)
            };

            item::run(env, &GitCli, seams, rest, io)
        }
        _ => run_with(env, args, server, providers, io),
    }
}

/// Run `args` (the words from the command name on) with no server to ask.
pub fn run(env: &Env, args: &[String], providers: Registry, io: &mut Io<'_>) -> Exit {
    run_with(env, args, &NoServer, providers, io)
}

/// `prs act`, run from HOME when the working folder is gone.
fn prs_act(env: &Env, server: &dyn Server, rest: &[&str], io: &mut Io<'_>) -> Exit {
    let cwd = if env.cwd.exists() {
        env.cwd.clone()
    } else {
        std::path::PathBuf::from(std::env::var("HOME").unwrap_or_default())
    };
    pr_act::run(
        env,
        &pr_act::GhProc {
            cwd: &cwd,
            limit: pr_act::LIMIT,
        },
        server,
        rest,
        io,
    )
}

fn pr_action(env: &Env, server: &dyn Server, asked: (&str, &[&str]), io: &mut Io<'_>) -> Exit {
    match asked {
        ("receipts", rest) => pr_receipts::run(env, &GitCli, server, rest, io),
        ("body", rest) => pr_body::run(rest, &mut std::io::stdin(), io),
        ("request-reviews", rest) => pr_request_reviews::run(env, &GitCli, server, rest, io),
        _ => pr_thread::run(env, &GitCli, server, asked, io),
    }
}

/// Run `args` (the words from the command name on), asking `server` what a command reads from it.
pub fn run_with(
    env: &Env,
    args: &[String],
    server: &dyn Server,
    providers: Registry,
    io: &mut Io<'_>,
) -> Exit {
    let words: Vec<&str> = args.iter().map(String::as_str).collect();

    match words.as_slice() {
        ["gh", "api", rest @ ..] => gh_api::run(env, server, rest, io),
        // ob-life serves the PR writes
        ["gh", "pr", ..] => Exit::Fallback,
        ["gh", rest @ ..] => gh::run(env, &GitCli, server, rest, io),
        ["pr", "checks", rest @ ..] => pr_checks::run(env, &GitCli, server, rest, io),
        ["pr", "context", rest @ ..] => pr_context::run(env, &GitCli, server, rest, io),
        ["pr", "status", rest @ ..] => pr_status::run(env, &GitCli, server, rest, io),
        [
            "pr",
            sub @ ("reply" | "resolve" | "receipts" | "body" | "request-reviews"),
            rest @ ..,
        ] if !pr_thread::shadowed(env, sub) => pr_action(env, server, (sub, rest), io),
        ["plan", "page", rest @ ..] => plan_page::run(env, rest, io),
        ["shot", rest @ ..] => shot::run(env, rest, io),
        ["item", rest @ ..] => match rest {
            [
                "view" | "from-branch" | "branch" | "assigned" | "brief" | "create" | "edit"
                | "close" | "comment" | "reopen",
                ..,
            ] => item::run(env, &GitCli, item::Seams::real(server), rest, io),
            _ => Exit::Fallback,
        },
        ["ci", rest @ ..] => ci::run(env, &GitCli, server, rest, io),
        // `review approve <ws> <since>` approves a local review, which `ob-life` owns; the flag forms approve a PR review.
        ["review", "approve", ws, since] if !ws.starts_with('-') && !since.starts_with('-') => {
            Exit::Fallback
        }
        ["review", "plan", rest @ ..] => review::run_plan(env, server, providers, rest, io),
        ["review", rest @ ..] => review::run(env, providers, rest, io),
        ["ship", rest @ ..] => ship::run(env, &GitCli, providers, rest, io),
        ["stack", "policy", rest @ ..] => stack_policy::run(env, rest, io),
        ["stack", rest @ ..] => stack_verify::run(env, rest, io),
        ["decorators", rest @ ..] => {
            decorators::run(env, &decorators_run::Host::system(), rest, io)
        }
        ["diff", "focus", rest @ ..] => diff::run(env, rest, io),
        ["diff", "open", rest @ ..] => diff_open::run(env, &diff_open::Desktop, rest, io),
        ["diff", "panel", rest @ ..] => diff_panel::run(env, rest, io),
        ["diff", rest @ ..] => diff_show::run(env, &diff_git::Proc, rest, io),
        ["local-review", "clear", rest @ ..] => local_review::clear(env, rest, io),
        ["app", rest @ ..] => app::run(env, &app::System, app::starter(), rest, io),
        ["artifacts", rest @ ..] => artifacts::run(env, &artifacts::Host::from_process(), rest, io),
        ["browser", rest @ ..] => browser::run(env, &browser::System, rest, io),
        ["whoami", ..] => whoami::run(env, io),
        ["silence", rest @ ..] => silence::run(env, server, rest, io),
        ["init", rest @ ..] => registry::init(env, rest, io),
        ["repo", "add", rest @ ..] => registry::repo_add(env, rest, io),
        ["repo", "unlock", rest @ ..] => repo_unlock::run(env, rest, io),
        ["repo", "ls" | "list"] => match ob_cli::run(env, &GitCli, args) {
            ob_cli::Outcome::Done(text) => match write!(io.out, "{text}") {
                Ok(()) => Exit::Code(0),
                Err(_) => Exit::Code(1),
            },
            ob_cli::Outcome::Fallback | ob_cli::Outcome::Logged { .. } => Exit::Code(1),
            ob_cli::Outcome::Failed(message) => {
                drop(writeln!(io.err, "overbridge: {message}"));
                Exit::Code(1)
            }
        },
        ["repo", ..] => {
            drop(writeln!(
                io.err,
                "overbridge: usage: overbridge repo add|ls|unlock"
            ));
            Exit::Code(1)
        }
        ["scratch-tree", rest @ ..] => scratch_tree::run(env, rest, io),
        ["render", rest @ ..] => media::run(env, &media::System, media::Kind::Render, rest, io),
        ["frames", rest @ ..] => media::run(env, &media::System, media::Kind::Frames, rest, io),
        ["prs", "triage", rest @ ..] => prs_triage::run(env, server, rest, io),
        ["prs", "act", rest @ ..] => prs_act(env, server, rest, io),
        ["explore", rest @ ..] => explore_sync::run(env, rest, io),
        ["sync-main", rest @ ..] => sync_main::run(env, rest, io),
        ["view", rest @ ..] => view::run(env, server, rest, io),
        ["whip", "plan", rest @ ..] => whip_plan::run(env, server, rest, io),
        ["lsp", rest @ ..] => lsp::run(env, server, rest, io),
        ["phase", rest @ ..] => phase::run(env, rest, io),
        ["handoff", rest @ ..] => handoff::run(env, rest, io),
        ["task", rest @ ..] => task::run(env, rest, io),
        ["inbox", rest @ ..] => inbox::run(env, rest, io),
        ["ahead", rest @ ..] => ahead::run(env, &git::GitProc, rest, io),
        ["prereqs", ..] => match skill::Host::from_process() {
            Some(host) => skill::prereqs(&host, io),
            None => skill::refuse(io, "HOME is not set"),
        },
        ["skill", rest @ ..] => match skill::Host::from_process() {
            Some(host) => skill::begin(env, &GitCli, &host, rest, io),
            None => skill::refuse(io, "HOME is not set"),
        },
        _ => Exit::Fallback,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_local_review_approval_is_left_to_the_lifecycle_commands() {
        let env = Env {
            root: std::path::PathBuf::from("/nonexistent"),
            cwd: std::path::PathBuf::from("/nonexistent"),
            name: None,
        };
        let (mut out, mut err) = (Vec::new(), Vec::new());
        let words = ["review", "approve", "w1", "2026-12-01T10:00:00Z"].map(str::to_owned);
        let exit = run(
            &env,
            &words,
            Registry::new(&[]),
            &mut Io {
                now_ms: 0,
                out: &mut out,
                err: &mut err,
            },
        );

        assert!(matches!(exit, Exit::Fallback));
    }

    #[test]
    fn every_route_is_answered_or_falls_back_never_panics() {
        let env = Env {
            root: std::path::PathBuf::from("/nonexistent"),
            cwd: std::path::PathBuf::from("/nonexistent"),
            name: None,
        };
        let (mut out, mut err) = (Vec::new(), Vec::new());
        let mut io = Io {
            now_ms: 0,
            out: &mut out,
            err: &mut err,
        };

        // prereqs reads the machine's skills folders, so their answers are not fixed; decorators, silence, whoami, init, repo, scratch-tree, render, frames, stack, pr, skill and ship are served in Rust only, so they never fall back
        for route in ROUTES.iter().filter(|result| {
            ![
                "gh",
                "handoff",
                "phase",
                "task",
                "ahead",
                "prereqs",
                "inbox",
                "decorators",
                "silence",
                "app",
                "local-review",
                "whoami",
                "shot",
                "init",
                "repo",
                "scratch-tree",
                "render",
                "frames",
                "plan",
                "stack",
                "pr",
                "prs",
                "skill",
                "sync-main",
                "view",
                "whip",
                "item",
                "lsp",
                "ship",
                "ci",
                "diff",
                "review",
                "artifacts",
            ]
            .contains(&result[0])
        }) {
            let args: Vec<String> = route.iter().map(|ws| (*ws).to_owned()).collect();

            assert_eq!(
                run(&env, &args, Registry::new(&[]), &mut io),
                Exit::Fallback,
                "{route:?}"
            );
        }
    }
}
