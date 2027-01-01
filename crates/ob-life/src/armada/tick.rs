//! One scheduling pass: read what became of each item, plan with `ob_armada`, then start, thaw, link and
//! retarget. Each step is recorded as soon as it is done, so a pass cut short repeats nothing.

use crate::journal;
use crate::watch_deliver::can_open;
use ob_automation::Note;
use ob_fs::inbox::holds;
use ob_ids::GithubRepo;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::mpsc::{self, RecvTimeoutError};
use std::time::Duration;

use ob_armada::{
    Action, Armada, Base, Fact, Item, Limits, Linked, Mode, Shelf, Stacking, Status, keep_started,
    observe, plan, standing, start_failed, stuck,
};
use ob_cli::git::Cli;
use ob_decor_run::worklist_facts;
use ob_fs::armada_priority::DEFAULT;
use ob_fs::closeness;
use ob_fs::inbox::Once;
use ob_fs::{LockError, LockPolicy, StateLock, SystemPace};
use ob_ghcli::{GhCall, GhProcess, GhRunner as _};
use ob_inbox::push_once;
use ob_proto::gui::WorkRow;
use ob_stack::{StackSection, Style};
use ob_stacks::worktree_path;
use serde_json::Value;

use super::read::{Asked, Wanted, asked, facts};
use super::shelve;
use super::{landing, mode_word, section, store};
use crate::add::get_repo;
use crate::block::watch_enabled;
use crate::cleanup::root_limits;
use crate::config::LifeSection;
use crate::failure::Failure;
use crate::layout::own_command;
use crate::light_read;
use crate::order::pid_alive;
use crate::relaunch::agent_running;
use crate::rm_unsaved::work_list;
use crate::start::{read_pressure, repo_config};
use crate::start_many::cap_for;
use crate::state::{read_state_value, record_in, with_state, workspace, workspaces_in};
use crate::{Ctx, SessionApi};

/// The inbox the orchestrator reads.
pub(super) const ORCHESTRATOR: &str = "@root";

/// A pass killed while it held the lock is taken over after this.
const LOCK_STALE: Duration = Duration::from_mins(10);
/// How long a removal waits for the pass holding the lock.
const HOLD_WAIT: Duration = Duration::from_mins(1);
/// How often a removal renews the lock it holds.
pub(super) const HOLD_BEAT: Duration = Duration::from_mins(1);
/// Room for closeness to shipping under a ticket's class, above `closeness::NOT_STARTED`.
const BEHIND_SPAN: usize = 8;

/// How `repo` stacks and how deep, from its committed config.
type Stackings = BTreeMap<String, (Stacking, u32)>;

fn stacking_of(ctx: &Ctx<'_>, repo: &str) -> Result<(Stacking, u32), Failure> {
    let config = repo_config(ctx, repo)?;
    let stack =
        StackSection::from_config(&config).map_err(|fault| Failure::say(fault.to_string()))?;
    let style = match stack.style {
        Style::GhStack => Stacking::GhStack,
        Style::Branch => Stacking::Branch,
        Style::None => Stacking::Off,
    };

    Ok((style, stack.max_depth))
}

/// The stacking of each repo of `armada`; merge mode needs none.
pub(crate) fn stackings(ctx: &Ctx<'_>, armada: &Armada) -> Result<Stackings, Failure> {
    let mut found = Stackings::new();

    if armada.mode == Mode::Merge {
        return Ok(found);
    }
    for item in &armada.items {
        if !found.contains_key(&item.repo) {
            found.insert(item.repo.clone(), stacking_of(ctx, &item.repo)?);
        }
    }

    Ok(found)
}

/// What the user should know about how `armada` will run.
pub(crate) fn warnings(ctx: &Ctx<'_>, armada: &Armada) -> Result<Vec<String>, Failure> {
    let mut lines = Vec::new();

    if !watch_enabled(ctx)? {
        lines.push(format!(
            "the watch is off (watch.enabled), so nothing runs it: use `overbridge armada tick {}`",
            armada.name
        ));
    }
    for (repo, (stacking, _depth)) in stackings(ctx, armada)? {
        if stacking == Stacking::Off {
            lines.push(format!(
                "{repo} has stack.style none, so its items wait for merges"
            ));
        }
    }

    Ok(lines)
}

/// Run `gh` with `args` under its time limit; its stdout, else why not.
fn gh(ctx: &Ctx<'_>, dir: &Path, args: &[&str]) -> Result<String, String> {
    let path = (ctx.var)("PATH");
    let call = GhCall::new(args, root_limits(&ctx.env.root).gh)
        .in_dir(dir)
        .with_path(path.as_deref());

    GhProcess::default()
        .run(&call)
        .map(|out| out.stdout)
        .map_err(|fault| fault.to_string())
}

