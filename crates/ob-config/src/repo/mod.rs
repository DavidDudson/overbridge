mod project_management;

use self::project_management::project_management;
use crate::approvals::APPROVAL_KINDS;
use crate::commit_style::valid_subject;
use crate::error::ConfigError;
use crate::js::{Json, Obj, def, is_extension_key, js_keys, put, put_in, stringify};
use crate::pr_open::PrOpen;
use crate::problems::Problems;
use ob_shellview::CheckKind;
use serde_json::{Value, json};
use std::collections::HashSet;

use crate::repo_apps::apps;
use crate::repo_browser::browser;
use crate::repo_buttons::{laid_out, validate_button, validate_layout};

#[derive(Debug, Clone, Copy, Default)]
pub struct Options {
    /// A missing required key may come from another merged layer.
    pub partial: bool,
    /// Only the root config.yml may set the root-only keys.
    pub root: bool,
}

pub(crate) const CONFIG_VERSION: i64 = 1;
const ROOT_ONLY: &str =
    "only allowed in the root config.yml, so a checked-out branch can't run commands";

const LOCAL_REVIEW_ROOT_ONLY: &str =
    "only allowed in the root config.yml, so a checked-out branch can't turn the review off";

const TOP_KEYS: &[&str] = &[
    "version",
    "providers",
    "project-management",
    "board",
    "apps",
    "commands",
    "review",
    "ci",
    "ide",
    "shell",
    "check-queue",
    "check-inputs",
    "check-verify-only",
    "check-defer",
    "check-kinds",
    "check-scope",
    "check-assertions",
    "check-changed",
    "check-split",
    "icebox",
    "browser",
    "pre-commit",
    "pr-artifacts",
    "loop",
    "sync",
    "branch",
    "diff",
    "hooks",
    "buttons",
    "button-layout",
    "mcp-servers",
    "agent",
    "comments",
];
const PM_NAMES: &[&str] = &["github", "jira"];
const PM_KEYS: &[&str] = &[
    "name",
    "project",
    "url",
    "tech-debt",
    "branch",
    "workspace",
    "branch-types",
    "issue-type",
    "worklist-jql",
    "worklist-scope",
    "worklist-project",
    "worklist-statuses",
    "worklist-join",
    "pr-scope",
    "sync",
];
const SYNC_KEYS: &[&str] = &["assign", "status", "fields", "labels", "estimate-field"];
/// The `sync.status` keys that name a board option, with their resolved names.
const SYNC_STATUSES: &[(&str, &str)] = &[
    ("todo", "todo"),
    ("in-progress", "inProgress"),
    ("in-review", "inReview"),
    ("done", "done"),
];
const WORKLIST_SCOPES: &[&str] = &["assigned", "unassigned", "all"];
const PR_SCOPES: &[&str] = &["repo", "owner"];
const BRANCH_PLACEHOLDERS: &[&str] = &["id", "number", "slug", "type"];
const WORKSPACE_PLACEHOLDERS: &[&str] = &["id", "number", "repo", "title"];
const WORK_STATUSES: &[&str] = &["todo", "in-progress", "blocked", "done"];
const COMMAND_NAMES: &[&str] = &["lint", "typecheck", "test", "build", "format"];
const HOOK_ENABLED: &str = "enabled";
const HOOK_KEYS: &[&str] = &[
    "post-add",
    "post-checkout",
    "post-pr",
    "pre-remove",
    "sync-conflict",
    HOOK_ENABLED,
];
pub(crate) const HOOK_NAMES: &[&str] = &[
    "post-add",
    "post-checkout",
    "post-pr",
    "pre-remove",
    "sync-conflict",
];
const CHECK_SCOPE_KEYS: &[&str] = &["mode", "max-projects", "full-suite-recipes", "lint"];
const CHECK_SCOPE_MODES: &[&str] = &["enforce", "warn", "off"];
const CHECK_SCOPE_LINT: &[&str] = &["project", "changed"];
const CHECK_ASSERTIONS_KEYS: &[&str] = &["mode", "helpers"];
const GATE_MODES: &[&str] = &["fail", "warn", "off"];
const CHECK_CHANGED_KEYS: &[&str] = &["split", "test-args", "cargo", "reach"];
const DIFF_KEYS: &[&str] = &["generated", "context", "relaxed-context", "matters"];
const MATTERS_KEYS: &[&str] = &["paths", "off"];
const MATTERS_RULES: &[&str] = &[
    "new-item",
    "signature",
    "tests-weakened",
    "contract",
    "paths",
];
const AGENT_SETTING_KEYS: &[&str] = &[
    "approvals",
    "attribution",
    "auto-merge",
    "close-fully",
    "commit-subject",
    "local-review",
    "pr-open",
];
const COMMENT_MODES: &[&str] = &["all", "proposal", "none"];
const COMMENTS_ROOT_ONLY: &str = "only allowed in the root config.yml, so a checked-out branch can't let its agent post comments";
const AUTO_MERGE_ROOT_ONLY: &str =
    "only allowed in the root config.yml, so a checked-out branch can't turn on its own merging";
const PR_OPEN_ROOT_ONLY: &str =
    "only allowed in the root config.yml, so a checked-out branch can't open its PR as ready";
const REVIEW_KEYS: &[&str] = &[
    "personas",
    "exclude",
    "local-dir",
    "ship-pr",
    "max-parallel",
    "record",
    "coderabbit",
];
const CODERABBIT_KEYS: &[&str] = &["enabled", "flags", "timeout-seconds", "pending-seconds"];
const CI_KEYS: &[&str] = &["gates"];
const ICEBOX_KEYS: &[&str] = &["prune", "idle-days"];
const PRE_COMMIT_KEYS: &[&str] = &["skip", "run"];
const SHELL_KEYS: &[&str] = &["enter", "env", "key"];
const IDES: &[&str] = &["vscode", "zed", "webstorm", "none"];
const IDE_KEYS: &[&str] = &["name", "link", "github"];
pub(crate) const CHECK_QUEUE_KEYS: &[&str] = &[
    "max-load-percent",
    "max-cpu-percent",
    "max-parallel",
    "timeout-seconds",
    "heavy-timeout-seconds",
    "timeout-rules",
    "timeout-headroom",
    "max-timeout-seconds",
    "stall-seconds",
    "wait-seconds",
    "skip-queue-seconds",
    "reuse-ref-checks",
    "bin-dirs",
    "threads",
    "heavy-max-parallel",
    "heavy-threads",
    "heavy-memory-mb",
    "heavy-memory-floor-mb",
    "job-budget",
    "heavy-skip-queue-seconds",
    "priority",
    "priority-rules",
    "sccache",
];
const TIMEOUT_RULE_KEYS: &[&str] = &["match", "seconds"];
const PRIORITY_RULE_KEYS: &[&str] = &["priority", "branch", "item", "type", "label"];
const PERSONA_DIR: &str = ".overbridge/personas";
const HARNESS_SUBAGENT_CAP: f64 = 20.0;
const MAX_CODERABBIT_TIMEOUT_SECONDS: f64 = 7200.0;
const MAX_CODERABBIT_PENDING_SECONDS: f64 = 3600.0;
const LINK_PLACEHOLDERS: &[&str] = &["path", "line", "relpath", "owner", "repo", "sha"];
const OWNED_FLAGS: &[&str] = &[
    "--agent",
    "--api-key",
    "--remote",
    "--source-branch",
    "--show-prompts",
    "--usage",
    "--committed",
    "--uncommitted",
    "--include-untracked",
    "--base",
    "--base-commit",
    "--dir",
];

