//! `overbridge reclaim [apply [--dry-run] | resume] [--json]`: the streaks the server counted, a pass now, or waking what is asleep.

use ob_env::Env;
use ob_machine::pass;
use ob_machine::pressure::{describe_action, machine_line};
use ob_machine::pressure_state::{PressureState, read_pressure, read_reclaim};
use ob_machine::reclaim_run::{self, RunReport, iso};
use ob_provider::Registry;
use serde_json::{Value, json};

use crate::{Exit, Io, Machine, Stored, jsnum, scan};

const USAGE: &str = "usage: overbridge reclaim [apply [--dry-run] | resume] [--json]";
const OFF: &str = "reclaim: off (reclaim.enabled: false) or the process list could not be read. Nothing was changed";

/// Run `args` (the words after `reclaim`).
pub(crate) fn run(
    env: &Env,
    args: &[&str],
    io: &mut Io<'_>,
    stored: Stored<'_>,
    (machine, tops, providers): (Machine<'_>, Machine<'_>, Registry),
) -> Exit {
    let json = args.contains(&"--json");
    let text = match args.first().copied() {
        Some("resume") => resume(env),
        Some("apply") => match apply(
            env,
            io.now_ms,
            Mode {
                dry_run: args.contains(&"--dry-run"),
                json,
            },
            (stored, machine, tops, providers),
        ) {
            Ok(text) => text,
            Err(message) => return fail(io, &format!("overbridge reclaim apply: {message}")),
        },
        None | Some("--json") => status(env, json, machine().as_ref()),
        Some(other) => {
            return fail(
                io,
                &format!("overbridge reclaim: unknown action \"{other}\" ({USAGE})"),
            );
        }
    };
    match writeln!(io.out, "{text}") {
        Ok(()) => Exit::Code(0),
        Err(_) => Exit::Code(1),
    }
}

fn fail(io: &mut Io<'_>, message: &str) -> Exit {
    let _written = writeln!(io.err, "{message}");
    Exit::Code(1)
}

fn measured(view: &Value) -> Option<PressureState> {
    serde_json::from_value(view.get("pressure")?.clone()).ok()?
}

fn status(env: &Env, json: bool, view: Option<&Value>) -> String {
    let meta = env.meta();
    let state = read_reclaim(&meta);
    let mut pressure = read_pressure(&meta);
    if let Some(held) = view.and_then(measured) {
        pressure.take_measured(&held);
    }
    if json {
        let mut value = serde_json::to_value(&state).unwrap_or_default();
        if let Some(object) = value.as_object_mut() {
            object.insert(
                "machine".to_owned(),
                serde_json::to_value(&pressure).unwrap_or_default(),
            );
        }
        return jsnum::pretty(value);
    }
    let mut lines: Vec<String> = state
        .streaks
        .iter()
        .map(|(ws, streak)| {
            format!(
                "{ws}: over CPU limit {}, over memory limit {} passes in a row",
                streak.cpu, streak.mem
            )
        })
        .collect();
    lines.extend(pressure.asleep.iter().map(|sleeper| {
        format!(
            "{}: asleep since {}: {}",
            sleeper.ws,
            iso(sleeper.since),
            sleeper.label.chars().take(80).collect::<String>()
        )
    }));
    lines.push(pressure.last.as_ref().map_or_else(
        || {
            view.map_or_else(
                || "machine: unknown (the server is not answering)",
                |_| "machine: not sampled yet",
            )
            .to_owned()
        },
        |sample| format!("machine: {}", machine_line(sample)),
    ));
    lines.join("\n")
}

fn resume(env: &Env) -> String {
    let Ok(runtime) = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
    else {
        return "nothing is asleep".to_owned();
    };
    let resumed = reclaim_run::resume_sleepers(&env.meta(), runtime.handle());
    if resumed.is_empty() {
        "nothing is asleep".to_owned()
    } else {
        format!("resumed {}", resumed.join(", "))
    }
}

/// One pass now: the text to print, or why it could not run.
fn apply(
    env: &Env,
    now_ms: u64,
    mode: Mode,
    (stored, machine, tops, providers): (Stored<'_>, Machine<'_>, Machine<'_>, Registry),
) -> Result<String, pass::Failure> {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|err| pass::Failure::from(format!("cannot start a runtime: {err}")))?;
    let Some(procs) = scan::list(&runtime) else {
        return Ok(OFF.to_owned());
    };
    let report = reclaim_run::run_reported(&reclaim_run::Pass {
        providers,
        root: &env.root,
        meta: &env.meta(),
        rt: runtime.handle(),
        procs: &procs,
        taken: None,
        previous: stored().as_ref(),
        held: machine().as_ref().and_then(measured).as_ref(),
        // the clock is whole milliseconds, well inside what a float holds exactly
        now: now_ms.to_string().parse().unwrap_or(0.0),
        tops: &crate::held_tops(tops),
        dry_run: mode.dry_run,
    })?;
    Ok(describe(&report, mode))
}

/// How a pass was asked for.
#[derive(Debug, Clone, Copy)]
struct Mode {
    dry_run: bool,
    json: bool,
}

fn describe(report: &RunReport, mode: Mode) -> String {
    let mut lines = Vec::new();
    if let Some(machine) = &report.machine {
        let acts: Vec<String> = machine.plan.actions.iter().map(describe_action).collect();
        let line = format!("machine: {}", machine_line(&machine.sample));
        lines.push(if acts.is_empty() {
            line
        } else {
            let note = if machine.dry_run {
                " (dry run: nothing done)"
            } else {
                ""
            };
            format!("{line}\n  {}{note}", acts.join("\n  "))
        });
    }
    let Some(reclaim) = &report.reclaim else {
        lines.push(OFF.to_owned());
        return lines.join("\n");
    };
    if mode.json {
        let reclaimed: Vec<_> = reclaim
            .reclaimed
            .iter()
            .map(|item| json!({"ws": item.ws, "reason": reason_of(reclaim, &item.ws), "pids": item.pids, "told": item.told}))
            .collect();
        let plan = json!({"state": reclaim.plan.state, "hogs": reclaim.plan.hogs});
        lines.push(jsnum::pretty(json!({"plan": plan, "reclaimed": reclaimed})));
    } else if reclaim.plan.hogs.is_empty() {
        lines.push("nothing to reclaim".to_owned());
    } else {
        lines.extend(reclaim.plan.hogs.iter().map(|hog| {
            format!(
                "{}: {} cpu {}% mem {}%, {} heavy trees{}",
                hog.ws,
                hog.reason.name(),
                hog.cpu_percent.round(),
                hog.mem_percent.round(),
                hog.roots.len(),
                if mode.dry_run {
                    " (dry run: nothing ended)"
                } else {
                    " ended"
                }
            )
        }));
    }
    lines.join("\n")
}

fn reason_of(report: &ob_machine::reclaim_pass::ReclaimReport, ws: &str) -> &'static str {
    report
        .plan
        .hogs
        .iter()
        .find(|hog| hog.ws == ws)
        .map_or("cpu", |hog| hog.reason.name())
}