pub(super) fn slug_of(ctx: &Ctx<'_>, repo: &str) -> Result<String, Failure> {
    let spec = get_repo(ctx, repo)?;

    spec.url
        .parse::<GithubRepo>()
        .ok()
        .map(|repo| repo.to_string())
        .ok_or_else(|| Failure::say(format!("{repo} is not a GitHub repo")))
}

/// What GitHub says of the items of `repo` that are not landed.
fn read_repo(ctx: &Ctx<'_>, armada: &Armada, repo: &str) -> Result<landing::Checked, Failure> {
    let wanted: Vec<Wanted> = armada
        .items
        .iter()
        .filter(|item| item.repo == repo && !item.status.landed())
        .map(|item| Wanted {
            key: item.key(),
            id: item.id.clone(),
            branch: item.branch.clone(),
            pr: item.pr,
        })
        .collect();
    let Asked { numbers, branches } = asked(&wanted);

    if numbers.is_empty() && branches.is_empty() {
        return Ok((Vec::new(), Vec::new()));
    }
    let slug = slug_of(ctx, repo)?;
    let repository = light_read::read(ctx, &slug, (&numbers, &branches), false)
        .map_err(|why| Failure::say(format!("could not read {slug}: {why}")))?;

    let found = facts(&wanted, &repository);

    landing::check(ctx, (repo, &slug), &repository, found)
}

/// The PR and issue facts, then the workspaces that are gone.
fn gather(ctx: &Ctx<'_>, armada: &Armada) -> Result<landing::Checked, Failure> {
    let mut repos: Vec<&str> = armada.items.iter().map(|item| item.repo.as_str()).collect();

    repos.sort_unstable();
    repos.dedup();
    let mut found = Vec::new();
    let mut unread = Vec::new();

    for repo in repos {
        let (facts, notes) = read_repo(ctx, armada, repo)?;

        found.extend(facts);
        unread.extend(notes);
    }
    let state = read_state_value(ctx)?;
    let record = |ws: &str| {
        state
            .as_ref()
            .and_then(|state| workspaces_in(state)?.fields().get(ws))
    };

    for item in &armada.items {
        let Some(ws) = item.workspace.as_deref() else {
            continue;
        };

        match record(ws) {
            None => found.push((item.key(), Fact::WorkspaceGone)),
            Some(record) => {
                let iceboxed = record.get("iceboxed").is_some_and(|mark| !mark.is_null());
                let fact = if item.held {
                    Some(Fact::Iceboxed(iceboxed))
                } else if iceboxed {
                    // the pause's own freeze ends with the resume, so it holds no focus back
                    Some(Fact::Waiting(!shelve::shelved(record)))
                } else {
                    asks(ctx, ws).map(Fact::Waiting)
                };

                found.extend(fact.map(|fact| (item.key(), fact)));
                found.push((item.key(), Fact::Shelved(shelve::shelved(record))));
                if !iceboxed && item.shelf == Some(Shelf::Frozen) && agent_running(ctx, ws) {
                    found.push((item.key(), Fact::Awake));
                }
            }
        }
    }

    Ok((found, unread))
}

/// Whether `ws`'s agent waits on the user. `None` once its state is stale, so an old question stands.
fn asks(ctx: &Ctx<'_>, ws: &str) -> Option<bool> {
    let now = serde_json::Number::from(ctx.now_ms)
        .as_f64()
        .unwrap_or_default();
    let alive = |pid: u32| pid_alive(u64::from(pid));

    ob_ws::agent_state(&ctx.env.meta(), ws, now, &alive).map(|state| state == "waiting")
}

/// How many workspaces may run now: the configured limit, less while the machine is loaded.
fn room(ctx: &Ctx<'_>) -> Result<usize, Failure> {
    let max = usize::try_from(section(ctx)?.max_parallel).unwrap_or(usize::MAX);

    Ok(cap_for(max, &read_pressure(ctx.obd)))
}

/// How many more workspaces the machine takes before it passes the ideal of `armada`'s repos.
fn slots(ctx: &Ctx<'_>, armada: &Armada) -> usize {
    crate::capacity::load(ctx, &repos_of(armada)).map_or(usize::MAX, |(busy, limit)| {
        usize::try_from(limit.ideal.saturating_sub(busy)).unwrap_or(usize::MAX)
    })
}

/// The repos `armada`'s items are in.
pub(super) fn repos_of(armada: &Armada) -> Vec<&str> {
    armada
        .items
        .iter()
        .filter(|item| item.status == Status::Pending)
        .map(|item| item.repo.as_str())
        .collect()
}