pub(crate) fn default_classes() -> Value {
    json!([
        { "name": "high", "icon": "\u{f0737}" },
        { "name": "normal", "icon": "\u{f070b}", "default": true },
        { "name": "low", "icon": "\u{f072e}", "background": true },
    ])
}

pub(crate) fn default_config() -> Value {
    json!({
        "version": CONFIG_VERSION,
        "boardColumns": {},
        "apps": [],
        "commands": {},
        "review": { "exclude": [], "localDir": PERSONA_DIR, "shipPr": true, "maxParallel": 0, "record": true, "coderabbit": { "enabled": "auto", "flags": [], "timeoutSeconds": 300, "pendingSeconds": 300 } },
        "ci": { "gates": [] },
        "diff": { "generated": [], "context": 1, "relaxedContext": 3 },
        "checkQueue": {
            "maxLoadPercent": 300, "maxCpuPercent": 75, "timeoutSeconds": 120, "heavyTimeoutSeconds": 360, "timeoutRules": [], "timeoutHeadroom": 2,
            "maxTimeoutSeconds": 480, "stallSeconds": 60, "waitSeconds": 900, "skipQueueSeconds": 10, "reuseRefChecks": true, "binDirs": ["node_modules/.bin"],
            "threads": 2, "heavyMaxParallel": 1, "heavyThreads": 1, "heavyMemoryMb": 4096, "priorityRules": [], "classes": default_classes(),
        },
        "checkInputs": {},
        "agent": { "approvals": { "agentFiles": false, "readmes": false, "docs": false, "comments": true } },
        "checkChanged": { "split": true, "testArgs": ["--changed", "{base}"] },
        "checkScope": { "mode": "enforce", "maxProjects": 5 },
        "checkAssertions": { "mode": "warn", "helpers": [] },
        "icebox": { "prune": [] },
        "browser": { "mode": "manual", "idleCloseMinutes": 10, "profile": "workspace" },
        "preCommit": { "skip": true },
        "loop": { "pr": true, "approve": "ask", "plan": true },
        "branch": { "unique": "collision" },
        "buttons": [],
        "mcpServers": [],
    })
}

fn placeholders(template: &str) -> Vec<&str> {
    let mut used: Vec<&str> = Vec::new();
    let mut rest = template;

    while let Some((_, after)) = rest.split_once('{') {
        let Some((name, tail)) = after.split_once('}') else {
            break;
        };
        used.push(name);
        rest = tail;
    }

    used
}

/// A missing `{id}`/`{number}` is a problem only when one is required.
fn template_problems(template: &str, allowed: &[&str], needs_id: bool) -> Vec<String> {
    let used = placeholders(template);
    let list = allowed
        .iter()
        .map(|left| format!("{{{left}}}"))
        .collect::<Vec<_>>()
        .join(", ");
    let mut problems: Vec<String> = used
        .iter()
        .filter(|pred| !allowed.contains(pred))
        .map(|pred| format!("unknown placeholder {{{pred}}} (allowed: {list})"))
        .collect();

    // a title can stand alone only where nothing reads the item back from the name, so where it is allowed
    let titled = allowed.contains(&"title") && used.contains(&"title");

    if needs_id && !titled && !used.iter().any(|pred| *pred == "id" || *pred == "number") {
        let holders = if allowed.contains(&"title") {
            "{id}, {number} or {title}"
        } else {
            "{id} or {number}"
        };

        problems.push(format!("needs {holders}, so a branch names its item"));
    }

    problems
}

fn link_template_problems(template: &str) -> Vec<String> {
    let used = placeholders(template);
    let allowed = LINK_PLACEHOLDERS
        .iter()
        .map(|left| format!("{{{left}}}"))
        .collect::<Vec<_>>()
        .join(", ");
    let mut problems: Vec<String> = used
        .iter()
        .filter(|pred| !LINK_PLACEHOLDERS.contains(pred))
        .map(|pred| format!("unknown placeholder {{{pred}}} (allowed: {allowed})"))
        .collect();

    if !used.contains(&"path") && !used.contains(&"relpath") {
        problems.push("needs {path} or {relpath}, so the link names a file".to_owned());
    }

    problems
}

/// No `..`, absolute path, glob or pathspec magic, and never git's or the workspace's own files.
fn is_prunable_path(path: &str) -> bool {
    let mut normalized = path;

    while let Some(rest) = normalized.strip_prefix("./") {
        normalized = rest;
    }

    let normalized = normalized.trim_end_matches('/');
    let parts: Vec<&str> = normalized.split('/').collect();

    !path.starts_with('/')
        && !parts.iter().any(|pred| matches!(*pred, "" | ".." | "."))
        && !matches!(parts.first(), Some(&(".git" | ".claude")))
        && !path.contains(['*', '?', '[', '\\', ':'])
}

fn flag_problem(flag: &str) -> Option<String> {
    let name = flag.split('=').next().unwrap_or(flag);

    if name == "--api-key" {
        return Some("never put an API key in a repo file: run `coderabbit auth login --api-key` once on the machine".to_owned());
    }

    OWNED_FLAGS
        .contains(&name)
        .then(|| format!("overbridge sets {name} itself"))
}

fn default_ide(name: &str) -> Obj {
    let link = match name {
        "zed" => Some("zed://file{path}:{line}"),
        "vscode" => Some("vscode://file{path}:{line}"),
        "webstorm" => Some("webstorm://open?file={path}&line={line}"),
        _ => None,
    };
    let mut ide = Obj::new();
    ide.insert("name".into(), name.into());

    if let Some(link) = link {
        ide.insert("link".into(), link.into());
    }

    ide.insert("github".into(), true.into());

    ide
}

fn present(value: Option<&String>) -> Option<&String> {
    value.filter(|val| !val.is_empty())
}

