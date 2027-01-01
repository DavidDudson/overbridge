//! `GET /view/<path>` answered in obd.
//!
//! The views `ob_view::read::view` builds (`sidebar`, `agent/<ws>`, `turns/<ws>`, `requests`,
//! `top/<ws>`, `worklist`, `prs/<kind>`, `held/<ws>`) are read on a blocking thread from the meta
//! directory, with top data from obd's memory; `stats` and `review` are built by `view_extra`, `apps` from `view_apps`'s reads.
//! An unknown view or workspace is a 404 `{error}`, a state file that does not read a 502
//! `{error}`.

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::sync::{Arc, LazyLock, Mutex};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use ob_artifacts::{Wanted as ArtifactsWanted, gui_artifacts};
use ob_decor_run::{pr_decor, worklist_decor, worklist_facts};
use ob_env::Env;
use ob_fs::SystemPace;
use ob_fs::liveness::pid_alive;
use ob_git::worktree::Cli as GitCli;
use ob_inbox::Notice;
use ob_prlist::Lists;
use ob_proto::gui::{BindingRow, Bindings, Component, Figure, Restore, RuleRow, WorkRow};
use ob_state::Finisher;
use ob_view::read::{Probe, Settings, Tops, ViewError, view_with};
use ob_view::worklist::Facts;
use serde_json::{Value, json};

use crate::analytics_run::AnalyticsHandle;
use crate::checks_cache::{Cached, ChecksCache, Windowed};
use crate::checks_view;
use crate::files::meta_dir;
use crate::handler::Reply;
use crate::live::MachineStore;
use crate::spawn_run;
use crate::view_apps;
use crate::view_extra;
use crate::view_marks;

pub(crate) const ROUTE_PREFIX: &str = "/view/";

pub(crate) const COMPONENTS: &str = "components";

const BUILT: [&str; 39] = [
    "armadas",
    "milestones",
    "departures",
    "labels",
    "work-index",
    "repos",
    "artifacts",
    "automation",
    "releases",
    "settings",
    "finished",
    crate::finished_turns_run::LOG,
    crate::finished_turns_run::ONE,
    "apps",
    "apps-usage",
    "checkout",
    COMPONENTS,
    "bindings",
    "find",
    "sidebar",
    "agent",
    "turns",
    "requests",
    "proposals",
    "top",
    "worklist",
    "prs",
    "stats",
    "review",
    "held",
    "config",
    "tasks",
    "inbox",
    "feedback",
    "perf",
    "procs",
    "usage",
    "machine",
    "checks",
];

/// The config sections a frontend may read from `GET /view/config/<section>`.
const CONFIG_SECTIONS: [&str; 3] = ["gui-views", "gui-chat", "screensaver"];

/// `GET /view/config/<section>`: the root config's section, `{}` when it sets none; 404 for a
/// section not on the list.
fn config_section(root: &Path, name: &str) -> Reply {
    if !CONFIG_SECTIONS.contains(&name) {
        return Reply::json(
            404,
            &json!({ "error": format!("no config section {name}") }),
        );
    }

    Reply::json(
        200,
        &root_config(root)
            .get(name)
            .cloned()
            .unwrap_or_else(|| json!({})),
    )
}

fn apps(meta: &Path, root: &Path) -> Result<Value, ViewError> {
    let input = view_apps::input(meta, root).map_err(ViewError::State)?;

    serde_json::to_value(ob_view::apps::apps(input))
        .map_err(|err| ViewError::State(err.to_string()))
}

/// `artifacts`, `artifacts/<ws>` or `artifacts/<ws>/<id>`, from the scan behind `artifacts ls`.
fn artifacts(root: &Path, rest: &str) -> Result<Value, ViewError> {
    let mut parts = rest.splitn(3, '/').skip(1);
    let wanted = match (parts.next(), parts.next()) {
        (None, _) => ArtifactsWanted::All,
        (Some(ws), None) => ArtifactsWanted::Workspace(ws),
        (Some(ws), Some(id)) => ArtifactsWanted::One(ws, id),
    };
    let now = Duration::from_millis(now_ms()).as_secs_f64() * 1000.0;
    let input =
        gui_artifacts(root, wanted, now).ok_or_else(|| ViewError::NoView(rest.to_owned()))?;

    serde_json::to_value(ob_view::artifacts::artifacts(input))
        .map_err(|err| ViewError::State(err.to_string()))
}