/// Tell `ws` something once; a next-stack message also thaws a blocked workspace.
fn tell(ctx: &Ctx<'_>, ws: &str, (id, body): (&str, &str)) -> Result<(), Failure> {
    let once = Once {
        id,
        category: "next-stack",
        priority: 5,
        summary: "your armada moved",
        body,
        sender: ob_inbox::Sender::Orchestrator.key(),
    };

    let told = holds(&ctx.env.meta(), ws, id);

    if push_once(&ctx.env.meta(), ws, &once, &SystemPace) {
        if !told {
            let note = Note::done(("armada", "message"), "told it the armada moved");
            journal(ctx).note(&note.ws(ws).target(id));
        }
        Ok(())
    } else {
        Err(Failure::say(format!("could not write {ws}'s inbox")))
    }
}

/// Record the branch `ws`'s `repo` claim is based on, or that it is the default.
fn set_claim_base(
    ctx: &mut Ctx<'_>,
    armada: &str,
    (ws, repo): (&str, &str),
    base: Option<&str>,
) -> Result<(), Failure> {
    // a damaged value counts as a change: the write below replaces it
    let was = ob_cli::env::claim_base(&ctx.env.root, ws, repo).ok();
    with_state(ctx, |_ctx, state| {
        // a removed workspace has no claim to change
        let Ok(found) = workspace(state, ws) else {
            return Ok(());
        };
        let claim = found
            .get_mut("repos")
            .and_then(|repos| repos.get_mut(repo))
            .and_then(Value::as_object_mut);

        if let Some(claim) = claim {
            match base {
                Some(base) => claim.insert("base".to_owned(), Value::from(base)),
                None => claim.shift_remove("base"),
            };
        }

        Ok(())
    })?;
    if was.as_ref().map(Option::as_deref) != Some(base) {
        let why = base.map_or_else(
            || "claim base cleared".to_owned(),
            |base| format!("claim based on {base}"),
        );
        let note = Note::done(("armada", "claim-base"), &why).ws(ws);
        journal(ctx).note(&note.repo(repo).target(armada));
    }

    Ok(())
}

/// The prompt a workspace of `armada` starts with.
fn prompt(armada: &Armada, item: &Item, base: Option<&Base>) -> String {
    // loop items are unrelated: each runs as a start of its own would
    if armada.at_once.is_some() {
        return format!("/loop-item {}", item.id);
    }
    let others: Vec<String> = armada
        .items
        .iter()
        .filter(|other| other.key() != item.key())
        .map(|other| format!("{} {}", other.key(), other.title))
        .collect();
    let mut text = format!(
        "/loop-item {}\n\nThis workspace is one item of armada {} ({} mode). The other items: {}.",
        item.id,
        armada.name,
        mode_word(armada.mode),
        others.join("; ")
    );

    if let Some(base) = base {
        let (branch, parent) = (&base.branch, &base.parent);

        for part in [
            "\nYour branch is cut from `",
            branch,
            "`, the unmerged branch of ",
            parent,
            ". Open your PR against it (`overbridge gh pr create --base ",
            branch,
            "`).",
        ] {
            text.push_str(part);
        }
    }
    text.push_str(
        "\nIf the work cannot go on until another item of the armada lands, commit and push what you have, run `overbridge armada blocked --on <item> --why <text>` and stop. You are thawed when it can go on.",
    );

    text
}

/// Run `overbridge start` for `item` as a child of its own; the workspace's name.
fn start_child(
    ctx: &Ctx<'_>,
    armada: &Armada,
    item: &Item,
    base: Option<&Base>,
) -> Result<String, String> {
    let words = own_command(ctx);
    let Some((program, fixed)) = words.split_first() else {
        return Err("no program to start with".to_owned());
    };
    let limits = LifeSection::from_root(&ctx.env.root)
        .map_err(|fault| fault.to_string())?
        .start_many;
    let mut command = Command::new(program);

    command
        .args(fixed)
        .args(["start", &item.repo, &item.id, "--prompt"])
        .arg(prompt(armada, item, base));
    if let Some(base) = base {
        command.args(["--base", &base.branch]);
    }
    // a child bound to the caller's workspace would move that workspace onto the item
    command
        .current_dir(&ctx.env.root)
        .env_remove("OVERBRIDGE_NAME");
    if let Some(path) = (ctx.var)("PATH") {
        command.env("PATH", path);
    }
    let limit = Duration::from_millis(u64::from(ob_units::Millis::from(limits.child_timeout)));
    let done = ob_spawn::capture(&mut command, limit).map_err(|fault| fault.to_string())?;

    if !done.success {
        return Err(done.stderr.trim().to_owned());
    }

    done.stdout
        .lines()
        .rev()
        .map(str::trim)
        .find(|line| !line.is_empty())
        .map(str::to_owned)
        .ok_or_else(|| "start named no workspace".to_owned())
}

