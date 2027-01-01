//! `POST /gh/read` and `POST /gh/invalidate` over a real daemon socket, with a scripted GitHub and
//! a hand-moved clock: the answers, what is cached, what a write drops, and the refusals.
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::SystemTime;

use ob_ghcli::RateGate;
use ob_provider_github_run::{ContextReads, GhBulk, GhError, GraphQl, PrContextStore};
use obd::context_run::ContextHandle;
use obd::daemon::{Config, Daemon};
use obd::files::meta_dir;
use obd::gh_run::{BULK_WINDOW, GhHandle, Links, Settings};
use obd::version::BuildId;
use pretty_assertions::assert_eq;
use serde_json::{Value, json};
use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
use tokio::net::UnixStream;

type Res<T = ()> = Result<T, Box<dyn std::error::Error>>;

const T0: u64 = 1_800_000_000_000;

/// A GitHub that serves issue numbers by alias and counts the queries.
#[derive(Clone, Default)]
struct World(Arc<Mutex<u64>>);

impl World {
    fn queries(&self) -> u64 {
        *self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

impl GraphQl for World {
    fn query(
        &self,
        query: &str,
        _vars: &Value,
        _forced: bool,
    ) -> impl Future<Output = Result<Value, GhError>> + Send {
        let mut count = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        *count = count.saturating_add(1);
        drop(count);
        let mut repo = serde_json::Map::new();
        for number in query
            .split("issueOrPullRequest(number:")
            .skip(1)
            .filter_map(|text| text.split(')').next()?.parse::<u64>().ok())
        {
            repo.insert(
                format!("i{number}"),
                json!({ "__typename": "Issue", "number": number, "title": format!("issue {number}"), "state": "OPEN",
                    "url": format!("https://x/{number}"), "labels": { "nodes": [] }, "closedAt": null,
                    "closedByPullRequestsReferences": { "nodes": [] } }),
            );
        }
        std::future::ready(Ok(
            json!({ "data": { "rateLimit": { "cost": 1, "remaining": 4000, "resetAt": "2099-01-01T00:00:00Z" }, "repository": repo } }),
        ))
    }
}

struct Rig {
    dir: tempfile::TempDir,
    world: World,
    sock: PathBuf,
    task: tokio::task::JoinHandle<()>,
}

impl Rig {
    fn new(config: &str) -> Res<Self> {
        // a short path: a unix socket path must fit `sockaddr_un`
        let dir = tempfile::Builder::new().prefix("obd").tempdir_in("/tmp")?;
        std::fs::write(dir.path().join("config.yml"), config)?;
        std::fs::create_dir_all(meta_dir(dir.path()))?;
        std::fs::write(
            dir.path().join("repos.toml"),
            "[repos.web]\nurl = \"git@github.com:o/web.git\"\n[repos.api]\nurl = \"git@github.com:o/api.git\"\n",
        )?;
        std::fs::write(
            meta_dir(dir.path()).join("state.json"),
            r#"{"version":1,"workspaces":{"w1":{"repos":{"web":{},"api":{}}}}}"#,
        )?;
        let world = World::default();
        let now = Arc::new(AtomicU64::new(T0));
        let clock: ob_ghcli::Clock = {
            let now = Arc::clone(&now);
            Arc::new(move || now.load(Ordering::SeqCst))
        };
        let gate = Arc::new(RateGate::new(Arc::clone(&clock)));
        let settings = Settings::load(dir.path());
        let make = {
            let (world, gate, clock) = (world.clone(), Arc::clone(&gate), Arc::clone(&clock));
            move || {
                GhBulk::new(
                    world.clone(),
                    Arc::clone(&gate),
                    Arc::clone(&clock),
                    settings.policy,
                    BULK_WINDOW,
                )
            }
        };
        let cfg = Config {
            root: dir.path().to_path_buf(),
            stem: "obd".into(),
            id: BuildId {
                version: "v1".into(),
                build_time: None,
            },
            pid: 100,
            uid: 1000,
            runtime_dir: dir.path().to_path_buf(),
            upstream: None,
            worker_file: None,
            passes: Vec::new(),
            watch: None,
        };
        let daemon =
            Daemon::start(&cfg, |_| true, SystemTime::now())?.ok_or("the daemon did not start")?;
        daemon
            .core()
            .set_context(ContextHandle::new(PrContextStore::new(ContextReads::new(
                make(),
                &meta_dir(dir.path()),
                Box::new(|_| None),
                None,
                (obd::providers::CI.runs, obd::providers::BOTS),
            ))));
        daemon.core().set_gh(GhHandle::new(
            make(),
            make,
            settings,
            Links {
                root: dir.path().to_path_buf(),
                upstream: None,
                also: Arc::new(|_, _| 0),
            },
        ));
        let task = tokio::spawn(daemon.run(std::future::pending()));
        Ok(Self {
            dir,
            world,
            sock: cfg.sock(),
            task,
        })
    }

    async fn post(&self, target: &str, body: &str) -> Res<(u16, Value)> {
        let mut text = UnixStream::connect(&self.sock).await?;
        let req = format!(
            "POST {target} HTTP/1.1\r\nhost: x\r\nconnection: close\r\ncontent-length: {}\r\n\r\n{body}",
            body.len()
        );
        text.write_all(req.as_bytes()).await?;
        let mut raw = String::new();
        text.read_to_string(&mut raw).await?;
        let status = raw.split(' ').nth(1).ok_or("no status line")?.parse()?;
        let body = raw.split("\r\n\r\n").nth(1).unwrap_or_default();
        Ok((status, serde_json::from_str(body).unwrap_or(Value::Null)))
    }

    async fn get(&self, target: &str) -> Res<(u16, Value)> {
        let mut text = UnixStream::connect(&self.sock).await?;
        let req = format!("GET {target} HTTP/1.1\r\nhost: x\r\nconnection: close\r\n\r\n");
        text.write_all(req.as_bytes()).await?;
        let mut raw = String::new();
        text.read_to_string(&mut raw).await?;
        let status = raw.split(' ').nth(1).ok_or("no status line")?.parse()?;
        let body = raw.split("\r\n\r\n").nth(1).unwrap_or_default();
        Ok((status, serde_json::from_str(body).unwrap_or(Value::Null)))
    }

    async fn read(&self, body: &Value) -> Res<(u16, Value)> {
        self.post("/gh/read", &body.to_string()).await
    }

    fn stop(self) {
        self.task.abort();
        drop(self.dir);
    }
}

fn items(numbers: &[u64]) -> Value {
    json!({ "op": "items", "repo": "o/web", "numbers": numbers, "need": "meta" })
}

#[tokio::test]
async fn a_read_is_served_from_the_store_until_a_write_drops_it() -> Res {
    let rig = Rig::new("version: 1\n")?;

    let (status, first) = rig.read(&items(&[7])).await?;
    assert_eq!(status, 200);
    assert_eq!(first["items"]["7"]["item"]["title"], "issue 7");
    assert_eq!(rig.world.queries(), 1);

    let _again = rig.read(&items(&[7])).await?;
    assert_eq!(rig.world.queries(), 1);

    let (status, dropped) = rig
        .post("/gh/invalidate?repo=o%2Fweb&numbers=7", "")
        .await?;
    assert_eq!((status, dropped), (200, json!({ "touched": 1 })));
    let _third = rig.read(&items(&[7])).await?;
    assert_eq!(rig.world.queries(), 2);
    rig.stop();

    Ok(())
}

#[tokio::test]
async fn a_workspace_write_drops_every_repo_the_workspace_holds() -> Res {
    let rig = Rig::new("version: 1\n")?;
    let _web = rig.read(&items(&[1])).await?;
    let _api = rig
        .read(&json!({ "op": "items", "repo": "o/api", "numbers": [2], "need": "meta" }))
        .await?;

    let (status, dropped) = rig.post("/gh/invalidate?ws=w1&numbers=1,2", "").await?;
    assert_eq!((status, dropped), (200, json!({ "touched": 2 })));
    let (status, none) = rig.post("/gh/invalidate?ws=nobody&numbers=1,2", "").await?;
    assert_eq!((status, none), (200, json!({ "touched": 0 })));
    rig.stop();

    Ok(())
}

#[tokio::test]
async fn a_disabled_store_reads_live_every_time() -> Res {
    let rig = Rig::new("version: 1\ngh-bulk:\n  enabled: false\n")?;

    let _one = rig.read(&items(&[7])).await?;
    let _two = rig.read(&items(&[7])).await?;
    assert_eq!(rig.world.queries(), 2);
    rig.stop();

    Ok(())
}

#[tokio::test]
async fn bad_requests_are_refused_with_the_text_the_ts_server_gave() -> Res {
    let rig = Rig::new("version: 1\n")?;
    let cases = [
        ("/gh/read", "nope", "body must be a JSON request"),
        (
            "/gh/read",
            r#"{"op":"items","repo":"nope","numbers":[1],"need":"meta"}"#,
            "repo must be owner/name",
        ),
        (
            "/gh/read",
            r#"{"op":"items","repo":"o/web","numbers":[],"need":"meta"}"#,
            "numbers must be 1 to 200 positive integers",
        ),
        ("/gh/invalidate?repo=bad", "", "repo must be owner/name"),
        ("/gh/invalidate?ws=a%20b", "", "ws is not a workspace name"),
    ];

    for (target, body, error) in cases {
        let (status, reply) = rig.post(target, body).await?;
        assert_eq!(
            (status, reply),
            (400, json!({ "error": error })),
            "{target}"
        );
    }
    assert_eq!(rig.world.queries(), 0);
    rig.stop();

    Ok(())
}

#[tokio::test]
async fn pr_context_answers_a_failed_build_as_data_and_a_bad_query_as_400() -> Res {
    let rig = Rig::new("version: 1\n")?;

    let (status, bad) = rig.get("/pr-context?repo=o%2Fweb").await?;
    assert_eq!(
        (status, bad),
        (
            400,
            json!({ "error": "pass repo=<owner/name> and pr=<number>" })
        )
    );

    let (status, none) = rig.get("/pr-context?repo=o%2Fweb&pr=7").await?;
    assert_eq!((status, none["ok"].clone()), (200, json!(false)));
    assert_eq!(none["reason"].is_string(), true);
    rig.stop();

    Ok(())
}
