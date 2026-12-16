//! `validateConfig`: one parsed config layer, checked key by key with the TypeScript error text.

#![allow(
    clippy::indexing_slicing,
    reason = "these values are objects this module built or just matched, so a key it indexes exists"
)]

use crate::error::ConfigError;
use crate::js::{Json, Obj, def, fmt_num, is_extension_key, js_keys, stringify, whole};
use crate::problems::Problems;
use serde_json::{Value, json};
use std::collections::HashSet;

/// How a layer is read: `partial` layers may omit required keys; `root` allows the root-only keys.
#[derive(Debug, Clone, Copy, Default)]
pub struct Options {
    /// The layer is one of several that are merged, so a missing required key may come from another.
    pub partial: bool,
    /// The layer comes from the root config.yml, which alone may set the root-only keys.
    pub root: bool,
}

pub(crate) const CONFIG_VERSION: i64 = 1;
const ROOT_ONLY: &str =
    "only allowed in the root config.yml, so a checked-out branch can't run commands";

const TOP_KEYS: &[&str] = &[
    "version",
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
    "check-scope",
    "check-assertions",
    "check-changed",
    "icebox",
    "pre-commit",
    "loop",
    "branch",
    "diff",
    "hooks",
    "buttons",
    "mcp-servers",
    "agent",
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
];
const WORKLIST_SCOPES: &[&str] = &["assigned", "unassigned", "all"];
const BRANCH_PLACEHOLDERS: &[&str] = &["id", "number", "slug", "type"];
const WORKSPACE_PLACEHOLDERS: &[&str] = &["id", "number", "repo"];
const WORK_STATUSES: &[&str] = &["todo", "in-progress", "blocked", "done"];
const APP_KEYS: &[&str] = &[
    "id", "label", "dir", "start", "stop", "prepare", "ports", "ready", "open", "when",
];
const APP_WHEN: &[&str] = &["always", "feature-branch"];
const COMMAND_NAMES: &[&str] = &["lint", "typecheck", "test", "build", "format"];
const HOOK_NAMES: &[&str] = &["post-add", "post-checkout", "post-pr", "pre-remove"];
const BUTTON_KEYS: &[&str] = &["id", "label", "status", "run", "url", "side"];
const CHECK_SCOPE_KEYS: &[&str] = &["mode", "max-projects"];
const CHECK_SCOPE_MODES: &[&str] = &["enforce", "warn", "off"];
const CHECK_ASSERTIONS_KEYS: &[&str] = &["mode", "helpers"];
const GATE_MODES: &[&str] = &["fail", "warn", "off"];
const CHECK_CHANGED_KEYS: &[&str] = &["split", "test-args"];
const DIFF_KEYS: &[&str] = &["generated", "context", "relaxed-context"];
const AGENT_SETTING_KEYS: &[&str] = &["zero-comments"];
const REVIEW_KEYS: &[&str] = &[
    "personas",
    "exclude",
    "local-dir",
    "ship-pr",
    "max-parallel",
    "record",
    "coderabbit",
];
const CODERABBIT_KEYS: &[&str] = &["enabled", "flags", "timeout-seconds"];
const CI_KEYS: &[&str] = &["gates"];
const ICEBOX_KEYS: &[&str] = &["prune", "idle-days"];
const PRE_COMMIT_KEYS: &[&str] = &["skip", "run"];
const SHELL_KEYS: &[&str] = &["enter", "env", "key"];
const IDES: &[&str] = &["vscode", "zed", "webstorm", "none"];
const IDE_KEYS: &[&str] = &["name", "link", "github"];
const CHECK_QUEUE_KEYS: &[&str] = &[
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
    "priority",
    "priority-rules",
];
const TIMEOUT_RULE_KEYS: &[&str] = &["match", "seconds"];
const PRIORITY_RULE_KEYS: &[&str] = &["priority", "branch", "item", "type", "label"];
const PERSONA_DIR: &str = ".overbridge/personas";
const HARNESS_SUBAGENT_CAP: f64 = 20.0;
const MAX_CODERABBIT_TIMEOUT_SECONDS: f64 = 7200.0;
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

