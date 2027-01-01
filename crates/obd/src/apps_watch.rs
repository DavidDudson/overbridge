//! Notices that an app started, became ready, stopped or exited, and publishes the `apps` view key.
//!
//! A changed config also publishes it, since that can declare or drop an app.
//!
//! An exit writes no file, so no file watch can see it. While an `/events` stream is open, a scan every `EVERY` compares the
//! app records, their processes and their ready checks; with no stream open it reads nothing.

use std::collections::BTreeMap;
use std::os::unix::fs::MetadataExt as _;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime};

use ob_apps::{Ready, System};

use crate::apps_usage;
use crate::checkout_view;
use crate::files::meta_dir;
use crate::handler::Core;
use crate::view_apps::{
    EXPLORE, config_of, folders, recorded_ids, repos_of, root_layers, workspaces,
};

/// The view key a change publishes.
const KEY: &str = "apps";
const LOG_KEY: &str = "applogs";
/// How often the apps are looked at while someone listens.
const EVERY: Duration = Duration::from_secs(2);

/// What the scan asks of the machine.
trait Live {
    fn alive(&self, pid: u32) -> bool;
    fn ready(&self, ready: &Ready, port: Option<u16>) -> bool;
}

impl Live for System {
    fn alive(&self, pid: u32) -> bool {
        ob_apps::Procs::alive(self, pid)
    }

    fn ready(&self, ready: &Ready, port: Option<u16>) -> bool {
        ob_apps::Probe::ready(self, ready, port)
    }
}

/// An app as the last scan saw it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Seen {
    pid: u32,
    port: Option<u16>,
    alive: bool,
    ready: bool,
}

/// Workspace, repo and app id.
pub(crate) type Key = (String, String, String);
type Apps = BTreeMap<Key, Seen>;

/// Whether the config could say what makes an app ready.
enum Check {
    /// The app declares no ready check.
    Nothing,
    Ask(Ready),
    /// The config or the app's entry cannot be read, so the next scan looks again.
    Unreadable,
}

fn ready_of(root: &Path, ws: &str, repo: &str, id: &str) -> Check {
    let spec = config_of(root, &root_layers(root), ws, repo)
        .ok()
        .and_then(|config| ob_apps::specs_of(&config))
        .and_then(|specs| specs.into_iter().find(|spec| spec.id == id));

    spec.map_or(Check::Unreadable, |spec| {
        spec.ready.map_or(Check::Nothing, Check::Ask)
    })
}

/// The record of `key` as it stands; none once it is gone. A process already seen ready is not asked again.
fn seen_of(root: &Path, key: &Key, before: &Apps, live: &dyn Live) -> Option<Seen> {
    let (ws, repo, id) = key;
    let record = ob_apps::read_record(root, ws, repo, id)?;
    let alive = live.alive(record.pid);
    let was_ready = before
        .get(key)
        .is_some_and(|seen| seen.pid == record.pid && seen.ready);
    let ready = alive
        && (was_ready
            || match ready_of(root, ws, repo, id) {
                Check::Nothing => true,
                Check::Ask(check) => live.ready(&check, record.port),
                Check::Unreadable => false,
            });

    Some(Seen {
        pid: record.pid,
        port: record.port,
        alive,
        ready,
    })
}

/// The keys of every app record of `ws`.
fn keys_of(root: &Path, ws: &str) -> Vec<Key> {
    let repos = std::fs::read_dir(root.join(ws).join(".overbridge/apps"))
        .into_iter()
        .flatten()
        .filter_map(Result::ok)
        .filter_map(|entry| entry.file_name().into_string().ok());

    repos
        .flat_map(|repo| {
            recorded_ids(root, ws, &repo)
                .into_iter()
                .map(move |id| (ws.to_owned(), repo.clone(), id))
        })
        .collect()
}

pub(crate) fn recorded(root: &Path) -> Vec<Key> {
    let mut names: Vec<String> = workspaces(&meta_dir(root))
        .inspect_err(|error| crate::state_read::report(error))
        .unwrap_or_default()
        .into_iter()
        .map(|(ws, _)| ws)
        .filter(|ws| !ws.starts_with('@'))
        .collect();

    let gone: Vec<String> = folders(root)
        .into_iter()
        .filter(|ws| !ws.starts_with('@') && !names.contains(ws))
        .collect();

    names.extend(gone);
    names.push(EXPLORE.to_owned());

    names.iter().flat_map(|ws| keys_of(root, ws)).collect()
}

