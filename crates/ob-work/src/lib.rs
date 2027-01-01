//! The work-item commands as native clients, each owning stdout, stderr and exit code.
//!
//! `run` answers or returns [`Exit::Fallback`] with nothing printed: a failure, usage error or unread input. A
//! native answer matches the TypeScript CLI byte for byte.

// Tier-2 lints (see the note in `[workspace.lints]`).
#![deny(clippy::as_conversions, clippy::wildcard_enum_match_arm)]

use ob_artifacts as artifacts;
use ob_cli::Env;
use ob_cli::GitCli;
use ob_decor_run::{
    decorators, decorators_run, held_list, held_lists, held_worklist, silence, worklist_facts,
};
use ob_diff_panel::{diff, diff_panel, diff_ws, node_args};
use ob_forge::{CiRuns, Forge};
use ob_prlist::Bots;
use ob_provider::Registry;

mod ahead;
mod app;
mod audited;
mod browser;
mod ci;
pub mod config;
mod diff_git;
mod diff_open;
mod diff_render;
mod diff_show;
mod diff_toggle;
mod explore_sync;
mod gh;
mod gh_api;
mod git;
mod handoff;
mod inbox;
mod lsp;
mod media;
mod phase;
mod plan_page;
mod pr_act;
mod pr_arm;
mod pr_automerge;
mod pr_body;
mod pr_checks;
mod pr_context;
mod pr_receipts;
mod pr_request_reviews;
mod pr_stage;
mod pr_status;
mod pr_target;
mod pr_thread;
mod prs_triage;
mod registry;
mod repo_unlock;
mod scratch_tree;
mod ship;
pub mod ship_block;
mod shot;
pub mod skill;
mod skills;
mod stack_policy;
mod stack_verify;
mod state;
mod sync_main;
mod task;
#[cfg(test)]
mod testkit_bots;
mod view;
mod viewer;
mod whip_plan;
mod whoami;

pub use ob_cmd::{Exit, Io, NoServer, Server, private};
pub use ob_findings::{Undecided, refusal, undecided, undecided_anywhere};
pub use ob_review::Reviewers;
pub use ob_workitem::{
    Filed, ItemFacts, ItemNames, ItemProvider, ItemProviders, NameFault, OnFiled, TrackerWrite,
    branch_stamp, sync_tracker,
};
pub use pr_thread::proposed::{QuotedThread, post_reply, reply_quote};
pub use skills::run as skills_lint;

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