fn default_config() -> Value {
    json!({
        "version": CONFIG_VERSION,
        "boardColumns": {},
        "apps": [],
        "commands": {},
        "review": { "exclude": [], "localDir": PERSONA_DIR, "shipPr": true, "maxParallel": 0, "record": true, "coderabbit": { "enabled": "auto", "flags": [], "timeoutSeconds": 1200 } },
        "ci": { "gates": [] },
        "diff": { "generated": [], "context": 1, "relaxedContext": 3 },
        "checkQueue": {
            "maxLoadPercent": 300, "maxCpuPercent": 75, "timeoutSeconds": 120, "heavyTimeoutSeconds": 360, "timeoutRules": [], "timeoutHeadroom": 2,
            "maxTimeoutSeconds": 480, "stallSeconds": 60, "waitSeconds": 900, "skipQueueSeconds": 10, "reuseRefChecks": true, "binDirs": ["node_modules/.bin"],
            "threads": 2, "heavyMaxParallel": 1, "heavyThreads": 1, "heavyMemoryMb": 4096, "priorityRules": [], "classes": default_classes(),
        },
        "checkInputs": {},
        "agent": { "zeroComments": false },
        "checkChanged": { "split": true, "testArgs": ["--changed", "{base}"] },
        "checkScope": { "mode": "enforce", "maxProjects": 5 },
        "checkAssertions": { "mode": "warn", "helpers": [] },
        "icebox": { "prune": [] },
        "preCommit": { "skip": true },
        "loop": { "pr": true, "approve": "ask" },
        "branch": { "unique": "collision" },
        "buttons": [],
        "mcpServers": [],
    })
}

/// The text of every `{name}` in `template`, in order.
#[expect(
    clippy::string_slice,
    reason = "the indices come from finding ASCII braces, so they sit on char boundaries"
)]
fn placeholders(template: &str) -> Vec<&str> {
    let mut used: Vec<&str> = Vec::new();
    let mut rest = template;

    while let Some(open) = rest.find('{') {
        let Some(close) = rest[open + 1..].find('}') else {
            break;
        };
        used.push(&rest[open + 1..open + 1 + close]);
        rest = &rest[open + close + 2..];
    }

    used
}

/// Problems with a name template: unknown placeholders, and a missing `{id}`/`{number}` when one is required.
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

    if needs_id && !used.iter().any(|pred| *pred == "id" || *pred == "number") {
        problems.push("needs {id} or {number}, so a branch names its item".to_owned());
    }

    problems
}

/// `ide.link` problems: unknown placeholders, or no file in it.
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

pub(crate) fn app_id_ok(id: &str) -> bool {
    let mut chars = id.chars();

    chars.next().is_some_and(|ch| ch.is_ascii_alphanumeric())
        && chars.all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '.' | '_' | '-'))
}

fn app_id_message(id: &str) -> String {
    format!(
        "'{id}' must start with a letter or digit and use only letters, digits, '.', '_' and '-'"
    )
}

fn port_ok(val: &Value) -> bool {
    whole(val).is_some_and(|func| (1.0..=65535.0).contains(&func))
}

/// A path below the repo root: no `..`, no absolute path, no glob or pathspec magic, and never git's or the workspace's own files.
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

/// Validate parsed YAML. The error names `file` and every offending key. With `partial`, `raw` is one layer
/// of a merged config, so a missing required key is not an error. With `root`, the root-only keys (`hooks`,
/// `buttons`, `mcp-servers`) are allowed, and `check-queue.timeout-seconds` is read rather than ignored.
///
/// # Errors
/// [`ConfigError::Rejected`] with the TypeScript parser's text, or [`ConfigError::Defer`].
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
        config["extensions"] = Value::Object(extensions);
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
    check_assertions(&mut pred, raw, &mut config, root);
    diff(&mut pred, raw, &mut config, root);
    agent(&mut pred, raw, &mut config);
    check_inputs(&mut pred, raw, &mut config);
    mcp_servers_and_buttons(&mut pred, raw, &mut config, root);
    commands(&mut pred, raw, &mut config);
    review(&mut pred, raw, &mut config);
    ci(&mut pred, raw, &mut config, root);
    loop_config(&mut pred, raw, &mut config);
    branch(&mut pred, raw, &mut config);
    icebox(&mut pred, raw, &mut config);
    pre_commit(&mut pred, raw, &mut config);

    if let Some(ide) = parse_ide(&mut pred, raw.get("ide")) {
        config["ide"] = Value::Object(ide);
    }

    shell(&mut pred, raw, &mut config);
    check_queue(&mut pred, raw, &mut config, root);

    pred.finish(file).map(|()| config)
}