fn bindings(root: &Path) -> Result<Value, ViewError> {
    let (list, fault) = ob_bindings_run::load(root, ob_bindings::BindingPane::Tickets);
    let (window, _same_fault) = ob_bindings_run::load(root, ob_bindings::BindingPane::Window);
    let (prs, _same_fault) = ob_bindings_run::load(root, ob_bindings::BindingPane::Prs);
    let row = |binding: &ob_bindings::KeyBinding| BindingRow {
        key: binding.key.clone(),
        label: binding.label.clone(),
        prompt: binding.prompt.clone(),
        press: binding.press.clone(),
        digest: ob_bindings_run::digest(binding),
    };
    let model = Bindings {
        bindings: list.iter().map(row).collect(),
        window: window.iter().map(row).collect(),
        prs: prs.iter().map(row).collect(),
        fault,
    };

    serde_json::to_value(model).map_err(|err| ViewError::State(err.to_string()))
}

fn checks(
    meta: &Path,
    rest: &str,
    analytics: Option<AnalyticsHandle>,
    held: &ChecksCache,
) -> Result<Value, ViewError> {
    let now = i64::try_from(now_ms()).unwrap_or(i64::MAX);
    let history = Windowed::new(meta, analytics);
    let mut source = Cached::new(checks_view::disk(meta), held, meta, history);

    checks_view::model(&mut source, rest, now).ok_or_else(|| ViewError::NoView(rest.to_owned()))
}

fn extra(built: Result<Value, view_extra::Unreadable>) -> Result<Value, ViewError> {
    built.map_err(|err| ViewError::State(err.0))
}

#[derive(Clone, Debug)]
pub(crate) struct ViewHandle {
    meta: Arc<Path>,
    pub(crate) root: PathBuf,
    pub(crate) program: OsString,
    /// Read for the reaper's marks.
    machine: Option<Arc<MachineStore>>,
    finisher: Arc<Mutex<Finisher>>,
    analytics: Option<AnalyticsHandle>,
    checks: Arc<ChecksCache>,
}

impl ViewHandle {
    #[must_use]
    pub(crate) fn new(root: &Path) -> Self {
        Self {
            meta: Arc::from(meta_dir(root)),
            root: root.to_path_buf(),
            program: crate::export_run::ob_program(),
            machine: None,
            finisher: Arc::default(),
            analytics: None,
            checks: Arc::default(),
        }
    }

    /// Read the `@checks` history through the database.
    #[must_use]
    pub(crate) fn querying(mut self, analytics: AnalyticsHandle) -> Self {
        self.analytics = Some(analytics);
        self
    }

    #[must_use]
    pub(crate) fn reading(mut self, machine: Arc<MachineStore>) -> Self {
        self.machine = Some(machine);
        self
    }
}

/// Matches `/view/<name>[/<arg>]` for a view built here, or the spawn spec of
/// `/ws/<ws>/spawn/agent`.
#[must_use]
pub(crate) fn view_of(path: &str) -> Option<&str> {
    if spawn_run::named(path).is_some() {
        return path.strip_prefix('/');
    }
    let rest = path.strip_prefix(ROUTE_PREFIX)?;
    let name = rest.split('/').next()?;

    BUILT.contains(&name).then_some(rest)
}

pub(crate) fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .ok()
        .and_then(|since| u64::try_from(since.as_millis()).ok())
        .unwrap_or_default()
}

/// The root config's view settings, with the local offset where working hours need it. The offset
/// is read once per process, as the sidebar does.
fn view_settings(root: &Path) -> Settings {
    static OFFSET_MIN: std::sync::OnceLock<f64> = std::sync::OnceLock::new();

    let mut settings = Settings::of(&root_config(root), crate::providers::PROVIDERS.vocabulary());
    let parse = |text: &str| ob_config::parse_yaml(text, "config.yml").ok();
    settings.claude_projects = ob_view::restart::projects_dir(&|key| std::env::var(key).ok());
    settings.automation = ob_automation::AutomationSection::of_root(
        ob_config::read_root_text(&root.join("config.yml")),
        parse,
    );
    if settings.working_hours.is_some() {
        settings.offset_min = *OFFSET_MIN.get_or_init(ob_history_native::local_offset_min);
    }

    settings
}

