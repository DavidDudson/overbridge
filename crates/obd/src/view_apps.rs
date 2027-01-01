//! The reads behind `GET /view/apps`: every claimed repo and Explore checkout, its declared apps and their records.

use ob_proto::state_view::{Record as StateRecord, StateError, Workspaces};
use std::collections::HashSet;
use std::path::Path;
use std::time::Duration;

use ob_apps::{Found, Procs as _, Record, Starter, Status, System, runs_under};
use ob_browser::{BrowserConfig, BrowserMode};
use ob_config::{RootLayers, load_config_file, load_root_layers};
use ob_guard::ship_ask::mark_live;
use ob_proc::tree::is_gone;
use ob_proto::gui::{AppBrowser, AppStarter, LeftOver, RunStatus};
use ob_view::apps::{AppIn, CheckoutIn, Input};
use serde_json::Value;

use ob_machine::reap_run::holds_workspace;

/// The workspace key of the Explore checkouts, a folder of the root.
pub(crate) const EXPLORE: &str = ob_apps::EXPLORE_TAB;
/// How long the branch of a `when: feature-branch` checkout may take to read.
const GIT_LIMIT: Duration = Duration::from_secs(10);

/// The resolved config of `repo`'s checkout in `ws`, or why it cannot be read.
pub(crate) fn config_of(
    root: &Path,
    layers: &Result<RootLayers, String>,
    ws: &str,
    repo: &str,
) -> Result<Value, String> {
    let layers = layers.as_ref().map_err(Clone::clone)?;
    let env = ob_env::Env {
        root: root.to_path_buf(),
        cwd: root.to_path_buf(),
        name: None,
        vocabulary: crate::providers::PROVIDERS.vocabulary(),
    };
    let owner = ob_env::repos::owner_of(&env, layers.to_json(), repo)
        .ok_or_else(|| "cannot read the repo registry".to_owned())?;
    let file = root.join(ws).join(repo).join("overbridge.yml");

    load_config_file(&file, Some(repo), layers, owner.as_deref()).map_err(|why| why.to_string())
}

/// The root config's layers, or why they do not load.
pub(crate) fn root_layers(root: &Path) -> Result<RootLayers, String> {
    load_root_layers(
        &root.join("config.yml"),
        crate::providers::PROVIDERS.vocabulary(),
    )
    .map_err(|why| why.to_string())
}

/// The ids `repo` of `ws` holds an app record for; a browser panel's record (`@...`) is not an app.
pub(crate) fn recorded_ids(root: &Path, ws: &str, repo: &str) -> Vec<String> {
    std::fs::read_dir(ob_apps::apps_dir(root, ws, repo))
        .into_iter()
        .flatten()
        .filter_map(Result::ok)
        .filter_map(|entry| {
            let name = entry.file_name().into_string().ok()?;
            let id = name.strip_suffix(".json")?;

            (!id.starts_with('@')).then(|| id.to_owned())
        })
        .collect()
}

/// The folders under `dir` whose name does not start with a dot, sorted.
pub(crate) fn folders(dir: &Path) -> Vec<String> {
    let mut names: Vec<String> = std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .filter_map(Result::ok)
        .filter(|entry| entry.path().is_dir())
        .filter_map(|entry| entry.file_name().into_string().ok())
        .filter(|name| !name.starts_with('.'))
        .collect();

    names.sort();

    names
}

const fn status_word(status: Status) -> RunStatus {
    match status {
        Status::Stopped => RunStatus::Stopped,
        Status::Starting => RunStatus::Starting,
        Status::Running => RunStatus::Running,
        Status::Exited => RunStatus::Exited,
    }
}

fn set_aside(record: &Value) -> bool {
    ["admin", "iceboxed", "review"]
        .iter()
        .any(|mark| record.get(mark).is_some_and(|set| !set.is_null()))
}

fn cleanup_live(root: &Path, ws: &str, record: &Value) -> bool {
    let heads = record
        .get("cleanup")
        .and_then(|mark| mark.get("heads"))
        .and_then(Value::as_object);
    let repos = crate::state_read::repos(ws, record);

    heads
        .zip(repos)
        .is_some_and(|(heads, repos)| mark_live(heads, repos, root, ws))
}