#[expect(
    clippy::too_many_lines,
    reason = "one block per key, in the order the TypeScript parser reports problems"
)]
fn project_management(pred: &mut Problems, raw: &Obj, config: &mut Value) {
    let Some(pm) = def(raw, "project-management") else {
        return;
    };
    let Value::Object(pm) = pm else {
        pred.add(
            "project-management",
            "expected a mapping with name and project",
        );

        return;
    };
    let path = "project-management";

    pred.unknown_keys(pm, PM_KEYS, path);
    let name_text = pred.string(pm, "name", path, true);
    let name = pred.one_of(name_text.as_deref(), PM_NAMES, "project-management.name");
    let project = pred.string(pm, "project", path, true);
    let url = pred.string(pm, "url", path, false);
    let tech_debt = pred.string(pm, "tech-debt", path, false);
    let branch = pred.string(pm, "branch", path, false);

    if let Some(branch) = present(branch.as_ref()) {
        for problem in template_problems(branch, BRANCH_PLACEHOLDERS, true) {
            pred.add("project-management.branch", &problem);
        }
    }

    let workspace = pred.string(pm, "workspace", path, false);

    if let Some(workspace) = present(workspace.as_ref()) {
        for problem in template_problems(workspace, WORKSPACE_PLACEHOLDERS, true) {
            pred.add("project-management.workspace", &problem);
        }
    }

    let issue_type = pred.string(pm, "issue-type", path, false);
    let worklist_jql = if pm.get("worklist-jql").and_then(Value::as_str) == Some("") {
        Some(String::new())
    } else {
        pred.string(pm, "worklist-jql", path, false)
    };
    let scope_text = pred.string(pm, "worklist-scope", path, false);
    let worklist_scope = pred.one_of(
        scope_text.as_deref(),
        WORKLIST_SCOPES,
        "project-management.worklist-scope",
    );
    let worklist_project = pred.string(pm, "worklist-project", path, false);

    if let Some(project) = present(worklist_project.as_ref())
        && !is_worklist_project(project)
    {
        pred.add(
            "project-management.worklist-project",
            "expected <owner>/<number> or a project number, e.g. DavidDudson/2",
        );
    }

    let worklist_statuses = pred.string_list(pm, "worklist-statuses", path);
    let mut branch_types: Option<Obj> = None;

    if let Some(types) = def(pm, "branch-types") {
        if let Value::Object(types) = types {
            let mut out = Obj::new();

            for ty in js_keys(types) {
                if let Some(value) = pred.string(types, ty, "project-management.branch-types", true)
                {
                    out.insert(ty.clone(), value.into());
                }
            }

            branch_types = Some(out);
        } else {
            pred.add(
                "project-management.branch-types",
                "expected a mapping of item type to branch type",
            );
        }
    }

    let (Some(name), Some(project)) = (name, project.filter(|sval| !sval.is_empty())) else {
        return;
    };
    let mut out = Obj::new();
    out.insert("name".into(), name.into());
    out.insert("project".into(), project.into());

    for (key, value) in [
        ("url", &url),
        ("techDebt", &tech_debt),
        ("branch", &branch),
        ("workspace", &workspace),
        ("issueType", &issue_type),
    ] {
        if let Some(val) = present(value.as_ref()) {
            out.insert(key.into(), val.clone().into());
        }
    }

    if let Some(types) = branch_types {
        out.insert("branchTypes".into(), Value::Object(types));
    }

    if let Some(jql) = worklist_jql {
        out.insert("worklistJql".into(), jql.into());
    }

    if let Some(scope) = worklist_scope {
        out.insert("worklistScope".into(), scope.into());
    }

    if let Some(project) = present(worklist_project.as_ref()) {
        out.insert("worklistProject".into(), project.clone().into());
    }

    if let Some(statuses) = worklist_statuses {
        out.insert("worklistStatuses".into(), json!(statuses));
    }

    config["projectManagement"] = Value::Object(out);
}

