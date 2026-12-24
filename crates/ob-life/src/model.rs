//! `overbridge model <name> [<model>|default] [--effort <level>|default] [--fresh] [--force] [--when-idle]`: restart the agent on another
//! model or effort level (`switchModel` in `src/relaunch.ts`), or with neither print the one the workspace's agent starts on, which layers the root config's
//! `agent-launch` under the workspace's own launch.

use std::process::Command;
use std::time::Duration;

use ob_proto::state::AgentLaunch;
use ob_pty::supervise::SessionMode;
use ob_spawn::capture;
use ob_ws::{
    DEFAULT_MODEL, ModelVerdict, effort_fault, launch_model, layer_launch, model_fault,
    probe_models, with_effort, with_model,
};

use crate::Ctx;
use crate::args::parse;
use crate::failure::Failure;
use crate::relaunch::{Applied, Change, Options, apply_when_idle, current_launch, relaunch};
use crate::state::{Record, agent_of, read_workspace, require_ws};

const USAGE: &str = "usage: overbridge model <name> [<model>|default] [--effort <level>|default] [--fresh] [--force] [--when-idle]";
const CHECK_USAGE: &str = "usage: overbridge model <name> --check";

/// How long one model probe may run.
const PROBE_LIMIT: Duration = Duration::from_secs(20);

/// The root config's `agent-launch` layer for `kind`, if it has one.
fn root_layer(ctx: &Ctx<'_>, kind: &str) -> Result<Option<AgentLaunch>, Failure> {
    let layers = ob_cli::load_root_layers(&ctx.env.root.join("config.yml"))
        .map_err(|error| Failure::say(error.to_string()))?;

    layers
        .to_json()
        .get("agentLaunch")
        .and_then(|launches| launches.get(kind))
        .map(|layer| serde_json::from_value(layer.clone()))
        .transpose()
        .map_err(|odd| Failure::say(odd.to_string()))
}

/// `overbridge model <name> --check`: run the model the workspace's claude starts on through the installed `claude` with its
/// launch env, and fail when it does not recognise it.
fn check(ctx: &mut Ctx<'_>, record: &Record) -> Result<(), Failure> {
    let kind = agent_of(record)?;

    if kind != "claude" {
        return Err(Failure::say(format!(
            "--check probes the installed claude. This workspace's agent is {kind}"
        )));
    }
    let launch = layer_launch(
        root_layer(ctx, &kind)?.as_ref(),
        Some(&current_launch(record)?),
    );
    let ids: Vec<String> = launch_model(&launch).into_iter().collect();

    if ids.is_empty() {
        drop(writeln!(
            ctx.out,
            "no model is configured, so there is nothing to check"
        ));

        return Ok(());
    }
    let path = (ctx.var)("PATH");
    let verdicts = probe_models(&ids, |id| {
        let mut claude = Command::new("claude");

        claude.args(["--model", id, "-p", "ok", "--max-turns", "1"]);

        claude.envs(&launch.env).current_dir(std::env::temp_dir());

        if let Some(path) = &path {
            claude.env("PATH", path);
        }

        capture(&mut claude, PROBE_LIMIT)
            .map(|done| (done.success, format!("{}\n{}", done.stdout, done.stderr)))
            .map_err(|error| error.to_string())
    });

    for (id, verdict) in &verdicts {
        match verdict {
            ModelVerdict::Accepted => drop(writeln!(ctx.out, "{id}: ok")),
            ModelVerdict::Unrecognized => drop(writeln!(ctx.out, "{id}: unrecognized_model")),
            ModelVerdict::Unknown(why) => drop(writeln!(ctx.out, "{id}: unknown ({why})")),
        }
    }
    let rejected = verdicts
        .iter()
        .filter(|(_, verdict)| *verdict == ModelVerdict::Unrecognized)
        .count();

    if rejected == 0 {
        Ok(())
    } else {
        Err(Failure::say(format!(
            "{rejected} model id(s) not recognized by the installed claude"
        )))
    }
}

/// `overbridge model`.
pub(crate) fn run(ctx: &mut Ctx<'_>, words: &[&str]) -> Result<(), Failure> {
    let parsed = parse(
        words,
        &["effort"],
        &["fresh", "force", "check", "when-idle"],
    )?;
    let effort = parsed.value("effort");
    let (asked, model) = match parsed.positionals.as_slice() {
        [asked] => (asked, None),
        [asked, model] => (asked, Some(model)),
        _ => return Err(Failure::say(USAGE)),
    };
    let ws = require_ws(ctx, Some(asked))?;
    let record = read_workspace(ctx, &ws)?;

    if parsed.flag("check") {
        return match model {
            None if effort.is_none() => check(ctx, &record),
            _ => Err(Failure::say(CHECK_USAGE)),
        };
    }
    if model.is_none() && effort.is_none() {
        let own = current_launch(&record)?;
        let starts_on = launch_model(&layer_launch(
            root_layer(ctx, &agent_of(&record)?)?.as_ref(),
            Some(&own),
        ));

        drop(writeln!(
            ctx.out,
            "{}",
            starts_on.as_deref().unwrap_or(DEFAULT_MODEL)
        ));

        return Ok(());
    }
    let mut launch = current_launch(&record)?;
    let mut words = Vec::new();
    let mut on = Vec::new();

    if let Some(model) = model {
        let chosen = (model != DEFAULT_MODEL).then_some(model.as_str());

        if let Some(fault) = chosen.and_then(model_fault) {
            return Err(Failure::say(format!("model '{model}': {fault}")));
        }
        launch = with_model(&launch, chosen);
        words.push(model.to_owned());
        on.push(chosen.unwrap_or("its default model").to_owned());
    }
    if let Some(level) = effort {
        let chosen = (level != DEFAULT_MODEL).then_some(level);

        if let Some(fault) = chosen.and_then(effort_fault) {
            return Err(Failure::say(format!("effort '{level}': {fault}")));
        }
        launch = with_effort(&launch, chosen);
        words.push(format!("--effort {level}"));
        on.push(format!("{} effort", chosen.unwrap_or("default")));
    }
    let (words, on) = (words.join(" "), on.join(" at "));
    let next = format!(
        "`overbridge model {ws} {words}` restarted the agent on {on}. Continue the task in progress"
    );
    let when_idle = parsed.flag("when-idle");
    let opts = Options {
        launch,
        change: Change::Model,
        next: Some(&next),
        prompt: None,
        session: if parsed.flag("fresh") {
            SessionMode::Fresh
        } else {
            SessionMode::Continue
        },
        force: parsed.flag("force"),
        when_idle,
    };

    if when_idle {
        let how = match apply_when_idle(ctx, &ws, &record, &opts)? {
            Applied::Stored => "It applies at the agent's next start",
            Applied::Restarting => "Restarting the agent",
            Applied::Waiting => "It applies when the current turn ends",
        };

        drop(writeln!(ctx.out, "{ws} set to {words}. {how}"));

        return Ok(());
    }
    let handoff = relaunch(ctx, &ws, &record, &opts)?;

    drop(writeln!(
        ctx.out,
        "relaunching {ws} on {words}. The handoff is at {handoff}"
    ));

    Ok(())
}
