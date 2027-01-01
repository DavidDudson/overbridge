use crate::layering::{AGENT_ROLES, without_roles};
use ob_shellview::Vocabulary;
use serde_json::json;

use crate::js::def;

use super::{
    ConfigError, Obj, Options, Problems, RootLayers, Value, not_false, parse_agent_gate,
    parse_agent_launch, parse_agent_roles, parse_bindings, parse_check_wake, parse_decorators,
    parse_gh_bulk, parse_logs, parse_native_tools, parse_perf, parse_prices, parse_reclaim,
    parse_repo_roles, parse_request, parse_review_env, parse_runner_rates, parse_timeouts,
    parse_watch, parse_working_hours, validate_config,
};

pub(super) fn assemble(
    file: &str,
    out: Obj,
    defaults: Option<Obj>,
    owners: Obj,
    repos: Obj,
) -> RootLayers {
    let check_classes = out.get("checkClasses").cloned().unwrap_or_default();
    let mut json = Obj::new();
    json.insert("file".into(), file.into());

    if let Some(data) = &defaults {
        json.insert("defaults".into(), Value::Object(data.clone()));
    }

    for (key_k, val) in out {
        json.insert(key_k, val);
    }

    json.insert("owners".into(), Value::Object(owners.clone()));
    json.insert("repos".into(), Value::Object(repos.clone()));

    RootLayers {
        file: file.into(),
        defaults,
        owners,
        repos,
        app_repos: Obj::new(),
        check_classes,
        json: Value::Object(json),
    }
}

/// In the order their problems are reported.
pub(super) fn parse_blocks(pred: &mut Problems, vocabulary: Vocabulary, raw: &Obj, out: &mut Obj) {
    out.insert(
        "agentGate".into(),
        parse_agent_gate(pred, raw.get("agent-gate")),
    );
    out.insert(
        "checkWake".into(),
        parse_check_wake(pred, raw.get("check-wake")),
    );
    out.insert(
        "nativeTools".into(),
        parse_native_tools(pred, raw.get("native-tools")),
    );
    out.insert(
        "agentLaunch".into(),
        parse_agent_launch(pred, raw.get("agent-launch")),
    );

    if let Some(roles) = parse_agent_roles(pred, raw.get("agent-roles")) {
        out.insert("agentRoles".into(), roles);
    }

    if let Some(dir) = pred
        .string(raw, "mods-dir", "", false)
        .filter(|data| !data.is_empty())
    {
        out.insert("modsDir".into(), dir.into());
    }

    match raw.get("editor") {
        None | Some(Value::Null) => {}
        Some(Value::String(command)) if !command.is_empty() => {
            out.insert("editor".into(), command.clone().into());
        }
        Some(_) => pred.add("editor", "expected a non-empty string"),
    }

    if let Some(val) = raw.get("bundled-mods")
        && !val.is_boolean()
    {
        pred.add("bundled-mods", "expected true or false");
    }

    out.insert("bundledMods".into(), not_false(raw, "bundled-mods").into());
    let off = pred.string_list(raw, "mods-off", "").unwrap_or_default();
    if !off.is_empty() {
        out.insert("modsOff".into(), off.into());
    }
    out.insert("prices".into(), parse_prices(pred, raw.get("prices")));
    // Absent unless set: the built-in rates live with the code that prices jobs.
    if let Some(rates) = def(raw, "runner-rates") {
        out.insert("runnerRates".into(), parse_runner_rates(pred, rates));
    }
    out.insert("timeouts".into(), parse_timeouts(pred, raw.get("timeouts")));
    out.insert(
        "watch".into(),
        parse_watch(pred, raw.get("watch"), &mut |pred, source| {
            pred.pattern_ok(source)
        }),
    );
    out.insert(
        "reviewEnv".into(),
        parse_review_env(pred, raw.get("review-env")),
    );
    out.insert("reclaim".into(), parse_reclaim(pred, raw.get("reclaim")));
    out.insert("ghBulk".into(), parse_gh_bulk(pred, raw.get("gh-bulk")));
    out.insert(
        "request".into(),
        parse_request(pred, vocabulary, raw.get("request")),
    );
    // Absent unless set: a question then never times out.
    if let Some(wait) = def(raw, "question-timeout") {
        match wait
            .as_str()
            .filter(|text| QUESTION_TIMEOUTS.contains(text))
        {
            Some(wait) => {
                out.insert("questionTimeout".into(), wait.into());
            }
            None => pred.add(
                "question-timeout",
                &format!("expected one of {}", QUESTION_TIMEOUTS.join(", ")),
            ),
        }
    }
    out.insert("logs".into(), parse_logs(pred, raw.get("logs")));
}

/// What Claude Code's `askUserQuestionTimeout` takes.
const QUESTION_TIMEOUTS: &[&str] = &["never", "60s", "5m", "10m"];

const PTY_KEYS: &[&str] = &["scrollback-kib"];

/// None when absent or setting nothing.
fn parse_pty(pred: &mut Problems, raw: Option<&Value>) -> Option<Value> {
    let raw = raw.filter(|result| !result.is_null())?;
    let Value::Object(raw) = raw else {
        pred.add(
            "pty",
            &format!("expected a mapping with {}", PTY_KEYS.join(", ")),
        );

        return None;
    };

    pred.unknown_keys(raw, PTY_KEYS, "pty");
    let kib = pred.positive_int(raw, "scrollback-kib", "pty", None)?;

    Some(json!({ "scrollbackKib": kib }))
}

pub(super) fn parse_more(pred: &mut Problems, raw: &Obj, out: &mut Obj) {
    if let Some(hours) = parse_working_hours(pred, raw.get("working-hours")) {
        out.insert("workingHours".into(), hours);
    }

    if let Some(decorators) = parse_decorators(pred, raw.get("decorators")) {
        out.insert("decorators".into(), decorators);
    }

    if let Some(bindings) = parse_bindings(pred, raw.get("bindings")) {
        out.insert("bindings".into(), bindings);
    }

    if let Some(pty) = parse_pty(pred, raw.get("pty")) {
        out.insert("pty".into(), pty);
    }

    out.insert("perf".into(), parse_perf(pred, raw));
}

/// Every layer passes the same check a repo's own file does.
pub(super) fn validate_layers(
    file: &str,
    defaults: Option<&Obj>,
    owners: &Obj,
    repos: &Obj,
) -> Result<(), ConfigError> {
    let layer = Options {
        partial: true,
        root: true,
    };

    if let Some(data) = defaults {
        validate_config(
            Some(&Value::Object(data.clone())),
            &format!("{file} (defaults)"),
            layer,
        )?;
    }

    for (owner, line) in owners {
        validate_config(Some(line), &format!("{file} (owners.{owner})"), layer)?;
    }

    for (name, line) in repos {
        let label = format!("{file} (repos.{name})");
        let mut pred = Problems::new(false);
        parse_repo_roles(&mut pred, line.get(AGENT_ROLES));
        pred.finish(&label)?;
        validate_config(Some(&without_roles(line)), &label, layer)?;
    }

    Ok(())
}