/// `/^(?:[\w.-]+\/)?\d+$/`.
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
            config["boardColumns"][name.trim().to_lowercase()] = status.into();
        }
    }
}

fn apps(pred: &mut Problems, raw: &Obj, config: &mut Value) {
    let Some(apps) = def(raw, "apps") else { return };
    let Value::Array(apps) = apps else {
        pred.add("apps", "expected a list");

        return;
    };
    let mut seen: HashSet<String> = HashSet::new();
    let mut out: Vec<Value> = Vec::new();

    for (idx, entry) in apps.iter().enumerate() {
        let path = format!("apps[{idx}]");
        let Value::Object(entry) = entry else {
            pred.add(&path, "expected a mapping");

            continue;
        };
        let before = pred.list.len();

        if let Some(app) = validate_app(entry, &path, pred) {
            let id = app["id"].as_str().unwrap_or_default().to_owned();

            if seen.contains(&id) {
                pred.add(&format!("{path}.id"), &format!("duplicate app id '{id}'"));
            }

            seen.insert(id);

            if pred.list.len() == before {
                out.push(app);
            }
        }
    }

    config["apps"] = Value::Array(out);
}

fn validate_app(entry: &Obj, path: &str, pred: &mut Problems) -> Option<Value> {
    pred.unknown_keys(entry, APP_KEYS, path);
    let id = pred.string(entry, "id", path, true);

    if let Some(id) = &id
        && !app_id_ok(id)
    {
        pred.add(&format!("{path}.id"), &app_id_message(id));
    }

    let start = pred.string(entry, "start", path, true);
    let label = pred.string(entry, "label", path, false);
    let dir = pred.string(entry, "dir", path, false);
    let prepare = pred.string(entry, "prepare", path, false);
    let stop = if def(entry, "stop").is_some() {
        pred.string(entry, "stop", path, false)
    } else {
        None
    };
    let mut ports: Vec<Value> = Vec::new();

    if let Some(val) = entry.get("ports") {
        match val {
            Value::Array(items) if items.iter().all(port_ok) => {
                let unique: HashSet<String> = items
                    .iter()
                    .filter_map(|val| whole(val).map(fmt_num))
                    .collect();

                if unique.len() == items.len() {
                    ports.clone_from(items);
                } else {
                    pred.add(&format!("{path}.ports"), "duplicate port");
                }
            }
            _ => pred.add(
                &format!("{path}.ports"),
                "expected a list of ports (1-65535)",
            ),
        }
    }

    let ready = parse_ready(pred, entry, path);
    let mut open = false;

    if let Some(val) = entry.get("open") {
        match val.as_bool() {
            Some(right) => open = right,
            None => pred.add(&format!("{path}.open"), "expected true or false"),
        }
    }

    let when_text = pred.string(entry, "when", path, false);
    let when = pred
        .one_of(when_text.as_deref(), APP_WHEN, &format!("{path}.when"))
        .unwrap_or("always");
    let ready_url = ready.as_ref().and_then(|res| {
        (res["kind"] == "http").then(|| res["url"].as_str().unwrap_or_default().to_owned())
    });
    let uses_port = [
        start.as_deref(),
        stop.as_deref(),
        prepare.as_deref(),
        ready_url.as_deref(),
    ]
    .iter()
    .any(|sval| sval.is_some_and(|sval| sval.contains("{port}")));

    if uses_port && ports.is_empty() {
        pred.add(
            &format!("{path}.ports"),
            "required when a command or ready url uses {port}",
        );
    }

    if ready
        .as_ref()
        .is_some_and(|res| res["kind"] == "tcp" && !res.contains_key("port"))
        && ports.is_empty()
    {
        pred.add(&format!("{path}.ready.tcp"), "{port} needs ports");
    }

    let (Some(id), Some(start)) = (
        id.filter(|sval| !sval.is_empty()),
        start.filter(|sval| !sval.is_empty()),
    ) else {
        return None;
    };
    let mut app = Obj::new();
    app.insert("id".into(), id.clone().into());
    app.insert("label".into(), label.unwrap_or(id).into());
    app.insert("dir".into(), dir.unwrap_or_else(|| ".".into()).into());
    app.insert("start".into(), start.into());
    app.insert("ports".into(), Value::Array(ports));
    app.insert("open".into(), open.into());
    app.insert("when".into(), when.into());

    for (key, value) in [("stop", stop), ("prepare", prepare)] {
        if let Some(val) = value.filter(|val| !val.is_empty()) {
            app.insert(key.into(), val.into());
        }
    }

    if let Some(ready) = ready {
        app.insert("ready".into(), Value::Object(ready));
    }

    Some(Value::Object(app))
}