fn left_over(root: &Path, ws: &str, record: Option<&Value>, status: Status) -> Option<LeftOver> {
    if !matches!(status, Status::Starting | Status::Running) {
        return None;
    }
    let Some(record) = record else {
        let holds = |name: &str| holds_workspace(&root.join(name));

        return is_gone(ws, &HashSet::new(), &holds).then_some(LeftOver::Gone);
    };
    let finished = !set_aside(record)
        && (record
            .get("markedForRemoval")
            .is_some_and(|set| !set.is_null())
            || cleanup_live(root, ws, record));

    finished.then_some(LeftOver::Finished)
}

const fn starter_word(starter: Starter) -> AppStarter {
    match starter {
        Starter::User => AppStarter::User,
        Starter::Agent => AppStarter::Agent,
    }
}

fn started_at(record: Option<Record>) -> Option<u64> {
    record
        .map(|record| record.started_at_ms)
        .filter(|at| *at > 0)
}

fn app_of(
    root: &Path,
    ws: &str,
    repo: &str,
    record: Option<&Value>,
    raw: &Value,
) -> Result<AppIn, String> {
    let spec = ob_apps::spec_of(raw)
        .ok_or_else(|| "apps: not in the shape the schema allows".to_owned())?;
    let checkout = root.join(ws).join(repo);
    let available =
        !spec.feature_branch || ob_git::on_feature_branch(root, repo, &checkout, GIT_LIMIT);
    let label = ob_apps::label_of(raw, &spec.id);
    let found = Found {
        repo: repo.to_owned(),
        dir: checkout,
        spec,
    };
    let status = ob_apps::status_of(root, &System, ws, &found);
    let recorded = ob_apps::read_record(root, ws, repo, &found.spec.id);
    let port = recorded.and_then(|record| record.port);
    let url = (status != Status::Stopped)
        .then(|| ob_apps::url_of(found.spec.ready_url(), port))
        .flatten();

    Ok(AppIn {
        label,
        left_over: record.and_then(|record| left_over(root, ws, Some(record), status)),
        status: status_word(status),
        available,
        port,
        url,
        started_by: recorded.and_then(|record| record.by).map(starter_word),
        started_at_ms: started_at(recorded),
        preferred_port: recorded.and_then(|record| record.preferred),
        dir: found
            .dir
            .join(&found.spec.dir)
            .to_string_lossy()
            .into_owned(),
        log: ob_apps::log_path(root, ws, repo, &found.spec.id)
            .to_string_lossy()
            .into_owned(),
        id: found.spec.id,
    })
}

/// None for the defaults; a setting that does not parse also reads as them, as `config check` reports it.
fn browser_of(config: &Value) -> Option<AppBrowser> {
    let browser = BrowserConfig::from_resolved(config).ok()?;

    (browser != BrowserConfig::default()).then(|| AppBrowser {
        auto: browser.mode == BrowserMode::Auto,
        off: browser.mode == BrowserMode::Off,
        idle_close_minutes: browser.idle_close_minutes,
    })
}

/// The checkout of `repo` in `ws`; none when it has no app and no `browser` setting, and reads fine.
fn checkout(
    root: &Path,
    layers: &Result<RootLayers, String>,
    ws: &str,
    repo: &str,
    record: Option<&Value>,
) -> Option<CheckoutIn> {
    let set_aside = record.is_some_and(set_aside);
    let config = config_of(root, layers, ws, repo);
    let browser = config.as_ref().ok().and_then(browser_of);
    let read = config.and_then(|config| {
        config
            .get("apps")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .map(|raw| app_of(root, ws, repo, record, raw))
            .collect::<Result<Vec<_>, _>>()
    });
    let (apps, error) = match read {
        Ok(apps) if apps.is_empty() && browser.is_none() => return None,
        Ok(apps) => (apps, None),
        Err(why) => (Vec::new(), Some(why)),
    };

    Some(CheckoutIn {
        workspace: ws.to_owned(),
        repo: repo.to_owned(),
        set_aside,
        recorded: !recorded_ids(root, ws, repo).is_empty(),
        apps,
        error,
        browser,
    })
}

