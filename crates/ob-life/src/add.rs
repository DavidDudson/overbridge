//! `overbridge add <repo>... [--ws name]`: add a worktree of each repo to a workspace (`addRepo` in `src/commands.ts`).

use std::cell::RefCell;
use std::io::Write;
use std::path::Path;
use std::time::Duration;

use ob_git::RepoSpec;
use ob_ws::{Hook, HookContext, Report, Sinks, Site};
use serde_json::{Map, Value, json};

use crate::Ctx;
use crate::args::parse;
use crate::failure::Failure;
use crate::pr_record::own_command;
use crate::state::{read_workspace, require_ws, with_state, workspace};

const USAGE: &str = "usage: overbridge add <repo>... [--ws name]";

/// How long a git write may run: `RUN_TIMEOUT_MS` of `src/util.ts`, which `addWorktree` runs under.
pub(crate) const GIT_LIMIT: Duration = Duration::from_mins(15);

/// Every registered repo, in the order `repos.toml` lists them.
pub(crate) fn read_repos(root: &Path) -> Result<Vec<RepoSpec>, Failure> {
    let table: toml::Table = match std::fs::read_to_string(root.join("repos.toml")) {
        Ok(text) => text.parse().map_err(|fault: toml::de::Error| {
            Failure::say(format!("repos.toml: {}", fault.message()))
        })?,
        Err(fault) if fault.kind() == std::io::ErrorKind::NotFound => toml::Table::new(),
        Err(fault) => return Err(Failure::say(format!("repos.toml: {fault}"))),
    };
    let mut found = Vec::new();

    if let Some(toml::Value::Table(repos)) = table.get("repos") {
        for (repo, entry) in repos {
            let url = entry
                .get("url")
                .and_then(toml::Value::as_str)
                .filter(|text| !text.is_empty())
                .ok_or_else(|| Failure::say(format!("repos.toml: repos.{repo} has no url")))?;

            found.push(RepoSpec {
                name: repo.clone(),
                url: url.to_owned(),
                default_branch: entry
                    .get("default_branch")
                    .and_then(toml::Value::as_str)
                    .map(str::to_owned),
            });
        }
    }

    Ok(found)
}

/// The registered repo `name`: `repos.toml` names its url and, optionally, its default branch.
pub(crate) fn get_repo(ctx: &Ctx<'_>, name: &str) -> Result<RepoSpec, Failure> {
    lookup_repo(&ctx.env.root, name)
}

/// The registered repo `name` of the registry under `root`.
pub(crate) fn lookup_repo(root: &Path, name: &str) -> Result<RepoSpec, Failure> {
    read_repos(root)?
        .into_iter()
        .find(|spec| spec.name == name)
        .ok_or_else(|| {
            Failure::say(format!(
                "unknown repo '{name}'; register it with `overbridge repo add {name} <url>`"
            ))
        })
}

pub(crate) use ob_launch::package_dir;

/// The repo whose dev shell the workspace's agent was launched in, if any.
fn shell_leak(ctx: &Ctx<'_>, ws: &str, added: &str) -> Option<String> {
    let file = ctx.env.meta().join("agent").join(format!("{ws}.shell"));
    let inside = std::fs::read_to_string(file).ok()?.trim().to_owned();

    (!inside.is_empty() && inside != added).then(|| {
        format!(
            "warning: the agent in {ws} runs inside {inside}'s dev shell, so that env leaks into work on {added}. Use `overbridge shell {added} -- <cmd>` for {added}'s own tools."
        )
    })
}

/// Write the files the agent reads for `ws`; what could not be read is reported on stderr.
pub(crate) fn scaffold(ctx: &mut Ctx<'_>, ws: &str) -> Result<(), Failure> {
    ob_launch::scaffold(&mut ctx.site(), ws)
}