fn parse_ready(pred: &mut Problems, entry: &Obj, path: &str) -> Option<Obj> {
    let res = def(entry, "ready")?;
    let here = format!("{path}.ready");
    let Value::Object(res) = res else {
        pred.add(&here, "expected a mapping with http or tcp");

        return None;
    };

    pred.unknown_keys(res, &["http", "tcp"], &here);

    if res.contains_key("http") == res.contains_key("tcp") {
        pred.add(&here, "set exactly one of http or tcp");

        return None;
    }

    if res.contains_key("http") {
        return pred.string(res, "http", &here, true).map(|url| {
            Obj::from_iter([
                ("kind".to_owned(), "http".into()),
                ("url".to_owned(), url.into()),
            ])
        });
    }

    let tcp = &res["tcp"];

    if tcp.as_str() == Some("{port}") || tcp.as_bool() == Some(true) {
        Some(Obj::from_iter([("kind".to_owned(), "tcp".into())]))
    } else if port_ok(tcp) {
        Some(Obj::from_iter([
            ("kind".to_owned(), "tcp".into()),
            ("port".to_owned(), tcp.clone()),
        ]))
    } else {
        pred.add(
            &format!("{here}.tcp"),
            "expected a port number or \"{port}\"",
        );

        None
    }
}

fn hooks(pred: &mut Problems, raw: &Obj, config: &mut Value, root: bool) {
    let Some(hooks) = def(raw, "hooks") else {
        return;
    };

    if !root {
        pred.add("hooks", ROOT_ONLY);

        return;
    }

    let Value::Object(hooks) = hooks else {
        pred.add(
            "hooks",
            "expected a mapping of hook name to a command or a list of commands",
        );

        return;
    };

    pred.unknown_keys(hooks, HOOK_NAMES, "hooks");
    let mut out = Obj::new();

    for name in HOOK_NAMES {
        let Some(value) = def(hooks, name) else {
            continue;
        };
        let list = match value {
            Value::String(sval) if sval.is_empty() => {
                pred.add(&format!("hooks.{name}"), "expected a non-empty string");

                None
            }
            Value::String(sval) => Some(vec![sval.clone()]),
            _ => pred.string_list(hooks, name, "hooks"),
        };

        if let Some(list) = list.filter(|line| !line.is_empty()) {
            out.insert((*name).into(), json!(list));
        }
    }

    if !out.is_empty() {
        config["hooks"] = Value::Object(out);
    }
}

/// A root-only mapping whose `mode` may be a bare `off` (YAML 1.1 reads that as false).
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

    if let Some(mode) = mode {
        config["checkScope"]["mode"] = mode.into();
    }

    if let Some(max) = max_projects {
        config["checkScope"]["maxProjects"] = max.into();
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
        config["checkChanged"]["split"] = split.into();
    }

    if let Some(args) = test_args {
        config["checkChanged"]["testArgs"] = json!(args);
    }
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
        config["checkAssertions"]["mode"] = mode.into();
    }

    if let Some(helpers) = helpers {
        config["checkAssertions"]["helpers"] = json!(helpers);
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
    config["diff"]["generated"] = json!(
        pred.string_list(diff, "generated", "diff")
            .unwrap_or_default()
    );

    if let Some(count) = pred.positive_int(diff, "context", "diff", None) {
        config["diff"]["context"] = count.into();
    }

    if let Some(count) = pred.positive_int(diff, "relaxed-context", "diff", None) {
        config["diff"]["relaxedContext"] = count.into();
    }
}

