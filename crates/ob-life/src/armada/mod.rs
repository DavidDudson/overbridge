//! `overbridge armada`: a list of work items with dependencies, started workspace by workspace as each is
//! unblocked (the rules are `ob_armada`'s).
//!
//! A workspace's agent may run `ls`, `status` and `blocked`; every other command is the user's and the
//! orchestrator's. The watch runs one `tick` per beat.

use std::path::PathBuf;

use ob_armada::{
    Armada, ArmadaSection, Item, LOOP, Limits, Linked, MOST_AT_ONCE, Mode, Shelf, Stacking, Status,
    chain, check, focus_stuck, refill,
};
use ob_fs::armada_priority::{HIGHEST, LOWEST};
use ob_section::Section as _;
use serde::Deserialize;
use serde_json::{Map, Value, json};

use crate::Ctx;
use crate::args::{Parsed, parse};
use crate::caller::current_caller;
use crate::failure::Failure;
use crate::new::valid_name;
use crate::order::is_removing;
use crate::rm::remove_workspace;
use crate::state::{with_state, workspace};
use crate::{RemoveError, RemoveIo, SessionApi};

mod blocked;
pub(crate) mod follow;
mod landing;
mod read;
pub(crate) mod shelve;
mod store;
pub(crate) mod tick;

const USAGE: &str = "usage: overbridge armada create <name> --file <json> [--mode merge|pr] [--focus <item>] [--priority 1-99] | priority <name> <1-99> | ls [--closed] | status [name] [--json] | add <name> <id> --repo <repo> [--title text] [--after ids] | drop <name> <item> | dep <name> <item> --on <item> | focus <name> [<item>] | retry <name> <item> | pause <name> | resume <name> | rm <name> [--workspaces] [--created <ms>] | loop <repo>#<id>... [--at-once 1-3] | tick [name] | blocked --on <item> --why <text>";

/// `--file` of `create`.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Listed {
    /// The repo of every item that names none.
    #[serde(default)]
    repo: Option<String>,
    items: Vec<ListedItem>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ListedItem {
    id: Value,
    #[serde(default)]
    repo: Option<String>,
    #[serde(default)]
    title: String,
    /// Ids of the same repo, or `repo#id`.
    #[serde(default)]
    after: Vec<Value>,
}

fn word_of(value: &Value) -> String {
    value
        .as_str()
        .map_or_else(|| value.to_string(), str::to_owned)
}

/// `word` as an item key, in `repo` when it names none.
fn key_in(repo: &str, word: &str) -> String {
    if word.contains('#') {
        word.to_owned()
    } else {
        format!("{repo}#{word}")
    }
}

fn items_of(listed: Listed) -> Result<Vec<Item>, Failure> {
    let default = listed.repo;

    listed
        .items
        .into_iter()
        .map(|found| {
            let id = word_of(&found.id);
            let repo = found
                .repo
                .or_else(|| default.clone())
                .ok_or_else(|| Failure::say(format!("item {id} names no repo")))?;
            let after = found
                .after
                .iter()
                .map(|word| key_in(&repo, &word_of(word)))
                .collect();

            Ok(Item {
                repo,
                id,
                title: found.title,
                after,
                ..Item::default()
            })
        })
        .collect()
}

/// The root `armada:` section.
pub(crate) fn section(ctx: &Ctx<'_>) -> Result<ArmadaSection, Failure> {
    let layers = ob_cli::load_root_layers(&ctx.env.root.join("config.yml"), ctx.env.vocabulary)
        .map_err(|error| Failure::say(error.to_string()))?;

    ArmadaSection::load(layers.to_json()).map_err(|fault| Failure::say(fault.to_string()))
}

fn mode_of(word: &str) -> Result<Mode, Failure> {
    match word {
        "merge" => Ok(Mode::Merge),
        "pr" => Ok(Mode::Pr),
        other => Err(Failure::say(format!(
            "--mode is merge or pr, not '{other}'"
        ))),
    }
}

pub(crate) const fn mode_word(mode: Mode) -> &'static str {
    match mode {
        Mode::Merge => "merge",
        Mode::Pr => "pr",
    }
}