/// Change one item of the stored armada.
fn record(
    ctx: &Ctx<'_>,
    name: &str,
    key: &str,
    change: impl FnOnce(&mut Item),
) -> Result<(), Failure> {
    store::change(ctx, name, |armada| {
        if let Some(item) = armada.item_mut(key) {
            change(item);
        }

        Ok(())
    })
}

fn start_item(
    ctx: &Ctx<'_>,
    armada: &Armada,
    (item, base): (&Item, Option<Base>),
) -> Result<String, Failure> {
    let key = item.key();
    let started = if can_open(ctx) {
        start_child(ctx, armada, item, base.as_ref())
    } else {
        Err("no server to start its agent on. Start it with `overbridge serve`".to_owned())
    };
    let ws = match started {
        Ok(ws) => ws,
        Err(why) => {
            let said = format!("{key}: start failed: {why}");
            journal(ctx).note(&Note::failed(("armada", "start"), &said).target(&armada.name));

            let now_ms = ctx.now_ms;

            record(ctx, &armada.name, &key, |item| {
                start_failed(item, &why, now_ms);
            })?;

            return Ok(said);
        }
    };
    let branch = read_state_value(ctx)?.and_then(|state| {
        record_in(&state, &ws)?
            .get("repos")?
            .get(&item.repo)?
            .get("branch")?
            .as_str()
            .map(str::to_owned)
    });
    let said = format!("{key}: started in {ws}");
    let note = Note::done(("armada", "start"), &said).ws(&ws);
    journal(ctx).note(&note.target(&armada.name));

    store::change(ctx, &armada.name, |held| {
        keep_started(held, item);
        Ok(())
    })?;
    let now_ms = ctx.now_ms;
    record(ctx, &armada.name, &key, |item| {
        item.started_at = Some(now_ms);
        item.status = Status::Running;
        item.workspace = Some(ws);
        item.branch = branch;
        item.base = base;
        item.why = None;
        item.tries = 0;
        item.retry_at = None;
    })?;

    Ok(said)
}

fn thaw_item(
    ctx: &mut Ctx<'_>,
    armada: &Armada,
    (item, base): (&Item, Option<Base>),
) -> Result<String, Failure> {
    let key = item.key();
    let ws = item.workspace.clone().unwrap_or_default();
    let rebase = base.as_ref().map_or_else(
        || "Bring the default branch into yours".to_owned(),
        |base| {
            format!(
                "Rebase onto `origin/{}`, the branch of {}",
                base.branch, base.parent
            )
        },
    );
    let since = item.tip.clone().unwrap_or_default();
    let on = base.as_ref().map_or("default", |base| base.branch.as_str());
    let id = format!(
        "armada:{}:{key}:thaw:{}:{on}:{since}",
        armada.name, item.blocks
    );
    let body = format!(
        "Armada {}: {key} is unblocked. {rebase} (fetch first), then continue.",
        armada.name
    );

    tell(ctx, &ws, (&id, &body))?;
    set_claim_base(
        ctx,
        &armada.name,
        (&ws, &item.repo),
        base.as_ref().map(|base| base.branch.as_str()),
    )?;
    let why = format!("{key}: unblocked");
    let note = Note::done(("armada", "thaw"), &why).ws(&ws);
    journal(ctx).note(&note.target(&armada.name));
    record(ctx, &armada.name, &key, |item| {
        item.status = Status::Running;
        item.held = false;
        item.frozen = false;
        item.waiting = false;
        item.base = base;
    })?;

    Ok(format!("{key}: unblocked, told {ws}"))
}

/// Give each based item's claim its base again: the watch brings a removed workspace back without one.
fn rebase_claims(ctx: &mut Ctx<'_>, armada: &Armada) -> Result<(), Failure> {
    for item in &armada.items {
        let (Some(ws), Some(base)) = (item.workspace.as_deref(), item.base.as_ref()) else {
            continue;
        };

        let held = ob_cli::env::claim_base(&ctx.env.root, ws, &item.repo);

        if !matches!(&held, Ok(Some(held)) if *held == base.branch) {
            set_claim_base(ctx, &armada.name, (ws, &item.repo), Some(&base.branch))?;
        }
    }

    Ok(())
}

pub(super) fn lock_path(ctx: &Ctx<'_>) -> PathBuf {
    store::dir(ctx).join("tick.lock")
}

/// Keep passes out while the returned lock lives, waiting for the one running.
pub(super) fn hold(ctx: &Ctx<'_>) -> Result<StateLock, Failure> {
    let policy = LockPolicy::new(HOLD_WAIT, LOCK_STALE, Duration::from_millis(50));

    StateLock::acquire(&lock_path(ctx), policy, &SystemPace)
        .map_err(|fault| Failure::say(fault.to_string()))
}

