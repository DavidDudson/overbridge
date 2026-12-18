//! `overbridge admin start [name] [-r repo]...` (`src/admin-cmd.ts`): the user starts an admin workspace. An agent never opens one.

use ob_cli::env::workspace_of;
use ob_mux::TabFocus;
use ob_ws::admin_name;
use serde_json::{Value, json};

use crate::Ctx;
use crate::caller::current_caller;
use crate::failure::Failure;
use crate::new::create_workspace;
use crate::opening::{Opening, require_tab};
use crate::state::{read_workspace, with_state};

const USAGE: &str = "usage: overbridge admin start [name] [-r repo]... (the workspace is named admin-<name>; run it yourself, outside any agent)";
const REFUSED: &str =
    "overbridge admin: an admin workspace is started by the user, from a terminal outside Claude";
/// The name `admin start` gives a workspace when it is given none.
const DEFAULT_NAME: &str = "home";

/// Whether an agent runs this: Claude's own environment marker, a supervisor above the process, or a bound workspace (a name set by hand
/// that disagrees with the folder speaks for no workspace). The ancestors' executable names are not read: the supervisor covers an agent
/// this tool launched, and Claude marks its own shells.
fn under_agent(ctx: &Ctx<'_>) -> Result<bool, Failure> {
    let marked = (ctx.var)("CLAUDECODE").is_some_and(|value| !value.is_empty());
    let by_folder = workspace_of(&ctx.env.root, &ctx.env.cwd);
    let bound = match (&ctx.env.name, by_folder) {
        (Some(named), Some(folder)) => *named == folder,
        (named, _) => named.is_some(),
    };

    Ok(marked || bound || current_caller(ctx)?.agent)
}

/// The repos and the name `admin start` was given.
fn parse(words: &[&str]) -> Result<(String, Vec<String>), Failure> {
    let usage = || Failure::say(USAGE);
    let mut repos = Vec::new();
    let mut name = String::new();
    let mut rest = words.iter();

    while let Some(word) = rest.next() {
        if *word == "-r" || *word == "--repo" {
            let repo = rest
                .next()
                .filter(|repo| !repo.is_empty())
                .ok_or_else(usage)?;

            repos.push((*repo).to_owned());
        } else if word.starts_with('-') || !name.is_empty() {
            return Err(usage());
        } else {
            (*word).clone_into(&mut name);
        }
    }

    Ok((name, repos))
}

/// Create the workspace, mark it admin and open its tab. The mark is written before the tab opens, so the agent never starts unmarked.
pub(crate) fn run(ctx: &mut Ctx<'_>, words: &[&str]) -> Result<(), Failure> {
    if under_agent(ctx)? {
        return Err(Failure::say(REFUSED));
    }

    let ["start", rest @ ..] = words else {
        return Err(Failure::say(USAGE));
    };
    let (name, repos) = parse(rest)?;
    let ws = admin_name(if name.is_empty() { DEFAULT_NAME } else { &name });

    create_workspace(ctx, &ws, &repos, Some("claude"), None)?;
    let since = i64::try_from(ctx.now_ms)
        .ok()
        .and_then(ob_cli::prlist_rows::iso)
        .ok_or(Failure::Fallback)?;

    with_state(ctx, |_ctx, state| {
        let record = state
            .get_mut("workspaces")
            .and_then(Value::as_object_mut)
            .ok_or(Failure::Fallback)?
            .get_mut(&ws)
            .and_then(Value::as_object_mut)
            .ok_or_else(|| {
                Failure::say(format!(
                    "workspace {ws} is not in state: it was not marked, so no tab was opened"
                ))
            })?;

        record.insert("admin".to_owned(), json!({"since": since}));

        Ok(())
    })
    .map_err(|fault| match fault {
        Failure::Message(text) => {
            Failure::say(format!("{text}; remove it with `overbridge rm {ws}`"))
        }
        Failure::Fallback => Failure::Fallback,
    })?;
    let record = read_workspace(ctx, &ws)?;

    require_tab(
        ctx,
        &Opening {
            ws: &ws,
            record: &record,
            prompt: None,
            resume: false,
            focus: TabFocus::Background,
        },
    )?;
    drop(writeln!(ctx.out, "{ws}"));

    Ok(())
}