/// The error names `file` and every offending key.
///
/// With `partial`, `raw` is one layer of a merged config, so a missing
/// required key is not an error. With `root`, the root-only keys (`hooks`, `buttons`, `mcp-servers`) are allowed, and
/// `check-queue.timeout-seconds` is read rather than ignored.
///
/// # Errors
/// [`ConfigError::Rejected`] with the validation message, or [`ConfigError::Defer`].
pub fn validate_config(
    raw: Option<&Json>,
    file: &str,
    options: Options,
) -> Result<Json, ConfigError> {
    let Some(raw) = raw.filter(|res| !res.is_null()) else {
        return Ok(default_config());
    };
    let Value::Object(raw) = raw else {
        return Err(ConfigError::Rejected(format!(
            "{file}: expected a mapping at the top level"
        )));
    };
    let Options { partial, root } = options;
    let mut pred = Problems::new(partial);
    let mut config = default_config();

    pred.unknown_keys_with(raw, TOP_KEYS, "", true);
    let extensions: Obj = raw
        .iter()
        .filter(|(kind, _)| is_extension_key(kind))
        .map(|(kind, val)| (kind.clone(), val.clone()))
        .collect();

    if !extensions.is_empty() {
        put(&mut config, "extensions", Value::Object(extensions));
    }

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

    project_management(&mut pred, raw, &mut config);
    board(&mut pred, raw, &mut config);
    apps(&mut pred, raw, &mut config);
    hooks(&mut pred, raw, &mut config, root);
    check_scope(&mut pred, raw, &mut config, root);
    check_changed(&mut pred, raw, &mut config);
    check_split(&mut pred, raw, &mut config);
    check_assertions(&mut pred, raw, &mut config, root);
    diff(&mut pred, raw, &mut config, root);
    agent(&mut pred, raw, &mut config, root);
    comments(&mut pred, raw, &mut config, root);
    check_inputs(&mut pred, raw, &mut config);
    check_verify_only(&mut pred, raw, &mut config);
    check_defer(&mut pred, raw, &mut config);
    check_kinds(&mut pred, raw, &mut config);
    mcp_servers_and_buttons(&mut pred, raw, &mut config, root);
    button_layout(&mut pred, raw, &mut config, root);
    commands(&mut pred, raw, &mut config);
    review(&mut pred, raw, &mut config);
    ci(&mut pred, raw, &mut config, root);
    loop_config(&mut pred, raw, &mut config);
    crate::providers::check_providers(&mut pred, raw);
    sync_config(&mut pred, raw, &mut config);
    branch(&mut pred, raw, &mut config);
    icebox(&mut pred, raw, &mut config);
    browser(&mut pred, raw, &mut config);
    pre_commit(&mut pred, raw, &mut config);
    pr_artifacts(&mut pred, raw, &mut config);

    if let Some(ide) = parse_ide(&mut pred, raw.get("ide")) {
        put(&mut config, "ide", Value::Object(ide));
    }

    shell(&mut pred, raw, &mut config);
    check_queue(&mut pred, raw, &mut config, root);

    pred.finish(file).map(|()| config)
}

fn is_worklist_project(text: &str) -> bool {
    let number = match text.split_once('/') {
        Some((owner, rest))
            if !owner.is_empty()
                && owner
                    .chars()
                    .all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '_' | '.' | '-')) =>
        {
            rest
        }
        Some(_) => return false,
        None => text,
    };

    !number.is_empty() && number.chars().all(|ch| ch.is_ascii_digit())
}

fn board(pred: &mut Problems, raw: &Obj, config: &mut Value) {
    let Some(board) = def(raw, "board") else {
        return;
    };
    let Value::Object(board) = board else {
        pred.add("board", "expected a mapping with columns");

        return;
    };

    pred.unknown_keys(board, &["columns"], "board");
    let Some(columns) = def(board, "columns") else {
        return;
    };
    let Value::Object(columns) = columns else {
        pred.add(
            "board.columns",
            &format!(
                "expected a mapping of column name to {}",
                WORK_STATUSES.join(", ")
            ),
        );

        return;
    };

    for name in js_keys(columns) {
        let text = pred.string(columns, name, "board.columns", true);

        if let Some(status) = pred.one_of(
            text.as_deref(),
            WORK_STATUSES,
            &format!("board.columns.{name}"),
        ) {
            put_in(
                config,
                &["boardColumns", &name.trim().to_lowercase()],
                status.into(),
            );
        }
    }
}

fn hooks(pred: &mut Problems, raw: &Obj, config: &mut Value, root: bool) {
    if !root && raw.contains_key("hooks") {
        pred.add("hooks", ROOT_ONLY);

        return;
    }

    let Some(hooks) = def(raw, "hooks") else {
        return;
    };

    let Value::Object(hooks) = hooks else {
        pred.add(
            "hooks",
            "expected a mapping of hook name to a command or a list of commands",
        );

        return;
    };

    pred.unknown_keys(hooks, HOOK_KEYS, "hooks");
    let off = hooks_off(pred, hooks);
    let mut out = Obj::new();

    for name in HOOK_NAMES {
        let Some(value) = def(hooks, name) else {
            continue;
        };
        let list = if let Value::String(sval) = value {
            if sval.is_empty() {
                pred.add(&format!("hooks.{name}"), "expected a non-empty string");
                None
            } else {
                Some(vec![sval.clone()])
            }
        } else {
            pred.string_list(hooks, name, "hooks")
        };
        if let Some(list) = list.filter(|line| !line.is_empty() && !off.contains(name)) {
            out.insert((*name).into(), json!(list));
        }
    }

    if !out.is_empty() {
        put(config, "hooks", Value::Object(out));
    }
}

/// The hooks `hooks.enabled` switches off. A hook it does not name is on.
fn hooks_off(pred: &mut Problems, hooks: &Obj) -> Vec<&'static str> {
    let Some(value) = def(hooks, HOOK_ENABLED) else {
        return Vec::new();
    };
    let path = "hooks.enabled";
    let Value::Object(enabled) = value else {
        pred.add(path, "expected a mapping of hook name to true or false");

        return Vec::new();
    };

    pred.unknown_keys(enabled, HOOK_NAMES, path);

    HOOK_NAMES
        .iter()
        .copied()
        .filter(|name| match def(enabled, name) {
            None | Some(Value::Bool(true)) => false,
            Some(Value::Bool(false)) => true,
            Some(_) => {
                pred.add(&format!("{path}.{name}"), "expected true or false");
                false
            }
        })
        .collect()
}

/// YAML 1.1 reads a bare `off` mode as false.
fn mode_of<'a>(pred: &mut Problems, obj: &Obj, path: &str, choices: &[&'a str]) -> Option<&'a str> {
    if obj.get("mode") == Some(&Value::Bool(false)) {
        return choices.iter().find(|ch| **ch == "off").copied();
    }

    let text = pred.string(obj, "mode", path, false);

    pred.one_of(text.as_deref(), choices, &format!("{path}.mode"))
}

