//! `overbridge icebox <name> [--wait-inbox] [--prune] [--drop-worktree]`: pause a workspace.
//!
//! Refuses while a repo holds unsaved work, stops the workspace's running apps, browser panels and queued
//! checks, writes a handoff, marks it iceboxed (claims stay) and reclaims what was asked: `--prune` deletes
//! each repo's configured `icebox.prune` paths, `--drop-worktree` removes the worktrees and keeps the claimed
//! branches for `thaw`. The reclaim comes last, after every step that can fail without losing anything; a
//! failure of it still closes the tab. A config the native parser cannot judge (`ConfigError::Defer`) refuses
//! the command before anything changes, as `config` does.

use std::path::{Path, PathBuf};

use serde_json::{Map, Value, json};

use ob_apps::{Found, Status, System, close_browsers, status_of, stop_app, stoppable_of};
use ob_checkq::run::stop_checks_for;
use ob_git::{CliGit, Git, GitRead as _, Tracked};
use ob_proto::state::IceboxReason;
use ob_ws::{ConfigError, Handoff, Reason, Row, repo_config, write as write_handoff};

use crate::add::{GIT_LIMIT, get_repo};
use crate::args::{Parsed, parse};
use crate::failure::Failure;
use crate::layout::ORCHESTRATION;
use crate::next::{attention_tabs, landing_tab};
use crate::opening::{log, sidebar_pane};
use crate::order::is_removing;
use crate::session_agent;
use crate::state::{held_phrase, read_workspace, repo_names, require_ws, with_state, workspace};
use crate::up::headless;
use crate::{Ctx, next_major};

const USAGE: &str = "usage: overbridge icebox <name> [--wait-inbox] [--prune] [--drop-worktree]";
const KILL_GRACE_ENV: &str = "OVERBRIDGE_CHECK_KILL_GRACE_MS";
const DEFAULT_KILL_GRACE_MS: u64 = 10_000;
const SHORT_SHA: usize = 7;
/// How many ignored files the refusal of `--drop-worktree` names before it counts the rest.
const LOST_SHOWN: usize = 5;
/// `prunable`'s reason for a configured path that is simply absent; it is not logged.
const NOT_THERE: &str = "not there";
const UNLISTED: &str = "(git could not list the ignored files)";

type Record = Map<String, Value>;

/// The configured prune paths of each repo that has a worktree, in the order the repos are claimed.
type PrunePaths = Vec<(String, Vec<String>)>;

/// What `icebox` reclaims, and only when asked.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct Reclaim {
    /// Delete each repo's configured `icebox.prune` paths.
    pub(crate) prune: bool,
    /// Remove the worktrees, keeping every claimed branch.
    pub(crate) drop_worktree: bool,
}

/// The words of a repo config that cannot be used: a config the native parser cannot judge is worded as `config` words it.
fn unusable(error: &ConfigError) -> Failure {
    match error {
        ConfigError::Defer(why) => Failure::say(format!("cannot judge this config: {why}")),
        ConfigError::Rejected(text) | ConfigError::Yaml(text) | ConfigError::Io(text) => {
            Failure::say(text.clone())
        }
    }
}

/// The repos of `record` whose worktree holds uncommitted changes or unpushed commits.
fn unsaved(root: &Path, ws: &str, repos: &[String], keeps_commits: bool) -> Vec<String> {
    let git = Git::default();

    repos
        .iter()
        .filter(|repo| {
            let tree = root.join(ws).join(repo);

            tree.exists() && (git.is_dirty(&tree) || (!keeps_commits && git.has_unpushed(&tree)))
        })
        .cloned()
        .collect()
}