/// Refuse an item another armada still works on.
fn unshared(ctx: &Ctx<'_>, armada: &Armada) -> Result<(), Failure> {
    for other in store::all(ctx)? {
        if other.name == armada.name || other.done() {
            continue;
        }
        if let Some(item) = armada
            .items
            .iter()
            .find(|item| other.item(&item.key()).is_some())
        {
            return Err(Failure::say(format!(
                "{} is already in armada {}",
                item.key(),
                other.name
            )));
        }
    }

    Ok(())
}

fn create(ctx: &mut Ctx<'_>, name: &str, parsed: &Parsed) -> Result<(), Failure> {
    if !valid_name(name) {
        return Err(Failure::say(format!("invalid armada name '{name}'")));
    }
    let file = parsed.value("file").ok_or_else(|| Failure::say(USAGE))?;
    let path = ctx.env.cwd.join(PathBuf::from(file));
    let shown = path.display().to_string();
    let text = std::fs::read_to_string(&path)
        .map_err(|fault| Failure::say(format!("{shown}: {fault}")))?;
    let listed: Listed =
        serde_json::from_str(&text).map_err(|fault| Failure::say(format!("{shown}: {fault}")))?;
    let mode = parsed
        .value("mode")
        .map_or_else(|| section(ctx).map(|found| found.mode), mode_of)?;
    let priority = parsed.value("priority").map(priority_of).transpose()?;
    let listed = Armada {
        name: name.to_owned(),
        mode,
        paused: false,
        pauses: 0,
        focus: None,
        at_once: None,
        priority,
        created_at: Some(ctx.now_ms),
        closed_at: None,
        workspaces: std::collections::BTreeSet::new(),
        items: items_of(listed)?,
    };
    let focus = parsed
        .value("focus")
        .map(|word| key_of(&listed, word))
        .transpose()?;
    let armada = Armada { focus, ..listed };

    check(&armada).map_err(|fault| Failure::say(fault.to_string()))?;
    for item in &armada.items {
        crate::add::get_repo(ctx, &item.repo)?;
    }
    unshared(ctx, &armada)?;
    store::create(ctx, &armada)?;
    drop(writeln!(
        ctx.out,
        "armada {name}: {} items, {} mode",
        armada.items.len(),
        mode_word(mode)
    ));
    for line in tick::warnings(ctx, &armada)? {
        drop(writeln!(ctx.out, "{line}"));
    }

    Ok(())
}

/// The item a `<repo>#<id>` word names.
fn queued(word: &str) -> Result<Item, Failure> {
    word.split_once('#')
        .filter(|(repo, id)| !repo.is_empty() && !id.is_empty())
        .map(|(repo, id)| Item {
            repo: repo.to_owned(),
            id: id.to_owned(),
            ..Item::default()
        })
        .ok_or_else(|| Failure::say(format!("{word} is not <repo>#<id>")))
}

/// Start the loop over `words`, or give the one running a new list.
fn queue(ctx: &mut Ctx<'_>, words: &[&str], parsed: &Parsed) -> Result<(), Failure> {
    let at_once = parsed
        .value("at-once")
        .map_or(Ok(1), str::parse::<u32>)
        .ok()
        .filter(|most| (1..=MOST_AT_ONCE).contains(most))
        .ok_or_else(|| Failure::say(format!("--at-once is 1 to {MOST_AT_ONCE}")))?;
    let items: Vec<Item> = words
        .iter()
        .map(|word| queued(word))
        .collect::<Result<_, _>>()?;

    for item in &items {
        crate::add::get_repo(ctx, &item.repo)?;
    }
    unshared(ctx, &refill(None, &items, at_once))?;
    let armada = store::upsert(ctx, LOOP, |held| {
        if !held.name.is_empty() && held.at_once.is_none() && !held.done() {
            return Err(Failure::say(format!(
                "armada {LOOP} is not a loop. Remove it first with `overbridge armada rm {LOOP}`"
            )));
        }
        let held_loop = held.at_once.map(|_| &*held);
        *held = refill(held_loop, &items, at_once);

        Ok(held.clone())
    })?;

    drop(writeln!(
        ctx.out,
        "armada {LOOP}: {} items, {at_once} at once",
        armada.items.len()
    ));
    for line in tick::warnings(ctx, &armada)? {
        drop(writeln!(ctx.out, "{line}"));
    }

    Ok(())
}

