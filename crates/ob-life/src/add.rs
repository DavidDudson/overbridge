//! `overbridge add <repo>... [--ws name]`: add a worktree of each repo to a workspace (`addRepo` in `src/commands.ts`).

use std::cell::RefCell;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::Duration;

use ob_git::RepoSpec;
use ob_ws::{Hook, HookContext, Report, ScaffoldSite, ScaffoldWorkspace, Sinks, Site};
use serde_json::{Map, Value, json};

use crate::Ctx;
use crate::args::parse;
use crate::failure::Failure;
use crate::layout::agent_dir;
use crate::pr_record::own_command;
use crate::state::{agent_of, read_workspace, repo_names, require_ws, with_state, workspace};

const USAGE: &str = "usage: overbridge add <repo>... [--ws name]";

/// How long a git write may run: `RUN_TIMEOUT_MS` of `src/util.ts`, which `addWorktree` runs under.
pub(crate) const GIT_LIMIT: Duration = Duration::from_mins(15);

/// Every registered repo, in the order `repos.toml` lists them.
pub(crate) fn read_repos(root: &Path) -> Result<Vec<RepoSpec>, Failure> {
    let table: toml::Table = match std::fs::read_to_string(root.join("repos.toml")) {
        Ok(text) => text.parse().map_err(|fault: toml::de::Error| {
            Failure::say(format!("repos.toml: {}", fault.message()))
        })?,
        Err(_missing) => toml::Table::new(),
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

/// The overbridge package: `OVERBRIDGE_PACKAGE`, else the folder above the `overbridge` command that holds a plugin marketplace.
pub(crate) fn package_dir(var: &dyn Fn(&str) -> Option<String>) -> Option<PathBuf> {
    if let Some(dir) = var("OVERBRIDGE_PACKAGE").filter(|text| !text.is_empty()) {
        return Some(PathBuf::from(dir));
    }
    let command = var("OVERBRIDGE_TS")
        .filter(|text| !text.is_empty())
        .unwrap_or_else(|| "overbridge".to_owned());
    let program = on_path(&command, var)?;
    let real = std::fs::canonicalize(program).ok()?;

    real.ancestors()
        .find(|dir| {
            dir.join(".claude-plugin")
                .join("marketplace.json")
                .is_file()
        })
        .map(Path::to_path_buf)
}

/// `name` as a path, or the first executable of that name on `PATH`.
pub(crate) fn on_path(name: &str, var: &dyn Fn(&str) -> Option<String>) -> Option<PathBuf> {
    if name.contains('/') {
        return Some(PathBuf::from(name));
    }

    std::env::split_paths(&var("PATH")?)
        .map(|dir| dir.join(name))
        .find(|candidate| candidate.is_file())
}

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

/// What `ScaffoldSite` borrows: the folders and variables the agent's files are made from.
pub(crate) struct SiteFiles {
    home: PathBuf,
    package: Option<PathBuf>,
    hook_bin: Option<String>,
    claude_config: Option<String>,
    cache_home: Option<String>,
    ide_env: Option<String>,
}

impl SiteFiles {
    pub(crate) fn of(ctx: &Ctx<'_>) -> Self {
        Self {
            home: PathBuf::from((ctx.var)("HOME").unwrap_or_default()),
            package: package_dir(ctx.var),
            hook_bin: (ctx.var)("OVERBRIDGE_HOOK_BIN")
                .filter(|text| !text.is_empty())
                .or_else(|| {
                    on_path("ob-hook", ctx.var).map(|path| path.to_string_lossy().into_owned())
                }),
            claude_config: (ctx.var)("CLAUDE_CONFIG_DIR"),
            cache_home: (ctx.var)("XDG_CACHE_HOME"),
            ide_env: (ctx.var)("OVERBRIDGE_IDE"),
        }
    }

    /// The site for an agent that starts in `start`.
    pub(crate) fn site<'site>(
        &'site self,
        root: &'site Path,
        start: &'site Path,
    ) -> ScaffoldSite<'site> {
        ScaffoldSite {
            root,
            home: &self.home,
            package: self.package.as_deref().unwrap_or_else(|| Path::new("")),
            agent_dir: start,
            hook_bin: self.hook_bin.as_deref(),
            claude_config: self.claude_config.as_deref(),
            cache_home: self.cache_home.as_deref(),
            ide_env: self.ide_env.as_deref(),
        }
    }

    /// The warning for a package that cannot be found, which the plugins it holds are then missing for.
    pub(crate) const fn package_warning(&self) -> Option<&'static str> {
        if self.package.is_none() {
            Some(
                "warning: cannot find the overbridge package (set OVERBRIDGE_PACKAGE); this workspace loads no overbridge plugins",
            )
        } else {
            None
        }
    }
}

/// Write the files the agent reads for `ws`; what could not be read is reported on stderr.
pub(crate) fn scaffold(ctx: &mut Ctx<'_>, ws: &str) -> Result<(), Failure> {
    let record = read_workspace(ctx, ws)?;
    let repos = repo_names(&record)?;
    let agent = agent_of(&record)?;
    let start = PathBuf::from(agent_dir(ctx, ws, &repos, &agent));
    let files = SiteFiles::of(ctx);
    let warned = RefCell::new(Vec::new());
    let warn = |text: &str| warned.borrow_mut().push(text.to_owned());

    if let Some(text) = files.package_warning() {
        warn(text);
    }
    let site = files.site(&ctx.env.root, &start);
    let facts = ScaffoldWorkspace {
        name: ws,
        repos: &repos,
        agy: agent == "agy",
        admin: record.get("admin").is_some_and(|mark| !mark.is_null()),
        zero_comments: record.get("zeroComments").and_then(Value::as_bool),
    };
    let scaffolded = ob_ws::scaffold(&site, &facts, &warn);

    for line in warned.take() {
        drop(writeln!(ctx.err, "{line}"));
    }

    scaffolded.map_err(|fault| Failure::say(fault.to_string()))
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