/// Why `ws` cannot be iceboxed.
fn refuse(
    ctx: &Ctx<'_>,
    ws: &str,
    record: &Record,
    repos: &[String],
    how: &Freezing<'_>,
) -> Result<(), Failure> {
    let keeps_commits = how.keeps_commits;
    let for_checks = how.for_checks();

    if ORCHESTRATION.iter().any(|(tab, _pane)| *tab == ws) {
        return Err(Failure::say(format!(
            "{ws} is an orchestration tab. It cannot be iceboxed"
        )));
    }
    if is_removing(record, ctx.now_ms) {
        return Err(Failure::say(format!("{ws} is being removed")));
    }
    if record.contains_key("iceboxed") {
        let held = held_phrase(&ctx.env.meta(), record);

        return Err(Failure::say(format!("{ws} is already {held}")));
    }
    // a pause keeps the worktrees as they are, so nothing in them can be lost
    let unsaved = if for_checks || how.reason == IceboxReason::ArmadaPaused.as_str() {
        Vec::new()
    } else {
        unsaved(&ctx.env.root, ws, repos, keeps_commits)
    };

    if unsaved.is_empty() {
        Ok(())
    } else if keeps_commits {
        Err(Failure::say(format!(
            "{ws} has uncommitted changes in {}. Commit first",
            unsaved.join(", ")
        )))
    } else {
        Err(Failure::say(format!(
            "{ws} has uncommitted changes or unpushed commits in {}. Commit and push first",
            unsaved.join(", ")
        )))
    }
}

/// The apps of every repo of `ws`. An invalid config adds none (the problem shows on its card); one the
/// native parser cannot judge refuses the command, since its apps might be running.
fn discover(ctx: &Ctx<'_>, ws: &str, repos: &[String]) -> Result<Vec<Found>, Failure> {
    let mut found = Vec::new();

    for repo in repos {
        let dir = ctx.env.root.join(ws).join(repo);

        match repo_config(&ctx.env.root, &dir, repo) {
            Ok(config) => found.extend(stoppable_of(&config).into_iter().map(|spec| Found {
                repo: repo.clone(),
                dir: dir.clone(),
                spec,
            })),
            Err(error @ ConfigError::Defer(_)) => return Err(unusable(&error)),
            Err(ConfigError::Rejected(_) | ConfigError::Yaml(_) | ConfigError::Io(_)) => {}
        }
    }

    Ok(found)
}

/// Each claim of `ws` with its worktree's HEAD, as in a handoff's State table. A number or boolean branch
/// reads as written; a claim without a branch or a PR has none.
pub(crate) fn rows(ctx: &Ctx<'_>, ws: &str, record: &Record, repos: &[String]) -> Vec<Row> {
    let git = Git::default();

    repos
        .iter()
        .map(|repo| {
            let claim = record.get("repos").and_then(|claims| claims.get(repo));
            let branch = match claim.and_then(|found| found.get("branch")) {
                None | Some(Value::Null) => String::new(),
                Some(Value::String(name)) => name.clone(),
                Some(other) => other.to_string(),
            };
            let pr = claim
                .and_then(|found| found.get("pr"))
                .and_then(Value::as_u64)
                .filter(|number| *number != 0);
            let head = git
                .head_sha(&ctx.env.root.join(ws).join(repo))
                .map_or_default(|sha| sha.chars().take(SHORT_SHA).collect());

            Row {
                repo: repo.clone(),
                branch,
                head,
                pr,
            }
        })
        .collect()
}

pub(crate) fn kill_grace_ms(ctx: &Ctx<'_>) -> u64 {
    (ctx.var)(KILL_GRACE_ENV)
        .filter(|raw| !raw.starts_with('0'))
        .and_then(|raw| raw.parse().ok())
        .unwrap_or(DEFAULT_KILL_GRACE_MS)
}

/// `path` without a leading `./` or trailing `/`, so a configured prune path compares equal to what git lists.
fn normalize_prune_path(path: &str) -> &str {
    let mut rest = path;

    while let Some(inner) = rest.strip_prefix("./") {
        rest = inner;
    }

    rest.trim_end_matches('/')
}

