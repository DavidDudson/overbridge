mod agent;
pub use agent::EFFORTS;
mod bindings;
mod blocks;
mod decorators;
mod hours;
mod limits;
mod machine;
mod notify;
mod pr_labels;

use self::agent::{
    parse_agent_gate, parse_agent_launch, parse_agent_roles, parse_agent_rules, parse_check_wake,
    parse_native_tools, parse_repo_roles,
};
use self::bindings::parse_bindings;
use self::blocks::{assemble, parse_blocks, parse_more, validate_layers};
use self::decorators::parse_decorators;
use self::hours::parse_working_hours;
use self::limits::{
    parse_gh_bulk, parse_guard, parse_perf, parse_prices, parse_runner_rates, parse_timeouts,
};
use self::machine::{parse_reclaim, parse_request, parse_review_env};
use self::notify::parse_watch;
use self::pr_labels::parse_pr_label_rules;
use crate::error::ConfigError;
use crate::js::{Json, Obj, def, js_keys, stringify};
use crate::layering::{AGENT_ROLES, overlay};
use crate::problems::Problems;
use crate::repo::{CONFIG_VERSION, Options, default_classes, validate_config};
use crate::root_classes::parse_classes;
use crate::root_logs::{default_logs, parse_logs};
use ob_shellview::Vocabulary;
use serde_json::{Value, json};

const ROOT_KEYS: &[&str] = &[
    "version",
    "max-workspaces",
    "defaults",
    "owners",
    "repos",
    "skill-extensions",
    "persona-dirs",
    "guard",
    "github-orgs",
    "priority-classes",
    "agent",
    "agent-rules",
    "pr-label-rules",
    "agent-launch",
    "agent-roles",
    "cpu-priority",
    "reap",
    "agent-gate",
    "mods-dir",
    "bundled-mods",
    "mods-off",
    "tmux-conf",
    "prices",
    "runner-rates",
    "perf",
    "timeouts",
    "watch",
    "review-env",
    "reclaim",
    "gh-bulk",
    "native-tools",
    "request",
    "question-timeout",
    "logs",
    "sidebar-run",
    "working-hours",
    "check-wake",
    "decorators",
    "bindings",
    "pty",
    "editor",
];

const AGENT_KINDS: &[&str] = &["claude"];

const WEBHOOK_EVENTS: &[&str] = &[
    "pull_request",
    "pull_request_review",
    "pull_request_review_comment",
    "issue_comment",
    "check_suite",
    "check_run",
    "push",
];

const DEFAULT_REQUIRE_CHECK_SCRIPTS: &[&str] = &[
    "build",
    "test",
    "lint",
    "typecheck",
    "e2e",
    "compile",
    "check",
    "verify",
    "ci",
    "tsc",
];

const DEFAULT_WATCH_BOTS: &[&str] = &[
    "^coderabbitai$",
    "^copilot-pull-request-reviewer$",
    "^claude$",
];

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RootLayers {
    pub(crate) file: String,
    pub(crate) defaults: Option<Obj>,
    pub(crate) owners: Obj,
    pub(crate) repos: Obj,
    /// `repos` of the app file, under `repos`.
    pub(crate) app_repos: Obj,
    pub(crate) check_classes: Value,
    json: Value,
}

impl RootLayers {
    /// As named in errors.
    #[must_use]
    pub fn file(&self) -> &str {
        &self.file
    }

    /// Camel-cased; a regular expression is `{ regex, flags }`.
    #[must_use]
    pub const fn to_json(&self) -> &Json {
        &self.json
    }

    /// [`Self::to_json`] with `repo`'s own `agent-roles` over the global ones, field by field: `config.yml`'s over the
    /// app file's.
    #[must_use]
    pub fn json_for_repo(&self, repo: Option<&str>) -> Json {
        let global = self.json.get("agentRoles").cloned();
        let roles = repo
            .into_iter()
            .flat_map(|name| [self.app_repos.get(name), self.repos.get(name)])
            .flatten()
            // each layer passed this parse when it loaded
            .filter_map(|layer| layer.get(AGENT_ROLES))
            .fold(None, |under, over| overlay(under.as_ref(), Some(over)))
            .and_then(|raw| parse_repo_roles(&mut Problems::new(false), Some(&raw)))
            .map_or_else(|| global.clone(), |roles| overlay(global.as_ref(), Some(&roles)));
        let mut json = self.json.clone();

        if let (Some(map), Some(roles)) = (json.as_object_mut(), roles) {
            map.insert("agentRoles".into(), roles);
        }

        json
    }