/// Rewrites `lock` each `every` while `work` runs, so work longer than the stale time keeps it.
pub(super) fn renewing<T>(lock: &Path, every: Duration, work: impl FnOnce() -> T) -> T {
    std::thread::scope(|scope| {
        let (done, stop) = mpsc::channel::<()>();
        scope.spawn(move || {
            while stop.recv_timeout(every) == Err(RecvTimeoutError::Timeout) {
                drop(std::fs::write(lock, b""));
            }
        });
        let out = work();
        drop(done);

        out
    })
}

/// Items taken out of `name`: their workspaces stop targeting a blocker's branch and are no longer blocked by it.
pub(crate) fn release(ctx: &mut Ctx<'_>, name: &str, items: &[Item]) -> Result<(), Failure> {
    for item in items {
        let Some(ws) = item.workspace.as_deref() else {
            continue;
        };

        // nothing else thaws what the pause froze
        if matches!(item.shelf, Some(Shelf::Asked(_) | Shelf::Frozen)) {
            shelve::carry_on(ctx, &store::read(ctx, name)?, item)?;
        }
        if item.status.landed() || (!item.held && item.base.is_none()) {
            continue;
        }
        let key = item.key();
        let rebase = item.base.as_ref().map_or_else(String::new, |base| {
            format!(
                " Your branch sits on `origin/{}`: once that lands, rebase onto the default branch and retarget your PR.",
                base.branch
            )
        });
        let id = format!("armada:{name}:{key}:released:{}", item.blocks);
        let body = format!("Armada {name} no longer tracks {key}, so continue.{rebase}");

        tell(ctx, ws, (&id, &body))?;
        set_claim_base(ctx, name, (ws, &item.repo), None)?;
    }

    Ok(())
}

/// `gh stack link` the PRs of a chain; a failure leaves plain PRs on their bases and is not retried.
fn link(ctx: &Ctx<'_>, armada: &Armada, (item, prs): (&Item, &[u64])) -> Result<String, Failure> {
    let key = item.key();
    let tree = item.workspace.as_deref().map_or_else(
        || ctx.env.root.clone(),
        |ws| worktree_path(&ctx.env.root, ws, &item.repo),
    );
    let tree = if tree.is_dir() {
        tree
    } else {
        ob_git::bare_path(&ctx.env.root, &item.repo)
    };
    let numbers: Vec<String> = prs.iter().map(u64::to_string).collect();
    let mut args = vec!["stack", "link"];

    args.extend(numbers.iter().map(String::as_str));
    let done = gh(ctx, &tree, &args);
    let said = match &done {
        Ok(_) => format!("{key}: linked PRs {} as a stack", numbers.join(" ")),
        Err(why) => format!(
            "{key}: gh stack link failed, so its PR stays plain: {}",
            why.trim()
        ),
    };

    let outcome = if done.is_ok() {
        Note::done
    } else {
        Note::failed
    };
    journal(ctx).note(&outcome(("armada", "link"), &said).target(&armada.name));
    record(ctx, &armada.name, &key, |item| match done {
        Ok(_) => item.linked = Linked::Yes,
        Err(_) => item.linked = Linked::Failed,
    })?;

    Ok(said)
}

/// The parent landed: the child's PR moves to the default branch and its agent drops the parent's commits.
fn retarget(
    ctx: &mut Ctx<'_>,
    armada: &Armada,
    (item, from): (&Item, &Base),
) -> Result<String, Failure> {
    let key = item.key();
    let spec = get_repo(ctx, &item.repo)?;
    let default = ob_git::default_branch(&ctx.env.root, &spec, Duration::from_mins(1))
        .map_err(|fault| Failure::say(fault.to_string()))?;

    if let Some(number) = item.pr {
        let slug = slug_of(ctx, &item.repo)?;

        gh(
            ctx,
            &ctx.env.root,
            &[
                "pr",
                "edit",
                &number.to_string(),
                "--base",
                &default,
                "-R",
                &slug,
            ],
        )
        .map_err(|why| Failure::say(format!("{key}: could not retarget PR #{number}: {why}")))?;
    }
    if let Some(ws) = &item.workspace {
        let tip = from.tip.as_deref().unwrap_or(&from.branch);
        let id = format!("armada:{}:{key}:landed:{}", armada.name, from.branch);
        let body = format!(
            "Armada {}: {} merged, and your PR now targets {default}. Run `git fetch origin`, then `git rebase --onto origin/{default} {tip}`, and push with --force-with-lease.",
            armada.name, from.parent
        );

        tell(ctx, ws, (&id, &body))?;
        set_claim_base(ctx, &armada.name, (ws, &item.repo), None)?;
    }
    record(ctx, &armada.name, &key, |item| item.base = None)?;
    let said = format!("{key}: {} landed, moved to {default}", from.parent);
    journal(ctx).note(&Note::done(("armada", "retarget"), &said).target(&armada.name));

    Ok(said)
}