/// The Node-style error code of a failed `lstat`, as `prunable` words it.
fn stat_code(error: &std::io::Error) -> &'static str {
    match error.raw_os_error() {
        Some(2) => "ENOENT",
        Some(13) => "EACCES",
        Some(20) => "ENOTDIR",
        Some(36) => "ENAMETOOLONG",
        Some(40) => "ELOOP",
        Some(_) | None => "undefined",
    }
}

/// Whether a configured prune path may be deleted.
enum Prunable {
    Yes(PathBuf),
    No(String),
}

/// `path` (repo-relative) if it exists, is git-ignored and untracked and does not leave `wt` through a
/// symlink, else why not. An unresolvable folder reads as outside the repo.
fn prunable(wt: &Path, path: &str) -> Prunable {
    let abs = wt.join(path);

    if let Err(error) = std::fs::symlink_metadata(&abs) {
        return Prunable::No(if error.kind() == std::io::ErrorKind::NotFound {
            NOT_THERE.to_owned()
        } else {
            format!("cannot stat: {}", stat_code(&error))
        });
    }
    let inside = std::fs::canonicalize(wt).ok().zip(
        abs.parent()
            .and_then(|parent| std::fs::canonicalize(parent).ok()),
    );

    if !inside.is_some_and(|(base, parent)| parent.starts_with(base)) {
        return Prunable::No("outside the repo".to_owned());
    }
    let git = CliGit::default();

    if !git.is_ignored(wt, path) {
        return Prunable::No("not ignored by git".to_owned());
    }

    match git.tracked(wt, path) {
        Tracked::No => Prunable::Yes(abs),
        Tracked::Yes => Prunable::No("tracked by git".to_owned()),
        Tracked::Unknown => Prunable::No("git could not say whether it is tracked".to_owned()),
    }
}

/// The configured prune paths of each repo of `ws` that has a worktree; a bad config fails here, before anything changes.
fn prune_paths(ctx: &Ctx<'_>, ws: &str, repos: &[String]) -> Result<PrunePaths, Failure> {
    let mut found = Vec::new();

    for repo in repos {
        let dir = ctx.env.root.join(ws).join(repo);

        if dir.exists() {
            let config =
                repo_config(&ctx.env.root, &dir, repo).map_err(|error| unusable(&error))?;
            let list = config
                .pointer("/icebox/prune")
                .and_then(Value::as_array)
                .map_or_default(|items| {
                    items
                        .iter()
                        .filter_map(Value::as_str)
                        .map(str::to_owned)
                        .collect()
                });

            found.push((repo.clone(), list));
        }
    }

    Ok(found)
}

/// Delete the file or folder at `abs`.
fn remove_path(abs: &Path) -> Result<(), Failure> {
    let is_folder = std::fs::symlink_metadata(abs)
        .map_err(|error| Failure::say(error.to_string()))?
        .is_dir();
    let gone = if is_folder {
        std::fs::remove_dir_all(abs)
    } else {
        std::fs::remove_file(abs)
    };

    gone.map_err(|error| Failure::say(format!("{error}, rm '{}'", abs.display())))
}

/// Delete the given prune paths; returns what was removed as `repo/path`. What is kept is logged with why.
fn prune(ctx: &mut Ctx<'_>, ws: &str, paths: &PrunePaths) -> Result<Vec<String>, Failure> {
    let mut removed = Vec::new();

    for (repo, list) in paths {
        let wt = ctx.env.root.join(ws).join(repo);

        for path in list {
            match prunable(&wt, path) {
                Prunable::No(why) if why == NOT_THERE => {}
                Prunable::No(why) => log(ctx, &format!("kept {repo}/{path}: {why}")),
                Prunable::Yes(abs) => {
                    remove_path(&abs)?;
                    removed.push(format!("{repo}/{path}"));
                }
            }
        }
    }

    Ok(removed)
}