    /// `guard.requireCheck` is null until set here or by the root config: the default list is the providers'.
    #[must_use]
    pub fn with_require_check(mut self, programs: &[&str]) -> Self {
        if let Some(listed) = self.json.pointer_mut("/guard/requireCheck")
            && listed.is_null()
        {
            *listed = json!(programs);
        }

        self
    }

    /// The `checkQueue.classes` every resolved config carries.
    #[must_use]
    pub const fn check_classes(&self) -> &Json {
        &self.check_classes
    }
}

fn regex_value(source: &str, flags: &str) -> Value {
    json!({ "regex": crate::js::regex_source(source), "flags": flags })
}

fn default_root() -> Obj {
    let mut opts = Obj::new();
    let mut put = |key_k: &str, val: Value| {
        opts.insert(key_k.into(), val);
    };

    put("owners", json!({}));
    put("repos", json!({}));
    put("skillExtensions", json!([]));
    put("personaDirs", json!([]));
    put(
        "guard",
        json!({ "readPaths": [], "readRootConfig": true, "browserMcp": false, "deny": [], "requireCheck": null, "requireCheckScripts": DEFAULT_REQUIRE_CHECK_SCRIPTS }),
    );
    put("githubOrgs", json!([]));
    put("checkClasses", default_classes());
    put("agent", "claude".into());
    put("agentRules", json!([]));
    put("cpuPriority", true.into());
    put("reap", true.into());
    put("agentGate", default_agent_gate());
    put("checkWake", default_check_wake());
    put("agentLaunch", json!({}));
    put("bundledMods", true.into());
    put("prices", json!({}));
    put(
        "perf",
        json!({ "idleDays": 7, "liveExport": true, "usageIntervalSeconds": 60 }),
    );
    put("logs", default_logs());
    put("timeouts", default_timeouts());
    put("watch", default_watch());
    put("reviewEnv", default_review_env());
    put("reclaim", default_reclaim());
    put("ghBulk", default_gh_bulk());
    put("nativeTools", json!({ "mode": "ban", "allow": [] }));
    put("request", default_request());
    opts
}

fn default_agent_gate() -> Value {
    json!({ "enabled": true, "maxRunning": 6, "maxCpuPercent": 85, "waitSeconds": 600 })
}

fn default_check_wake() -> Value {
    json!({ "enabled": true, "agentWaitSeconds": 30, "iceboxAfterMinutes": 10 })
}

fn default_timeouts() -> Value {
    json!({ "pass": 120, "job": 600, "refresh": 180, "gh": 60, "git": 30, "query": 15 })
}

fn default_webhooks() -> Value {
    json!({ "enabled": true, "port": 47821, "secretEnv": "OVERBRIDGE_WEBHOOK_SECRET", "secretCommand": [], "maxBodyKb": 256, "events": WEBHOOK_EVENTS })
}

fn default_watch() -> Value {
    json!({
        "enabled": true, "idleMinutes": 10, "localReviewIdleMinutes": 30,
        "bots": DEFAULT_WATCH_BOTS.iter().map(|second| regex_value(second, "i")).collect::<Vec<_>>(),
        "nudge": true, "nudgeCooldownMinutes": 30, "nudgeMax": 3, "nudgeThaw": false, "draftHoldHours": 24,
        "skipMainRed": true, "conditionalPoll": true, "landedRefresh": true, "reconcileMinutes": 5, "webhooks": default_webhooks(),
    })
}

fn default_review_env() -> Value {
    json!({ "enabled": false, "maxActive": 3, "includeTeams": false })
}

fn default_machine() -> Value {
    json!({ "enabled": true, "dryRun": false, "cpuLimit": 90, "memoryPercent": 92, "memoryCritical": 97, "swapRate": 500, "psiMemory": 25, "psiCpu": 0, "samples": 3, "clearSamples": 4, "cooldownSeconds": 60, "sleepMaxSeconds": 600, "pause": true, "pauseDieSeconds": 3600, "minShare": 3, "protect": [] })
}

