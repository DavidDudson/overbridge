//! `overbridge admin start [name] [-r repo]...` (`src/admin-cmd.ts`): the user starts an admin workspace. An agent never opens one.

use ob_cli::env::workspace_of;
use ob_mux::TabFocus;
use ob_ws::LaunchRole;
use ob_ws::admin_name;
use serde_json::{Value, json};

use crate::Ctx;
use crate::caller::current_caller;
use crate::failure::Failure;
use crate::names::free_name;
use crate::new::{Origin, create_workspace};
use crate::opening::{Opening, require_tab};
use crate::state::{read_workspace, with_state};

const USAGE: &str = "usage: overbridge admin start [name] [-r repo]... (the workspace is named admin-<name>; run it yourself, outside any agent)";
const REFUSED: &str =
    "overbridge admin: an admin workspace is started by the user, from a terminal outside Claude";
/// The name `admin start` gives a workspace when it is given none.
const DEFAULT_NAME: &str = "home";

/// A hand-set workspace name that disagrees with the folder speaks for no workspace; ancestor executable names are deliberately not read.
fn under_agent(ctx: &Ctx<'_>) -> bool {
    let marked = (ctx.var)("CLAUDECODE").is_some_and(|value| !value.is_empty());
    let by_folder = workspace_of(&ctx.env.root, &ctx.env.cwd);
    let bound = match (&ctx.env.name, by_folder) {
        (Some(named), Some(folder)) => *named == folder,
        (named, _) => named.is_some(),
    };

    // a caller that cannot be read counts as an agent: this command fails closed
    marked || bound || current_caller(ctx).map_or(true, |caller| caller.agent)
}

/// The repos and the name `admin start` was given.
fn parse(words: &[&str]) -> Result<(Option<String>, Vec<String>), Failure> {
    let usage = || Failure::say(USAGE);
    let mut repos = Vec::new();
    let mut name: Option<String> = None;
    let mut rest = words.iter();

    while let Some(word) = rest.next() {
        if *word == "-r" || *word == "--repo" {
            let repo = rest
                .next()
                .filter(|repo| !repo.is_empty())
                .ok_or_else(usage)?;

            repos.push((*repo).to_owned());
        } else if word.starts_with('-') || name.is_some() {
            return Err(usage());
        } else {
            name = Some((*word).to_owned());
        }
    }

    Ok((name, repos))
}

/// Write the admin mark on workspace `ws`.
fn mark(ctx: &mut Ctx<'_>, ws: &str, since: &str) -> Result<(), Failure> {
    with_state(ctx, |_ctx, state| {
        let record = state
            .get_mut("workspaces")
            .and_then(Value::as_object_mut)
            .ok_or(Failure::Fallback)?
            .get_mut(ws)
            .and_then(Value::as_object_mut)
            .ok_or_else(|| {
                Failure::say(format!(
                    "workspace {ws} is not in state: it was not marked, so no tab was opened"
                ))
            })?;

        record.insert("admin".to_owned(), json!({"since": since}));

        Ok(())
    })
}

/// Create the workspace, mark it admin and open its tab. The mark is written before the tab opens, so the agent never starts unmarked.
pub(crate) fn run(ctx: &mut Ctx<'_>, words: &[&str]) -> Result<(), Failure> {
    if under_agent(ctx) {
        return Err(Failure::say(REFUSED));
    }

    let ["start", rest @ ..] = words else {
        return Err(Failure::say(USAGE));
    };
    let (name, repos) = parse(rest)?;
    let ws = match name.as_deref() {
        Some(chosen) => admin_name(chosen),
        None => free_name(ctx, &admin_name(DEFAULT_NAME))?,
    };
    let since = i64::try_from(ctx.now_ms)
        .ok()
        .and_then(ob_cli::prlist_rows::iso)
        .ok_or(Failure::Fallback)?;

    create_workspace(
        ctx,
        &ws,
        &repos,
        Some("claude"),
        (None, Origin::Fresh(None)),
    )?;
    let rm_hint = format!("remove it with `overbridge rm {ws}`");

    // the workspace exists now, so a state that cannot be read is said, never handed to a CLI that has no `admin`
    mark(ctx, &ws, &since).map_err(|fault| match fault {
        Failure::Message(text) => Failure::say(format!("{text}; {rm_hint}")),
        Failure::Reported => Failure::Reported,
        Failure::Fallback => {
            Failure::say(format!("could not write the admin mark on {ws}; {rm_hint}"))
        }
    })?;
    let record = read_workspace(ctx, &ws).map_err(|_unreadable| {
        Failure::say(format!(
            "could not read {ws} back to open its tab; {rm_hint}"
        ))
    })?;

    require_tab(
        ctx,
        &Opening {
            ws: &ws,
            record: &record,
            prompt: None,
            resume: false,
            focus: TabFocus::Background,
            role: LaunchRole::Implementer,
        },
    )
    .map_err(|fault| match fault {
        Failure::Message(text) => Failure::say(text),
        Failure::Reported => Failure::Reported,
        Failure::Fallback => Failure::say(format!("could not open the tab of {ws}; {rm_hint}")),
    })?;
    drop(writeln!(ctx.out, "{ws}"));

    Ok(())
}