/// The parent has new commits: tell the child once a tip.
fn moved(ctx: &Ctx<'_>, armada: &Armada, (item, to): (&Item, Base)) -> Result<String, Failure> {
    let key = item.key();
    let said = format!("{key}: {} has new commits", to.parent);

    if let Some(ws) = &item.workspace {
        let tip = to.tip.clone().unwrap_or_default();
        let id = format!("armada:{}:{key}:moved:{tip}", armada.name);
        let body = format!(
            "Armada {}: {}, which your branch sits on, has new commits. Run `git fetch origin` and rebase onto `origin/{}`.",
            armada.name, to.parent, to.branch
        );

        tell(ctx, ws, (&id, &body))?;
    }
    record(ctx, &armada.name, &key, |item| item.base = Some(to))?;

    Ok(said)
}

fn key_of(action: &Action) -> &str {
    match action {
        Action::Start { key, .. }
        | Action::Thaw { key, .. }
        | Action::Freeze { key }
        | Action::Resume { key }
        | Action::Link { key, .. }
        | Action::Retarget { key, .. }
        | Action::Moved { key, .. } => key,
    }
}

/// Run `action`; what was done, none when it only waits.
fn act(ctx: &mut Ctx<'_>, armada: &Armada, action: Action) -> Result<Option<String>, Failure> {
    let item = |key: &str| {
        armada
            .item(key)
            .ok_or_else(|| Failure::say(format!("no item {key}")))
    };

    let launches = matches!(
        action,
        Action::Start { .. } | Action::Thaw { .. } | Action::Resume { .. }
    );
    if launches && ob_fs::login::expired(&ctx.env.meta()) {
        return Ok(None);
    }

    match action {
        Action::Start { key, base } => start_item(ctx, armada, (item(&key)?, base)),
        Action::Thaw { key, base } => thaw_item(ctx, armada, (item(&key)?, base)),
        Action::Freeze { key } => return shelve::freeze_item(ctx, armada, item(&key)?),
        Action::Resume { key } => shelve::resume_item(ctx, armada, item(&key)?),
        Action::Link { key, prs } => link(ctx, armada, (item(&key)?, &prs)),
        Action::Retarget { key, from } => retarget(ctx, armada, (item(&key)?, &from)),
        Action::Moved { key, to } => moved(ctx, armada, (item(&key)?, to)),
    }
    .map(Some)
}

/// The class rank of each item still to start or resume, by key. An item the work list does not hold
/// is ranked by what its repo's rules see of its id.
fn ranks(ctx: &Ctx<'_>, armada: &Armada) -> BTreeMap<String, usize> {
    let waiting: Vec<&Item> = armada
        .items
        .iter()
        .filter(|item| item.status == Status::Pending || item.shelf == Some(Shelf::Frozen))
        .collect();

    // one has nothing to be ordered against
    if waiting.len() < 2 {
        return BTreeMap::new();
    }
    let listed: Vec<WorkRow> = work_list(ctx.obd.map(|api| -> &dyn SessionApi { api }))
        .and_then(|mut held| serde_json::from_value(held.get_mut("rows")?.take()).ok())
        .unwrap_or_default();
    let rows: Vec<WorkRow> = waiting
        .iter()
        .filter_map(|item| {
            listed
                .iter()
                .find(|row| row.id == item.id && repos_in(row).contains(&item.repo))
                .cloned()
                .or_else(|| unlisted(item))
        })
        .collect();
    let classes = worklist_facts(ctx.env, &Cli, &rows).classes;

    waiting
        .iter()
        .zip(classes)
        .filter_map(|(item, class)| Some((item.key(), class?.rank)))
        .collect()
}

/// The repos a row can be started in.
fn repos_in(row: &WorkRow) -> Vec<String> {
    row.repos.clone().unwrap_or_else(|| vec![row.repo.clone()])
}

/// A row for an item the work list does not hold.
fn unlisted(item: &Item) -> Option<WorkRow> {
    serde_json::from_value(serde_json::json!({
        "repo": item.repo,
        "id": item.id,
        "title": item.title,
        "url": "",
        "status": "todo",
        "labels": [],
        "blockedBy": [],
        "updatedAt": "",
    }))
    .ok()
}

/// How far `item`'s work is from shipping.
fn behind(meta: &Path, item: &Item) -> u32 {
    item.workspace
        .as_deref()
        .map_or(closeness::NOT_STARTED, |ws| {
            closeness::of_workspace(meta, ws)
        })
}