fn default_reclaim() -> Value {
    json!({ "enabled": true, "cpuPercent": 80, "memoryPercent": 80, "samples": 3, "graceSeconds": 5, "machine": default_machine() })
}

fn default_gh_bulk() -> Value {
    json!({ "enabled": true, "metaTtlSeconds": 600, "metaStaleSeconds": 3600, "stateTtlSeconds": 20, "stateSettledTtlSeconds": 120, "searchTtlSeconds": 120, "missingTtlSeconds": 60, "immutableTtlSeconds": 0, "lowRemaining": 300, "maxEntries": 5000, "nudge": true, "windowSeconds": 120 })
}

fn default_request() -> Value {
    json!({ "enabled": true, "allow": [], "env": [], "maxPending": 3, "expirySeconds": 600, "timeoutSeconds": 120, "maxPerHour": 20, "outputBytes": 65_536, "grantHours": 12, "prompts": false, "promptTimeoutSeconds": 300 })
}

fn not_false(obj: &Obj, key: &str) -> bool {
    obj.get(key) != Some(&Value::Bool(false))
}

/// Null counts as set.
fn check_bool(pred: &mut Problems, obj: &Obj, key: &str, path: &str) {
    if let Some(val) = obj.get(key)
        && !val.is_boolean()
    {
        pred.add(&format!("{path}.{key}"), "expected true or false");
    }
}

fn unwrap_or<Item>(value: Option<Item>, fallback: Item) -> Item {
    value.unwrap_or(fallback)
}

/// `false` turns a block off; null or unset is the default. A non-mapping is a problem worded with `expected`.
enum Block<'a> {
    Off,
    Default,
    Map(&'a Obj),
}

fn block<'a>(pred: &mut Problems, raw: Option<&'a Value>, path: &str, expected: &str) -> Block<'a> {
    match raw {
        Some(Value::Bool(false)) => Block::Off,
        None | Some(Value::Null) => Block::Default,
        Some(Value::Object(opts)) => Block::Map(opts),
        Some(_) => {
            pred.add(path, expected);

            Block::Default
        }
    }
}

const LAYER_NOT_A_MAPPING: &str = "expected a mapping in overbridge.yml's format";

/// A mapping, or null for none.
fn layer_map(pred: &mut Problems, raw: &Obj, key: &str, expected: &str, lower: bool) -> Obj {
    let mut out = Obj::new();
    let Some(val) = def(raw, key) else { return out };
    let Value::Object(layers) = val else {
        pred.add(key, expected);

        return out;
    };

    for name in js_keys(layers) {
        match &layers[name.as_str()] {
            layer @ Value::Object(_) => {
                out.insert(
                    if lower {
                        name.to_lowercase()
                    } else {
                        name.clone()
                    },
                    layer.clone(),
                );
            }
            Value::Null => {}
            Value::Bool(_) | Value::Number(_) | Value::String(_) | Value::Array(_) => {
                pred.add(&format!("{key}.{name}"), LAYER_NOT_A_MAPPING);
            }
        }
    }

    out
}

