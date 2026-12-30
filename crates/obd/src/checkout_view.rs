//! `GET /view/checkout/<repo>`: reading it keeps the repo's @explore checkout synced, so it is synced while a
//! repo page is open and no longer.

use std::collections::BTreeMap;
use std::path::Path;
use std::process::Stdio;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use ob_view::checkout::{Input, Synced, checkout};
use serde_json::json;

use crate::export_run::ob_program;
use crate::handler::{Core, Reply};
use crate::view_apps::{EXPLORE, config_of, root_layers};
use crate::view_run::now_ms;

pub(crate) const PREFIX: &str = "checkout/";
/// How old a sync gets before the next one.
const EVERY: Duration = Duration::from_secs(60);
/// How long one read keeps the syncs going: past `EVERY`, so the read a sync's end brings reaches the next.
const LEASE: Duration = Duration::from_secs(90);
/// A first sync clones the repo.
const LIMIT: Duration = Duration::from_mins(15);

#[derive(Debug)]
struct Held {
    read: Instant,
    started: Option<Instant>,
    running: bool,
    synced: Option<Synced>,
}

impl Held {
    fn due(&self, now: Instant) -> bool {
        !self.running
            && self
                .started
                .is_none_or(|started| now.saturating_duration_since(started) >= EVERY)
    }
}

/// The repos whose checkout was read, and how their last sync went.
#[derive(Debug, Clone, Default)]
pub(crate) struct CheckoutLease(Arc<Mutex<BTreeMap<String, Held>>>);

impl CheckoutLease {
    fn held(&self) -> MutexGuard<'_, BTreeMap<String, Held>> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Keeps the lease and says how the last sync went, and whether to start one now.
    fn read(&self, repo: &str, now: Instant) -> (Option<Synced>, bool) {
        let mut held = self.held();
        let repo = held.entry(repo.to_owned()).or_insert(Held {
            read: now,
            started: None,
            running: false,
            synced: None,
        });
        let start = repo.due(now);

        repo.read = now;
        if start {
            repo.started = Some(now);
            repo.running = true;
        }

        let synced = repo.synced.clone();

        drop(held);

        (synced, start)
    }

    fn done(&self, repo: &str, synced: Synced) {
        if let Some(repo) = self.held().get_mut(repo) {
            repo.running = false;
            repo.synced = Some(synced);
        }
    }

    /// The repos still read whose sync has aged: a window showing one reads it again, which syncs it.
    pub(crate) fn due(&self, now: Instant) -> Vec<String> {
        self.held()
            .iter()
            .filter(|(_, held)| now.saturating_duration_since(held.read) < LEASE && held.due(now))
            .map(|(repo, _)| repo.clone())
            .collect()
    }
}

/// Says which checkouts have aged under a read.
pub(crate) fn publish_due(core: &Core) {
    for repo in core.checkouts().due(Instant::now()) {
        core.events().publish(&key(&repo));
    }
}

/// The event key of one repo's checkout.
pub(crate) fn key(repo: &str) -> String {
    format!("checkout:{repo}")
}

async fn sync(root: &Path, repo: &str) -> Synced {
    let mut cmd = tokio::process::Command::new(ob_program());

    cmd.args(["explore", "sync", repo])
        .env("OVERBRIDGE_ROOT", root)
        .env("OVERBRIDGE_CALLER", "daemon")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    ob_meter::count_spawn(cmd.as_std().get_program(), ["explore"]);

    let started = Instant::now();
    let ended = match crate::meter::ask(&mut cmd).spawn() {
        Ok(child) => tokio::time::timeout(LIMIT, child.wait_with_output())
            .await
            .map_err(|_late| "overbridge: the sync timed out".to_owned())
            .and_then(|out| out.map_err(|err| format!("overbridge: {err}"))),
        Err(err) => Err(format!("overbridge: could not start the sync: {err}")),
    };
    let (ok, stderr) = match ended {
        Ok(mut out) => {
            crate::meter::child("explore sync", started, &mut out.stderr);

            (
                out.status.success(),
                String::from_utf8_lossy(&out.stderr).into_owned(),
            )
        }
        Err(why) => (false, why),
    };

    Synced {
        at: now_ms(),
        ok,
        stderr,
    }
}

fn input(root: &Path, repo: String, synced: Option<Synced>) -> Input {
    let ide = root_layers(root)
        .and_then(|layers| config_of(root, &Ok(layers), EXPLORE, &repo))
        .ok()
        .and_then(|config| Some(config.get("ide")?.get("name")?.as_str()?.to_owned()));

    let dir = ob_apps::explore_dir(root, &repo);

    Input {
        dir: if dir.is_dir() {
            dir.to_string_lossy().into_owned()
        } else {
            String::new()
        },
        repo,
        synced,
        ide,
    }
}

pub(crate) async fn reply(core: &Core, repo: &str) -> Option<Reply> {
    let root = core.view()?.root.clone();

    let (registered, name) = (root.clone(), repo.to_owned());
    let known = tokio::task::spawn_blocking(move || {
        ob_view::read::registry(&registered).contains_key(&name)
    })
    .await;

    if !known.unwrap_or(false) {
        return Some(Reply::json(404, &json!({ "error": "no such repo" })));
    }
    let (synced, start) = core.checkouts().read(repo, Instant::now());

    if start {
        let (lease, events) = (core.checkouts().clone(), core.events().clone());
        let (root, repo) = (root.clone(), repo.to_owned());

        tokio::spawn(async move {
            let synced = sync(&root, &repo).await;

            lease.done(&repo, synced);
            events.publish(&key(&repo));
        });
    }
    let repo = repo.to_owned();
    let built = tokio::task::spawn_blocking(move || checkout(input(&root, repo, synced))).await;

    Some(built.map_or_else(
        |_panicked| Reply::json(502, &json!({ "error": "cannot read the checkout" })),
        |model| Reply::json(200, &json!(model)),
    ))
}

#[cfg(test)]
mod tests {
    use std::time::{Duration, Instant};

    use ob_view::checkout::Synced;
    use pretty_assertions::assert_eq;

    use super::CheckoutLease;

    #[test]
    fn a_read_syncs_once_a_minute_and_no_longer_once_the_reads_stop() {
        let lease = CheckoutLease::default();
        let start = Instant::now();
        let at = |secs| start + Duration::from_secs(secs);
        let synced = Synced {
            at: 7,
            ok: true,
            stderr: String::new(),
        };

        assert_eq!(lease.read("web", at(0)), (None, true));
        assert_eq!(lease.read("web", at(70)), (None, false), "one is running");
        lease.done("web", synced.clone());
        assert_eq!(lease.read("web", at(30)), (Some(synced.clone()), false));
        assert_eq!(lease.due(at(59)), Vec::<String>::new());
        assert_eq!(lease.due(at(60)), ["web"]);
        assert_eq!(lease.due(at(120)), Vec::<String>::new(), "nobody reads it");
        assert_eq!(lease.read("web", at(120)), (Some(synced), true));
    }
}