fn line_of(item: &Item) -> String {
    let mut parts = vec![item.key(), item.status.word().to_owned()];

    if item.held {
        parts.push("(blocked)".to_owned());
    }
    if let Some(ws) = &item.workspace {
        parts.push(format!("ws {ws}"));
    }
    if let Some(pr) = item.pr {
        parts.push(format!("PR #{pr}"));
    }
    if !item.status.landed() && !item.after.is_empty() {
        parts.push(format!("after {}", item.after.join(", ")));
    }
    if let Some(why) = &item.why {
        parts.push(format!(": {why}"));
    }

    format!("  {}", parts.join("  "))
}

/// `focus app#3 (chain: app#1, app#3)`, while a focus is still to land.
fn focus_of(armada: &Armada) -> Option<String> {
    let chain: Vec<String> = chain(armada).into_iter().collect();
    let key = armada.focus.as_ref().filter(|_| !chain.is_empty())?;

    Some(format!("focus {key} (chain: {})", chain.join(", ")))
}

/// Why the focus lets other items run, when nothing in its chain can move.
fn stuck_focus(ctx: &Ctx<'_>, armada: &Armada) -> Result<Option<String>, Failure> {
    if armada.focus.is_none() {
        return Ok(None);
    }
    let stacking = tick::stackings(ctx, armada)?;
    let repo = |repo: &str| stacking.get(repo).copied().unwrap_or((Stacking::Off, 0));
    let limits = Limits {
        max_parallel: usize::MAX,
        open: usize::MAX,
        now_ms: ctx.now_ms,
        freezes: false,
        repo: &repo,
        class: &|_| 0,
    };

    Ok(focus_stuck(armada, limits).map(|why| {
        format!(
            "focus stuck ({}), so other items fill free slots",
            why.join(", ")
        )
    }))
}

fn report(ctx: &mut Ctx<'_>, armada: &Armada) {
    let paused = if armada.paused { ", paused" } else { "" };
    let closed = if armada.closed_at.is_some() {
        ", closed"
    } else {
        ""
    };
    let at_once = armada
        .at_once
        .map_or_else(String::new, |most| format!(", {most} at once"));

    drop(writeln!(
        ctx.out,
        "{} ({} mode{at_once}{}{paused}{closed})",
        armada.name,
        mode_word(armada.mode),
        priority_word(armada)
    ));
    if let Some(focus) = focus_of(armada) {
        drop(writeln!(ctx.out, "  {focus}"));
    }
    for item in &armada.items {
        drop(writeln!(ctx.out, "{}", line_of(item)));
    }
}

fn status(ctx: &mut Ctx<'_>, name: Option<&str>, json: bool) -> Result<(), Failure> {
    let armadas = match name {
        Some(name) => vec![store::read_or_closed(ctx, name)?],
        None => store::all(ctx)?,
    };

    if json {
        let text = serde_json::to_string_pretty(&armadas)
            .map_err(|fault| Failure::say(fault.to_string()))?;

        drop(writeln!(ctx.out, "{text}"));

        return Ok(());
    }
    if armadas.is_empty() {
        drop(writeln!(ctx.out, "no armadas"));
    }
    for armada in &armadas {
        report(ctx, armada);
        if let Some(why) = stuck_focus(ctx, armada)? {
            drop(writeln!(ctx.out, "  {why}"));
        }
        if !armada.done()
            && let repos = tick::repos_of(armada)
            && !repos.is_empty()
            && let Some((busy, limit)) = crate::capacity::load(ctx, &repos)
            && busy >= limit.ideal
        {
            drop(writeln!(
                ctx.out,
                "  holding: {busy} workspaces are active, the ideal is {}",
                limit.ideal
            ));
        }
    }

    Ok(())
}

fn list(ctx: &mut Ctx<'_>, closed: bool) -> Result<(), Failure> {
    let armadas = if closed {
        store::closed(ctx)?
    } else {
        store::all(ctx)?
    };

    for armada in armadas {
        let landed = armada
            .items
            .iter()
            .filter(|item| item.status.landed())
            .count();

        drop(writeln!(
            ctx.out,
            "{}  {}  {landed}/{} landed{}{}",
            armada.name,
            mode_word(armada.mode),
            armada.items.len(),
            priority_word(&armada),
            focus_of(&armada).map_or_else(String::new, |focus| format!("  {focus}"))
        ));
    }

    Ok(())
}