/// Ignored top-level entries of `wt` outside `pruned`: removing the worktree would lose them, and git does not count them as unsaved.
fn ignored_left(wt: &Path, pruned: &[String]) -> Vec<String> {
    let Some(listed) = CliGit::default().ignored_untracked(wt) else {
        return vec![UNLISTED.to_owned()];
    };
    let roots: Vec<&str> = pruned
        .iter()
        .map(|path| normalize_prune_path(path))
        .collect();

    listed
        .into_iter()
        .filter(|entry| {
            let bare = entry.strip_suffix('/').unwrap_or(entry);

            !roots.iter().any(|root| {
                bare == *root
                    || entry
                        .strip_prefix(root)
                        .is_some_and(|rest| rest.starts_with('/'))
            })
        })
        .collect()
}

/// Refuse a `--drop-worktree` that would delete ignored files git does not track.
fn refuse_ignored_loss(
    ctx: &Ctx<'_>,
    ws: &str,
    repos: &[String],
    paths: &PrunePaths,
) -> Result<(), Failure> {
    let lost: Vec<String> = repos
        .iter()
        .flat_map(|repo| {
            let wt = ctx.env.root.join(ws).join(repo);
            let pruned = paths
                .iter()
                .find(|(name, _list)| name == repo)
                .map_or_default(|(_name, list)| list.as_slice());

            if wt.exists() {
                ignored_left(&wt, pruned)
                    .into_iter()
                    .map(|entry| format!("{repo}/{entry}"))
                    .collect()
            } else {
                Vec::new()
            }
        })
        .collect();

    if lost.is_empty() {
        return Ok(());
    }
    let shown = lost
        .iter()
        .take(LOST_SHOWN)
        .map(String::as_str)
        .collect::<Vec<_>>()
        .join(", ");
    let more = lost
        .len()
        .checked_sub(LOST_SHOWN)
        .filter(|rest| *rest > 0)
        .map_or_default(|rest| format!(" and {rest} more"));

    Err(Failure::say(format!(
        "{ws}: --drop-worktree would delete ignored files git does not track: {shown}{more}. Move them out, or list them in icebox.prune and pass --prune"
    )))
}

/// Remove each worktree of `ws`, recording its branch as dropped as it goes so a failure leaves state true.
fn drop_worktrees(ctx: &mut Ctx<'_>, ws: &str, repos: &[String]) -> Result<(), Failure> {
    let git = Git::default();

    for repo in repos {
        let wt = ctx.env.root.join(ws).join(repo);
        let branch = git.current_branch(&wt);

        if wt.exists() {
            get_repo(ctx, repo)
                .map_err(|fault| fault.to_string())
                .and_then(|spec| {
                    ob_git::remove_worktree(&ctx.env.root, &spec, &wt, false, GIT_LIMIT)
                        .map_err(|fault| fault.to_string())
                })
                .map_err(|why| Failure::say(format!("cannot drop {ws}/{repo}: {why}")))?;
        }
        let mut record = Map::new();

        record.insert("repo".to_owned(), json!(repo));

        if let Some(name) = branch {
            record.insert("branch".to_owned(), json!(name));
        }

        with_state(ctx, |_ctx, state| {
            let current = workspace(state, ws)?;
            let Some(Value::Object(iceboxed)) = current.get_mut("iceboxed") else {
                return Err(Failure::say(format!(
                    "{ws} is no longer paused or iceboxed"
                )));
            };
            let dropped = iceboxed
                .entry("dropped")
                .or_insert_with(|| Value::Array(Vec::new()));

            if let Value::Array(all) = dropped {
                all.push(Value::Object(record));
            }

            Ok(())
        })?;
    }

    Ok(())
}