fn agent(pred: &mut Problems, raw: &Obj, config: &mut Value) {
    let Some(val) = def(raw, "agent") else { return };
    let Value::Object(settings) = val else {
        pred.add(
            "agent",
            &format!("expected a mapping with {}", AGENT_SETTING_KEYS.join(", ")),
        );

        return;
    };

    pred.unknown_keys(settings, AGENT_SETTING_KEYS, "agent");

    if let Some(zero) = def(settings, "zero-comments") {
        match zero.as_bool() {
            Some(right) => config["agent"]["zeroComments"] = right.into(),
            None => pred.add("agent.zero-comments", "expected true or false"),
        }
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
            Some(globs) => config["checkInputs"][command] = json!(globs),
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

    let Some(buttons) = def(raw, "buttons") else {
        return;
    };

    if !root {
        pred.add("buttons", ROOT_ONLY);

        return;
    }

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

        pred.unknown_keys(entry, BUTTON_KEYS, &here);
        let id = pred.string(entry, "id", &here, true);

        if let Some(id) = &id
            && !app_id_ok(id)
        {
            pred.add(&format!("{here}.id"), &app_id_message(id));
        }

        if let Some(id) = present(id.as_ref()) {
            if seen.contains(id) {
                pred.add(
                    &format!("{here}.id"),
                    &format!("duplicate button id '{id}'"),
                );
            }

            seen.insert(id.clone());
        }

        let label = pred.string(entry, "label", &here, true);
        let status = pred.string(entry, "status", &here, false);
        let run = pred.string(entry, "run", &here, false);
        let url = pred.string(entry, "url", &here, false);

        if present(run.as_ref()).is_some() && present(url.as_ref()).is_some() {
            pred.add(&here, "set run or url, not both");
        }

        if present(run.as_ref()).is_none()
            && present(url.as_ref()).is_none()
            && present(status.as_ref()).is_none()
            && !pred.partial
        {
            pred.add(&here, "set run, url or status");
        }

        let side_text = pred.string(entry, "side", &here, false);
        let side = pred
            .one_of(
                side_text.as_deref(),
                &["left", "right"],
                &format!("{here}.side"),
            )
            .unwrap_or("right");

        if let (Some(id), Some(label)) = (
            id.filter(|sval| !sval.is_empty()),
            label.filter(|sval| !sval.is_empty()),
        ) {
            let mut button = Obj::new();
            button.insert("id".into(), id.into());
            button.insert("label".into(), label.into());
            button.insert("side".into(), side.into());

            for (key, value) in [("status", status), ("run", run), ("url", url)] {
                if let Some(val) = value.filter(|val| !val.is_empty()) {
                    button.insert(key.into(), val.into());
                }
            }

            out.push(Value::Object(button));
        }
    }

    config["buttons"] = Value::Array(out);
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
            config["commands"][*name] = command.into();
        }
    }
}

/// A boolean setting that defaults to true when unset.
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
        config["review"]["personas"] = json!(personas);
    }

    config["review"]["exclude"] = json!(
        pred.string_list(review, "exclude", "review")
            .unwrap_or_default()
    );
    config["review"]["localDir"] = pred
        .string(review, "local-dir", "review", false)
        .unwrap_or_else(|| PERSONA_DIR.into())
        .into();
    config["review"]["shipPr"] = bool_or_true(pred, review, "ship-pr", "review").into();
    config["review"]["maxParallel"] = pred
        .positive_int(review, "max-parallel", "review", Some(HARNESS_SUBAGENT_CAP))
        .unwrap_or(0)
        .into();
    config["review"]["record"] = bool_or_true(pred, review, "record", "review").into();
    config["review"]["coderabbit"] = parse_coderabbit(pred, review.get("coderabbit"));
}