fn check_scope(pred: &mut Problems, raw: &Obj, config: &mut Value, root: bool) {
    let Some(val) = raw.get("check-scope") else {
        return;
    };

    if !root {
        pred.add(
            "check-scope",
            "only allowed in the root config.yml, so a checked-out branch can't loosen it",
        );

        return;
    }

    if val.is_null() {
        return;
    }

    let Value::Object(scope) = val else {
        pred.add(
            "check-scope",
            &format!("expected a mapping with {}", CHECK_SCOPE_KEYS.join(", ")),
        );

        return;
    };

    pred.unknown_keys(scope, CHECK_SCOPE_KEYS, "check-scope");
    let mode = mode_of(pred, scope, "check-scope", CHECK_SCOPE_MODES);
    let max_projects = pred.positive_int(scope, "max-projects", "check-scope", None);
    let full_suite = pred.string_list(scope, "full-suite-recipes", "check-scope");
    let lint = pred.string(scope, "lint", "check-scope", false);
    let lint = pred.one_of(lint.as_deref(), CHECK_SCOPE_LINT, "check-scope.lint");

    if let Some(lint) = lint {
        put_in(config, &["checkScope", "lint"], lint.into());
    }

    if let Some(mode) = mode {
        put_in(config, &["checkScope", "mode"], mode.into());
    }

    if let Some(max) = max_projects {
        put_in(config, &["checkScope", "maxProjects"], max.into());
    }

    if let Some(recipes) = full_suite {
        put_in(config, &["checkScope", "fullSuiteRecipes"], recipes.into());
    }
}

fn check_split(pred: &mut Problems, raw: &Obj, config: &mut Value) {
    if let Some(split) = pred.bool(raw, "check-split", "") {
        put_in(config, &["checkSplit"], split.into());
    }
}

fn check_changed(pred: &mut Problems, raw: &Obj, config: &mut Value) {
    let Some(val) = def(raw, "check-changed") else {
        return;
    };
    let Value::Object(changed) = val else {
        pred.add(
            "check-changed",
            &format!("expected a mapping with {}", CHECK_CHANGED_KEYS.join(", ")),
        );

        return;
    };

    pred.unknown_keys(changed, CHECK_CHANGED_KEYS, "check-changed");
    let split = pred.bool(changed, "split", "check-changed");
    let test_args = pred.string_list(changed, "test-args", "check-changed");

    if let Some(split) = split {
        put_in(config, &["checkChanged", "split"], split.into());
    }

    if let Some(args) = test_args {
        put_in(config, &["checkChanged", "testArgs"], json!(args));
    }
    cargo_commands(pred, changed, config);
    reach_globs(pred, changed, config);
}

/// `check-changed.reach`: by glob, the Cargo packages a file outside every package reaches.
fn reach_globs(pred: &mut Problems, changed: &Obj, config: &mut Value) {
    let Some(val) = def(changed, "reach") else {
        return;
    };
    let Value::Object(reach) = val else {
        pred.add(
            "check-changed.reach",
            "expected a mapping of glob to a list of package names",
        );

        return;
    };

    let globs: Obj = js_keys(reach)
        .into_iter()
        .filter_map(|glob| {
            let names = pred.string_list(reach, glob, "check-changed.reach")?;

            Some((glob.to_owned(), json!(names)))
        })
        .collect();

    put_in(config, &["checkChanged", "reach"], Value::Object(globs));
}

/// `check-changed.cargo`: by target name, a command holding `{packages}`, or `false` for no Cargo scoping.
fn cargo_commands(pred: &mut Problems, changed: &Obj, config: &mut Value) {
    let Some(val) = def(changed, "cargo") else {
        return;
    };
    let Value::Object(commands) = val else {
        pred.add(
            "check-changed.cargo",
            "expected a mapping of target to command",
        );

        return;
    };

    for (target, command) in commands {
        let off = command.as_bool() == Some(false);
        let scoped = command
            .as_str()
            .is_some_and(|text| text.contains("{packages}"));

        if !off && !scoped {
            pred.add(
                &format!("check-changed.cargo.{target}"),
                "expected false or a command with {packages} in it",
            );
        }
    }
    put_in(config, &["checkChanged", "cargo"], val.clone());
}

fn check_assertions(pred: &mut Problems, raw: &Obj, config: &mut Value, root: bool) {
    let Some(val) = raw.get("check-assertions") else {
        return;
    };

    if !root {
        pred.add(
            "check-assertions",
            "only allowed in the root config.yml, so a checked-out branch can't loosen it",
        );

        return;
    }

    if val.is_null() {
        return;
    }

    let Value::Object(gate) = val else {
        pred.add(
            "check-assertions",
            &format!(
                "expected a mapping with {}",
                CHECK_ASSERTIONS_KEYS.join(", ")
            ),
        );

        return;
    };

    pred.unknown_keys(gate, CHECK_ASSERTIONS_KEYS, "check-assertions");
    let mode = mode_of(pred, gate, "check-assertions", GATE_MODES);
    let helpers = pred.string_list(gate, "helpers", "check-assertions");

    if let Some(mode) = mode {
        put_in(config, &["checkAssertions", "mode"], mode.into());
    }

    if let Some(helpers) = helpers {
        put_in(config, &["checkAssertions", "helpers"], json!(helpers));
    }
}

fn diff(pred: &mut Problems, raw: &Obj, config: &mut Value, root: bool) {
    let Some(val) = raw.get("diff") else { return };

    if !root {
        pred.add("diff", "only allowed in the root config.yml, so a checked-out branch can't hide its own files from a reviewer");

        return;
    }

    if val.is_null() {
        return;
    }

    let Value::Object(diff) = val else {
        pred.add(
            "diff",
            &format!("expected a mapping with {}", DIFF_KEYS.join(", ")),
        );

        return;
    };

    pred.unknown_keys(diff, DIFF_KEYS, "diff");
    put_in(
        config,
        &["diff", "generated"],
        json!(
            pred.string_list(diff, "generated", "diff")
                .unwrap_or_default()
        ),
    );

    if let Some(count) = pred.positive_int(diff, "context", "diff", None) {
        put_in(config, &["diff", "context"], count.into());
    }

    if let Some(count) = pred.positive_int(diff, "relaxed-context", "diff", None) {
        put_in(config, &["diff", "relaxedContext"], count.into());
    }

    matters(pred, diff, config);
}

fn matters(pred: &mut Problems, diff: &Obj, config: &mut Value) {
    let matters = match diff.get("matters") {
        None | Some(Value::Null) => return,
        Some(Value::Object(matters)) => matters,
        Some(_) => {
            let keys = MATTERS_KEYS.join(", ");

            pred.add("diff.matters", &format!("expected a mapping with {keys}"));

            return;
        }
    };

    pred.unknown_keys(matters, MATTERS_KEYS, "diff.matters");
    if let Some(paths) = pred.string_list(matters, "paths", "diff.matters") {
        put_in(config, &["diff", "matters", "paths"], json!(paths));
    }
    let Some(off) = pred.string_list(matters, "off", "diff.matters") else {
        return;
    };

    off.iter()
        .filter(|rule| !MATTERS_RULES.contains(&rule.as_str()))
        .for_each(|rule| {
            let known = MATTERS_RULES.join(", ");

            pred.add("diff.matters.off", &format!("{rule} is not one of {known}"));
        });
    put_in(config, &["diff", "matters", "off"], json!(off));
}