/// Add `repo` to `ws`: the worktree, its claim, the files and the `post-add` hooks.
pub(crate) fn add_repo(
    ctx: &mut Ctx<'_>,
    repo: &str,
    explicit: Option<&str>,
) -> Result<(), Failure> {
    let ws = require_ws(ctx, explicit)?;
    let spec = get_repo(ctx, repo)?;
    let record = read_workspace(ctx, &ws)?;
    let claimed_repos = record
        .get("repos")
        .and_then(Value::as_object)
        .ok_or_else(|| Failure::say(format!("{ws} has no repos map in state.json")))?;

    if claimed_repos.contains_key(repo) {
        return Err(Failure::say(format!("{repo} is already in {ws}")));
    }
    let path = ctx.env.root.join(&ws).join(repo);

    if path.exists() {
        return Err(Failure::say(format!("{} already exists", path.display())));
    }
    drop(writeln!(ctx.err, "adding {repo} to {ws}"));
    let mut progress = Vec::new();
    let added = ob_git::add_worktree(&ctx.env.root, &spec, &path, GIT_LIMIT, &mut |line| {
        progress.push(line.to_owned());
    });

    for line in progress {
        drop(writeln!(ctx.err, "{line}"));
    }
    added.map_err(|fault| Failure::say(fault.to_string()))?;
    with_state(ctx, |_ctx, state| {
        let claims: &mut Map<String, Value> = workspace(state, &ws)?
            .get_mut("repos")
            .and_then(Value::as_object_mut)
            .ok_or_else(|| Failure::say(format!("{ws} has no repos map in state.json")))?;
        claims.insert(repo.to_owned(), json!({}));

        Ok(())
    })?;

    if let Some(line) = shell_leak(ctx, &ws, repo) {
        drop(writeln!(ctx.err, "{line}"));
    }
    scaffold(ctx, &ws)?;
    post_add(ctx, &ws, repo);

    Ok(())
}

/// One buffer two sinks write into, so what a hook prints stays between the lines about it.
struct Shared<'buffer>(&'buffer RefCell<Vec<u8>>);

impl Write for Shared<'_> {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        self.0.borrow_mut().extend_from_slice(bytes);

        Ok(bytes.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

/// Run the `post-add` hooks; a failing hook is reported and does not fail the command.
fn post_add(ctx: &mut Ctx<'_>, ws: &str, repo: &str) {
    let context = HookContext {
        ws,
        repo,
        branch: None,
        pr: None,
    };

    run_hooks(ctx, Hook::PostAdd, &context);
}

/// Run the `hook` commands in the worktree `context` names; a failing one is reported on stderr, between the lines about it.
pub(crate) fn run_hooks(ctx: &mut Ctx<'_>, hook: Hook, context: &HookContext<'_>) {
    drop(hooks_report(
        &ctx.env.root,
        ctx.var,
        &mut *ctx.err,
        hook,
        context,
    ));
}

/// `run_hooks` that also says how the hooks ended, for a caller that stops on a failure.
pub(crate) fn hooks_report(
    root: &Path,
    var: &dyn Fn(&str) -> Option<String>,
    err: &mut dyn Write,
    hook: Hook,
    context: &HookContext<'_>,
) -> Report {
    let own = own_command(var);
    let tree = root.join(context.ws).join(context.repo);
    let buffer = RefCell::new(Vec::new());
    let (mut log, mut printed) = (Shared(&buffer), Shared(&buffer));
    let site = Site {
        root,
        worktree: &tree,
        own: &own,
    };
    let mut sinks = Sinks {
        log: &mut log,
        err: &mut printed,
    };
    let report = ob_ws::run(&site, hook, context, &mut sinks);
    drop(err.write_all(&buffer.take()));

    report
}

/// `overbridge add`.
pub(crate) fn run(ctx: &mut Ctx<'_>, words: &[&str]) -> Result<(), Failure> {
    let parsed = parse(words, &["ws"], &[])?;

    if parsed.positionals.is_empty() {
        return Err(Failure::say(USAGE));
    }

    for repo in &parsed.positionals {
        add_repo(ctx, repo, parsed.value("ws"))?;
    }

    Ok(())
}