/// The reclaim step; the failure comes back as text so the tab still closes.
fn reclaim(
    ctx: &mut Ctx<'_>,
    ws: &str,
    repos: &[String],
    what: Reclaim,
    paths: &PrunePaths,
) -> Result<(), Failure> {
    if what.prune {
        let removed = prune(ctx, ws, paths)?;

        log(
            ctx,
            &if removed.is_empty() {
                "nothing to prune".to_owned()
            } else {
                format!("pruned {}", removed.join(", "))
            },
        );
    }

    if what.drop_worktree {
        drop_worktrees(ctx, ws, repos)?;
    }

    Ok(())
}

/// Leave the tab of `ws`: from inside it, first go to the tab that needs the user, else the neighbour; then close it.
fn leave_tab(ctx: &Ctx<'_>, ws: &str) -> Result<(), Failure> {
    if ctx.mux.current_tab().as_deref() == Some(ws)
        && let Some(target) = landing_tab(&attention_tabs(ctx)?, ws, None)
    {
        let pane = sidebar_pane(ctx, &target);

        drop(ctx.mux.go_to_tab(&target, pane.as_deref()));
    }
    let _closed = ctx.mux.close_tab(ws);

    Ok(())
}

/// Close the tab of `ws`, which hangs its agent's session up; with no tmux, end the session itself.
fn stop_showing(ctx: &mut Ctx<'_>, ws: &str) -> Result<(), Failure> {
    if ctx.mux.in_session() {
        return leave_tab(ctx, ws);
    }
    if headless(ctx).is_some_and(|api| !session_agent::end(api, ws)) {
        log(ctx, &format!("{ws}: the server did not stop its agent"));
    }

    Ok(())
}

/// How a workspace is frozen: why, what it waits on, the handoff's Next line and what is reclaimed.
pub(crate) struct Freezing<'how> {
    pub(crate) reason: &'how str,
    pub(crate) blocked: Option<Value>,
    pub(crate) next: &'how str,
    pub(crate) reclaim: Reclaim,
    /// Unpushed commits are kept; only uncommitted changes refuse.
    pub(crate) keeps_commits: bool,
}

impl Freezing<'_> {
    /// A freeze waiting on checks or the inbox keeps checks running and reclaims nothing, so unsaved work is
    /// not refused.
    fn for_checks(&self) -> bool {
        matches!(self.reason, "check-wait" | "inbox-wait")
            && !self.reclaim.prune
            && !self.reclaim.drop_worktree
    }
}

/// Pause `ws`: refuse unsaved work, stop its apps and queued checks, write the handoff, mark it iceboxed,
/// reclaim what was asked, close its tab.
///
/// Returns the handoff path. Every refusal is decided before anything changes.
pub(crate) fn freeze(
    ctx: &mut Ctx<'_>,
    ws: &str,
    record: &Record,
    how: &Freezing<'_>,
) -> Result<String, Failure> {
    let repos = repo_names(record)?;

    let for_checks = how.for_checks();

    // a paused workspace is woken through its tmux tab, so with none it keeps running
    if (for_checks || how.blocked.is_some()) && headless(ctx).is_some() {
        return Err(Failure::say(format!(
            "{ws} stays running: with no tmux nothing would wake it"
        )));
    }
    refuse(ctx, ws, record, &repos, how)?;
    let paths = if how.reclaim.prune {
        prune_paths(ctx, ws, &repos)?
    } else {
        Vec::new()
    };

    if how.reclaim.drop_worktree {
        refuse_ignored_loss(ctx, ws, &repos, &paths)?;
    }
    let apps = discover(ctx, ws, &repos)?;
    let rows = rows(ctx, ws, record, &repos);
    let host = System;

    for app in &apps {
        if matches!(
            status_of(&ctx.env.root, &host, ws, app),
            Status::Running | Status::Starting
        ) {
            stop_app(&host, &ctx.env.root, ws, app)
                .map_err(|failed| Failure::say(failed.to_string()))?;
        }
    }
    close_browsers(&host, &ctx.env.root, ws);
    if !for_checks {
        stop_checks_for(
            ws,
            &ctx.env.meta().join("check-queue"),
            kill_grace_ms(ctx),
            i64::MAX,
        )
        .map_err(|failed| Failure::say(failed.to_string()))?;
    }
    let handoff = write_handoff(
        &ctx.env.root,
        &Handoff {
            ws,
            reason: Reason::Icebox,
            next: how.next,
            rows: &rows,
        },
        ctx.now_ms,
    )
    .map_err(|failed| Failure::say(failed.to_string()))?;
    let path = handoff.display().to_string();
    let mut mark = json!({
        "since": ob_time::iso_text(ctx.now_ms),
        "handoff": path,
        "reason": how.reason,
    });

    if let (Some(blocked), Some(fields)) = (&how.blocked, mark.as_object_mut()) {
        fields.insert("blocked".to_owned(), blocked.clone());
    }

    with_state(ctx, |ctx, state| {
        let current = workspace(state, ws)?;

        if current.contains_key("iceboxed") {
            let held = held_phrase(&ctx.env.meta(), current);

            return Err(Failure::say(format!("{ws} is already {held}")));
        }
        current.insert("iceboxed".to_owned(), mark);

        Ok(())
    })?;
    let reclaimed = reclaim(ctx, ws, &repos, how.reclaim, &paths);

    stop_showing(ctx, ws)?;

    reclaimed
        .map_err(|why| Failure::say(format!("{ws} is iceboxed but not fully reclaimed: {why}")))?;

    Ok(path)
}