fn approvals(pred: &mut Problems, settings: &Obj, config: &mut Value, root: bool) {
    let Some(val) = def(settings, "approvals") else {
        return;
    };

    if !root {
        pred.add("agent.approvals", "only allowed in the root config.yml, so a checked-out branch can't lift its own approvals");

        return;
    }

    let Value::Object(block) = val else {
        pred.add(
            "agent.approvals",
            &format!("expected a mapping with {}", APPROVAL_KINDS.join(", ")),
        );

        return;
    };

    pred.unknown_keys(block, APPROVAL_KINDS, "agent.approvals");

    for (name, stored) in APPROVAL_KINDS
        .iter()
        .zip(["agentFiles", "readmes", "docs", "comments"])
    {
        if let Some(set) = def(block, name) {
            match set.as_bool() {
                Some(on) => put_in(config, &["agent", "approvals", stored], on.into()),
                None => pred.add(&format!("agent.approvals.{name}"), "expected true or false"),
            }
        }
    }
}

fn agent(pred: &mut Problems, raw: &Obj, config: &mut Value, root: bool) {
    let Some(val) = def(raw, "agent") else { return };
    let Value::Object(settings) = val else {
        pred.add(
            "agent",
            &format!("expected a mapping with {}", AGENT_SETTING_KEYS.join(", ")),
        );

        return;
    };

    pred.unknown_keys(settings, AGENT_SETTING_KEYS, "agent");

    approvals(pred, settings, config, root);

    if let Some(close) = def(settings, "close-fully") {
        match close.as_bool() {
            Some(right) => put_in(config, &["agent", "closeFully"], right.into()),
            None => pred.add("agent.close-fully", "expected true or false"),
        }
    }

    commit_style(pred, settings, config);

    if let Some(review) = def(settings, "local-review") {
        match review.as_bool() {
            _ if !root => pred.add("agent.local-review", LOCAL_REVIEW_ROOT_ONLY),
            Some(on) => put_in(config, &["agent", "localReview"], on.into()),
            None => pred.add("agent.local-review", "expected true or false"),
        }
    }

    auto_merge(pred, settings, config, root);

    if let Some(open) = def(settings, "pr-open") {
        match open.as_str().and_then(PrOpen::from_name) {
            _ if !root => pred.add("agent.pr-open", PR_OPEN_ROOT_ONLY),
            Some(mode) => put_in(config, &["agent", "prOpen"], mode.name().into()),
            None => pred.add("agent.pr-open", "expected draft, ready or ready-on-green"),
        }
    }
}

fn comments(pred: &mut Problems, raw: &Obj, config: &mut Value, root: bool) {
    let Some(value) = def(raw, "comments") else {
        return;
    };

    if !root {
        pred.add("comments", COMMENTS_ROOT_ONLY);

        return;
    }
    let Value::Object(block) = value else {
        pred.add("comments", "expected a mapping with mode");

        return;
    };

    pred.unknown_keys(block, &["mode"], "comments");

    if let Some(mode) = def(block, "mode") {
        match mode.as_str().filter(|name| COMMENT_MODES.contains(name)) {
            Some(name) => config["comments"] = json!({ "mode": name }),
            None => pred.add("comments.mode", "expected all, proposal or none"),
        }
    }
}

fn commit_style(pred: &mut Problems, settings: &Obj, config: &mut Value) {
    if let Some(subject) = def(settings, "commit-subject") {
        match subject.as_str().filter(|text| valid_subject(text)) {
            Some(text) => put_in(config, &["agent", "commitSubject"], text.into()),
            None => pred.add(
                "agent.commit-subject",
                "expected one line holding {summary}, without $, backtick, quote or backslash, with no placeholder but {type}, {scope}, {id} and {summary}",
            ),
        }
    }

    if let Some(attribution) = def(settings, "attribution") {
        match attribution.as_bool() {
            Some(on) => put_in(config, &["agent", "attribution"], on.into()),
            None => pred.add("agent.attribution", "expected true or false"),
        }
    }
}

fn auto_merge(pred: &mut Problems, settings: &Obj, config: &mut Value, root: bool) {
    let Some(auto) = def(settings, "auto-merge") else {
        return;
    };
    match auto.as_bool() {
        _ if !root => pred.add("agent.auto-merge", AUTO_MERGE_ROOT_ONLY),
        Some(on) => put_in(config, &["agent", "autoMerge"], on.into()),
        None => pred.add("agent.auto-merge", "expected true or false"),
    }
}

fn check_defer(pred: &mut Problems, raw: &Obj, config: &mut Value) {
    if def(raw, "check-defer").is_none() {
        return;
    }
    if let Some(commands) = pred.string_list(raw, "check-defer", "") {
        config["checkDefer"] = json!(commands);
    }
}

fn check_kinds(pred: &mut Problems, raw: &Obj, config: &mut Value) {
    let Some(val) = def(raw, "check-kinds") else {
        return;
    };
    let Value::Object(recipes) = val else {
        pred.add("check-kinds", "expected a mapping of recipe to check kind");

        return;
    };

    let mut kinds = serde_json::Map::new();

    for recipe in js_keys(recipes) {
        match recipes
            .get(recipe)
            .and_then(Value::as_str)
            .and_then(CheckKind::from_name)
        {
            Some(kind) => {
                kinds.insert(recipe.clone(), json!(kind.name()));
            }
            None => pred.add(
                &format!("check-kinds.{recipe}"),
                "expected one of test, lint, typecheck, format, build, budget, deps, visual, docs, codegen, git or other",
            ),
        }
    }

    put_in(config, &["checkKinds"], Value::Object(kinds));
}

fn check_verify_only(pred: &mut Problems, raw: &Obj, config: &mut Value) {
    if def(raw, "check-verify-only").is_none() {
        return;
    }

    if let Some(commands) = pred.string_list(raw, "check-verify-only", "") {
        config["checkVerifyOnly"] = json!(commands);
    }
}

fn check_inputs(pred: &mut Problems, raw: &Obj, config: &mut Value) {
    let Some(val) = def(raw, "check-inputs") else {
        return;
    };
    let Value::Object(inputs) = val else {
        pred.add(
            "check-inputs",
            "expected a mapping of check command to a list of globs",
        );

        return;
    };

    for command in js_keys(inputs) {
        match pred.string_list(inputs, command, "check-inputs") {
            Some(globs) if globs.is_empty() => pred.add(
                &format!("check-inputs.{command}"),
                "expected at least one glob",
            ),
            Some(globs) => put_in(config, &["checkInputs", command], json!(globs)),
            None => {}
        }
    }
}

