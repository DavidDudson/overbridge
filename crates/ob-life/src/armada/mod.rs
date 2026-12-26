//! `overbridge armada`: a list of work items with dependencies, started workspace by workspace as each is
//! unblocked (the rules are `ob_armada`'s).
//!
//! A workspace's agent may run `ls`, `status` and `blocked`; every other command is the user's and the
//! orchestrator's. The watch runs one `tick` per beat.

use std::path::PathBuf;

use ob_armada::{Armada, ArmadaSection, Item, Linked, Mode, Status, check};
use ob_section::Section as _;
use serde::Deserialize;

use crate::Ctx;
use crate::args::{Parsed, parse};
use crate::caller::current_caller;
use crate::failure::Failure;
use crate::new::valid_name;

mod blocked;
mod landing;
mod read;
mod store;
pub(crate) mod tick;

const USAGE: &str = "usage: overbridge armada create <name> --file <json> [--mode merge|pr] | ls | status [name] [--json] | add <name> <id> --repo <repo> [--title text] [--after ids] | drop <name> <item> | dep <name> <item> --on <item> | retry <name> <item> | pause <name> | resume <name> | rm <name> | tick [name] | blocked --on <item> --why <text>";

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
    id: serde_json::Value,
    #[serde(default)]
    repo: Option<String>,
    #[serde(default)]
    title: String,
    /// Ids of the same repo, or `repo#id`.
    #[serde(default)]
    after: Vec<serde_json::Value>,
}

fn word_of(value: &serde_json::Value) -> String {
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
    let layers = ob_cli::load_root_layers(&ctx.env.root.join("config.yml"))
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
    let armada = Armada {
        name: name.to_owned(),
        mode,
        paused: false,
        items: items_of(listed)?,
    };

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

fn report(ctx: &mut Ctx<'_>, armada: &Armada) {
    let paused = if armada.paused { ", paused" } else { "" };

    drop(writeln!(
        ctx.out,
        "{} ({} mode{paused})",
        armada.name,
        mode_word(armada.mode)
    ));
    for item in &armada.items {
        drop(writeln!(ctx.out, "{}", line_of(item)));
    }
}

fn status(ctx: &mut Ctx<'_>, name: Option<&str>, json: bool) -> Result<(), Failure> {
    let armadas = match name {
        Some(name) => vec![store::read(ctx, name)?],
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

fn list(ctx: &mut Ctx<'_>) -> Result<(), Failure> {
    for armada in store::all(ctx)? {
        let landed = armada
            .items
            .iter()
            .filter(|item| item.status.landed())
            .count();

        drop(writeln!(
            ctx.out,
            "{}  {}  {landed}/{} landed",
            armada.name,
            mode_word(armada.mode),
            armada.items.len()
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
    let armada = store::read(ctx, name)?;
    let gone = key_of(&armada, word)?;
    let gone: Vec<Item> = armada.item(&gone).cloned().into_iter().collect();

    edit(ctx, name, |armada| {
        let key = key_of(armada, word)?;

        armada.items.retain(|item| item.key() != key);
        for item in &mut armada.items {
            item.after.retain(|after| *after != key);
        }

        Ok(format!("dropped {key}; its workspace, if any, stays"))
    })?;

    tick::release(ctx, name, &gone)
}

fn remove(ctx: &mut Ctx<'_>, name: &str) -> Result<(), Failure> {
    let armada = store::read(ctx, name)?;

    tick::release(ctx, name, &armada.items)?;
    store::remove(ctx, name)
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
            Some(item)
                if item.status == Status::Stalled
                    || (item.status == Status::Pending && item.retry_at.is_some()) =>
            {
                item.status = Status::Pending;
                item.why = None;
                item.tries = 0;
                item.retry_at = None;
                item.told = None;
                item.given_up = item.pr.take().or(item.given_up);
                item.workspace = None;
                item.branch = None;
                item.tip = None;
                item.base = None;
                item.merged_into = None;
                item.held = false;
                item.frozen = false;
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

        armada.paused = paused;

        Ok(format!("{} is {now}", armada.name))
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
            "on",
            "why",
            "max-starts",
        ],
        &["json"],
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
        ["ls"] => list(ctx),
        ["status"] => status(ctx, None, parsed.flag("json")),
        ["status", name] => status(ctx, Some(name), parsed.flag("json")),
        ["add", name, id] => add(ctx, (name, id), &parsed),
        ["drop", name, item] => drop_item(ctx, name, item),
        ["dep", name, item] => dep(ctx, (name, item), &parsed),
        ["retry", name, item] => retry(ctx, name, item),
        ["pause", name] => pause(ctx, name, true),
        ["resume", name] => pause(ctx, name, false),
        ["rm", name] => remove(ctx, name),
        ["tick"] => tick::run(ctx, None, parsed.value("max-starts")),
        ["tick", name] => tick::run(ctx, Some(name), parsed.value("max-starts")),
        ["blocked"] => blocked::run(ctx, &parsed),
        _ => Err(Failure::say(USAGE)),
    }
}
