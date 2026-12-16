//! `rootLayersFrom`: the root `config.yml`, checked block by block with the TypeScript error text.

#![allow(
    clippy::indexing_slicing,
    reason = "these values are objects this module built or just matched, so a key it indexes exists"
)]

use crate::error::ConfigError;
use crate::js::{
    Json, Obj, def, fmt_num, js_keys, num_json, number_with_unit, stringify, to_js_string, whole,
};
use crate::problems::Problems;
use crate::repo::{CONFIG_VERSION, Options, default_classes, validate_config};
use serde_json::{Value, json};

const ROOT_KEYS: &[&str] = &[
    "version",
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
    "agent-launch",
    "cpu-priority",
    "reap",
    "agent-gate",
    "mods-dir",
    "bundled-mods",
    "tmux-conf",
    "prices",
    "perf",
    "timeouts",
    "watch",
    "review-env",
    "reclaim",
    "gh-bulk",
    "native-tools",
    "request",
    "logs",
    "working-hours",
    "check-wake",
    "rust",
    "decorators",
    "bindings",
];
/// The panes a key binding can live in (`BINDING_PANES` in `src/binding-types.ts`).
const BINDING_PANES: &[&str] = &["sidebar", "tickets", "prs"];
/// The keys of one binding.
const BINDING_FIELDS: &[&str] = &["label", "run", "send", "prompt", "to"];
const AGENT_KINDS: &[&str] = &["claude", "agy"];
const AGENT_GATE_KEYS: &[&str] = &["max-running", "max-cpu-percent", "wait-seconds"];
const CHECK_WAKE_KEYS: &[&str] = &["agent-wait-seconds", "icebox-after-minutes"];
const DECORATOR_KEYS: &[&str] = &[
    "id",
    "run",
    "timeout-seconds",
    "refresh-seconds",
    "groups",
    "lists",
];
const DECORATOR_LISTS: &[&str] = &["workspaces", "tickets", "prs"];
const DEFAULT_DECORATOR_TIMEOUT_SECONDS: i64 = 10;
const MAX_DECORATOR_TIMEOUT_SECONDS: f64 = 120.0;
const DEFAULT_DECORATOR_REFRESH_SECONDS: i64 = 60;
const PRICE_KEYS: &[&str] = &[
    "input",
    "output",
    "cache-write-5m",
    "cache-write-1h",
    "cache-read",
];
const TIMEOUT_KEYS: &[&str] = &[
    "pass-seconds",
    "job-seconds",
    "refresh-seconds",
    "gh-seconds",
    "git-seconds",
    "query-seconds",
];
const LOGS_KEYS: &[&str] = &["level", "max-size", "max-files", "max-total", "max-age"];
const LOG_LEVELS: &[&str] = &["error", "warn", "info", "debug"];
const PERF_KEYS: &[&str] = &["idle-days", "live-export", "usage-interval-seconds"];
const WATCH_KEYS: &[&str] = &[
    "enabled",
    "idle-minutes",
    "local-review",
    "local-review-idle-minutes",
    "bots",
    "nudge",
    "nudge-cooldown-minutes",
    "nudge-max",
    "nudge-thaw",
    "draft-hold-hours",
    "skip-main-red",
    "conditional-poll",
    "reconcile-minutes",
    "webhooks",
];
const WEBHOOK_EVENTS: &[&str] = &[
    "pull_request",
    "pull_request_review",
    "pull_request_review_comment",
    "issue_comment",
    "check_suite",
    "check_run",
    "push",
];
const WEBHOOK_KEYS: &[&str] = &[
    "enabled",
    "port",
    "secret-env",
    "secret-command",
    "max-body-kb",
    "events",
];
const REQUEST_KEYS: &[&str] = &[
    "enabled",
    "allow",
    "env",
    "max-pending",
    "expiry-seconds",
    "timeout-seconds",
    "max-per-hour",
    "output-bytes",
    "grant-hours",
    "prompts",
    "prompt-timeout-seconds",
];
const RECLAIM_KEYS: &[&str] = &[
    "enabled",
    "cpu-percent",
    "memory-percent",
    "samples",
    "grace-seconds",
    "machine",
];
const MACHINE_KEYS: &[&str] = &[
    "enabled",
    "dry-run",
    "cpu-limit",
    "memory-percent",
    "memory-critical",
    "swap-rate",
    "psi-memory",
    "psi-cpu",
    "samples",
    "clear-samples",
    "cooldown-seconds",
    "sleep-max-seconds",
    "pause",
    "pause-die-seconds",
    "min-share",
    "protect",
];
const REVIEW_ENV_KEYS: &[&str] = &["enabled", "max-active", "include-teams"];
const GH_BULK_KEYS: &[&str] = &[
    "enabled",
    "meta-ttl-seconds",
    "meta-stale-seconds",
    "state-ttl-seconds",
    "state-settled-ttl-seconds",
    "search-ttl-seconds",
    "missing-ttl-seconds",
    "immutable-ttl-seconds",
    "low-remaining",
    "max-entries",
    "nudge",
    "window-seconds",
];
const NATIVE_TOOLS_KEYS: &[&str] = &["mode", "allow"];
const NATIVE_MODES: &[&str] = &["off", "nudge", "ban"];
const RUST_SURFACES: &[&str] = &["hook", "mcp", "cli", "server"];
const RUST_MODES: &[&str] = &["off", "shadow", "on"];
const GUARD_KEYS: &[&str] = &[
    "read-paths",
    "read-root-config",
    "deny",
    "require-check",
    "require-check-scripts",
];
const WORKING_HOURS_KEYS: &[&str] = &["days", "start", "end", "breaks"];
const BREAK_KEYS: &[&str] = &["start", "end"];
const WEEKDAYS: &[&str] = &["sun", "mon", "tue", "wed", "thu", "fri", "sat"];
const RULE_CRITERIA: &[&str] = &["priority", "labels", "parent"];
const DEFAULT_REQUIRE_CHECK: &[&str] = &[
    "tsc",
    "vue-tsc",
    "eslint",
    "oxlint",
    "vitest",
    "jest",
    "nx",
    "playwright",
    "ng",
    "ngc",
    "ng-packagr",
    "karma",
    "cypress",
    "webpack",
    "vite",
    "esbuild",
    "rollup",
    "rspack",
    "turbo",
    "storybook",
    "bun test",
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
const MB: f64 = 1_048_576.0;
const DAY_MS: f64 = 86_400_000.0;
const MIN_WORKSPACE_NICE: f64 = 1.0;
const MAX_NICE: f64 = 19.0;

/// The root config's layers: what `RootLayers` is in `src/project-config.ts`, as the JSON the TypeScript side produces.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RootLayers {
    pub(crate) file: String,
    pub(crate) defaults: Option<Obj>,
    pub(crate) owners: Obj,
    pub(crate) repos: Obj,
    pub(crate) check_classes: Value,
    json: Value,
}

impl RootLayers {
    /// The file the layers came from, as named in errors.
    #[must_use]
    pub fn file(&self) -> &str {
        &self.file
    }