/// [`run_with`], telling `on_filed` of an item `item create` files.
pub fn run_filing(
    (env, bots): (&Env, Bots),
    args: &[String],
    (server, runs, forge): (&dyn Server, CiRuns, Forge),
    (providers, reviewers, items, on_filed): (Registry, Reviewers, ItemProviders, &OnFiled<'_>),
    io: &mut Io<'_>,
) -> Exit {
    let words: Vec<&str> = args.iter().map(String::as_str).collect();

    match words.as_slice() {
        ["item", rest @ ..] if rest.first() == Some(&"create") => {
            let seams = ob_workitem::Seams::real(server, items, forge).filing(on_filed);

            ob_workitem::run(env, &GitCli, seams, rest, io)
        }
        _ => run_linked(
            (env, bots),
            args,
            server,
            (providers, reviewers, (runs, forge), items),
            io,
        ),
    }
}

/// Run `args` (the words from the command name on) with no server to ask.
pub fn run(
    (env, bots): (&Env, Bots),
    args: &[String],
    ports: (Registry, CiRuns, Forge, ItemProviders),
    io: &mut Io<'_>,
) -> Exit {
    run_with((env, bots), args, &NoServer, ports, io)
}

/// `prs act`, run from HOME when the working folder is gone.
fn prs_act(
    (env, bots): (&Env, Bots),
    server: &dyn Server,
    (runs, forge): (CiRuns, Forge),
    rest: &[&str],
    io: &mut Io<'_>,
) -> Exit {
    let cwd = if env.cwd.exists() {
        env.cwd.clone()
    } else {
        std::path::PathBuf::from(std::env::var("HOME").unwrap_or_default())
    };
    pr_act::run(
        (env, bots),
        &pr_act::GhProc {
            cwd: &cwd,
            limit: pr_act::LIMIT,
        },
        (server, runs, forge),
        rest,
        io,
    )
}

fn pr_action(
    (env, bots): (&Env, Bots),
    server: &dyn Server,
    (runs, forge): (CiRuns, Forge),
    asked: (&str, &[&str]),
    io: &mut Io<'_>,
) -> Exit {
    match asked {
        ("receipts", rest) => pr_receipts::run(env, &GitCli, (server, runs, forge, bots), rest, io),
        ("body", rest) => pr_body::run(rest, &mut std::io::stdin(), io),
        ("request-reviews", rest) => {
            pr_request_reviews::run((env, bots), &GitCli, server, rest, io)
        }
        _ => pr_thread::run((env, bots), &GitCli, (server, runs, forge), asked, io),
    }
}

/// `review plan`, with the work item read through the tracker.
fn review_plan(
    env: &Env,
    (server, forge): (&dyn Server, Forge),
    (providers, reviewers, items): (Registry, Reviewers, ItemProviders),
    rest: &[&str],
    io: &mut Io<'_>,
) -> Exit {
    let named = |name: &str, branch: &str, title: Option<&str>, project: Option<&str>| {
        items
            .iter()
            .find(|provider| provider.name == name)
            .and_then(|provider| (provider.named_in)(branch, title, project))
    };
    let issue = |dir: &std::path::Path, project: Option<&str>, number: u64| {
        ob_workitem::read_issue(env, (server, forge), dir, project, number)
    };

    let disabled = |dir: &std::path::Path| server.disabled_skills(dir);
    let reads = ob_review::Reads {
        named: &named,
        issue: &issue,
        disabled: &disabled,
    };

    ob_review::run_plan(env, (providers, reviewers), rest, io, &reads)
}

/// Run `args` (the words from the command name on), asking `server` what a command reads from it, with no
/// reviewer outside the panel.
pub fn run_with(
    (env, bots): (&Env, Bots),
    args: &[String],
    server: &dyn Server,
    (providers, runs, forge, items): (Registry, CiRuns, Forge, ItemProviders),
    io: &mut Io<'_>,
) -> Exit {
    let ports = (providers, Reviewers::default(), (runs, forge), items);

    run_linked((env, bots), args, server, ports, io)
}

fn run_linked(
    (env, bots): (&Env, Bots),
    args: &[String],
    server: &dyn Server,
    (providers, reviewers, (runs, forge), items): (
        Registry,
        Reviewers,
        (CiRuns, Forge),
        ItemProviders,
    ),
    io: &mut Io<'_>,
) -> Exit {
    let words: Vec<&str> = args.iter().map(String::as_str).collect();

    match words.as_slice() {
        ["gh", "api", rest @ ..] => gh_api::run(env, (server, forge), rest, io),
        // ob-life serves the PR writes
        ["gh", "pr" | "stack", ..] => Exit::Fallback,
        ["gh", rest @ ..] => gh::run(env, &GitCli, (server, forge), rest, io),
        ["pr", "checks", rest @ ..] => pr_checks::run(env, &GitCli, (server, forge), rest, io),
        ["pr", "context", rest @ ..] => {
            pr_context::run((env, bots), &GitCli, (server, runs, forge), rest, io)
        }
        ["pr", "status", rest @ ..] => {
            pr_status::run((env, bots), &GitCli, (server, runs, forge), rest, io)
        }
        [
            "pr",
            sub @ ("reply" | "resolve" | "receipts" | "body" | "request-reviews"),
            rest @ ..,
        ] if !pr_thread::shadowed(env, sub) => {
            pr_action((env, bots), server, (runs, forge), (sub, rest), io)
        }
        ["plan", "page", rest @ ..] => plan_page::run(env, rest, io),
        ["shot", rest @ ..] => shot::run(env, rest, io),
        ["item", rest @ ..] => match rest {
            [
                "view" | "from-branch" | "branch" | "assigned" | "brief" | "create" | "edit"
                | "close" | "comment" | "reopen",
                ..,
            ] => ob_workitem::run(
                env,
                &GitCli,
                ob_workitem::Seams::real(server, items, forge),
                rest,
                io,
            ),
            _ => Exit::Fallback,
        },
        ["ci", rest @ ..] => ci::run(env, &GitCli, (server, runs, forge), rest, io),
        // `review approve <ws> <since>` approves a local review, which `ob-life` owns; the flag forms approve a PR review.
        ["review", "approve", ws, since] if !ws.starts_with('-') && !since.starts_with('-') => {
            Exit::Fallback
        }
        ["review", "plan", rest @ ..] => review_plan(
            env,
            (server, forge),
            (providers, reviewers, items),
            rest,
            io,
        ),
        ["review", rest @ ..] => ob_review::run(env, (providers, reviewers, forge), rest, io),
        ["ship", rest @ ..] => ship::run(env, &GitCli, (providers, bots, items, forge), rest, io),
        ["stack", "policy", rest @ ..] => stack_policy::run(env, rest, io),
        ["stack", rest @ ..] => stack_verify::run(env, rest, io),
        ["decorators", rest @ ..] => {
            decorators::run(env, &decorators_run::Host::system(), rest, io)
        }
        ["diff", "focus", rest @ ..] => diff::run(env, rest, io),
        ["diff", "open", rest @ ..] => diff_open::run(env, &diff_open::Desktop, rest, io),
        ["diff", "panel", rest @ ..] => diff_panel::run(env, rest, io),
        ["diff", rest @ ..] => diff_show::run(env, &diff_git::Proc, (rest, providers.diff()), io),
        ["local-review", "clear", rest @ ..] => ob_review::clear_local(env, rest, io),
        ["app", rest @ ..] => app::run(env, &app::System, app::starter(), rest, io),
        ["artifacts", rest @ ..] => artifacts::run(env, &artifacts::Host::from_process(), rest, io),
        ["browser", rest @ ..] => browser::run(env, &browser::System, rest, io),
        ["whoami", ..] => whoami::run(env, io),
        ["silence", rest @ ..] => silence::run(env, (server, forge), rest, io),
        ["init", rest @ ..] => registry::init(env, rest, io),
        ["repo", "add", rest @ ..] => registry::repo_add(env, rest, io),
        ["repo", "unlock", rest @ ..] => repo_unlock::run(env, rest, io),
        ["repo", "ls" | "list"] => repo_list(env, args, io),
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
        ["prs", "triage", rest @ ..] => prs_triage::run(env, bots, server, rest, io),
        ["prs", "act", rest @ ..] => prs_act((env, bots), server, (runs, forge), rest, io),
        ["explore", rest @ ..] => explore_sync::run(env, rest, io),
        ["sync-main", rest @ ..] => sync_main::run(env, rest, io),
        ["view", rest @ ..] => view::run(env, (bots, providers), server, rest, io),
        ["whip", "plan", rest @ ..] => whip_plan::run(env, (server, forge), rest, io),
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

/// `repo ls`, answered by `ob-cli`.
fn repo_list(env: &Env, args: &[String], io: &mut Io<'_>) -> Exit {
    match ob_cli::run(env, &GitCli, args) {
        ob_cli::Outcome::Done(text) => match write!(io.out, "{text}") {
            Ok(()) => Exit::Code(0),
            Err(_) => Exit::Code(1),
        },
        ob_cli::Outcome::Fallback | ob_cli::Outcome::Logged { .. } => Exit::Code(1),
        ob_cli::Outcome::Failed(message) => {
            drop(writeln!(io.err, "overbridge: {message}"));
            Exit::Code(1)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ob_provider_github_actions_run::CI;

    #[test]
    fn a_local_review_approval_is_left_to_the_lifecycle_commands() {
        let env = Env {
            root: std::path::PathBuf::from("/nonexistent"),
            cwd: std::path::PathBuf::from("/nonexistent"),
            name: None,
            vocabulary: ob_provider_all::PROVIDERS.vocabulary(),
        };
        let (mut out, mut err) = (Vec::new(), Vec::new());
        let words = ["review", "approve", "w1", "2026-12-01T10:00:00Z"].map(str::to_owned);
        let exit = run(
            (&env, testkit_bots::BOTS),
            &words,
            (
                ob_provider::registry![],
                CI.runs,
                ob_provider_github_run::FORGE,
                &[],
            ),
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
            vocabulary: ob_provider_all::PROVIDERS.vocabulary(),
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
                run(
                    (&env, testkit_bots::BOTS),
                    &args,
                    (
                        ob_provider::registry![],
                        CI.runs,
                        ob_provider_github_run::FORGE,
                        &[]
                    ),
                    &mut io,
                ),
                Exit::Fallback,
                "{route:?}"
            );
        }
    }
}