/// `file` names the file in errors. Every layer is validated with [`validate_config`].
///
/// # Errors
/// [`ConfigError::Rejected`] with the validation message, or [`ConfigError::Defer`].
pub fn root_layers_from(
    raw: Option<&Json>,
    file: &str,
    vocabulary: Vocabulary,
) -> Result<RootLayers, ConfigError> {
    let mut out = default_root();
    let mut defaults: Option<Obj> = None;
    let Some(raw) = raw.filter(|result| !result.is_null()) else {
        return Ok(assemble(file, out, None, Obj::new(), Obj::new()));
    };
    let Value::Object(raw) = raw else {
        return Err(ConfigError::Rejected(format!(
            "{file}: expected a mapping at the top level"
        )));
    };
    let mut pred = Problems::new(false);

    // `mux` was a section: accept it without listing it among the keys to use.
    let mut listed = raw.clone();
    listed.retain(|key, _| key != "mux");
    pred.unknown_keys(&listed, &root_keys(pred.next_major), "");

    if let Some(val) = raw.get("version")
        && val.as_i64() != Some(CONFIG_VERSION)
    {
        pred.add(
            "version",
            &format!(
                "unsupported version {} (this overbridge reads version {CONFIG_VERSION})",
                stringify(val)
            ),
        );
    }

    match def(raw, "defaults") {
        None => {}
        Some(Value::Object(data)) => defaults = Some(data.clone()),
        Some(_) => pred.add("defaults", "expected a mapping in overbridge.yml's format"),
    }

    let owners = layer_map(
        &mut pred,
        raw,
        "owners",
        "expected a mapping of GitHub owner to settings",
        true,
    );
    let repos = layer_map(
        &mut pred,
        raw,
        "repos",
        "expected a mapping of repo name to settings",
        false,
    );

    let classes = parse_root_agent_settings(&mut pred, raw, &mut out);

    parse_blocks(&mut pred, vocabulary, raw, &mut out);
    parse_more(&mut pred, raw, &mut out);

    if let Some(classes) = classes.filter(|ch| !ch.is_empty()) {
        out.insert("checkClasses".into(), Value::Array(classes));
    }

    out.insert("guard".into(), parse_guard(&mut pred, raw));
    pred.finish(file)?;
    validate_layers(file, defaults.as_ref(), &owners, &repos)?;

    Ok(assemble(file, out, defaults, owners, repos))
}

/// The next major refuses `logs` and `sidebar-run`, which nothing reads.
fn root_keys(next_major: bool) -> Vec<&'static str> {
    ROOT_KEYS
        .iter()
        .copied()
        .filter(|key| !next_major || !["logs", "sidebar-run"].contains(key))
        .collect()
}

/// `max-workspaces` is kept only when set: unset reads as `dynamic`.
fn parse_max_workspaces(pred: &mut Problems, raw: &Obj, out: &mut Obj) {
    let Some(val) = def(raw, "max-workspaces") else {
        return;
    };
    let valid = matches!(val.as_str(), Some("dynamic" | "off"))
        || val.as_u64().is_some_and(|count| count > 0);

    if valid {
        out.insert("maxWorkspaces".into(), val.clone());
    } else {
        pred.add(
            "max-workspaces",
            "expected dynamic, off or a positive integer",
        );
    }
}

/// Returns the priority classes.
fn parse_root_agent_settings(pred: &mut Problems, raw: &Obj, out: &mut Obj) -> Option<Vec<Value>> {
    out.insert(
        "skillExtensions".into(),
        json!(
            pred.string_list(raw, "skill-extensions", "")
                .unwrap_or_default()
        ),
    );
    out.insert(
        "personaDirs".into(),
        json!(
            pred.string_list(raw, "persona-dirs", "")
                .unwrap_or_default()
        ),
    );
    out.insert(
        "githubOrgs".into(),
        json!(pred.string_list(raw, "github-orgs", "").unwrap_or_default()),
    );
    parse_max_workspaces(pred, raw, out);
    let classes = parse_classes(pred, raw);
    let agent_text = pred.string(raw, "agent", "", false);
    out.insert(
        "agent".into(),
        pred.one_of(agent_text.as_deref(), AGENT_KINDS, "agent")
            .unwrap_or("claude")
            .into(),
    );
    out.insert(
        "agentRules".into(),
        Value::Array(parse_agent_rules(pred, raw.get("agent-rules"))),
    );
    let label_rules = parse_pr_label_rules(pred, raw.get("pr-label-rules"));

    if !label_rules.is_empty() {
        out.insert("prLabelRules".into(), Value::Array(label_rules));
    }

    for (key, field) in [("cpu-priority", "cpuPriority"), ("reap", "reap")] {
        if let Some(val) = raw.get(key)
            && !val.is_boolean()
        {
            pred.add(key, "expected true or false");
        }

        out.insert(field.into(), not_false(raw, key).into());
    }

    classes
}

#[cfg(test)]
mod tests {
    use super::root_keys;

    #[test]
    fn only_the_next_major_drops_the_unread_blocks() {
        for (next_major, key, want) in [
            (false, "logs", true),
            (true, "logs", false),
            (false, "sidebar-run", true),
            (true, "sidebar-run", false),
        ] {
            assert_eq!(
                root_keys(next_major).contains(&key),
                want,
                "{key} {next_major}"
            );
        }
    }
}