    /// Every layer and setting, camel-cased as in TypeScript; a regular expression is `{ regex, flags }`.
    #[must_use]
    pub const fn to_json(&self) -> &Json {
        &self.json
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
    let mut other = Obj::new();
    let mut put = |key_k: &str, val: Value| {
        other.insert(key_k.into(), val);
    };

    put("owners", json!({}));
    put("repos", json!({}));
    put("skillExtensions", json!([]));
    put("personaDirs", json!([]));
    put(
        "guard",
        json!({ "readPaths": [], "readRootConfig": true, "deny": [], "requireCheck": DEFAULT_REQUIRE_CHECK, "requireCheckScripts": DEFAULT_REQUIRE_CHECK_SCRIPTS }),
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
    put("rust", default_rust());
    other
}

fn default_rust() -> Value {
    json!({ "hook": "on", "mcp": "on", "cli": "on", "server": "on" })
}

fn default_agent_gate() -> Value {
    json!({ "enabled": true, "maxRunning": 6, "maxCpuPercent": 85, "waitSeconds": 600 })
}

fn default_check_wake() -> Value {
    json!({ "enabled": true, "agentWaitSeconds": 30, "iceboxAfterMinutes": 10 })
}

fn default_logs() -> Value {
    json!({ "level": "info", "maxSize": 5 * 1_048_576, "maxFiles": 5, "maxTotal": 200 * 1_048_576, "maxAge": 14 * 86_400_000_i64 })
}

fn default_timeouts() -> Value {
    json!({ "pass": 120, "job": 600, "refresh": 180, "gh": 60, "git": 30, "query": 15 })
}

fn default_webhooks() -> Value {
    json!({ "enabled": false, "port": 47821, "secretEnv": "OVERBRIDGE_WEBHOOK_SECRET", "secretCommand": [], "maxBodyKb": 256, "events": WEBHOOK_EVENTS })
}

fn default_watch() -> Value {
    json!({
        "enabled": true, "idleMinutes": 10, "localReview": true, "localReviewIdleMinutes": 30,
        "bots": DEFAULT_WATCH_BOTS.iter().map(|right| regex_value(right, "i")).collect::<Vec<_>>(),
        "nudge": true, "nudgeCooldownMinutes": 30, "nudgeMax": 3, "nudgeThaw": false, "draftHoldHours": 24,
        "skipMainRed": true, "conditionalPoll": true, "reconcileMinutes": 5, "webhooks": default_webhooks(),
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

/// `raw[key] !== false`.
fn not_false(obj: &Obj, key: &str) -> bool {
    obj.get(key) != Some(&Value::Bool(false))
}

/// `raw[key] !== undefined && !isBoolean(raw[key])` is a problem: null counts as set.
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
        Some(Value::Object(other)) => Block::Map(other),
        Some(_) => {
            pred.add(path, expected);

            Block::Default
        }
    }
}

fn parse_classes(pred: &mut Problems, raw: &Obj) -> Option<Vec<Value>> {
    let list = def(raw, "priority-classes")?;
    let Value::Array(list) = list else {
        pred.add(
            "priority-classes",
            "expected a non-empty list of { name, icon, default? }, highest first",
        );

        return None;
    };

    if list.is_empty() {
        pred.add(
            "priority-classes",
            "expected a non-empty list of { name, icon, default? }, highest first",
        );

        return None;
    }

    let mut classes: Vec<Obj> = Vec::new();

    for (idx, entry) in list.iter().enumerate() {
        let at = format!("priority-classes[{idx}]");
        let Value::Object(entry) = entry else {
            pred.add(&at, "expected a mapping with name and icon");

            continue;
        };

        pred.unknown_keys(
            entry,
            &["name", "icon", "default", "nice", "background"],
            &at,
        );
        let name = pred.string(entry, "name", &at, true);
        let icon = pred.string(entry, "icon", &at, true);

        for key in ["default", "background"] {
            if let Some(val) = entry.get(key)
                && !val.is_boolean()
            {
                pred.add(&format!("{at}.{key}"), "expected true or false");
            }
        }

        let nice = entry.get("nice");
        let nice_ok = nice
            .and_then(whole)
            .filter(|count_n| (MIN_WORKSPACE_NICE..=MAX_NICE).contains(count_n));

        if let Some(nice) = nice
            && nice_ok.is_none()
        {
            pred.add(&format!("{at}.nice"), &format!("expected a whole number from {} to {} (0 belongs to the multiplexer and the sidebars), got {}", fmt_num(MIN_WORKSPACE_NICE), fmt_num(MAX_NICE), stringify(nice)));
        }

        let (Some(name), Some(icon)) = (name, icon) else {
            continue;
        };
        let mut cls = Obj::new();
        cls.insert("name".into(), name.into());
        cls.insert("icon".into(), icon.into());

        if entry.get("default") == Some(&Value::Bool(true)) {
            cls.insert("default".into(), true.into());
        }

        if let Some(count_n) = nice_ok {
            cls.insert("nice".into(), num_json(count_n));
        }

        if entry.get("background") == Some(&Value::Bool(true)) {
            cls.insert("background".into(), true.into());
        }

        classes.push(cls);
    }

    let names: Vec<&str> = classes
        .iter()
        .map(|ch| ch["name"].as_str().unwrap_or_default())
        .collect();

    for (idx, count_n) in names.iter().enumerate() {
        if names.iter().position(|elem| elem == count_n) != Some(idx) {
            pred.add(
                "priority-classes",
                &format!("\"{count_n}\" is listed twice"),
            );
        }
    }

    if classes
        .iter()
        .filter(|ch| ch.contains_key("default"))
        .count()
        > 1
    {
        pred.add("priority-classes", "only one class can be the default");
    }

    Some(classes.into_iter().map(Value::Object).collect())
}

fn parse_agent_rules(pred: &mut Problems, raw: Option<&Value>) -> Vec<Value> {
    let Some(raw) = raw.filter(|res| !res.is_null()) else {
        return Vec::new();
    };
    let Value::Array(raw) = raw else {
        pred.add(
            "agent-rules",
            "expected a list of { agent, priority, labels, parent }",
        );

        return Vec::new();
    };
    let mut out = Vec::new();

    for (idx, entry) in raw.iter().enumerate() {
        let at = format!("agent-rules[{idx}]");
        let Value::Object(entry) = entry else {
            pred.add(
                &at,
                "expected a mapping with agent and at least one of priority, labels, parent",
            );

            continue;
        };
        let mut allowed = vec!["agent"];
        allowed.extend(RULE_CRITERIA);
        pred.unknown_keys(entry, &allowed, &at);
        let agent_text = pred.string(entry, "agent", &at, true);
        let agent = pred.one_of(agent_text.as_deref(), AGENT_KINDS, &format!("{at}.agent"));
        let priority = pred.string_list(entry, "priority", &at).unwrap_or_default();
        let labels = pred.string_list(entry, "labels", &at).unwrap_or_default();
        let parent = pred.string_list(entry, "parent", &at).unwrap_or_default();

        for (jdx, id) in parent.iter().enumerate() {
            let item = id.trim();
            let digits = item.strip_prefix('#').unwrap_or(item);

            if !digits.is_empty() && digits.bytes().all(|right| right.is_ascii_digit()) {
                pred.add(&format!("{at}.parent[{jdx}]"), &format!("\"{id}\" names no repo; write a GitHub issue as owner/repo#{digits}, since the rules apply to every repo"));
            }
        }

        if priority.is_empty() && labels.is_empty() && parent.is_empty() {
            pred.add(
                &at,
                &format!(
                    "set at least one of {}; the top-level agent is the default for every item",
                    RULE_CRITERIA.join(", ")
                ),
            );

            continue;
        }

        if let Some(agent) = agent {
            out.push(
                json!({ "agent": agent, "priority": priority, "labels": labels, "parent": parent }),
            );
        }
    }

    out
}

fn parse_agent_gate(pred: &mut Problems, raw: Option<&Value>) -> Value {
    match block(
        pred,
        raw,
        "agent-gate",
        &format!(
            "expected false or a mapping with {}",
            AGENT_GATE_KEYS.join(", ")
        ),
    ) {
        Block::Off => {
            let mut data = default_agent_gate();
            data["enabled"] = false.into();

            data
        }
        Block::Default => default_agent_gate(),
        Block::Map(raw) => {
            pred.unknown_keys(raw, AGENT_GATE_KEYS, "agent-gate");
            let max_running = pred.positive_int(raw, "max-running", "agent-gate", None);
            let cpu = pred.positive_int(raw, "max-cpu-percent", "agent-gate", None);
            let wait = pred.positive_int(raw, "wait-seconds", "agent-gate", None);

            json!({ "enabled": true, "maxRunning": unwrap_or(max_running, 6), "maxCpuPercent": unwrap_or(cpu, 85), "waitSeconds": unwrap_or(wait, 600) })
        }
    }
}

fn parse_check_wake(pred: &mut Problems, raw: Option<&Value>) -> Value {
    match block(
        pred,
        raw,
        "check-wake",
        &format!(
            "expected false or a mapping with {}",
            CHECK_WAKE_KEYS.join(", ")
        ),
    ) {
        Block::Off => {
            let mut data = default_check_wake();
            data["enabled"] = false.into();

            data
        }
        Block::Default => default_check_wake(),
        Block::Map(raw) => {
            pred.unknown_keys(raw, CHECK_WAKE_KEYS, "check-wake");
            let wait = pred.positive_int(raw, "agent-wait-seconds", "check-wake", None);
            let icebox = if raw.get("icebox-after-minutes") == Some(&Value::Bool(false)) {
                0
            } else {
                unwrap_or(
                    pred.positive_int(raw, "icebox-after-minutes", "check-wake", None),
                    10,
                )
            };

            json!({ "enabled": true, "agentWaitSeconds": unwrap_or(wait, 30), "iceboxAfterMinutes": icebox })
        }
    }
}

fn parse_native_tools(pred: &mut Problems, raw: Option<&Value>) -> Value {
    let default = json!({ "mode": "ban", "allow": [] });

    match block(
        pred,
        raw,
        "native-tools",
        &format!(
            "expected false or a mapping with {}",
            NATIVE_TOOLS_KEYS.join(", ")
        ),
    ) {
        Block::Off => json!({ "mode": "off", "allow": [] }),
        Block::Default => default,
        Block::Map(raw) => {
            pred.unknown_keys(raw, NATIVE_TOOLS_KEYS, "native-tools");
            let text = pred.string(raw, "mode", "native-tools", false);
            let mode = pred
                .one_of(text.as_deref(), NATIVE_MODES, "native-tools.mode")
                .unwrap_or("ban");
            let allow = pred
                .string_list(raw, "allow", "native-tools")
                .unwrap_or_default();

            json!({ "mode": mode, "allow": allow })
        }
    }
}

fn parse_rust(pred: &mut Problems, raw: Option<&Value>) -> Value {
    let mut out = default_rust();
    let Some(raw) = raw.filter(|res| !res.is_null()) else {
        return out;
    };
    let Value::Object(raw) = raw else {
        pred.add(
            "rust",
            &format!("expected a mapping with {}", RUST_SURFACES.join(", ")),
        );

        return out;
    };
    pred.unknown_keys(raw, RUST_SURFACES, "rust");

    for surface in RUST_SURFACES {
        let text = pred.string(raw, surface, "rust", false);
        let key = format!("rust.{surface}");

        if let Some(mode) = pred.one_of(text.as_deref(), RUST_MODES, &key)
            && let Some(slot) = out.get_mut(*surface)
        {
            *slot = mode.into();
        }
    }

    out
}

/// `parseDecorators`: the root `decorators` list, `None` when it is absent or names none.
/// An entry with a problem is left out and the problem reported, with the TypeScript text.
fn parse_decorators(pred: &mut Problems, raw: Option<&Value>) -> Option<Value> {
    let list = raw.filter(|val| !val.is_null())?;
    let Value::Array(list) = list else {
        pred.add(
            "decorators",
            "expected a list of { id, run, timeout-seconds?, refresh-seconds?, groups?, lists? }",
        );

        return None;
    };
    let mut seen: Vec<String> = Vec::new();
    let mut out: Vec<Value> = Vec::new();

    for (idx, entry) in list.iter().enumerate() {
        let at = format!("decorators[{idx}]");
        let Value::Object(entry) = entry else {
            pred.add(&at, "expected a mapping with id and run");

            continue;
        };

        pred.unknown_keys(entry, DECORATOR_KEYS, &at);
        let id = pred.string(entry, "id", &at, true);
        let run = pred.string(entry, "run", &at, true);
        let timeout = pred
            .positive_int(
                entry,
                "timeout-seconds",
                &at,
                Some(MAX_DECORATOR_TIMEOUT_SECONDS),
            )
            .unwrap_or(DEFAULT_DECORATOR_TIMEOUT_SECONDS);
        let refresh = pred
            .positive_int(entry, "refresh-seconds", &at, None)
            .unwrap_or(DEFAULT_DECORATOR_REFRESH_SECONDS);
        let groups = pred.string_list(entry, "groups", &at);
        let listed = pred.string_list(entry, "lists", &at);
        let lists = decorator_lists(pred, listed, &at);

        let (Some(id), Some(run)) = (id, run) else {
            continue;
        };
        let mut chars = id.chars();
        let first = chars.next().is_some_and(|ch| ch.is_ascii_alphanumeric());
        let rest = chars.all(|ch| ch.is_ascii_alphanumeric() || ".-_".contains(ch));

        if !(first && rest) {
            pred.add(&format!("{at}.id"), &format!("expected letters, digits, '.', '_' or '-', starting with a letter or digit (got {})", stringify(&Value::String(id))));

            continue;
        }

        if seen.contains(&id) {
            pred.add(
                &format!("{at}.id"),
                &format!("'{id}' is already the id of another decorator"),
            );

            continue;
        }

        seen.push(id.clone());
        let mut spec = Obj::new();
        spec.insert("id".into(), id.into());
        spec.insert("run".into(), run.into());
        spec.insert("timeoutSeconds".into(), timeout.into());
        spec.insert("refreshSeconds".into(), refresh.into());

        if let Some(groups) = groups.filter(|group| !group.is_empty()) {
            spec.insert("groups".into(), json!(groups));
        }

        if let Some(lists) = lists {
            spec.insert("lists".into(), json!(lists));
        }

        out.push(Value::Object(spec));
    }

    (!out.is_empty()).then_some(Value::Array(out))
}

/// A decorator's `lists`: each one of `DECORATOR_LISTS`, once, and at least one; `None` (the default) when unset or wrong.
fn decorator_lists(pred: &mut Problems, raw: Option<Vec<String>>, at: &str) -> Option<Vec<String>> {
    let raw = raw?;

    if raw.is_empty() {
        pred.add(
            &format!("{at}.lists"),
            &format!("expected at least one of {}", DECORATOR_LISTS.join(", ")),
        );

        return None;
    }

    let mut lists: Vec<String> = Vec::new();

    for name in &raw {
        if !DECORATOR_LISTS.contains(&name.as_str()) {
            pred.add(
                &format!("{at}.lists"),
                &format!(
                    "expected {} (got {})",
                    DECORATOR_LISTS.join(", "),
                    stringify(&Value::String(name.clone()))
                ),
            );
        } else if lists.contains(name) {
            pred.add(&format!("{at}.lists"), &format!("'{name}' is listed twice"));
        } else {
            lists.push(name.clone());
        }
    }

    (lists.len() == raw.len()).then_some(lists)
}

fn env_name_fault(name: &str) -> Option<String> {
    let mut chars = name.chars();
    let valid = chars
        .next()
        .is_some_and(|ch| ch.is_ascii_alphabetic() || ch == '_')
        && chars.all(|ch| ch.is_ascii_alphanumeric() || ch == '_');

    if !valid {
        return Some(
            "expected a name made of letters, digits and _, not starting with a digit".into(),
        );
    }

    name.starts_with("OVERBRIDGE_")
        .then(|| "OVERBRIDGE_* variables are set by overbridge".into())
}

fn parse_agent_launch(pred: &mut Problems, raw: Option<&Value>) -> Value {
    let Some(raw) = raw.filter(|res| !res.is_null()) else {
        return json!({});
    };
    let Value::Object(raw) = raw else {
        pred.add(
            "agent-launch",
            &format!(
                "expected a mapping of agent ({}) to env and args",
                AGENT_KINDS.join(", ")
            ),
        );

        return json!({});
    };

    pred.unknown_keys(raw, AGENT_KINDS, "agent-launch");
    let mut out = Obj::new();

    for kind in AGENT_KINDS {
        let Some(layer) = def(raw, kind) else {
            continue;
        };
        let at = format!("agent-launch.{kind}");
        let Value::Object(layer) = layer else {
            pred.add(&at, "expected a mapping with env and args");

            continue;
        };

        pred.unknown_keys(layer, &["env", "args"], &at);
        let env = def(layer, "env");

        if let Some(env) = env
            && !env.is_object()
        {
            pred.add(
                &format!("{at}.env"),
                "expected a mapping of variable name to value",
            );
        }

        let mut pairs = Obj::new();

        if let Some(Value::Object(env)) = env {
            for name in js_keys(env) {
                if let Some(fault) = env_name_fault(name) {
                    pred.add(&format!("{at}.env.{name}"), &fault);

                    continue;
                }

                match &env[name.as_str()] {
                    val @ (Value::String(_) | Value::Number(_) | Value::Bool(_)) => {
                        pairs.insert(name.clone(), to_js_string(val).into());
                    }
                    _ => pred.add(
                        &format!("{at}.env.{name}"),
                        "expected a string, number or boolean",
                    ),
                }
            }
        }

        let args = pred.string_list(layer, "args", &at).unwrap_or_default();
        out.insert((*kind).into(), json!({ "env": pairs, "args": args }));
    }

    Value::Object(out)
}

/// A key a binding may take: one printable ASCII character, not a space (`isBindingKey`).
fn is_binding_key(key: &str) -> bool {
    let mut chars = key.chars();

    matches!((chars.next(), chars.next()), (Some(ch), None) if ch.is_ascii_graphic())
}

/// One binding at `here`: `{ label, run | send, prompt?, to? }`, as `parseBinding` checks it. `None` when it is not
/// usable (a problem is recorded for it).
fn parse_binding(pred: &mut Problems, spec: &Obj, here: &str) -> Option<Value> {
    pred.unknown_keys(spec, BINDING_FIELDS, here);
    let label = pred.string(spec, "label", here, true);
    let run = pred.string(spec, "run", here, false);
    let send = pred.string(spec, "send", here, false);
    let prompt = pred.string(spec, "prompt", here, false);
    let to = pred.string(spec, "to", here, false);

    if run.is_some() && send.is_some() {
        pred.add(here, "set run or send, not both");
    } else if def(spec, "run").is_none() && def(spec, "send").is_none() {
        pred.add(here, "needs run or send");
    }

    // a leading ! runs a shell command in the agent's own TUI, outside every tool call the guard sees
    if send.as_deref().is_some_and(|sval| sval.starts_with('!')) {
        pred.add(
            &format!("{here}.send"),
            "may not start with '!': it would run a shell command outside the guard",
        );
    }

    if to.is_some() && send.is_none() {
        pred.add(&format!("{here}.to"), "only a send binding has a target");
    } else if to.as_deref().is_some_and(|item| !item.starts_with('@')) {
        pred.add(
            &format!("{here}.to"),
            "expected an orchestration tab such as @root",
        );
    }

    let label = label?;

    if run.is_some() == send.is_some() {
        return None;
    }

    let mut binding = Obj::new();
    binding.insert("label".into(), label.into());

    if let Some(run) = run {
        binding.insert("run".into(), run.into());
    } else if let Some(send) = send {
        binding.insert("send".into(), send.into());
    }

    if let Some(prompt) = prompt {
        binding.insert("prompt".into(), prompt.into());
    }

    if let Some(to) = to {
        binding.insert("to".into(), to.into());
    }

    Some(Value::Object(binding))
}

/// `bindings`: per pane, a key of one printable character mapped to `{ label, run | send, prompt?, to? }`.
/// Only the shape is checked, as in `parseBindings`; a clash with a pane's own keys is checked by the panes.
/// `None` when the block is absent or binds nothing.
fn parse_bindings(pred: &mut Problems, raw: Option<&Value>) -> Option<Value> {
    let raw = raw.filter(|res| !res.is_null())?;
    let Value::Object(raw) = raw else {
        pred.add(
            "bindings",
            &format!(
                "expected a mapping of pane ({}) to key bindings",
                BINDING_PANES.join(", ")
            ),
        );

        return None;
    };

    pred.unknown_keys(raw, BINDING_PANES, "bindings");
    let mut out = Obj::new();

    for pane in BINDING_PANES {
        let Some(keys) = def(raw, pane) else {
            continue;
        };
        let at = format!("bindings.{pane}");
        let Value::Object(keys) = keys else {
            pred.add(&at, "expected a mapping of key to { label, run or send }");

            continue;
        };
        let mut table = Obj::new();

        for key in js_keys(keys) {
            let here = format!("{at}.{key}");

            if !is_binding_key(key) {
                pred.add(&here, "a key is one printable character, such as N");

                continue;
            }

            let Value::Object(spec) = &keys[key.as_str()] else {
                pred.add(&here, "expected a mapping with label and run or send");

                continue;
            };

            if let Some(binding) = parse_binding(pred, spec, &here) {
                table.insert(key.clone(), binding);
            }
        }

        if !table.is_empty() {
            out.insert((*pane).into(), Value::Object(table));
        }
    }

    (!out.is_empty()).then_some(Value::Object(out))
}

fn parse_prices(pred: &mut Problems, raw: Option<&Value>) -> Value {
    let Some(raw) = raw.filter(|res| !res.is_null()) else {
        return json!({});
    };
    let Value::Object(raw) = raw else {
        pred.add("prices", "expected a mapping of model name to { input, output, cache-write-5m, cache-write-1h, cache-read }");

        return json!({});
    };
    let mut out = Obj::new();

    for model in js_keys(raw) {
        let at = format!("prices.{model}");
        let Value::Object(entry) = &raw[model.as_str()] else {
            pred.add(&at, "expected a mapping with input, output and optionally cache-write-5m, cache-write-1h, cache-read (USD per million tokens)");

            continue;
        };

        pred.unknown_keys(entry, PRICE_KEYS, &at);
        let mut num = |key: &str, required: bool| -> Option<Value> {
            let Some(val) = def(entry, key) else {
                if required {
                    pred.add(&format!("{at}.{key}"), "required");
                }

                return None;
            };

            if val.as_f64().is_some_and(|func| func >= 0.0) {
                Some(val.clone())
            } else {
                pred.add(
                    &format!("{at}.{key}"),
                    &format!(
                        "expected a price in USD per million tokens, 0 or more (got {})",
                        stringify(val)
                    ),
                );

                None
            }
        };
        let input = num("input", true);
        let output = num("output", true);
        let short_write = num("cache-write-5m", false);
        let long_write = num("cache-write-1h", false);
        let read = num("cache-read", false);
        let (Some(input), Some(output)) = (input, output) else {
            continue;
        };
        let mut price = Obj::new();
        price.insert("input".into(), input);
        price.insert("output".into(), output);

        for (key, val) in [
            ("cacheWrite5m", short_write),
            ("cacheWrite1h", long_write),
            ("cacheRead", read),
        ] {
            if let Some(val) = val {
                price.insert(key.into(), val);
            }
        }

        out.insert(model.clone(), Value::Object(price));
    }

    Value::Object(out)
}

fn parse_timeouts(pred: &mut Problems, raw: Option<&Value>) -> Value {
    let Some(raw) = raw.filter(|res| !res.is_null()) else {
        return default_timeouts();
    };
    let Value::Object(raw) = raw else {
        pred.add(
            "timeouts",
            &format!("expected a mapping with {}", TIMEOUT_KEYS.join(", ")),
        );

        return default_timeouts();
    };

    pred.unknown_keys(raw, TIMEOUT_KEYS, "timeouts");
    let mut out = default_timeouts();

    for kind in ["pass", "job", "refresh", "gh", "git", "query"] {
        if let Some(count_n) =
            pred.positive_int(raw, &format!("{kind}-seconds"), "timeouts", Some(3600.0))
        {
            out[kind] = count_n.into();
        }
    }

    out
}

/** `parseBytes`: `5MB`, `512k`, `1g` or a bare byte count. */
fn parse_bytes(value: &Value) -> Option<f64> {
    let (count_n, unit) = number_with_unit(&to_js_string(value))?;
    let factor = match unit.as_str() {
        "" | "b" => 1.0,
        "k" | "kb" => 1024.0,
        "m" | "mb" => MB,
        "g" | "gb" => 1024.0 * MB,
        _ => return None,
    };
    let bytes = (count_n * factor).floor();

    (bytes > 0.0).then_some(bytes)
}

fn parse_age(value: &Value) -> Option<f64> {
    let (count_n, unit) = number_with_unit(&to_js_string(value))?;
    let ms = count_n
        * match unit.as_str() {
            "" | "d" => DAY_MS,
            "h" => 3_600_000.0,
            "m" => 60_000.0,
            _ => return None,
        };

    (ms > 0.0).then_some(ms)
}

fn parse_count(value: &Value) -> Option<f64> {
    let text = to_js_string(value);
    let text = text.trim();
    let count_n: f64 = if !text.is_empty() && text.bytes().all(|right| right.is_ascii_digit()) {
        text.parse().ok()?
    } else {
        0.0
    };

    (count_n >= 1.0).then_some(count_n)
}

type SizeParser = fn(&Value) -> Option<f64>;

fn parse_logs(pred: &mut Problems, raw: Option<&Value>) -> Value {
    let mut out = default_logs();
    let Some(raw) = raw.filter(|res| !res.is_null()) else {
        return out;
    };
    let Value::Object(raw) = raw else {
        pred.add(
            "logs",
            &format!("expected a mapping with {}", LOGS_KEYS.join(", ")),
        );

        return out;
    };

    pred.unknown_keys(raw, LOGS_KEYS, "logs");

    if let Some(level) = raw.get("level") {
        match level.as_str().filter(|line| LOG_LEVELS.contains(line)) {
            Some(line) => out["level"] = line.into(),
            None => pred.add(
                "logs.level",
                &format!("expected one of {}", LOG_LEVELS.join(", ")),
            ),
        }
    }

    let sizes: [(&str, &str, SizeParser, &str); 4] = [
        ("max-size", "maxSize", parse_bytes, "a size such as 5MB"),
        ("max-total", "maxTotal", parse_bytes, "a size such as 200MB"),
        ("max-age", "maxAge", parse_age, "an age such as 14d"),
        (
            "max-files",
            "maxFiles",
            parse_count,
            "a whole number of files, at least 1",
        ),
    ];

    for (key, field, parse, hint) in sizes {
        let Some(val) = raw.get(key) else { continue };

        match parse(val) {
            Some(count_n) => out[field] = num_json(count_n),
            None => pred.add(&format!("logs.{key}"), &format!("expected {hint}")),
        }
    }

    out
}

fn parse_gh_bulk(pred: &mut Problems, raw: Option<&Value>) -> Value {
    match block(
        pred,
        raw,
        "gh-bulk",
        &format!(
            "expected false or a mapping with {}",
            GH_BULK_KEYS.join(", ")
        ),
    ) {
        Block::Off => {
            let mut data = default_gh_bulk();
            data["enabled"] = false.into();
            data["nudge"] = false.into();

            data
        }
        Block::Default => default_gh_bulk(),
        Block::Map(raw) => {
            pred.unknown_keys(raw, GH_BULK_KEYS, "gh-bulk");

            for key in ["enabled", "nudge"] {
                check_bool(pred, raw, key, "gh-bulk");
            }

            let mut out = default_gh_bulk();
            out["enabled"] = not_false(raw, "enabled").into();
            let fields: [(&str, &str, bool); 10] = [
                ("meta-ttl-seconds", "metaTtlSeconds", true),
                ("meta-stale-seconds", "metaStaleSeconds", false),
                ("state-ttl-seconds", "stateTtlSeconds", false),
                ("state-settled-ttl-seconds", "stateSettledTtlSeconds", false),
                ("search-ttl-seconds", "searchTtlSeconds", false),
                ("missing-ttl-seconds", "missingTtlSeconds", false),
                ("immutable-ttl-seconds", "immutableTtlSeconds", false),
                ("low-remaining", "lowRemaining", false),
                ("max-entries", "maxEntries", true),
                ("window-seconds", "windowSeconds", true),
            ];

            for (key, field, positive) in fields {
                let count_n = if positive {
                    pred.positive_int(raw, key, "gh-bulk", None)
                } else {
                    pred.whole_int(raw, key, "gh-bulk")
                };

                if let Some(count_n) = count_n {
                    out[field] = count_n.into();
                }
            }

            out["nudge"] = not_false(raw, "nudge").into();

            out
        }
    }
}

fn parse_webhooks(pred: &mut Problems, raw: Option<&Value>) -> Value {
    let mut out = default_webhooks();
    let Some(raw) = raw.filter(|res| !res.is_null()) else {
        return out;
    };
    let Value::Object(raw) = raw else {
        pred.add(
            "watch.webhooks",
            &format!("expected a mapping with {}", WEBHOOK_KEYS.join(", ")),
        );

        return out;
    };
    let path = "watch.webhooks";

    pred.unknown_keys(raw, WEBHOOK_KEYS, path);
    check_bool(pred, raw, "enabled", path);
    let port = pred.positive_int(raw, "port", path, Some(65535.0));

    if port.is_some_and(|count_n| count_n < 1024) {
        pred.add("watch.webhooks.port", "expected a port from 1024 to 65535");
    }

    let env = raw.get("secret-env");
    let env_ok = |sval: &str| {
        let mut ch = sval.chars();

        ch.next()
            .is_some_and(|ch| ch.is_ascii_alphabetic() || ch == '_')
            && ch.all(|ch| ch.is_ascii_alphanumeric() || ch == '_')
    };

    if let Some(env) = env
        && !env.as_str().is_some_and(env_ok)
    {
        pred.add(
            "watch.webhooks.secret-env",
            "expected the NAME of an environment variable, never the secret itself",
        );
    }

    let command = pred.string_list(raw, "secret-command", path);
    let events = pred.string_list(raw, "events", path);

    for err in events.iter().flatten() {
        if !WEBHOOK_EVENTS.contains(&err.as_str()) {
            pred.add(
                "watch.webhooks.events",
                &format!(
                    "unknown event {err}; expected {}",
                    WEBHOOK_EVENTS.join(", ")
                ),
            );
        }
    }

    out["enabled"] = (raw.get("enabled") == Some(&Value::Bool(true))).into();

    if let Some(count_n) = port.filter(|count_n| *count_n >= 1024) {
        out["port"] = count_n.into();
    }

    if let Some(Value::String(sval)) = env {
        out["secretEnv"] = sval.clone().into();
    }

    out["secretCommand"] = json!(command.unwrap_or_default());

    if let Some(count_n) = pred.positive_int(raw, "max-body-kb", path, Some(1024.0)) {
        out["maxBodyKb"] = count_n.into();
    }

    if let Some(events) = events {
        out["events"] = json!(events);
    }

    out
}

fn parse_watch(
    pred: &mut Problems,
    raw: Option<&Value>,
    defer_pattern: &mut dyn FnMut(&mut Problems, &str) -> bool,
) -> Value {
    let mut out = default_watch();
    let Some(raw) = raw.filter(|res| !res.is_null()) else {
        return out;
    };
    let Value::Object(raw) = raw else {
        pred.add(
            "watch",
            &format!("expected a mapping with {}", WATCH_KEYS.join(", ")),
        );

        return out;
    };

    pred.unknown_keys(raw, WATCH_KEYS, "watch");
    check_bool(pred, raw, "enabled", "watch");

    for key in ["nudge", "nudge-thaw", "conditional-poll", "local-review"] {
        check_bool(pred, raw, key, "watch");
    }

    let bots = pred.string_list(raw, "bots", "watch");
    let mut compiled = Vec::new();

    for source in bots.iter().flatten() {
        if defer_pattern(pred, source) {
            compiled.push(regex_value(source, "i"));
        }
    }

    out["enabled"] = not_false(raw, "enabled").into();

    for (key, field, fallback) in [
        ("idle-minutes", "idleMinutes", 10),
        ("local-review-idle-minutes", "localReviewIdleMinutes", 30),
    ] {
        out[field] = pred
            .positive_int(raw, key, "watch", None)
            .unwrap_or(fallback)
            .into();
    }

    out["localReview"] = not_false(raw, "local-review").into();

    if bots.is_some() {
        out["bots"] = Value::Array(compiled);
    }

    out["nudge"] = not_false(raw, "nudge").into();

    for (key, field, fallback) in [
        ("nudge-cooldown-minutes", "nudgeCooldownMinutes", 30),
        ("nudge-max", "nudgeMax", 3),
    ] {
        out[field] = pred
            .positive_int(raw, key, "watch", None)
            .unwrap_or(fallback)
            .into();
    }

    out["nudgeThaw"] = (raw.get("nudge-thaw") == Some(&Value::Bool(true))).into();
    out["draftHoldHours"] = pred
        .whole_int(raw, "draft-hold-hours", "watch")
        .unwrap_or(24)
        .into();
    out["skipMainRed"] = not_false(raw, "skip-main-red").into();
    out["conditionalPoll"] = not_false(raw, "conditional-poll").into();
    out["reconcileMinutes"] = pred
        .positive_int(raw, "reconcile-minutes", "watch", Some(1440.0))
        .unwrap_or(5)
        .into();
    out["webhooks"] = parse_webhooks(pred, raw.get("webhooks"));

    out
}

fn parse_request(pred: &mut Problems, raw: Option<&Value>) -> Value {
    let mut out = default_request();
    let Some(raw) = raw.filter(|res| !res.is_null()) else {
        return out;
    };
    let Value::Object(raw) = raw else {
        pred.add(
            "request",
            &format!("expected a mapping with {}", REQUEST_KEYS.join(", ")),
        );

        return out;
    };

    pred.unknown_keys(raw, REQUEST_KEYS, "request");

    for key in ["enabled", "prompts"] {
        match def(raw, key) {
            None => {}
            Some(Value::Bool(right)) => out[key] = (*right).into(),
            Some(_) => pred.add(&format!("request.{key}"), "expected true or false"),
        }
    }

    match def(raw, "allow") {
        None => {}
        Some(Value::Array(entries)) => {
            for (idx, entry) in entries.iter().enumerate() {
                let argv = entry
                    .as_array()
                    .filter(|left| left.iter().all(Value::is_string));

                if argv.is_none() {
                    pred.add(
                        &format!("request.allow[{idx}]"),
                        "expected a list of strings: the exact argv",
                    );
                } else {
                    pred.defer("request.allow: the argv policy lives in src/request-policy.ts");
                }
            }
        }
        Some(_) => pred.add("request.allow", "expected a list of argv lists"),
    }

    out["env"] = json!(pred.string_list(raw, "env", "request").unwrap_or_default());
    let limits: [(&str, &str, f64); 6] = [
        ("max-pending", "maxPending", 10.0),
        ("expiry-seconds", "expirySeconds", 3600.0),
        ("timeout-seconds", "timeoutSeconds", 900.0),
        ("max-per-hour", "maxPerHour", 200.0),
        ("output-bytes", "outputBytes", 1_048_576.0),
        ("grant-hours", "grantHours", 168.0),
    ];

    for (key, field, max) in limits {
        if let Some(count_n) = pred.positive_int(raw, key, "request", Some(max)) {
            out[field] = count_n.into();
        }
    }

    if let Some(count_n) = pred.positive_int(raw, "prompt-timeout-seconds", "request", Some(3600.0))
    {
        out["promptTimeoutSeconds"] = count_n.into();
    }

    out
}

fn parse_machine(pred: &mut Problems, raw: Option<&Value>) -> Value {
    match block(
        pred,
        raw,
        "reclaim.machine",
        &format!(
            "expected false or a mapping with {}",
            MACHINE_KEYS.join(", ")
        ),
    ) {
        Block::Off => {
            let mut data = default_machine();
            data["enabled"] = false.into();

            data
        }
        Block::Default => default_machine(),
        Block::Map(raw) => {
            let path = "reclaim.machine";

            pred.unknown_keys(raw, MACHINE_KEYS, path);

            for key in ["enabled", "dry-run", "pause"] {
                check_bool(pred, raw, key, path);
            }

            let mut out = default_machine();
            out["enabled"] = not_false(raw, "enabled").into();
            out["dryRun"] = (raw.get("dry-run") == Some(&Value::Bool(true))).into();
            let steps: [(&str, &str, Option<f64>, bool); 11] = [
                ("cpu-limit", "cpuLimit", Some(100.0), true),
                ("memory-percent", "memoryPercent", Some(100.0), true),
                ("memory-critical", "memoryCritical", Some(100.0), true),
                ("swap-rate", "swapRate", None, true),
                ("psi-memory", "psiMemory", None, false),
                ("psi-cpu", "psiCpu", None, false),
                ("samples", "samples", None, true),
                ("clear-samples", "clearSamples", None, true),
                ("cooldown-seconds", "cooldownSeconds", None, true),
                ("sleep-max-seconds", "sleepMaxSeconds", None, true),
                ("pause-die-seconds", "pauseDieSeconds", None, false),
            ];

            for (key, field, max, positive) in &steps[..10] {
                let count_n = if *positive {
                    pred.positive_int(raw, key, path, *max)
                } else {
                    pred.whole_int(raw, key, path)
                };

                if let Some(count_n) = count_n {
                    out[*field] = count_n.into();
                }
            }

            out["pause"] = not_false(raw, "pause").into();

            let (key, field, _, _) = steps[10];

            if let Some(count_n) = pred.whole_int(raw, key, path) {
                out[field] = count_n.into();
            }

            if let Some(count_n) = pred.positive_int(raw, "min-share", path, Some(100.0)) {
                out["minShare"] = count_n.into();
            }

            out["protect"] = json!(pred.string_list(raw, "protect", path).unwrap_or_default());

            out
        }
    }
}

fn parse_reclaim(pred: &mut Problems, raw: Option<&Value>) -> Value {
    match block(
        pred,
        raw,
        "reclaim",
        &format!(
            "expected false or a mapping with {}",
            RECLAIM_KEYS.join(", ")
        ),
    ) {
        Block::Off => {
            let mut data = default_reclaim();
            data["enabled"] = false.into();

            data
        }
        Block::Default => default_reclaim(),
        Block::Map(raw) => {
            pred.unknown_keys(raw, RECLAIM_KEYS, "reclaim");
            check_bool(pred, raw, "enabled", "reclaim");
            let mut out = default_reclaim();
            out["enabled"] = not_false(raw, "enabled").into();

            for (key, field, max) in [
                ("cpu-percent", "cpuPercent", Some(100.0)),
                ("memory-percent", "memoryPercent", Some(100.0)),
                ("samples", "samples", None),
                ("grace-seconds", "graceSeconds", None),
            ] {
                if let Some(count_n) = pred.positive_int(raw, key, "reclaim", max) {
                    out[field] = count_n.into();
                }
            }

            out["machine"] = parse_machine(pred, raw.get("machine"));

            out
        }
    }
}

fn parse_review_env(pred: &mut Problems, raw: Option<&Value>) -> Value {
    let mut out = default_review_env();
    let Some(raw) = raw.filter(|res| !res.is_null()) else {
        return out;
    };
    let Value::Object(raw) = raw else {
        pred.add(
            "review-env",
            &format!("expected a mapping with {}", REVIEW_ENV_KEYS.join(", ")),
        );

        return out;
    };

    pred.unknown_keys(raw, REVIEW_ENV_KEYS, "review-env");
    check_bool(pred, raw, "enabled", "review-env");
    check_bool(pred, raw, "include-teams", "review-env");
    out["enabled"] = (raw.get("enabled") == Some(&Value::Bool(true))).into();

    if let Some(count_n) = pred.positive_int(raw, "max-active", "review-env", None) {
        out["maxActive"] = count_n.into();
    }

    out["includeTeams"] = (raw.get("include-teams") == Some(&Value::Bool(true))).into();

    out
}

/// `parseClock`: `H:MM` or `HH:MM` from 00:00 to 24:00, as minutes.
fn parse_clock(text: &str) -> Option<i64> {
    let (handle, msg) = text.trim().split_once(':')?;
    let digits = |sval: &str, len: std::ops::RangeInclusive<usize>| {
        len.contains(&sval.len()) && sval.bytes().all(|right| right.is_ascii_digit())
    };

    if !digits(handle, 1..=2) || !digits(msg, 2..=2) {
        return None;
    }

    let (hours, minutes): (i64, i64) = (handle.parse().ok()?, msg.parse().ok()?);
    let total = hours * 60 + minutes;

    (minutes < 60 && total <= 1440).then_some(total)
}

fn clock_field(pred: &mut Problems, obj: &Obj, key: &str, path: &str) -> Option<i64> {
    let Some(val) = def(obj, key) else {
        pred.add(
            &format!("{path}.{key}"),
            "required, a quoted local time such as \"09:00\"",
        );

        return None;
    };
    let minutes = val.as_str().and_then(parse_clock);

    if minutes.is_none() {
        pred.add(&format!("{path}.{key}"), &format!("expected a quoted local time from \"00:00\" to \"24:00\", such as \"09:00\" (got {})", stringify(val)));
    }

    minutes
}

fn parse_working_hours(pred: &mut Problems, raw: Option<&Value>) -> Option<Value> {
    let raw = raw.filter(|res| !res.is_null())?;
    let Value::Object(raw) = raw else {
        pred.add(
            "working-hours",
            &format!("expected a mapping with {}", WORKING_HOURS_KEYS.join(", ")),
        );

        return None;
    };
    let path = "working-hours";

    pred.unknown_keys(raw, WORKING_HOURS_KEYS, path);
    let names = pred.string_list(raw, "days", path).unwrap_or_default();
    let days: Vec<&String> = names
        .iter()
        .filter(|data| WEEKDAYS.contains(&data.as_str()))
        .collect();

    for data in names
        .iter()
        .filter(|data| !WEEKDAYS.contains(&data.as_str()))
    {
        pred.add(
            "working-hours.days",
            &format!(
                "expected days from {} (got \"{data}\")",
                WEEKDAYS.join(", ")
            ),
        );
    }

    if def(raw, "days").is_none() || names.is_empty() {
        pred.add(
            "working-hours.days",
            "required, a non-empty list such as [mon, tue, wed, thu, fri]",
        );
    }

    let start = clock_field(pred, raw, "start", path);
    let end = clock_field(pred, raw, "end", path);

    if let (Some(sval), Some(err)) = (start, end)
        && sval >= err
    {
        pred.add("working-hours.end", "expected a time after start");
    }

    let empty = Value::Array(Vec::new());
    let raw_breaks = raw
        .get("breaks")
        .filter(|right| !right.is_null())
        .unwrap_or(&empty);
    let Value::Array(raw_breaks) = raw_breaks else {
        pred.add(
            "working-hours.breaks",
            "expected a list of { start, end }, such as [{ start: \"12:00\", end: \"13:00\" }]",
        );

        return None;
    };
    let mut breaks = Vec::new();

    for (idx, right) in raw_breaks.iter().enumerate() {
        let at = format!("working-hours.breaks[{idx}]");
        let Value::Object(right) = right else {
            pred.add(
                &at,
                "expected { start, end }, such as { start: \"12:00\", end: \"13:00\" }",
            );

            continue;
        };

        pred.unknown_keys(right, BREAK_KEYS, &at);
        let sval = clock_field(pred, right, "start", &at);
        let err = clock_field(pred, right, "end", &at);
        let (Some(sval), Some(err)) = (sval, err) else {
            continue;
        };

        if sval >= err {
            pred.add(&format!("{at}.end"), "expected a time after start");

            continue;
        }

        if let (Some(left), Some(val_z)) = (start, end)
            && (sval < left || err > val_z)
        {
            pred.add(&at, "expected a break inside start and end");
        }

        breaks.push(json!({ "startMin": sval, "endMin": err }));
    }

    let (Some(start), Some(end)) = (start, end) else {
        return None;
    };

    if days.is_empty() || start >= end {
        return None;
    }

    let mut unique: Vec<&String> = Vec::new();

    for data in days {
        if !unique.contains(&data) {
            unique.push(data);
        }
    }

    Some(json!({ "days": unique, "startMin": start, "endMin": end, "breaks": breaks }))
}

fn parse_perf(pred: &mut Problems, raw: &Obj) -> Value {
    let mut out = json!({ "idleDays": 7, "liveExport": true, "usageIntervalSeconds": 60 });
    let Some(perf) = def(raw, "perf") else {
        return out;
    };
    let Value::Object(perf) = perf else {
        pred.add(
            "perf",
            &format!("expected a mapping with {}", PERF_KEYS.join(", ")),
        );

        return out;
    };

    pred.unknown_keys(perf, PERF_KEYS, "perf");
    out["idleDays"] = pred
        .positive_int(perf, "idle-days", "perf", None)
        .unwrap_or(7)
        .into();
    out["liveExport"] = not_false(perf, "live-export").into();
    out["usageIntervalSeconds"] = pred
        .positive_int(perf, "usage-interval-seconds", "perf", None)
        .unwrap_or(60)
        .into();

    out
}

fn parse_guard(pred: &mut Problems, raw: &Obj) -> Value {
    let mut out = default_root().remove("guard").unwrap_or_default();
    let Some(guard) = def(raw, "guard") else {
        return out;
    };
    let Value::Object(guard) = guard else {
        pred.add("guard", "expected a mapping with read-paths and deny");

        return out;
    };

    pred.unknown_keys(guard, GUARD_KEYS, "guard");
    out["readPaths"] = json!(
        pred.string_list(guard, "read-paths", "guard")
            .unwrap_or_default()
    );
    check_bool(pred, guard, "read-root-config", "guard");
    out["readRootConfig"] = not_false(guard, "read-root-config").into();

    if let Some(list) = pred.string_list(guard, "require-check", "guard") {
        out["requireCheck"] = json!(list);
    }

    if let Some(list) = pred.string_list(guard, "require-check-scripts", "guard") {
        out["requireCheckScripts"] = json!(list);
    }

    match def(guard, "deny") {
        None => {}
        Some(Value::Array(rules)) => {
            let mut deny = Vec::new();

            for (idx, rule) in rules.iter().enumerate() {
                let at = format!("guard.deny[{idx}]");
                let Value::Object(rule) = rule else {
                    pred.add(&at, "expected a mapping with pattern and reason");

                    continue;
                };

                pred.unknown_keys(rule, &["pattern", "reason"], &at);
                let source = pred.string(rule, "pattern", &at, true);
                let reason = pred.string(rule, "reason", &at, true);
                let (Some(source), Some(reason)) = (source, reason) else {
                    continue;
                };

                if pred.pattern_ok(&source) {
                    deny.push(json!({ "pattern": regex_value(&source, ""), "reason": reason }));
                }
            }

            out["deny"] = Value::Array(deny);
        }
        Some(_) => pred.add("guard.deny", "expected a list of { pattern, reason }"),
    }

    out
}

/// A layer the root config holds: a mapping, or null for none.
fn layer_map(
    pred: &mut Problems,
    raw: &Obj,
    key: &str,
    expected: &str,
    per_layer: &str,
    lower: bool,
) -> Obj {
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
            _ => pred.add(&format!("{key}.{name}"), per_layer),
        }
    }

    out
}

/// Check parsed root config YAML (`file` names it in errors), validating every layer with [`validate_config`].
///
/// # Errors
/// [`ConfigError::Rejected`] with the TypeScript parser's text, or [`ConfigError::Defer`].
#[expect(
    clippy::too_many_lines,
    reason = "one step per root key, in the order the TypeScript parser reports problems"
)]
pub fn root_layers_from(raw: Option<&Json>, file: &str) -> Result<RootLayers, ConfigError> {
    let mut out = default_root();
    let mut defaults: Option<Obj> = None;
    let finish = |out: Obj, defaults: Option<Obj>, owners: Obj, repos: Obj| {
        let check_classes = out["checkClasses"].clone();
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
    };
    let Some(raw) = raw.filter(|res| !res.is_null()) else {
        return Ok(finish(out, None, Obj::new(), Obj::new()));
    };
    let Value::Object(raw) = raw else {
        return Err(ConfigError::Rejected(format!(
            "{file}: expected a mapping at the top level"
        )));
    };
    let mut pred = Problems::new(false);

    pred.unknown_keys(raw, ROOT_KEYS, "");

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
        "expected a mapping in overbridge.yml's format",
        true,
    );
    let repos = layer_map(
        &mut pred,
        raw,
        "repos",
        "expected a mapping of repo name to settings",
        "expected a mapping in overbridge.yml's format",
        false,
    );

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
    let classes = parse_classes(&mut pred, raw);
    let agent_text = pred.string(raw, "agent", "", false);
    out.insert(
        "agent".into(),
        pred.one_of(agent_text.as_deref(), AGENT_KINDS, "agent")
            .unwrap_or("claude")
            .into(),
    );
    out.insert(
        "agentRules".into(),
        Value::Array(parse_agent_rules(&mut pred, raw.get("agent-rules"))),
    );

    for (key, field) in [("cpu-priority", "cpuPriority"), ("reap", "reap")] {
        if let Some(val) = raw.get(key)
            && !val.is_boolean()
        {
            pred.add(key, "expected true or false");
        }

        out.insert(field.into(), not_false(raw, key).into());
    }

    out.insert(
        "agentGate".into(),
        parse_agent_gate(&mut pred, raw.get("agent-gate")),
    );
    out.insert(
        "checkWake".into(),
        parse_check_wake(&mut pred, raw.get("check-wake")),
    );
    out.insert(
        "nativeTools".into(),
        parse_native_tools(&mut pred, raw.get("native-tools")),
    );
    out.insert("rust".into(), parse_rust(&mut pred, raw.get("rust")));
    out.insert(
        "agentLaunch".into(),
        parse_agent_launch(&mut pred, raw.get("agent-launch")),
    );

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
    out.insert("prices".into(), parse_prices(&mut pred, raw.get("prices")));
    out.insert(
        "timeouts".into(),
        parse_timeouts(&mut pred, raw.get("timeouts")),
    );
    out.insert(
        "watch".into(),
        parse_watch(&mut pred, raw.get("watch"), &mut |pred, source| {
            pred.pattern_ok(source)
        }),
    );
    out.insert(
        "reviewEnv".into(),
        parse_review_env(&mut pred, raw.get("review-env")),
    );
    out.insert(
        "reclaim".into(),
        parse_reclaim(&mut pred, raw.get("reclaim")),
    );
    out.insert(
        "ghBulk".into(),
        parse_gh_bulk(&mut pred, raw.get("gh-bulk")),
    );
    out.insert(
        "request".into(),
        parse_request(&mut pred, raw.get("request")),
    );
    out.insert("logs".into(), parse_logs(&mut pred, raw.get("logs")));

    if let Some(hours) = parse_working_hours(&mut pred, raw.get("working-hours")) {
        out.insert("workingHours".into(), hours);
    }

    if let Some(decorators) = parse_decorators(&mut pred, raw.get("decorators")) {
        out.insert("decorators".into(), decorators);
    }

    if let Some(bindings) = parse_bindings(&mut pred, raw.get("bindings")) {
        out.insert("bindings".into(), bindings);
    }

    out.insert("perf".into(), parse_perf(&mut pred, raw));

    if let Some(classes) = classes.filter(|ch| !ch.is_empty()) {
        out.insert("checkClasses".into(), Value::Array(classes));
    }

    out.insert("guard".into(), parse_guard(&mut pred, raw));
    pred.finish(file)?;
    let layer = Options {
        partial: true,
        root: true,
    };

    if let Some(data) = &defaults {
        validate_config(
            Some(&Value::Object(data.clone())),
            &format!("{file} (defaults)"),
            layer,
        )?;
    }

    for (owner, line) in &owners {
        validate_config(Some(line), &format!("{file} (owners.{owner})"), layer)?;
    }

    for (name, line) in &repos {
        validate_config(Some(line), &format!("{file} (repos.{name})"), layer)?;
    }

    Ok(finish(out, defaults, owners, repos))
}