/// Null when there is no root `config.yml` or it does not parse (`config show` says why).
fn root_config(root: &Path) -> Value {
    ob_config::read_root_text(&root.join("config.yml"))
        .ok()
        .and_then(|text| ob_config::parse_yaml(&text, "config.yml").ok())
        .unwrap_or(Value::Null)
}

fn facts_of(root: &Path, rows: &[WorkRow], decorate: bool) -> Facts {
    let env = Env {
        cwd: root.to_path_buf(),
        root: root.to_path_buf(),
        name: None,
        vocabulary: crate::providers::PROVIDERS.vocabulary(),
    };

    let mut facts = worklist_facts(&env, &GitCli, rows);
    let own = [crate::export_run::ob_program()
        .to_string_lossy()
        .into_owned()];

    facts.decor = decorate
        .then(|| worklist_decor(&env, &own, rows, &facts.classes, &facts.behind))
        .flatten();

    facts
}

/// Outlives a view build, so an unchanged proposal runs no git on the next one.
static PATCHES: LazyLock<ob_guardprop::PatchCache> = LazyLock::new(Default::default);

/// Rejects the rule proposals that can no longer apply and tells each one's workspace it may propose
/// again.
pub fn expire_rules(root: &Path, meta: &Path) {
    let expired = ob_guardprop::expire(
        meta,
        &root.join("config.yml"),
        &PATCHES,
        crate::providers::PROVIDERS.vocabulary(),
        i64::try_from(now_ms()).unwrap_or(i64::MAX),
    );

    for found in expired {
        // a removed workspace keeps only the record
        if !found.ws.starts_with('@') && !root.join(&found.ws).is_dir() {
            continue;
        }
        let next = if found.read_only {
            "The root config.yml is read-only: do not propose again, ask the user to make the change in the source that generates it."
        } else {
            "If the change is still needed, read the root config.yml again and propose it anew with `guard_propose`."
        };
        let body = format!(
            "Your config proposal {} was rejected: no longer applicable. {next}",
            found.id.get(..8).unwrap_or(&found.id)
        );

        if !ob_inbox::push(meta, &found.ws, Notice::Info, &body, &SystemPace) {
            tracing::warn!(ws = %found.ws, "could not tell the workspace its proposal was rejected");
        }
    }
}

/// `ob-view` may not read the proposal store (`ob-guardprop` is in its layer), so obd joins it.
fn with_rules(root: &Path, meta: &Path, model: &mut Value) {
    expire_rules(root, meta);
    let rules: Vec<RuleRow> = ob_guardprop::open(
        meta,
        &root.join("config.yml"),
        &PATCHES,
        crate::providers::PROVIDERS.vocabulary(),
    )
    .into_iter()
    .map(|found| RuleRow {
        id: found.id,
        ws: found.ws,
        why: found.why,
        created_at: found.created_at,
        diff: found.diff,
        digest: found.digest,
        blocked: found.blocked,
    })
    .collect();
    let Some(fields) = model.as_object_mut().filter(|_| !rules.is_empty()) else {
        return;
    };

    if let Ok(found) = serde_json::to_value(rules) {
        fields.insert("rules".to_owned(), found);
    }
}

/// `ob-view` runs no command, so obd joins what the `prs` decorators say.
fn with_pr_decor(root: &Path, lists: &Lists, model: &mut Value) {
    let env = Env {
        cwd: root.to_path_buf(),
        root: root.to_path_buf(),
        name: None,
        vocabulary: crate::providers::PROVIDERS.vocabulary(),
    };
    let own = [crate::export_run::ob_program()
        .to_string_lossy()
        .into_owned()];
    let held = |kind| lists.get(kind);
    let Some(decor) = pr_decor(&env, &own, held("prs"), held("reviews")) else {
        return;
    };

    if let Some(rows) = model.get_mut("rows").and_then(Value::as_array_mut) {
        for row in rows.iter_mut().filter_map(Value::as_object_mut) {
            let found = row
                .get("url")
                .and_then(Value::as_str)
                .and_then(|url| decor.rows.get(url));
            if let Some(found) = found.and_then(|found| serde_json::to_value(found).ok()) {
                row.insert("decor".to_owned(), found);
            }
        }
    }
    if let Some(fields) = model.as_object_mut() {
        fields.insert("columns".to_owned(), json!(decor.columns));
        if let Some(error) = decor.error {
            fields.insert("note".to_owned(), json!(error));
        }
    }
}

