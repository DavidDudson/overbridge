//! The pieces of `root_layers_from`: the blocks it parses in order, and how the parsed root file is assembled and checked.

use serde_json::json;

use super::{
    ConfigError, Obj, Options, Problems, RootLayers, Value, not_false, parse_agent_gate,
    parse_agent_launch, parse_agent_roles, parse_bindings, parse_check_wake, parse_decorators,
    parse_gh_bulk, parse_logs, parse_native_tools, parse_perf, parse_prices, parse_reclaim,
    parse_request, parse_review_env, parse_timeouts, parse_watch, parse_working_hours,
    validate_config,
};

/// `finish`: the root layers and the JSON of the whole file, the parsed blocks first.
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
        check_classes,
        json: Value::Object(json),
    }
}

/// The blocks from `agent-gate` to `logs`, in the order the TypeScript parser reports their problems.
pub(super) fn parse_blocks(pred: &mut Problems, raw: &Obj, out: &mut Obj) {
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

    if let Some(path) = pred
        .string(raw, "tmux-conf", "", false)
        .filter(|func| !func.is_empty())
    {
        out.insert("tmuxConf".into(), path.into());
    }

    if let Some(val) = raw.get("bundled-mods")
        && !val.is_boolean()
    {
        pred.add("bundled-mods", "expected true or false");
    }

    out.insert("bundledMods".into(), not_false(raw, "bundled-mods").into());
    out.insert("prices".into(), parse_prices(pred, raw.get("prices")));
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
    out.insert("request".into(), parse_request(pred, raw.get("request")));
    out.insert("logs".into(), parse_logs(pred, raw.get("logs")));
}

const PTY_KEYS: &[&str] = &["scrollback-kib"];

/// `pty`: the scrollback each hosted terminal keeps; none when the block is absent or sets nothing.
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

/// The blocks from `working-hours` to `perf`.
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

/// Every layer of the root file passes the same check a repo's own file does.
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
        validate_config(Some(line), &format!("{file} (repos.{name})"), layer)?;
    }

    Ok(())
}
