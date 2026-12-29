//! `overbridge up` starts the agents on the server and opens the window; `overbridge up <name>` adds one workspace.

use ob_fs::{Pace as _, SystemPace};
use ob_ws::LaunchRole;

use crate::add::scaffold;
use crate::args::parse;
use crate::failure::Failure;
use crate::gui::{GUI_MISSING, open_window, resolve};
use crate::layout::{repos_table, tabbed};
use crate::opening::log;
use crate::{Ctx, SocketApi, session_agent, tab};

const USAGE: &str = "usage: overbridge up [--fresh] | overbridge up <name>";

/// The server, which holds the agents.
pub(crate) const fn headless<'ctx>(ctx: &Ctx<'ctx>) -> Option<&'ctx SocketApi> {
    ctx.obd
}

/// Start the agents, then open the window: its exit code.
fn gui(ctx: &mut Ctx<'_>) -> Result<i32, Failure> {
    let table = repos_table(ctx)?;
    let Some(program) = resolve(ctx) else {
        return Err(Failure::say(GUI_MISSING));
    };

    if let Some(api) = headless(ctx) {
        // an older server is replaced first, so the agents start on the one that stays
        (ctx.before_window)();
        // an agent that did not start is logged, and the window still opens to show it
        start_sessions(ctx, api)?;
    }

    open_window(ctx, &table, &program, &[])
}

/// Each workspace that would get a tab gets its agent on the server, resuming its conversation.
fn start_sessions(ctx: &mut Ctx<'_>, api: &SocketApi) -> Result<(), Failure> {
    let tabs = tabbed(ctx)?;
    let pause = |delay| SystemPace.pause(delay);

    for (name, _start) in &tabs {
        scaffold(ctx, name)?;
    }
    // the orchestration tab that runs an agent; obd keeps it up once started
    let agents = std::iter::once("@root").chain(tabs.iter().map(|(name, _start)| name.as_str()));

    for name in agents {
        let plain = (None, true, LaunchRole::Implementer);
        if let Err(why) = session_agent::ensure(api, &pause, name, plain) {
            log(ctx, &format!("could not start the agent of {name}: {why}"));
        }
    }

    Ok(())
}

/// `overbridge up`: the exit code. There is no fallback, so input this command cannot read is a message.
pub(crate) fn run(ctx: &mut Ctx<'_>, words: &[&str]) -> Result<i32, Failure> {
    up(ctx, words).map_err(|failure| match failure {
        Failure::Fallback => Failure::say(
            "up: an argument, repos.toml or a state.json record of a shape this command does not read",
        ),
        said @ (Failure::Message(_) | Failure::Reported) => said,
    })
}

fn up(ctx: &mut Ctx<'_>, words: &[&str]) -> Result<i32, Failure> {
    let parsed = parse(words, &[], &["fresh"])?;

    if parsed.flag("fresh") {
        return Err(Failure::say(
            "`up --fresh` rebuilds a tmux session, which the window replaces. Run `overbridge up`",
        ));
    }

    match parsed.positionals.as_slice() {
        [] => gui(ctx),
        [name] => {
            if !ctx.mux.in_session() && ctx.obd.is_none() {
                return Err(Failure::say(
                    "overbridge up <name> needs the server. Start it with `overbridge serve`",
                ));
            }
            tab::run(ctx, &[name.as_str()])?;

            Ok(0)
        }
        _ => Err(Failure::say(USAGE)),
    }
}