/// Every recorded app now.
fn scan(root: &Path, before: &Apps, live: &dyn Live) -> Apps {
    recorded(root)
        .into_iter()
        .filter_map(|key| {
            let seen = seen_of(root, &key, before, live)?;

            Some((key, seen))
        })
        .collect()
}

type Logs = BTreeMap<Key, (u64, Option<SystemTime>)>;

fn logs_of<'a>(root: &Path, keys: impl Iterator<Item = &'a Key>) -> Logs {
    keys.filter_map(|key| {
        let (ws, repo, id) = key;
        let log = std::fs::metadata(ob_apps::log_path(root, ws, repo, id)).ok()?;

        Some((key.clone(), (log.len(), log.modified().ok())))
    })
    .collect()
}

type Configs = BTreeMap<PathBuf, (u64, i64, i64)>;

/// The files that declare apps: the root `config.yml`, the repo registry that picks an owner's
/// layer, and each checkout's `overbridge.yml`.
fn configs_of(root: &Path) -> Configs {
    let claimed = workspaces(&meta_dir(root))
        .inspect_err(|error| crate::state_read::report(error))
        .unwrap_or_default()
        .into_iter()
        .filter(|(ws, _)| !ws.starts_with('@'))
        .flat_map(|(ws, record)| {
            let dir = root.join(&ws);

            repos_of(&ws, &record)
                .inspect_err(|error| crate::state_read::report(error))
                .unwrap_or_default()
                .into_iter()
                .map(|repo| dir.join(repo))
                .collect::<Vec<_>>()
        });
    let explore = folders(&root.join(EXPLORE))
        .into_iter()
        .map(|repo| root.join(EXPLORE).join(repo));

    [
        root.join("config.yml"),
        root.join(ob_config::APP_SETTINGS_FILE),
        root.join("repos.toml"),
    ]
    .into_iter()
    .chain(claimed.chain(explore).map(|dir| dir.join("overbridge.yml")))
    .filter_map(|path| {
        let file = std::fs::metadata(&path).ok()?;

        Some((path, (file.len(), file.ctime(), file.ctime_nsec())))
    })
    .collect()
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
struct Stale {
    apps: bool,
    logs: bool,
}

/// The scan's memory: what the last one saw, none while nobody listens.
#[derive(Debug, Default)]
struct Watch {
    seen: Option<Apps>,
    logs: Logs,
    configs: Configs,
}

impl Watch {
    /// Look once; whether the apps view is stale. The first look after a stream opens says it is: a change between that
    /// client's read and this look would otherwise go unseen.
    fn tick(&mut self, root: &Path, listening: bool, live: &dyn Live) -> Stale {
        if !listening {
            self.seen = None;
            self.logs.clear();
            self.configs.clear();

            return Stale::default();
        }
        let empty = Apps::new();
        let now = scan(root, self.seen.as_ref().unwrap_or(&empty), live);
        let logs = logs_of(root, now.keys());
        let configs = configs_of(root);
        let stale = Stale {
            apps: self.seen.as_ref() != Some(&now) || self.configs != configs,
            logs: self.logs != logs,
        };

        self.seen = Some(now);
        self.logs = logs;
        self.configs = configs;

        stale
    }
}

/// Scan for as long as the daemon runs.
pub fn start(root: PathBuf, core: Arc<Core>) -> tokio::task::JoinHandle<()> {
    tokio::spawn(async move {
        let mut watch = Watch::default();

        loop {
            tokio::time::sleep(EVERY).await;

            let listening = core.events().count() > 0;
            let root = root.clone();
            let looked = tokio::task::spawn_blocking(move || {
                let stale =
                    crate::meter::tally("apps-watch", || watch.tick(&root, listening, &System));

                (watch, stale)
            })
            .await;
            let Ok((back, stale)) = looked else {
                tracing::warn!("apps watch: a scan panicked; starting over");
                watch = Watch::default();

                continue;
            };

            watch = back;
            if stale.apps {
                core.events().publish(KEY);
            }
            if listening && core.apps_usage().wanted(Instant::now()) {
                core.events().publish(apps_usage::KEY);
            }
            if listening {
                checkout_view::publish_due(&core);
            }
            if stale.logs {
                core.events().publish(LOG_KEY);
            }
        }
    })
}

#[cfg(test)]
#[path = "apps_watch_tests.rs"]
mod tests;
