//! `overbridge model <name> [<model>|default] [--effort <level>|default] [--fresh] [--force] [--when-idle]`.
//!
//! Restarts the agent on another model or effort level; with neither, prints the one it starts on (root
//! `agent-launch` under the workspace's launch).

use std::process::Command;
use std::time::Duration;

use ob_launch::{Chosen, change_orchestrator};
use ob_proto::state::AgentLaunch;
use ob_pty::supervise::{
    RelaunchRequest, SessionMode, now_ms, read_launcher, relaunch_request_path,
    write_relaunch_request,
};
use ob_spawn::capture;
use ob_ws::{
    DEFAULT_MODEL, ModelVerdict, effort_fault, is_empty_launch, launch_model, layer_launch,
    model_fault, probe_models, with_effort, with_model,
};

use crate::Ctx;
use crate::args::parse;
use crate::caller::current_caller;
use crate::failure::Failure;
use crate::order::pid_alive;
use crate::relaunch::{Applied, Change, Options, apply_when_idle, current_launch, relaunch};
use crate::state::{Record, agent_of, read_workspace, require_ws};

const USAGE: &str = "usage: overbridge model <name> [<model>|default] [--effort <level>|default] [--fresh] [--force] [--when-idle]";
const ORCHESTRATOR: &str = "@root";
const ORCHESTRATOR_USAGE: &str =
    "usage: overbridge model @root [<model>|default] [--effort <level>|default]";
const CHECK_USAGE: &str = "usage: overbridge model <name> --check";

/// How long one model probe may run.
const PROBE_LIMIT: Duration = Duration::from_secs(20);

/// The root config's `agent-launch` layer for `kind`, if it has one.
fn root_layer(ctx: &Ctx<'_>, kind: &str) -> Result<Option<AgentLaunch>, Failure> {
    let layers = ob_cli::load_root_layers(&ctx.env.root.join("config.yml"), ctx.env.vocabulary)
        .map_err(|error| Failure::say(error.to_string()))?;

    layers
        .to_json()
        .get("agentLaunch")
        .and_then(|launches| launches.get(kind))
        .map(|layer| serde_json::from_value(layer.clone()))
        .transpose()
        .map_err(|odd| Failure::say(odd.to_string()))
}

/// `model <name> --check`: runs the start model through the installed `claude` with its launch env; fails if it is not recognised.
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
    let verdicts = probe(ctx, &launch, &ids);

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

/// Each of `ids` as the installed `claude` takes it under `launch`'s env.
fn probe(ctx: &Ctx<'_>, launch: &AgentLaunch, ids: &[String]) -> Vec<(String, ModelVerdict)> {
    let path = (ctx.var)("PATH");

    probe_models(ids, |id| {
        let mut claude = Command::new("claude");

        claude.args(["--model", id, "-p", "ok", "--max-turns", "1"]);

        claude.envs(&launch.env).current_dir(std::env::temp_dir());

        if let Some(path) = &path {
            claude.env("PATH", path);
        }

        capture(&mut claude, PROBE_LIMIT)
            .map(|done| (done.success, format!("{}\n{}", done.stdout, done.stderr)))
            .map_err(|error| error.to_string())
    })
}

/// `model @root`: stores the orchestrator's own setting and asks its session to restart on it once the turn ends.
fn orchestrator(
    ctx: &mut Ctx<'_>,
    model: Option<&str>,
    effort: Option<&str>,
) -> Result<(), Failure> {
    if model.is_none() && effort.is_none() {
        return Err(Failure::say(ORCHESTRATOR_USAGE));
    }
    if current_caller(ctx)?.agent {
        return Err(Failure::say(
            "only the user can change the orchestrator's model or effort",
        ));
    }
    let chosen = |word: &str| (word != DEFAULT_MODEL).then(|| word.to_owned());
    let model = model.map(chosen);
    let effort = effort.map(chosen);

    if let Some(id) = model.as_ref().and_then(Option::as_deref) {
        if let Some(fault) = model_fault(id) {
            return Err(Failure::say(format!("model '{id}': {fault}")));
        }
        let env = root_layer(ctx, "claude")?.unwrap_or_else(|| Chosen::default().own());
        let rejected = probe(ctx, &env, &[id.to_owned()])
            .iter()
            .any(|(_, verdict)| *verdict == ModelVerdict::Unrecognized);

        if rejected {
            return Err(Failure::say(format!(
                "model '{id}' is not recognized by the installed claude"
            )));
        }
    }
    if let Some(level) = effort.as_ref().and_then(Option::as_deref)
        && let Some(fault) = effort_fault(level)
    {
        return Err(Failure::say(format!("effort '{level}': {fault}")));
    }
    let meta = ctx.env.meta();

    // a restart still waiting has not run the last choice
    let waiting = relaunch_request_path(&meta, ORCHESTRATOR).exists();

    change_orchestrator(&meta, |held| {
        let launch = held.own();
        let launch = match &model {
            Some(model) => with_model(&launch, model.as_deref()),
            None => launch,
        };
        let launch = match &effort {
            Some(effort) => with_effort(&launch, effort.as_deref()),
            None => launch,
        };

        let launch = (!is_empty_launch(&launch)).then_some(launch);
        Some(if waiting {
            held.replaced_while_waiting(launch)
        } else {
            held.replaced_by(launch)
        })
    })?;

    let running = read_launcher(&meta, ORCHESTRATOR)
        .is_some_and(|found| pid_alive(found.pid.into()) && pid_alive(found.child.into()));

    if !running {
        drop(writeln!(
            ctx.out,
            "{ORCHESTRATOR} set. It applies at the orchestrator's next start"
        ));

        return Ok(());
    }
    let request = RelaunchRequest {
        session: SessionMode::Continue,
        prompt: String::new(),
        requested_at_ms: now_ms(),
        when_idle: true,
    };

    write_relaunch_request(&meta, ORCHESTRATOR, &request)
        .map_err(|fault| Failure::say(fault.to_string()))?;
    drop(writeln!(
        ctx.out,
        "{ORCHESTRATOR} set. It restarts when the current turn ends"
    ));

    Ok(())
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
    if asked.as_str() == ORCHESTRATOR {
        if parsed.flag("check") || parsed.flag("fresh") {
            return Err(Failure::say(ORCHESTRATOR_USAGE));
        }

        return orchestrator(ctx, model.map(String::as_str), effort);
    }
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
        // on stderr, so stdout stays the model alone
        if let Ok(Some(settings)) = ob_launch::agent_settings(ctx.env, &ws)
            && let Some((effort, reason)) = settings.effort.value.zip(settings.reason)
        {
            drop(writeln!(ctx.err, "planning effort {effort}: {reason}"));
        }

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