fn mcp_servers_and_buttons(pred: &mut Problems, raw: &Obj, config: &mut Value, root: bool) {
    if def(raw, "mcp-servers").is_some() {
        if root {
            config["mcpServers"] =
                json!(pred.string_list(raw, "mcp-servers", "").unwrap_or_default());
        } else {
            pred.add("mcp-servers", ROOT_ONLY);
        }
    }

    if !root && raw.contains_key("buttons") {
        pred.add("buttons", ROOT_ONLY);

        return;
    }

    let Some(buttons) = def(raw, "buttons") else {
        return;
    };

    let Value::Array(buttons) = buttons else {
        pred.add("buttons", "expected a list");

        return;
    };
    let mut seen: HashSet<String> = HashSet::new();
    let mut out: Vec<Value> = Vec::new();

    for (idx, entry) in buttons.iter().enumerate() {
        let here = format!("buttons[{idx}]");
        let Value::Object(entry) = entry else {
            pred.add(&here, "expected a mapping");

            continue;
        };

        out.extend(validate_button(pred, entry, &here, &mut seen));
    }

    put(config, "buttons", Value::Array(out));
}

fn button_layout(pred: &mut Problems, raw: &Obj, config: &mut Value, root: bool) {
    let Some(layout) = def(raw, "button-layout") else {
        return;
    };

    if !root {
        pred.add(
            "button-layout",
            "only allowed in the root config.yml, so a checked-out branch can't hide your buttons",
        );

        return;
    }

    let layout = validate_layout(pred, layout);

    if let Some(Value::Array(buttons)) = config.get_mut("buttons") {
        *buttons = laid_out(buttons, &layout);
    }
}

fn commands(pred: &mut Problems, raw: &Obj, config: &mut Value) {
    let Some(val) = def(raw, "commands") else {
        return;
    };
    let Value::Object(commands) = val else {
        pred.add(
            "commands",
            "expected a mapping of command name to shell command",
        );

        return;
    };

    pred.unknown_keys(commands, COMMAND_NAMES, "commands");

    for name in COMMAND_NAMES {
        if let Some(command) = pred
            .string(commands, name, "commands", false)
            .filter(|ch| !ch.is_empty())
        {
            put_in(config, &["commands", *name], command.into());
        }
    }
}

fn bool_or_true(pred: &mut Problems, obj: &Obj, key: &str, path: &str) -> bool {
    match def(obj, key) {
        None => true,
        Some(Value::Bool(right)) => *right,
        Some(_) => {
            pred.add(&format!("{path}.{key}"), "expected true or false");

            true
        }
    }
}

fn review(pred: &mut Problems, raw: &Obj, config: &mut Value) {
    let Some(val) = def(raw, "review") else {
        return;
    };
    let Value::Object(review) = val else {
        pred.add("review", "expected a mapping");

        return;
    };

    pred.unknown_keys(review, REVIEW_KEYS, "review");

    if let Some(personas) = pred.string_list(review, "personas", "review") {
        put_in(config, &["review", "personas"], json!(personas));
    }

    put_in(
        config,
        &["review", "exclude"],
        json!(
            pred.string_list(review, "exclude", "review")
                .unwrap_or_default()
        ),
    );
    put_in(
        config,
        &["review", "localDir"],
        pred.string(review, "local-dir", "review", false)
            .unwrap_or_else(|| PERSONA_DIR.into())
            .into(),
    );
    put_in(
        config,
        &["review", "shipPr"],
        bool_or_true(pred, review, "ship-pr", "review").into(),
    );
    put_in(
        config,
        &["review", "maxParallel"],
        pred.positive_int(review, "max-parallel", "review", Some(HARNESS_SUBAGENT_CAP))
            .unwrap_or(0)
            .into(),
    );
    put_in(
        config,
        &["review", "record"],
        bool_or_true(pred, review, "record", "review").into(),
    );
    put_in(
        config,
        &["review", "coderabbit"],
        parse_coderabbit(pred, review.get("coderabbit")),
    );
}

fn parse_coderabbit(pred: &mut Problems, raw: Option<&Value>) -> Value {
    let mut out =
        json!({ "enabled": "auto", "flags": [], "timeoutSeconds": 300, "pendingSeconds": 300 });
    let Some(raw) = raw.filter(|res| !res.is_null()) else {
        return out;
    };
    let Value::Object(raw) = raw else {
        pred.add(
            "review.coderabbit",
            &format!("expected a mapping with {}", CODERABBIT_KEYS.join(", ")),
        );

        return out;
    };

    pred.unknown_keys(raw, CODERABBIT_KEYS, "review.coderabbit");

    match def(raw, "enabled") {
        None => {}
        Some(val @ Value::Bool(_)) => put(&mut out, "enabled", val.clone()),
        Some(Value::String(sval)) if sval == "auto" => put(&mut out, "enabled", "auto".into()),
        Some(val) => pred.add(
            "review.coderabbit.enabled",
            &format!("expected true, false or auto (got {})", stringify(val)),
        ),
    }

    let flags = pred
        .string_list(raw, "flags", "review.coderabbit")
        .unwrap_or_default();

    for (idx, flag) in flags.iter().enumerate() {
        if let Some(problem) = flag_problem(flag) {
            pred.add(&format!("review.coderabbit.flags[{idx}]"), &problem);
        }
    }

    put(&mut out, "flags", json!(flags));

    if let Some(count) = pred.positive_int(
        raw,
        "timeout-seconds",
        "review.coderabbit",
        Some(MAX_CODERABBIT_TIMEOUT_SECONDS),
    ) {
        put(&mut out, "timeoutSeconds", count.into());
    }

    if let Some(count) = pred.positive_int(
        raw,
        "pending-seconds",
        "review.coderabbit",
        Some(MAX_CODERABBIT_PENDING_SECONDS),
    ) {
        put(&mut out, "pendingSeconds", count.into());
    }

    out
}

fn ci(pred: &mut Problems, raw: &Obj, config: &mut Value, root: bool) {
    let Some(val) = raw.get("ci") else { return };

    if !root {
        pred.add("ci", "only allowed in the root config.yml, so a checked-out branch can't exempt its own failing checks");

        return;
    }

    if val.is_null() {
        return;
    }

    let Value::Object(ci) = val else {
        pred.add("ci", "expected a mapping with gates");

        return;
    };

    pred.unknown_keys(ci, CI_KEYS, "ci");
    let gates = pred.string_list(ci, "gates", "ci").unwrap_or_default();

    for gate in &gates {
        pred.pattern_ok(gate);
    }

    put_in(config, &["ci", "gates"], json!(gates));
}