/// `overbridge icebox`.
pub(crate) fn run(ctx: &mut Ctx<'_>, words: &[&str]) -> Result<(), Failure> {
    let parsed = parse(words, &[], &["prune", "drop-worktree", "wait-inbox"])?;
    let [asked] = parsed.positionals.as_slice() else {
        return Err(Failure::say(USAGE));
    };
    if parsed.flag("wait-inbox") && next_major(ctx) {
        return Err(Failure::say(
            "`icebox --wait-inbox` is now `overbridge pause <name>`",
        ));
    }
    let inbox = parsed.flag("wait-inbox").then_some("iceboxed");

    hold(ctx, asked, &parsed, inbox)
}

/// `overbridge pause`: an inbox event resumes it.
pub(crate) fn pause(ctx: &mut Ctx<'_>, words: &[&str]) -> Result<(), Failure> {
    let parsed = parse(words, &[], &["prune", "drop-worktree"])?;
    let [asked] = parsed.positionals.as_slice() else {
        return Err(Failure::say(
            "usage: overbridge pause <name> [--prune] [--drop-worktree]",
        ));
    };

    hold(ctx, asked, &parsed, Some("paused"))
}

/// Freeze `asked`; with `inbox_wait_verb`, an inbox event resumes it.
fn hold(
    ctx: &mut Ctx<'_>,
    asked: &str,
    parsed: &Parsed,
    inbox_wait_verb: Option<&str>,
) -> Result<(), Failure> {
    let ws = require_ws(ctx, Some(asked))?;
    let record = read_workspace(ctx, &ws)?;
    let reclaim = Reclaim {
        prune: parsed.flag("prune"),
        drop_worktree: parsed.flag("drop-worktree"),
    };
    let recreated = if reclaim.drop_worktree {
        " and recreated the worktrees"
    } else {
        ""
    };
    let next = format!(
        "`overbridge thaw {ws}` was run{recreated}. Check each PR and branch, then continue"
    );
    let path = freeze(
        ctx,
        &ws,
        &record,
        &Freezing {
            reason: if inbox_wait_verb.is_some() {
                "inbox-wait"
            } else {
                "frozen"
            },
            blocked: None,
            next: &next,
            reclaim,
            keeps_commits: false,
        },
    )?;

    let done = inbox_wait_verb.unwrap_or("iceboxed");

    drop(writeln!(ctx.out, "{done} {ws}. The handoff is at {path}"));

    Ok(())
}