fn parse_coderabbit(pred: &mut Problems, raw: Option<&Value>) -> Value {
    let mut out = json!({ "enabled": "auto", "flags": [], "timeoutSeconds": 1200 });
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
        Some(val @ Value::Bool(_)) => out["enabled"] = val.clone(),
        Some(Value::String(sval)) if sval == "auto" => out["enabled"] = "auto".into(),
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

    out["flags"] = json!(flags);

    if let Some(count) = pred.positive_int(
        raw,
        "timeout-seconds",
        "review.coderabbit",
        Some(MAX_CODERABBIT_TIMEOUT_SECONDS),
    ) {
        out["timeoutSeconds"] = count.into();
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

    config["ci"]["gates"] = json!(gates);
}

fn loop_config(pred: &mut Problems, raw: &Obj, config: &mut Value) {
    let Some(val) = def(raw, "loop") else { return };
    let Value::Object(lp) = val else {
        pred.add("loop", "expected a mapping with pr, approve");

        return;
    };

    pred.unknown_keys(lp, &["pr", "approve"], "loop");

    match def(lp, "approve") {
        None => config["loop"]["approve"] = "ask".into(),
        Some(Value::String(sval)) if sval == "ask" || sval == "auto" => {
            config["loop"]["approve"] = sval.clone().into();
        }
        Some(_) => pred.add("loop.approve", "expected ask or auto"),
    }

    config["loop"]["pr"] = bool_or_true(pred, lp, "pr", "loop").into();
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
        None => config["branch"]["unique"] = "collision".into(),
        Some(Value::String(sval)) if matches!(sval.as_str(), "collision" | "always" | "never") => {
            config["branch"]["unique"] = sval.clone().into();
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

    config["icebox"]["prune"] = json!(prune);

    if let Some(days) = pred.positive_int(icebox, "idle-days", "icebox", None) {
        config["icebox"]["idleDays"] = days.into();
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

    config["preCommit"] = match run {
        None => json!({ "skip": skips }),
        Some(run) => json!({ "skip": skips, "run": run }),
    };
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
        _ => {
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
        Value::String(sval) => config["shell"] = json!({ "enter": sval, "key": [] }),
        Value::Object(shell) => {
            pred.unknown_keys(shell, SHELL_KEYS, "shell");
            let enter = pred.string(shell, "enter", "shell", true);
            let env = pred.string(shell, "env", "shell", false);
            let key = pred.string_list(shell, "key", "shell").unwrap_or_default();

            if !key.is_empty() && present(env.as_ref()).is_none() {
                pred.add(
                    "shell.key",
                    "needs shell.env: the key only invalidates a cached env",
                );
            }

            if let Some(enter) = enter.filter(|err| !err.is_empty()) {
                let mut spec = json!({ "enter": enter, "key": key });

                if let Some(env) = present(env.as_ref()) {
                    spec["env"] = env.clone().into();
                }

                config["shell"] = spec;
            }
        }
        _ => pred.add(
            "shell",
            "expected a command prefix or a mapping with enter, env, key",
        ),
    }
}

fn set_queue(config: &mut Value, field: &str, value: Option<i64>) {
    if let Some(val) = value {
        config["checkQueue"][field] = val.into();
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
        let val = pred.positive_int(queue, "heavy-timeout-seconds", path, Some(3600.0));
        set_queue(config, "heavyTimeoutSeconds", val);
        let val = pred.whole_int(queue, "timeout-headroom", path);
        set_queue(config, "timeoutHeadroom", val);
        let val = pred.positive_int(queue, "max-timeout-seconds", path, Some(3600.0));
        set_queue(config, "maxTimeoutSeconds", val);

        if let Some(rules) = parse_timeout_rules(pred, queue) {
            config["checkQueue"]["timeoutRules"] = Value::Array(rules);
        }
    }

    let val = pred.positive_int(queue, "stall-seconds", path, None);
    set_queue(config, "stallSeconds", val);
    let val = pred.positive_int(queue, "wait-seconds", path, None);
    set_queue(config, "waitSeconds", val);
    let val = pred.whole_int(queue, "skip-queue-seconds", path);
    set_queue(config, "skipQueueSeconds", val);

    if let Some(reuse) = pred.bool(queue, "reuse-ref-checks", path) {
        config["checkQueue"]["reuseRefChecks"] = reuse.into();
    }

    if let Some(dirs) = pred.string_list(queue, "bin-dirs", path) {
        config["checkQueue"]["binDirs"] = json!(dirs);
    }

    let priority = pred.string(queue, "priority", path, false);
    let rules = parse_priority_rules(pred, queue);

    if let Some(priority) = present(priority.as_ref()) {
        config["checkQueue"]["priority"] = priority.clone().into();
    }

    if let Some(rules) = rules {
        config["checkQueue"]["priorityRules"] = Value::Array(rules);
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
            pred.add(&here, "needs branch, item, type or label: a rule with none matches every claim (use check-queue.priority for that)");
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