fn loop_config(pred: &mut Problems, raw: &Obj, config: &mut Value) {
    let Some(val) = def(raw, "loop") else { return };
    let Value::Object(lp) = val else {
        pred.add("loop", "expected a mapping with pr, approve, plan");

        return;
    };

    pred.unknown_keys(lp, &["pr", "approve", "plan"], "loop");

    match def(lp, "approve") {
        None => put_in(config, &["loop", "approve"], "ask".into()),
        Some(Value::String(sval)) if sval == "ask" || sval == "auto" => {
            put_in(config, &["loop", "approve"], sval.clone().into());
        }
        Some(_) => pred.add("loop.approve", "expected ask or auto"),
    }

    put_in(
        config,
        &["loop", "pr"],
        bool_or_true(pred, lp, "pr", "loop").into(),
    );
    put_in(
        config,
        &["loop", "plan"],
        bool_or_true(pred, lp, "plan", "loop").into(),
    );
}

fn sync_config(pred: &mut Problems, raw: &Obj, config: &mut Value) {
    let Some(val) = def(raw, "sync") else { return };
    let Value::Object(map) = val else {
        pred.add("sync", "expected a mapping with strategy");

        return;
    };

    pred.unknown_keys(map, &["strategy"], "sync");

    match def(map, "strategy") {
        None => {}
        Some(Value::String(sval)) if sval == "merge" || sval == "rebase" => {
            put(config, "sync", json!({ "strategy": sval }));
        }
        Some(_) => pred.add("sync.strategy", "expected merge or rebase"),
    }
}

fn branch(pred: &mut Problems, raw: &Obj, config: &mut Value) {
    let Some(val) = def(raw, "branch") else {
        return;
    };
    let Value::Object(right) = val else {
        pred.add("branch", "expected a mapping with unique");

        return;
    };

    pred.unknown_keys(right, &["unique"], "branch");

    match def(right, "unique") {
        None => put_in(config, &["branch", "unique"], "collision".into()),
        Some(Value::String(sval)) if matches!(sval.as_str(), "collision" | "always" | "never") => {
            put_in(config, &["branch", "unique"], sval.clone().into());
        }
        Some(_) => pred.add("branch.unique", "expected collision, always, never"),
    }
}

fn icebox(pred: &mut Problems, raw: &Obj, config: &mut Value) {
    let Some(val) = def(raw, "icebox") else {
        return;
    };
    let Value::Object(icebox) = val else {
        pred.add("icebox", "expected a mapping with prune, idle-days");

        return;
    };

    pred.unknown_keys(icebox, ICEBOX_KEYS, "icebox");
    let prune = pred
        .string_list(icebox, "prune", "icebox")
        .unwrap_or_default();

    for path in &prune {
        if !is_prunable_path(path) {
            pred.add(
                "icebox.prune",
                &format!("'{path}' must be a path inside the repo, such as node_modules or target"),
            );
        }
    }

    put_in(config, &["icebox", "prune"], json!(prune));

    if let Some(days) = pred.positive_int(icebox, "idle-days", "icebox", None) {
        put_in(config, &["icebox", "idleDays"], days.into());
    }
}

fn pre_commit(pred: &mut Problems, raw: &Obj, config: &mut Value) {
    let Some(val) = def(raw, "pre-commit") else {
        return;
    };
    let Value::Object(pre) = val else {
        pred.add("pre-commit", "expected a mapping with skip, run");

        return;
    };

    pred.unknown_keys(pre, PRE_COMMIT_KEYS, "pre-commit");
    let skip = def(pre, "skip");

    if let Some(skip) = skip
        && !skip.is_boolean()
    {
        pred.add(
            "pre-commit.skip",
            &format!("expected true or false (got {})", stringify(skip)),
        );
    }

    let run = pred.string(pre, "run", "pre-commit", false);
    let skips = skip.and_then(Value::as_bool).unwrap_or(true);

    put(
        config,
        "preCommit",
        run.map_or_else(
            || json!({ "skip": skips }),
            |run| json!({ "skip": skips, "run": run }),
        ),
    );
}

fn pr_artifacts(pred: &mut Problems, raw: &Obj, config: &mut Value) {
    match def(raw, "pr-artifacts") {
        None => {}
        Some(Value::Bool(on)) => put(config, "prArtifacts", Value::Bool(*on)),
        Some(other) => pred.add(
            "pr-artifacts",
            &format!("expected true or false (got {})", stringify(other)),
        ),
    }
}

fn parse_ide(pred: &mut Problems, raw: Option<&Value>) -> Option<Obj> {
    let raw = raw.filter(|res| !res.is_null())?;

    match raw {
        Value::String(name) => pred.one_of(Some(name), IDES, "ide").map(default_ide),
        Value::Object(raw) => {
            pred.unknown_keys(raw, IDE_KEYS, "ide");
            let name_text = pred.string(raw, "name", "ide", true);
            let name = pred.one_of(name_text.as_deref(), IDES, "ide.name");
            let link = pred.string(raw, "link", "ide", false);

            if let Some(link) = &link {
                for problem in link_template_problems(link) {
                    pred.add("ide.link", &problem);
                }
            }

            if let Some(github) = raw.get("github")
                && !github.is_boolean()
            {
                pred.add("ide.github", "expected true or false");
            }

            let name = name?;
            let github = raw.get("github") != Some(&Value::Bool(false));
            let mut ide = default_ide(name);

            if let Some(link) = link {
                ide.insert("link".into(), link.into());
            }

            ide.insert("github".into(), github.into());

            Some(ide)
        }
        Value::Null | Value::Bool(_) | Value::Number(_) | Value::Array(_) => {
            pred.add(
                "ide",
                &format!(
                    "expected one of {}, or a mapping with {}",
                    IDES.join(", "),
                    IDE_KEYS.join(", ")
                ),
            );

            None
        }
    }
}

fn shell(pred: &mut Problems, raw: &Obj, config: &mut Value) {
    let Some(val) = def(raw, "shell") else { return };

    match val {
        Value::String(sval) if sval.is_empty() => {
            pred.add("shell", "expected a non-empty string or a mapping");
        }
        Value::String(sval) => put(config, "shell", json!({ "enter": sval, "key": [] })),
        Value::Object(shell) => {
            pred.unknown_keys(shell, SHELL_KEYS, "shell");
            let enter = pred.string(shell, "enter", "shell", true);
            let env = pred.string(shell, "env", "shell", false);
            let key = pred.string_list(shell, "key", "shell").unwrap_or_default();

            if !key.is_empty() && present(env.as_ref()).is_none() {
                pred.add(
                    "shell.key",
                    "needs shell.env. The key only invalidates a cached env",
                );
            }

            if let Some(enter) = enter.filter(|err| !err.is_empty()) {
                let mut spec = json!({ "enter": enter, "key": key });

                if let Some(env) = present(env.as_ref()) {
                    put(&mut spec, "env", env.clone().into());
                }

                put(config, "shell", spec);
            }
        }
        Value::Null | Value::Bool(_) | Value::Number(_) | Value::Array(_) => pred.add(
            "shell",
            "expected a command prefix or a mapping with enter, env, key",
        ),
    }
}