/// The names, the armada that goes first leading, so it takes the free places.
fn by_priority(mut armadas: Vec<Armada>, meta: &Path) -> Vec<String> {
    armadas.sort_by_cached_key(|armada| {
        let priority = armada.priority.unwrap_or(DEFAULT);

        (priority, standing(armada, |item| behind(meta, item)))
    });

    armadas.into_iter().map(|armada| armada.name).collect()
}

/// Tell the orchestrator `armada` closed, with what each item came to.
fn tell_closed(ctx: &Ctx<'_>, armada: &Armada) -> Result<(), Failure> {
    let name = &armada.name;
    let outcomes: Vec<String> = armada
        .items
        .iter()
        .map(|item| {
            let pr = item
                .pr
                .map_or_else(String::new, |pr| format!(" (PR #{pr})"));

            format!("{} {}{pr}", item.key(), item.status.word())
        })
        .collect();
    let keys: Vec<String> = armada.items.iter().map(Item::key).collect();
    // the same on a retry, and new for a later armada of this name
    let id = format!(
        "armada:{name}:closed:{}:{}",
        armada.created_at.unwrap_or_default(),
        keys.join(",")
    );
    let body = format!(
        "Armada {name} is closed: every item landed. {}. Read it with `overbridge armada status {name}`.",
        outcomes.join(", ")
    );
    let once = Once {
        id: &id,
        category: "message",
        priority: 5,
        summary: "an armada closed",
        body: &body,
        sender: ob_inbox::Sender::Orchestrator.key(),
    };

    if !push_once(&ctx.env.meta(), ORCHESTRATOR, &once, &SystemPace) {
        return Err(Failure::say("could not write the orchestrator's inbox"));
    }

    Ok(())
}

/// Every item landed: let its workspaces go, tell the orchestrator once and keep only the record.
fn close(ctx: &mut Ctx<'_>, armada: &Armada) -> Result<Vec<String>, Failure> {
    let name = &armada.name;

    release(ctx, name, &armada.items)?;
    if !store::close(ctx, name, |held| tell_closed(ctx, held))? {
        return Ok(Vec::new());
    }
    let why = "closed: every item landed";
    journal(ctx).note(&Note::done(("armada", "close"), why).target(name));

    Ok(vec![why.to_owned()])
}

/// One pass over `name`, starting at most `starts` workspaces; what it did.
fn pass(
    ctx: &mut Ctx<'_>,
    name: &str,
    starts: &mut usize,
    lock: &Path,
) -> Result<Vec<String>, Failure> {
    let armada = store::read(ctx, name)?;

    if armada.closable() {
        return close(ctx, &armada);
    }
    let frozen = armada
        .items
        .iter()
        .any(|item| item.shelf == Some(Shelf::Frozen));
    if armada.done() && !frozen {
        return Ok(Vec::new());
    }
    let (found, mut lines) = gather(ctx, &armada)?;
    for line in &lines {
        journal(ctx).note(&Note::idle(("armada", "read"), line).target(name));
    }
    let now_ms = ctx.now_ms;
    let observed = store::change(ctx, name, |armada| {
        let open = armada.open_keys();
        let lines = observe(armada, &found);
        armada.stamp_landed(&open, now_ms);

        Ok(lines)
    })?;
    for line in &observed {
        journal(ctx).note(&Note::done(("armada", "observe"), line).target(name));
    }

    lines.extend(observed);
    let armada = store::read(ctx, name)?;

    rebase_claims(ctx, &armada)?;
    let stacking = stackings(ctx, &armada)?;
    let repo = |repo: &str| stacking.get(repo).copied().unwrap_or((Stacking::Off, 0));
    let ranks = ranks(ctx, &armada);
    let meta = ctx.env.meta();
    let class = |item: &Item| {
        let rank = ranks
            .get(&item.key())
            .copied()
            .unwrap_or(usize::MAX / BEHIND_SPAN);
        let behind = usize::try_from(behind(&meta, item)).unwrap_or(0);

        rank.saturating_mul(BEHIND_SPAN).saturating_add(behind)
    };
    let limits = Limits {
        max_parallel: room(ctx)?,
        open: slots(ctx, &armada),
        now_ms: ctx.now_ms,
        freezes: shelve::freezes(ctx),
        repo: &repo,
        class: &class,
    };

    for action in plan(&armada, limits) {
        if matches!(action, Action::Start { .. }) {
            let Some(left) = starts.checked_sub(1) else {
                continue;
            };

            *starts = left;
        }
        // a lock is stale by age, so a long pass keeps renewing its own
        std::fs::write(lock, b"")
            .map_err(|fault| Failure::say(format!("{}: {fault}", lock.display())))?;
        let subject = format!("{name} {}", key_of(&action));
        match act(ctx, &armada, action) {
            Ok(line) => lines.extend(line),
            Err(Failure::Message(why)) => {
                journal(ctx).note(&Note::idle(("armada", "act"), &why).target(&subject));
                lines.push(why);
            }
            Err(fault) => return Err(fault),
        }
    }
    lines.extend(tell_stuck(ctx, name)?);
    if lines.is_empty() {
        journal(ctx).note(&Note::idle(("armada", "scan"), "nothing to do").target(name));
    }

    Ok(lines)
}

