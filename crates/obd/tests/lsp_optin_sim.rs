//! The machine-wide bounds, simulated: twelve workspaces opted in, a few that did not, a fake server at the process boundary.
//!
//! The gate is the one the daemon runs (`lsp_life::refusal`, then the pool), the pool is the real `ob_lsp::host::Host`; only the
//! language server process is replaced.

use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use ob_lsp::ClientError;
use ob_lsp::Readiness;
use ob_lsp::config::LspSection;
use ob_lsp::host::{Answer, Host, Request, Server, Spawner, Talk};
use ob_lsp::policy::Key;
use ob_proto::state::State;
use obd::lsp_life::{is_unserved, locate, refusal};
use pretty_assertions::assert_eq;
use rstest::rstest;
use serde_json::{Value, json};

const ROOT: &str = "/r";

#[derive(Default)]
struct Counts {
    spawned: AtomicUsize,
    stopped: AtomicUsize,
}

struct Process(Arc<Counts>);

impl Talk for Process {
    fn ready_within(&mut self, _: Duration) -> Result<Duration, ClientError> {
        Ok(Duration::ZERO)
    }
    fn call(&mut self, _: &str, _: &Value, _: Duration) -> Result<Value, ClientError> {
        Ok(json!(["hit"]))
    }
    fn tell(&mut self, _: &str, _: &Value) -> Result<(), ClientError> {
        Ok(())
    }
}

impl Server for Process {
    fn state(&self) -> Readiness {
        Readiness::Ready
    }
    fn running(&mut self) -> bool {
        true
    }
    fn process_id(&self) -> u32 {
        1
    }
    fn stop(self: Box<Self>, _: Duration) {
        self.0.stopped.fetch_add(1, Ordering::SeqCst);
    }
}

struct Machine(Arc<Counts>);

impl Spawner for Machine {
    fn may_start(&self) -> bool {
        true
    }
    fn spawn(&self, _: &Key, _: &LspSection) -> Result<Box<dyn Server>, ClientError> {
        self.0.spawned.fetch_add(1, Ordering::SeqCst);
        Ok(Box::new(Process(Arc::clone(&self.0))))
    }
    fn rss(&self, _: u32) -> Option<u64> {
        Some(100 * 1024 * 1024)
    }
}

fn pool() -> (Host<Machine>, Arc<Counts>) {
    let counts = Arc::new(Counts::default());
    let section = LspSection {
        enabled: true,
        ..LspSection::default().with_provider_servers(obd::providers::PROVIDERS)
    };

    (Host::new(Machine(Arc::clone(&counts)), section), counts)
}

/// Twelve opted-in workspaces `w00`..`w11` and one of each way of not being served.
fn state(opted_out: &[&str]) -> Result<State, serde_json::Error> {
    let mut workspaces = serde_json::Map::new();
    for number in 0..12 {
        let name = format!("w{number:02}");
        let record = if opted_out.contains(&name.as_str()) {
            json!({"repos": {}})
        } else {
            json!({"repos": {}, "lsp": {"since": "x"}})
        };
        workspaces.insert(name, record);
    }
    workspaces.insert("plain".into(), json!({"repos": {}}));
    workspaces.insert(
        "ice".into(),
        json!({"repos": {}, "lsp": {"since": "x"}, "iceboxed": {"since": "x"}}),
    );
    workspaces.insert(
        "gone".into(),
        json!({"repos": {}, "lsp": {"since": "x"}, "removing": {"since": "x"}}),
    );

    serde_json::from_value(json!({"version": 1, "workspaces": workspaces}))
}

fn key_of(ws: &str) -> Key {
    Key {
        root: PathBuf::from(ROOT).join(ws).join("repo"),
        lang: "rust".into(),
    }
}