/// Add what the agent starts on to an `agent/<ws>` view; a workspace or config that cannot be read
/// leaves it out.
fn with_settings(root: &Path, meta: &Path, rest: &str, model: &mut Value) {
    if rest == "requests" {
        return with_rules(root, meta, model);
    }
    let Some(ws) = rest.strip_prefix("agent/") else {
        return;
    };
    let env = Env {
        root: root.to_path_buf(),
        cwd: root.to_path_buf(),
        name: None,
        vocabulary: crate::providers::PROVIDERS.vocabulary(),
    };
    let Ok(Some(mut settings)) = ob_launch::agent_settings(&env, ws) else {
        return;
    };

    settings.pending = ob_pty::supervise::waits_for_rest(meta, ws);
    if let (Some(fields), Ok(found)) = (model.as_object_mut(), serde_json::to_value(settings)) {
        fields.insert("settings".to_owned(), found);
    }
}

/// Adds how far the take-over of held agents is to a `sidebar` reply; a failed read, or a take-over
/// of no agent, leaves it as is.
pub(crate) fn with_restore(reply: Reply, restore: &Restore) -> Reply {
    if reply.status != 200 || restore.total == 0 {
        return reply;
    }
    let Ok(mut model) = serde_json::from_str::<Value>(&reply.body) else {
        return reply;
    };
    if let (Some(fields), Ok(found)) = (model.as_object_mut(), serde_json::to_value(restore)) {
        fields.insert("restore".to_owned(), found);
    }

    Reply::json(reply.status, &model)
}

/// Puts `prompts` ahead of the rows of a `requests` reply: their agents are paused on them.
pub(crate) fn with_prompts(reply: Reply, prompts: &[ob_proto::gui::RequestRow]) -> Reply {
    if reply.status != 200 || prompts.is_empty() {
        return reply;
    }
    let Ok(mut model) = serde_json::from_str::<Value>(&reply.body) else {
        return reply;
    };
    if let Some(rows) = model.get_mut("rows").and_then(Value::as_array_mut) {
        let found = prompts
            .iter()
            .filter_map(|row| serde_json::to_value(row).ok());
        rows.splice(0..0, found);
    }

    Reply::json(reply.status, &model)
}

/// `GET /view/components`; `server` is this daemon's hello.
pub(crate) async fn components(handle: &ViewHandle, server: Value) -> Option<Reply> {
    let meta = Arc::clone(&handle.meta);
    let server = Component {
        name: "obd".to_owned(),
        version: server
            .get("version")
            .and_then(Value::as_str)
            .map(str::to_owned),
        build_time: server
            .get("buildTime")
            .and_then(Value::as_f64)
            .map(Figure::from),
        started_at_ms: server.get("startedAtMs").and_then(Value::as_u64),
    };

    tokio::task::spawn_blocking(move || {
        crate::meter::measure("view", "components", || {
            serde_json::to_value(ob_view::read::components(&meta, server, &pid_alive)).ok()
        })
    })
    .await
    .ok()
    .flatten()
    .map(|model| Reply::json(200, &model))
}

/// Read on a blocking thread; none when the view cannot be built.
pub(crate) async fn read(handle: &ViewHandle, rest: &str, tops: Tops) -> Option<Value> {
    let meta = Arc::clone(&handle.meta);
    let root = handle.root.clone();
    let rest = rest.to_owned();

    crate::meter::blocking("view", rest.clone(), move || {
        let probe = Probe {
            now_ms: now_ms(),
            alive: &pid_alive,
        };

        let mut settings = view_settings(&root);
        settings.tops = tops;
        let mut model = view_with(
            &meta,
            &rest,
            (probe, crate::providers::BOTS),
            &settings,
            &|rows| facts_of(&root, rows, true),
        )
        .ok()?;
        with_settings(&root, &meta, &rest, &mut model);

        Some(model)
    })
    .await
    .ok()
    .flatten()
}