/// Tell the orchestrator of each stuck item others wait on; one it could not tell is tried again.
fn tell_stuck(ctx: &Ctx<'_>, name: &str) -> Result<Vec<String>, Failure> {
    let found = store::change(ctx, name, |armada| Ok(stuck(armada)))?;
    // sent after the armada's lock is let go: the inbox takes its own
    let unsent: Vec<&str> = found
        .iter()
        .filter(|one| {
            let id = format!("armada:{name}:{}:stuck:{}", one.key, ctx.now_ms);
            let once = Once {
                id: &id,
                category: "message",
                priority: 1,
                summary: "an armada item is stuck",
                body: &one.body,
                sender: ob_inbox::Sender::Orchestrator.key(),
            };

            !push_once(&ctx.env.meta(), ORCHESTRATOR, &once, &SystemPace)
        })
        .map(|one| one.key.as_str())
        .collect();

    if !unsent.is_empty() {
        store::change(ctx, name, |armada| {
            armada
                .items
                .iter_mut()
                .filter(|item| unsent.contains(&item.key().as_str()))
                .for_each(|item| item.told = None);

            Ok(())
        })?;
    }

    for one in found
        .iter()
        .filter(|one| !unsent.contains(&one.key.as_str()))
    {
        let why = format!("told the orchestrator {} is stuck", one.key);
        journal(ctx).note(&Note::done(("armada", "message"), &why).target(name));
    }

    Ok(found.into_iter().map(|one| one.body).collect())
}

/// One pass over `name`, or every armada; the lines say what was done. Nothing runs beside another pass.
pub(crate) fn once(
    ctx: &mut Ctx<'_>,
    name: Option<&str>,
    mut starts: usize,
) -> Result<Vec<String>, Failure> {
    let names = match name {
        Some(name) => vec![store::read(ctx, name)?.name],
        None => by_priority(store::all(ctx)?, &ctx.env.meta()),
    };

    if names.is_empty() {
        return Ok(Vec::new());
    }
    let policy = LockPolicy::new(Duration::ZERO, LOCK_STALE, Duration::from_millis(50));
    let lock = lock_path(ctx);
    let _held = match StateLock::acquire(&lock, policy, &SystemPace) {
        Ok(held) => held,
        Err(LockError::Held { .. }) => {
            return Ok(vec!["another armada pass is running".to_owned()]);
        }
        Err(fault) => return Err(Failure::say(fault.to_string())),
    };
    let mut lines = Vec::new();

    for name in names {
        match pass(ctx, &name, &mut starts, &lock) {
            Ok(said) => lines.extend(said.into_iter().map(|line| format!("{name}: {line}"))),
            Err(Failure::Message(why)) => {
                let failed = format!("failed: {why}");
                journal(ctx).note(&Note::idle(("armada", "scan"), &failed).target(&name));
                lines.push(format!("{name}: {why}"));
            }
            Err(fault) => return Err(fault),
        }
    }

    Ok(lines)
}

/// `armada tick`.
pub(crate) fn run(
    ctx: &mut Ctx<'_>,
    name: Option<&str>,
    max_starts: Option<&str>,
) -> Result<(), Failure> {
    let starts = max_starts.map_or(Ok(usize::MAX), |word| {
        word.parse()
            .map_err(|_bad| Failure::say("--max-starts is a number"))
    })?;

    for line in once(ctx, name, starts)? {
        drop(writeln!(ctx.out, "{line}"));
    }

    Ok(())
}

#[cfg(test)]
mod tests {
    use std::fs::File;
    use std::time::{Instant, SystemTime, UNIX_EPOCH};

    use super::*;

    #[test]
    fn work_under_renewing_keeps_its_lock_fresh() -> std::io::Result<()> {
        let lock = std::env::temp_dir().join(format!("ob-tick-beat-{}", std::process::id()));
        File::create(&lock)?.set_modified(UNIX_EPOCH)?;
        let modified = || std::fs::metadata(&lock).and_then(|meta| meta.modified());

        let renewed = renewing(&lock, Duration::from_millis(1), || {
            let start = Instant::now();
            while modified()? == UNIX_EPOCH && start.elapsed() < Duration::from_secs(1) {
                std::thread::yield_now();
            }
            modified()
        })?;
        std::fs::remove_file(&lock)?;

        assert!(renewed > SystemTime::UNIX_EPOCH);
        Ok(())
    }
}