/// What the daemon does for a query: the gate first, the pool only when it passes.
fn ask(pool: &mut Host<Machine>, state: &State, ws: &str, at: u64) -> Result<Answer, String> {
    let key = key_of(ws);
    let found = locate(ROOT.as_ref(), &key.root).ok_or("outside every workspace")?;
    if let Some(reason) = refusal(&found.ws, Some(state), &|_| None) {
        return Err(reason.to_owned());
    }
    let request = Request {
        key: &key,
        doc: None,
        method: "workspace/symbol",
        params: &json!({}),
    };

    Ok(pool.query(&request, Duration::from_secs(at)))
}

const fn started(answer: &Result<Answer, String>) -> bool {
    matches!(answer, Ok(Answer::Value { .. }))
}

#[rstest]
#[case::never_opted_in("plain")]
#[case::iceboxed("ice")]
#[case::being_removed("gone")]
#[case::unknown("nobody")]
fn a_workspace_that_is_not_served_never_spawns_a_server(
    #[case] ws: &str,
) -> Result<(), serde_json::Error> {
    let (mut host, counts) = pool();
    let world = state(&[])?;

    for round in 0..5 {
        ask(&mut host, &world, ws, round).expect_err("a workspace that is not served is refused");
    }

    assert_eq!(counts.spawned.load(Ordering::SeqCst), 0);
    assert_eq!(host.keys().len(), 0);

    Ok(())
}

#[test]
fn twelve_opted_in_workspaces_never_run_more_servers_than_the_cap() -> Result<(), serde_json::Error>
{
    let (mut host, counts) = pool();
    let world = state(&[])?;
    let mut refused = 0;

    for round in 0..3_u64 {
        for number in 0..12 {
            let answer = ask(&mut host, &world, &format!("w{number:02}"), round);
            match answer {
                Ok(Answer::Unavailable(words)) => {
                    assert!(words.contains("limit of 2 language servers"), "{words}");
                    refused += 1;
                }
                other => assert!(started(&other), "{other:?}"),
            }
            assert!(host.keys().len() <= 2);
        }
    }

    assert_eq!(counts.spawned.load(Ordering::SeqCst), 2);
    assert_eq!(counts.stopped.load(Ordering::SeqCst), 0);
    assert_eq!(refused, 3 * 10);

    Ok(())
}

#[test]
fn opting_out_stops_the_server_and_frees_its_slot_for_another_workspace()
-> Result<(), serde_json::Error> {
    let (mut host, counts) = pool();
    let before = state(&[])?;
    assert!(started(&ask(&mut host, &before, "w00", 1)));
    assert!(started(&ask(&mut host, &before, "w01", 2)));
    assert!(!started(&ask(&mut host, &before, "w05", 3)));

    let after = state(&["w00"])?;
    let stopped = host.stop_where(|key| is_unserved(ROOT.as_ref(), key, Some(&after)));

    assert_eq!(stopped, [key_of("w00")]);
    assert_eq!(counts.stopped.load(Ordering::SeqCst), 1);
    ask(&mut host, &after, "w00", 4).expect_err("a workspace the state dropped is refused");
    assert!(started(&ask(&mut host, &after, "w05", 5)));
    assert_eq!(counts.spawned.load(Ordering::SeqCst), 3);
    assert_eq!(host.keys().len(), 2);

    Ok(())
}

#[test]
fn servers_idle_for_three_minutes_are_stopped_and_free_their_slots() -> Result<(), serde_json::Error>
{
    let (mut host, counts) = pool();
    let world = state(&[])?;
    assert!(started(&ask(&mut host, &world, "w00", 0)));
    assert!(started(&ask(&mut host, &world, "w01", 0)));

    assert_eq!(host.sweep(Duration::from_secs(179)).len(), 0);
    assert_eq!(host.sweep(Duration::from_secs(180)).len(), 2);

    assert_eq!(counts.stopped.load(Ordering::SeqCst), 2);
    assert!(started(&ask(&mut host, &world, "w07", 181)));

    Ok(())
}