fn gone_app(root: &Path, ws: &str, repo: &str, id: String) -> Option<AppIn> {
    let record = ob_apps::read_record(root, ws, repo, &id)?;
    let status = if System.alive(record.pid) && runs_under(&System, root, ws, record.pid) {
        Status::Running
    } else {
        Status::Exited
    };
    let left_over = left_over(root, ws, None, status)?;

    Some(AppIn {
        label: id.clone(),
        status: status_word(status),
        available: true,
        port: record.port,
        url: ob_apps::url_of(None, record.port),
        started_by: record.by.map(starter_word),
        started_at_ms: started_at(Some(record)),
        preferred_port: record.preferred,
        dir: root.join(ws).to_string_lossy().into_owned(),
        log: ob_apps::log_path(root, ws, repo, &id)
            .to_string_lossy()
            .into_owned(),
        left_over: Some(left_over),
        id,
    })
}

fn gone_checkouts(root: &Path, known: &HashSet<String>) -> Vec<CheckoutIn> {
    let mut checkouts = Vec::new();

    for ws in folders(root) {
        if known.contains(&ws) || ws.starts_with('@') {
            continue;
        }
        for repo in folders(&root.join(&ws).join(".overbridge").join("apps")) {
            let apps: Vec<AppIn> = recorded_ids(root, &ws, &repo)
                .into_iter()
                .filter_map(|id| gone_app(root, &ws, &repo, id))
                .collect();

            if !apps.is_empty() {
                checkouts.push(CheckoutIn {
                    workspace: ws.clone(),
                    repo,
                    set_aside: false,
                    recorded: true,
                    apps,
                    error: None,
                    browser: None,
                });
            }
        }
    }

    checkouts
}

/// The workspaces of `state.json`, in the order it lists them; none without the file.
pub(crate) fn workspaces(meta: &Path) -> Result<Vec<(String, Value)>, String> {
    let damaged = |error: StateError| error.to_string();
    let Some(state) = crate::state_read::value(meta).map_err(damaged)? else {
        return Ok(Vec::new());
    };
    let found = Workspaces::of(&state).map_err(damaged)?.fields();

    Ok(found
        .iter()
        .map(|(ws, record)| (ws.clone(), record.clone()))
        .collect())
}

/// The claimed repo names of a workspace's record.
///
/// # Errors
/// The record, its `repos` or a claim is not a mapping.
pub(crate) fn repos_of<'a>(ws: &'a str, record: &'a Value) -> Result<Vec<&'a str>, StateError> {
    let record = StateRecord::of(ws, record)?;

    record.claims()?;

    Ok(record.repo_names().unwrap_or_default())
}

/// Everything `ob_view::apps` draws from, read now.
pub(crate) fn input(meta: &Path, root: &Path) -> Result<Input, String> {
    let layers = root_layers(root);
    let mut checkouts = Vec::new();
    let listed = workspaces(meta)?;
    let known: HashSet<String> = listed.iter().map(|(ws, _)| ws.clone()).collect();

    for (ws, record) in listed {
        // an orchestration tab is not a workspace; the Explore checkouts are read below
        if ws.starts_with('@') {
            continue;
        }
        for repo in repos_of(&ws, &record).map_err(|error| error.to_string())? {
            checkouts.extend(checkout(root, &layers, &ws, repo, Some(&record)));
        }
    }
    for repo in folders(&root.join(EXPLORE)) {
        checkouts.extend(checkout(root, &layers, EXPLORE, &repo, None));
    }
    checkouts.extend(gone_checkouts(root, &known));

    let browser_drive = layers.is_ok_and(|layers| {
        layers.to_json().pointer("/guard/browserMcp") == Some(&Value::Bool(true))
    });

    Ok(Input {
        checkouts,
        browser_drive,
    })
}

#[cfg(test)]
#[path = "view_apps_tests.rs"]
mod tests;