fn set_queue(config: &mut Value, field: &str, value: Option<i64>) {
    if let Some(val) = value {
        put_in(config, &["checkQueue", field], val.into());
    }
}

fn check_queue(pred: &mut Problems, raw: &Obj, config: &mut Value, root: bool) {
    let Some(val) = def(raw, "check-queue") else {
        return;
    };
    let Value::Object(queue) = val else {
        pred.add(
            "check-queue",
            &format!("expected a mapping with {}", CHECK_QUEUE_KEYS.join(", ")),
        );

        return;
    };
    let path = "check-queue";

    pred.unknown_keys(queue, CHECK_QUEUE_KEYS, path);
    let val = pred.positive_int(queue, "max-load-percent", path, None);
    set_queue(config, "maxLoadPercent", val);
    let val = pred.positive_int(queue, "max-cpu-percent", path, None);
    set_queue(config, "maxCpuPercent", val);
    let val = pred.positive_int(queue, "max-parallel", path, None);
    set_queue(config, "maxParallel", val);
    let timeout = pred.positive_int(queue, "timeout-seconds", path, None);

    if root {
        set_queue(config, "timeoutSeconds", timeout);
    }

    let threads = pred.whole_int(queue, "threads", path);

    if root {
        set_queue(config, "threads", threads);
        let val = pred.whole_int(queue, "heavy-max-parallel", path);
        set_queue(config, "heavyMaxParallel", val);
        let val = pred.whole_int(queue, "heavy-threads", path);
        set_queue(config, "heavyThreads", val);
        let val = pred.whole_int(queue, "heavy-memory-mb", path);
        set_queue(config, "heavyMemoryMb", val);
        let val = pred.whole_int(queue, "heavy-memory-floor-mb", path);
        set_queue(config, "heavyMemoryFloorMb", val);
        let val = pred.whole_int(queue, "job-budget", path);
        set_queue(config, "jobBudget", val);
        let val = pred.whole_int(queue, "heavy-skip-queue-seconds", path);
        set_queue(config, "heavySkipQueueSeconds", val);
        let val = pred.positive_int(queue, "heavy-timeout-seconds", path, Some(3600.0));
        set_queue(config, "heavyTimeoutSeconds", val);
        let val = pred.whole_int(queue, "timeout-headroom", path);
        set_queue(config, "timeoutHeadroom", val);
        let val = pred.positive_int(queue, "max-timeout-seconds", path, Some(3600.0));
        set_queue(config, "maxTimeoutSeconds", val);

        if let Some(sccache) = pred.bool(queue, "sccache", path) {
            put_in(config, &["checkQueue", "sccache"], sccache.into());
        }

        if let Some(rules) = parse_timeout_rules(pred, queue) {
            put_in(config, &["checkQueue", "timeoutRules"], Value::Array(rules));
        }
    }

    let val = pred.positive_int(queue, "stall-seconds", path, None);
    set_queue(config, "stallSeconds", val);
    let val = pred.positive_int(queue, "wait-seconds", path, None);
    set_queue(config, "waitSeconds", val);
    let val = pred.whole_int(queue, "skip-queue-seconds", path);
    set_queue(config, "skipQueueSeconds", val);

    if let Some(reuse) = pred.bool(queue, "reuse-ref-checks", path) {
        put_in(config, &["checkQueue", "reuseRefChecks"], reuse.into());
    }

    if let Some(dirs) = pred.string_list(queue, "bin-dirs", path) {
        put_in(config, &["checkQueue", "binDirs"], json!(dirs));
    }

    let priority = pred.string(queue, "priority", path, false);
    let rules = parse_priority_rules(pred, queue);

    if let Some(priority) = present(priority.as_ref()) {
        put_in(config, &["checkQueue", "priority"], priority.clone().into());
    }

    if let Some(rules) = rules {
        put_in(
            config,
            &["checkQueue", "priorityRules"],
            Value::Array(rules),
        );
    }
}

fn parse_timeout_rules(pred: &mut Problems, queue: &Obj) -> Option<Vec<Value>> {
    let rules = def(queue, "timeout-rules")?;
    let Value::Array(rules) = rules else {
        pred.add(
            "check-queue.timeout-rules",
            "expected a list of { match, seconds }",
        );

        return None;
    };
    let mut out = Vec::new();

    for (idx, rule) in rules.iter().enumerate() {
        let here = format!("check-queue.timeout-rules[{idx}]");
        let Value::Object(rule) = rule else {
            pred.add(&here, "expected a mapping with match and seconds");

            continue;
        };

        pred.unknown_keys(rule, TIMEOUT_RULE_KEYS, &here);
        let matcher = pred.string(rule, "match", &here, true);
        let seconds = pred.positive_int(rule, "seconds", &here, Some(3600.0));

        if seconds.is_none() {
            pred.add(&here, "needs seconds");
        }

        if let (Some(matcher), Some(seconds)) = (matcher.filter(|msg| !msg.is_empty()), seconds) {
            out.push(json!({ "match": matcher, "seconds": seconds }));
        }
    }

    Some(out)
}

fn pattern(pred: &mut Problems, obj: &Obj, key: &str, here: &str) -> Option<String> {
    let source = pred.string(obj, key, here, false)?;

    pred.pattern_ok(&source).then_some(source)
}

fn parse_priority_rules(pred: &mut Problems, queue: &Obj) -> Option<Vec<Value>> {
    let rules = def(queue, "priority-rules")?;
    let Value::Array(rules) = rules else {
        pred.add(
            "check-queue.priority-rules",
            "expected a list of { priority, branch?, item?, type?, label? }",
        );

        return None;
    };
    let mut out = Vec::new();

    for (idx, rule) in rules.iter().enumerate() {
        let here = format!("check-queue.priority-rules[{idx}]");
        let Value::Object(rule) = rule else {
            pred.add(
                &here,
                "expected a mapping with priority and one of branch, item, type, label",
            );

            continue;
        };

        pred.unknown_keys(rule, PRIORITY_RULE_KEYS, &here);
        let priority = pred.string(rule, "priority", &here, true);
        let found: Vec<(&str, Option<String>)> = ["branch", "item", "type", "label"]
            .into_iter()
            .map(|kind| (kind, pattern(pred, rule, kind, &here)))
            .collect();

        if found.iter().all(|(_, val)| val.is_none()) {
            pred.add(&here, "needs branch, item, type or label. A rule with none matches every claim (use check-queue.priority for that)");
        }

        let Some(priority) = priority.filter(|sval| !sval.is_empty()) else {
            continue;
        };
        let mut parsed = Obj::new();
        parsed.insert("priority".into(), priority.into());

        for (key, value) in found {
            if let Some(value) = value {
                parsed.insert(key.into(), value.into());
            }
        }

        out.push(Value::Object(parsed));
    }

    Some(out)
}