/// The key of the item `word` names in `armada`.
fn key_of(armada: &Armada, word: &str) -> Result<String, Failure> {
    armada
        .key_of(word)
        .ok_or_else(|| Failure::say(format!("{word} is not one item of armada {}", armada.name)))
}

/// Change the list itself, refusing a change that could never finish.
fn edit(
    ctx: &mut Ctx<'_>,
    name: &str,
    change: impl FnOnce(&mut Armada) -> Result<String, Failure>,
) -> Result<(), Failure> {
    let said = store::change(ctx, name, |armada| {
        let mut next = armada.clone();
        let said = change(&mut next)?;

        check(&next).map_err(|fault| Failure::say(fault.to_string()))?;
        *armada = next;

        Ok(said)
    })?;

    drop(writeln!(ctx.out, "{said}"));

    Ok(())
}

fn add(ctx: &mut Ctx<'_>, (name, id): (&str, &str), parsed: &Parsed) -> Result<(), Failure> {
    let repo = parsed
        .value("repo")
        .ok_or_else(|| Failure::say("add needs --repo"))?;

    crate::add::get_repo(ctx, repo)?;
    let item = Item {
        repo: repo.to_owned(),
        id: id.to_owned(),
        title: parsed.value("title").unwrap_or_default().to_owned(),
        after: parsed
            .value("after")
            .unwrap_or_default()
            .split(',')
            .filter(|word| !word.is_empty())
            .map(|word| key_in(repo, word))
            .collect(),
        ..Item::default()
    };

    unshared(
        ctx,
        &Armada {
            name: name.to_owned(),
            items: vec![item.clone()],
            ..Armada::default()
        },
    )?;
    edit(ctx, name, |armada| {
        let said = format!("added {}", item.key());

        armada.items.push(item);

        Ok(said)
    })
}

fn drop_item(ctx: &mut Ctx<'_>, name: &str, word: &str) -> Result<(), Failure> {
    let _held = tick::hold(ctx)?;
    let armada = store::read(ctx, name)?;
    let gone = key_of(&armada, word)?;
    let gone: Vec<Item> = armada.item(&gone).cloned().into_iter().collect();

    // released while the armada still lists it, so a failed agent start can be dropped again
    let lock = tick::lock_path(ctx);
    tick::renewing(&lock, tick::HOLD_BEAT, || tick::release(ctx, name, &gone))?;

    edit(ctx, name, |armada| {
        let key = key_of(armada, word)?;

        armada.focus.take_if(|focus| *focus == key);
        armada.items.retain(|item| item.key() != key);
        for item in &mut armada.items {
            item.after.retain(|after| *after != key);
        }

        Ok(format!("dropped {key}; its workspace, if any, stays"))
    })
}

/// Why removing the armada leaves a workspace alone, as `rm --backup` does.
fn held_back(name: &str, record: &Map<String, Value>, now_ms: u64) -> Option<&'static str> {
    let marked = |key: &str| record.get(key).is_some_and(|mark| !mark.is_null());
    // a pause or a block is the armada's own freeze, so nobody set it aside
    let own_freeze = shelve::paused_icebox(record)
        || record
            .get("iceboxed")
            .and_then(|mark| mark.pointer("/blocked/armada")?.as_str())
            == Some(name);

    if is_removing(record, now_ms) {
        Some("already being removed")
    } else if marked("admin") {
        Some("an admin workspace")
    } else if marked("review") {
        Some("a review workspace")
    } else {
        (marked("iceboxed") && !own_freeze).then_some("iceboxed")
    }
}