/// The work list a view draws, and whether its `tickets` decorators run.
#[derive(Default)]
pub(crate) struct Listed {
    pub(crate) rows: Option<Arc<Value>>,
    pub(crate) decorate: bool,
    /// Workspaces whose agent is a chat session, which writes no launcher file.
    pub(crate) chats: Vec<String>,
}

/// `rest` is what `view_of` gave.
pub(crate) async fn answer(
    handle: &ViewHandle,
    rest: String,
    listed: Listed,
    lists: Lists,
    tops: Tops,
) -> Option<Reply> {
    let spawn_path = format!("/{rest}");
    let held_lists = lists.clone();

    if let Some(name) = rest.strip_prefix("config/") {
        return Some(config_section(&handle.root, name));
    }
    if let Some(encoded) = spawn_run::named(&spawn_path) {
        return Some(spawn_run::answer(&handle.root, encoded).await);
    }
    let meta = Arc::clone(&handle.meta);
    let root = handle.root.clone();
    let finisher = Arc::clone(&handle.finisher);
    let analytics = handle.analytics.clone();
    let held = Arc::clone(&handle.checks);
    let program = handle.program.clone();
    let machine = handle.machine.as_ref().map(|store| store.view());
    let built = crate::meter::blocking("view", rest.clone(), move || {
        let probe = Probe {
            now_ms: now_ms(),
            alive: &pid_alive,
        };

        let mut built = match rest.as_str() {
            "apps" => apps(&meta, &root),
            _ if crate::finished_turns_run::serves(&rest) => {
                crate::finished_turns_run::view(&root, &meta, &rest)
            }
            "settings" => {
                crate::settings_run::view(&program, &root, &listed.chats).map_err(ViewError::State)
            }
            _ if rest.split('/').next() == Some("artifacts") => artifacts(&root, &rest),
            "bindings" => bindings(&root),
            _ if rest.starts_with(checks_view::PREFIX) => checks(&meta, &rest, analytics, &held),
            _ if rest.starts_with(checks_view::WS_PREFIX) => {
                let now = i64::try_from(now_ms()).unwrap_or(i64::MAX);

                checks_view::workspace(&meta, &rest, now)
                    .ok_or_else(|| ViewError::NoView(rest.clone()))
            }
            "review" => extra(view_extra::review(&meta, SystemTime::now())),
            _ => {
                let mut settings = view_settings(&root);
                settings.worklist = listed.rows;
                settings.lists = lists;
                settings.tops = tops;
                if rest == "sidebar" {
                    let from = view_marks::Sources {
                        root: &root,
                        meta: &meta,
                        machine: machine.as_ref(),
                        tops: &settings.tops,
                    };
                    let now = Duration::from_millis(probe.now_ms).as_secs_f64() * 1000.0;

                    settings.marks = view_marks::marks(from, &finisher, now);
                    let limits = ob_machine::reclaim_run::load_config(
                        &root,
                        crate::providers::PROVIDERS.vocabulary(),
                    )
                    .ok();
                    settings.holds = view_marks::holds(
                        machine.as_ref(),
                        limits.as_ref().map(|config| &config.machine),
                    );
                }

                view_with(
                    &meta,
                    &rest,
                    (probe, crate::providers::BOTS),
                    &settings,
                    &|rows| facts_of(&root, rows, listed.decorate),
                )
            }
        };
        if let Ok(model) = &mut built {
            with_settings(&root, &meta, &rest, model);
            if rest.starts_with("prs/") {
                with_pr_decor(&root, &held_lists, model);
            }
        }

        built
    })
    .await
    .ok()?;

    Some(match built {
        Ok(model) => Reply::json(200, &model),
        Err(err @ (ViewError::NoView(_) | ViewError::NoWorkspace(_))) => {
            Reply::json(404, &json!({ "error": err.to_string() }))
        }
        Err(err @ ViewError::State(_)) => Reply::json(502, &json!({ "error": err.to_string() })),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_built_views_are_claimed() {
        assert_eq!(
            [
                view_of("/view/sidebar"),
                view_of("/view/armadas"),
                view_of("/view/agent/w1"),
                view_of("/view/top/w1"),
                view_of("/view/worklist"),
                view_of("/view/prs/reviews"),
                view_of("/view/stats"),
                view_of("/view/review"),
                view_of("/view/proposals"),
                view_of("/view/find/feat%2F7"),
                view_of("/view/other"),
                view_of("/status"),
            ],
            [
                Some("sidebar"),
                Some("armadas"),
                Some("agent/w1"),
                Some("top/w1"),
                Some("worklist"),
                Some("prs/reviews"),
                Some("stats"),
                Some("review"),
                Some("proposals"),
                Some("find/feat%2F7"),
                None,
                None
            ]
        );
    }

    /// Every path the GUI's views read is one this router answers, so a renamed route fails here
    /// and not as a blank window.
    #[test]
    fn every_view_the_gui_reads_is_served() {
        use ob_gui_views::{PrKind, ViewKey};
        let ws = || "w1".to_owned();
        let keys = [
            ViewKey::Sidebar,
            ViewKey::Agent(ws()),
            ViewKey::Top(ws()),
            ViewKey::Worklist,
            ViewKey::Bindings,
            ViewKey::Prs(PrKind::Prs),
            ViewKey::Prs(PrKind::Reviews),
            ViewKey::Stats,
            ViewKey::Turns(ws()),
            ViewKey::FinishedTurns(ws()),
            ViewKey::FinishedTurn(ws(), 1),
            ViewKey::Requests,
            ViewKey::Proposals,
            ViewKey::Review,
            ViewKey::AppsUsage,
            ViewKey::Components,
            ViewKey::Repos,
            ViewKey::Automation(String::new()),
            ViewKey::Held(ws()),
            ViewKey::Diff(ws()),
            ViewKey::CheckViews("queue".to_owned()),
        ];

        let unserved: Vec<String> = keys
            .iter()
            .map(ViewKey::path)
            .filter(|path| view_of(path).is_none() && crate::diff_run::diff_of(path).is_none())
            .collect();

        assert_eq!(unserved, Vec::<String>::new());
    }

    #[test]
    fn a_sidebar_names_a_take_over_only_while_agents_are_in_it() {
        let restore = |total| Restore {
            done: 1,
            total,
            current: None,
            pending: Vec::new(),
        };
        let body = |reply: Reply| reply.body;
        let sidebar = || Reply::json(200, &serde_json::json!({ "rows": [] }));

        assert_eq!(
            [
                body(with_restore(sidebar(), &restore(2))),
                body(with_restore(sidebar(), &restore(0))),
            ],
            [
                r#"{"rows":[],"restore":{"done":1,"total":2}}"#,
                r#"{"rows":[]}"#,
            ]
        );
    }

    #[test]
    fn a_frontend_reads_the_view_and_chat_sections_and_no_other() {
        let dir = tempfile::tempdir().expect("tempdir");

        let statuses =
            ["gui-views", "gui-chat", "guard"].map(|name| config_section(dir.path(), name).status);

        assert_eq!(statuses, [200, 200, 404]);
    }

    #[tokio::test]
    async fn an_unknown_workspace_is_a_404_and_a_sidebar_reads_state() {
        let dir = tempfile::tempdir().expect("tempdir");
        let meta = meta_dir(dir.path());

        std::fs::create_dir_all(&meta).expect("meta");
        std::fs::write(meta.join("state.json"), r#"{"version":1,"workspaces":{}}"#).expect("state");
        let handle = ViewHandle::new(dir.path());
        std::fs::write(
            meta.join("state.json"),
            r#"{"version":1,"workspaces":{"w1":{}}}"#,
        )
        .expect("state");
        let held = Tops::from([(
            "w1".to_owned(),
            Arc::new(json!({ "at": 5, "title": "held title", "links": [] })),
        )]);
        let seen = read(&handle, "top/w1", held).await.expect("top");
        assert!(seen.to_string().contains("\"at\":5"), "{seen}");
        let missing = answer(
            &handle,
            "turns/w9".to_owned(),
            Listed::default(),
            Lists::default(),
            Tops::default(),
        )
        .await
        .expect("reply");
        let sidebar = answer(
            &handle,
            "sidebar".to_owned(),
            Listed::default(),
            Lists::default(),
            Tops::default(),
        )
        .await
        .expect("reply");

        assert_eq!(
            (missing.status, missing.body, sidebar.status),
            (404, r#"{"error":"no workspace w9"}"#.to_owned(), 200)
        );
    }
}