/// Mark `ws` removing, unless it is held back: under one lock, so no `icebox` lands in between.
fn claim_removal(ctx: &mut Ctx<'_>, name: &str, ws: &str) -> Result<Option<&'static str>, Failure> {
    let now_ms = ctx.now_ms;

    with_state(ctx, |_ctx, state| {
        let Ok(record) = workspace(state, ws) else {
            return Ok(None);
        };
        let why = held_back(name, record, now_ms);

        if why.is_none() {
            record.insert(
                "removing".to_owned(),
                json!({
                    "since": ob_time::iso_text(now_ms),
                    "cause": "armada",
                    "pid": std::process::id(),
                }),
            );
        }

        Ok(why)
    })
}

/// Take the mark of [`claim_removal`] off a workspace that stays.
fn unclaim_removal(ctx: &mut Ctx<'_>, ws: &str) -> Result<(), Failure> {
    with_state(ctx, |_ctx, state| {
        if let Ok(record) = workspace(state, ws) {
            record.shift_remove("removing");
        }

        Ok(())
    })
}

/// Removes each unlanded workspace; returns the items whose workspace stays.
fn remove_members(ctx: &mut Ctx<'_>, name: &str, items: &[Item]) -> Result<Vec<Item>, Failure> {
    let mut kept = Vec::new();

    for item in items {
        let Some(ws) = item.workspace.as_deref().filter(|_| !item.status.landed()) else {
            kept.push(item.clone());
            continue;
        };
        let why = if let Some(why) = claim_removal(ctx, name, ws)? {
            why.to_owned()
        } else {
            let mut io = RemoveIo {
                bots: ctx.bots,
                err: &mut *ctx.err,
                var: ctx.var,
                obd: ctx.obd.map(|api| -> &dyn SessionApi { api }),
                tops: ctx.tops,
            };

            match remove_workspace(ctx.env, ws, false, &mut io) {
                Ok(()) => continue,
                Err(RemoveError::Failed(why)) => {
                    unclaim_removal(ctx, ws)?;
                    why
                }
            }
        };

        drop(writeln!(ctx.out, "kept {ws}: {why}"));
        kept.push(item.clone());
    }

    Ok(kept)
}

fn remove(
    ctx: &mut Ctx<'_>,
    name: &str,
    workspaces: bool,
    created: Option<&str>,
) -> Result<(), Failure> {
    // a pass running meanwhile would start or thaw what is being removed
    let _held = tick::hold(ctx)?;
    let armada = store::read(ctx, name)?;
    let made = armada.created_at.unwrap_or_default().to_string();
    if created.is_some_and(|seen| seen != made) {
        return Err(Failure::say(format!(
            "armada {name} was replaced since you confirmed, so nothing was removed"
        )));
    }
    // a pre-remove hook has no time limit and release starts agents, so the lock is renewed beside both
    let lock = tick::lock_path(ctx);
    tick::renewing(&lock, tick::HOLD_BEAT, || {
        let kept = if workspaces {
            remove_members(ctx, name, &armada.items)?
        } else {
            armada.items
        };

        tick::release(ctx, name, &kept)
    })?;
    store::remove(ctx, name)?;
    let stay = if workspaces {
        ""
    } else {
        "; its workspaces stay"
    };
    drop(writeln!(ctx.out, "removed armada {name}{stay}"));

    Ok(())
}

fn dep(ctx: &mut Ctx<'_>, (name, word): (&str, &str), parsed: &Parsed) -> Result<(), Failure> {
    let on = parsed.value("on").ok_or_else(|| Failure::say(USAGE))?;

    edit(ctx, name, |armada| {
        let (key, on) = (key_of(armada, word)?, key_of(armada, on)?);
        let said = format!("{key} now waits on {on}");

        if let Some(item) = armada.item_mut(&key)
            && !item.after.contains(&on)
        {
            item.after.push(on);
        }

        Ok(said)
    })
}

fn retry(ctx: &mut Ctx<'_>, name: &str, word: &str) -> Result<(), Failure> {
    edit(ctx, name, |armada| {
        let key = key_of(armada, word)?;

        match armada.item_mut(&key) {
            Some(item) if item.shelf == Some(Shelf::Frozen) => Err(Failure::say(format!(
                "{key} is frozen by a pause: resume {name} first"
            ))),
            Some(item)
                if item.status == Status::Stalled
                    || (item.status == Status::Pending && item.retry_at.is_some()) =>
            {
                item.retry();
                item.linked = Linked::Untried;

                Ok(format!("{key} is pending again"))
            }
            Some(_) | None => Err(Failure::say(format!("{key} is not stalled"))),
        }
    })
}

fn pause(ctx: &mut Ctx<'_>, name: &str, paused: bool) -> Result<(), Failure> {
    edit(ctx, name, |armada| {
        let now = if paused { "paused" } else { "running" };

        armada.set_paused(paused);

        Ok(format!("{} is {now}", armada.name))
    })
}

fn priority_of(word: &str) -> Result<u32, Failure> {
    word.parse()
        .ok()
        .filter(|found| (HIGHEST..=LOWEST).contains(found))
        .ok_or_else(|| {
            Failure::say(format!(
                "a priority is a number from {HIGHEST} (first) to {LOWEST}, not '{word}'"
            ))
        })
}

/// `, priority 1`, or nothing for one that sets none.
fn priority_word(armada: &Armada) -> String {
    armada
        .priority
        .map_or_else(String::new, |found| format!(", priority {found}"))
}

/// Every ordering reads the file, so nothing is restarted.
fn prioritise(ctx: &mut Ctx<'_>, name: &str, word: &str) -> Result<(), Failure> {
    let priority = priority_of(word)?;

    edit(ctx, name, |armada| {
        armada.priority = Some(priority);

        Ok(format!("{} has priority {priority}", armada.name))
    })
}

/// Set the item to finish first, or clear it with none.
fn focus(ctx: &mut Ctx<'_>, name: &str, word: Option<&str>) -> Result<(), Failure> {
    edit(ctx, name, |armada| {
        let key = word.map(|word| key_of(armada, word)).transpose()?;

        if let Some(key) = &key
            && armada.item(key).is_some_and(|item| item.status.landed())
        {
            return Err(Failure::say(format!("{key} has already landed")));
        }
        let said = key.as_ref().map_or_else(
            || format!("{} has no focus", armada.name),
            |key| format!("{} now finishes {key} first", armada.name),
        );
        armada.focus = key;

        Ok(said)
    })
}

/// `overbridge armada`.
pub(crate) fn run(ctx: &mut Ctx<'_>, words: &[&str]) -> Result<(), Failure> {
    let parsed = parse(
        words,
        &[
            "file",
            "mode",
            "repo",
            "title",
            "after",
            "focus",
            "on",
            "why",
            "max-starts",
            "at-once",
            "priority",
            "created",
        ],
        &["json", "closed", "workspaces"],
    )?;
    let words: Vec<&str> = parsed.positionals.iter().map(String::as_str).collect();

    // a workspace's agent reads armadas and reports its own blocks, and changes nothing else
    let reads = matches!(words.first(), Some(&("ls" | "status" | "blocked")));
    let caller = current_caller(ctx)?;

    if !reads && caller.agent && !caller.is_orchestrator() {
        return Err(Failure::say(
            "only the user or the orchestrator manages armadas. A workspace's agent runs `armada status` and `armada blocked`",
        ));
    }

    match words.as_slice() {
        ["create", name] => create(ctx, name, &parsed),
        ["loop", items @ ..] if !items.is_empty() => queue(ctx, items, &parsed),
        ["ls"] => list(ctx, parsed.flag("closed")),
        ["status"] => status(ctx, None, parsed.flag("json")),
        ["status", name] => status(ctx, Some(name), parsed.flag("json")),
        ["add", name, id] => add(ctx, (name, id), &parsed),
        ["drop", name, item] => drop_item(ctx, name, item),
        ["dep", name, item] => dep(ctx, (name, item), &parsed),
        ["retry", name, item] => retry(ctx, name, item),
        ["priority", name, priority] => prioritise(ctx, name, priority),
        ["focus", name] => focus(ctx, name, None),
        ["focus", name, item] => focus(ctx, name, Some(item)),
        ["pause", name] => pause(ctx, name, true),
        ["resume", name] => pause(ctx, name, false),
        ["rm", name] => remove(
            ctx,
            name,
            parsed.flag("workspaces"),
            parsed.value("created"),
        ),
        ["tick"] => tick::run(ctx, None, parsed.value("max-starts")),
        ["tick", name] => tick::run(ctx, Some(name), parsed.value("max-starts")),
        ["blocked"] => blocked::run(ctx, &parsed),
        _ => Err(Failure::say(USAGE)),
    }
}
