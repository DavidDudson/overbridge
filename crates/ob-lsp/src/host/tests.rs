use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use pretty_assertions::assert_eq;

use super::*;
use crate::config::OnFull;

#[derive(Default)]
struct World {
    log: Mutex<Vec<String>>,
    ready: AtomicBool,
    alive: AtomicBool,
    may_start: AtomicBool,
    spawned: AtomicUsize,
    rss: AtomicUsize,
}

impl World {
    fn record(&self, line: &str) {
        if let Ok(mut log) = self.log.lock() {
            log.push(line.to_owned());
        }
    }
}

struct Fake(Arc<World>);

impl Talk for Fake {
    fn ready_within(&mut self, deadline: Duration) -> Result<Duration, ClientError> {
        if self.0.ready.load(Ordering::SeqCst) {
            Ok(Duration::ZERO)
        } else {
            Err(ClientError::Timeout(deadline))
        }
    }
    fn call(&mut self, method: &str, _: &Value, _: Duration) -> Result<Value, ClientError> {
        self.0.record(method);
        Ok(json!(["hit"]))
    }
    fn tell(&mut self, method: &str, _: &Value) -> Result<(), ClientError> {
        self.0.record(method);
        Ok(())
    }
    fn published(
        &mut self,
        _: &str,
        _: Instant,
        wait: Duration,
    ) -> Result<Option<Report>, ClientError> {
        self.0.record("diagnostics");
        Ok((wait > Duration::ZERO).then(|| Report {
            items: vec![json!({"severity": 1})],
            age: Duration::from_millis(40),
        }))
    }
}

impl Server for Fake {
    fn state(&self) -> Readiness {
        if self.0.ready.load(Ordering::SeqCst) {
            Readiness::Ready
        } else {
            Readiness::Indexing
        }
    }
    fn running(&mut self) -> bool {
        self.0.alive.load(Ordering::SeqCst)
    }
    fn process_id(&self) -> u32 {
        7
    }
    fn stop(self: Box<Self>, _: Duration) {
        self.0.record("stop");
    }
}

struct Ports(Arc<World>);

impl Spawner for Ports {
    fn may_start(&self) -> bool {
        self.0.may_start.load(Ordering::SeqCst)
    }
    fn spawn(&self, _: &Key, _: &LspSection) -> Result<Box<dyn Server>, ClientError> {
        self.0.spawned.fetch_add(1, Ordering::SeqCst);
        self.0.alive.store(true, Ordering::SeqCst);
        Ok(Box::new(Fake(Arc::clone(&self.0))))
    }
    fn rss(&self, _: u32) -> Option<u64> {
        u64::try_from(self.0.rss.load(Ordering::SeqCst)).ok()
    }
}

fn ob_providers() -> ob_provider::Registry {
    ob_provider::Registry::new(&[ob_provider_rust::PROVIDER, ob_provider_typescript::PROVIDER])
}

fn host(max_servers: u32) -> (Host<Ports>, Arc<World>) {
    host_with(max_servers, OnFull::Refuse)
}

fn host_with(max_servers: u32, on_full: OnFull) -> (Host<Ports>, Arc<World>) {
    let world = Arc::new(World::default());
    world.may_start.store(true, Ordering::SeqCst);
    world.ready.store(true, Ordering::SeqCst);
    let section = LspSection {
        enabled: true,
        max_servers,
        on_full,
        ..LspSection::default().with_provider_servers(ob_providers())
    };

    (Host::new(Ports(Arc::clone(&world)), section), world)
}

fn key(root: &str) -> Key {
    Key {
        root: PathBuf::from(root),
        lang: "rust".into(),
    }
}

fn secs(count: u64) -> Duration {
    Duration::from_secs(count)
}

fn ask(host: &mut Host<Ports>, root: &str, now: u64) -> Answer {
    let request = Request {
        key: &key(root),
        doc: None,
        method: "workspace/symbol",
        params: &json!({}),
    };
    host.query(&request, secs(now))
}

fn log(world: &World) -> Vec<String> {
    world.log.lock().unwrap().clone()
}

#[test]
fn a_server_that_is_still_indexing_answers_not_ready_never_a_list() {
    let (mut pool, world) = host(3);
    world.ready.store(false, Ordering::SeqCst);

    let answer = ask(&mut pool, "/a", 4);

    assert_eq!(
        answer,
        Answer::NotReady {
            state: Readiness::Indexing,
            elapsed: Duration::ZERO
        }
    );
    assert_eq!(log(&world), Vec::<String>::new());
}

#[test]
fn a_document_is_opened_once_and_changed_only_when_its_text_changes() {
    let (mut pool, world) = host(3);
    let doc = |text: &str| Doc {
        uri: "file:///a/lib.rs".into(),
        language_id: "rust".into(),
        text: text.into(),
    };
    for text in ["one", "one", "two"] {
        let found = doc(text);
        let request = Request {
            key: &key("/a"),
            doc: Some(&found),
            method: "q",
            params: &json!({}),
        };
        pool.query(&request, secs(1));
    }

    assert_eq!(
        log(&world),
        [
            "textDocument/didOpen",
            "q",
            "q",
            "textDocument/didChange",
            "q"
        ]
    );
}

#[test]
fn a_new_server_evicts_the_least_recently_used_one_at_the_cap() {
    let (mut pool, world) = host_with(2, OnFull::EvictIdle);
    ask(&mut pool, "/a", 1);
    ask(&mut pool, "/b", 2);
    ask(&mut pool, "/a", 3);
    ask(&mut pool, "/c", 4);

    let roots: Vec<PathBuf> = pool
        .status(secs(4))
        .into_iter()
        .map(|row| row.key.root)
        .collect();

    assert_eq!(roots, [PathBuf::from("/a"), PathBuf::from("/c")]);
    assert_eq!(world.spawned.load(Ordering::SeqCst), 3);
}

#[test]
fn the_cap_refuses_a_new_server_and_touches_no_running_one() {
    let (mut pool, world) = host(2);
    ask(&mut pool, "/a", 1);
    ask(&mut pool, "/b", 2);

    let refused = ask(&mut pool, "/c", 3);

    let Answer::Unavailable(words) = refused else {
        panic!("{refused:?}")
    };
    assert!(words.contains("limit of 2 language servers"), "{words}");
    assert_eq!(world.spawned.load(Ordering::SeqCst), 2);
    assert!(!log(&world).contains(&"stop".to_owned()));
    assert_eq!(pool.keys().len(), 2);
}

#[test]
fn a_language_cap_replaces_the_section_cap() {
    let (mut pool, world) = host(3);
    pool.section.servers[0].max_rss = Some(ob_units::ByteSize::from(ob_units::Bytes::from(1024)));
    ask(&mut pool, "/a", 0);
    world.rss.store(2048, Ordering::SeqCst);

    let events = pool.sweep(secs(1));

    assert_eq!(
        events.first().map(|event| event.kind),
        Some(EventKind::OverMemory)
    );
}

#[test]
fn sweep_stops_an_idle_server_and_the_next_call_starts_it_again() {
    let (mut pool, world) = host(3);
    ask(&mut pool, "/a", 0);

    let events = pool.sweep(secs(181));
    ask(&mut pool, "/a", 182);

    assert_eq!(
        events,
        [Event {
            key: key("/a"),
            kind: EventKind::Idle
        }]
    );
    assert_eq!(world.spawned.load(Ordering::SeqCst), 2);
}

#[test]
fn a_server_over_the_memory_cap_is_stopped() {
    let (mut pool, world) = host(3);
    ask(&mut pool, "/a", 0);
    world.rss.store(5 * 1024 * 1024 * 1024, Ordering::SeqCst);

    let events = pool.sweep(secs(1));

    assert_eq!(
        events.first().map(|event| event.kind),
        Some(EventKind::OverMemory)
    );
}

fn crash(pool: &mut Host<Ports>, world: &World, now: u64) {
    world.alive.store(false, Ordering::SeqCst);
    ask(pool, "/a", now);
}

#[test]
fn a_crash_backs_off_then_restarts() {
    let (mut pool, world) = host(3);
    ask(&mut pool, "/a", 0);

    crash(&mut pool, &world, 1);
    assert!(matches!(ask(&mut pool, "/a", 2), Answer::Unavailable(_)));
    assert_eq!(world.spawned.load(Ordering::SeqCst), 1);

    assert!(matches!(ask(&mut pool, "/a", 4), Answer::Value { .. }));
    assert_eq!(world.spawned.load(Ordering::SeqCst), 2);
}

#[test]
fn five_crashes_in_the_window_give_up() {
    let (mut pool, world) = host(3);
    ask(&mut pool, "/a", 0);
    for second in [10, 80, 150, 220] {
        crash(&mut pool, &world, second);
        ask(&mut pool, "/a", second + 60);
    }
    crash(&mut pool, &world, 300);

    assert_eq!(
        pool.status(secs(300)).first().map(|row| row.state),
        Some("gave-up")
    );
}

#[test]
fn a_busy_machine_refuses_a_cold_start_but_not_a_warm_query() {
    let (mut pool, world) = host(3);
    world.may_start.store(false, Ordering::SeqCst);
    assert!(matches!(ask(&mut pool, "/a", 0), Answer::Unavailable(_)));

    world.may_start.store(true, Ordering::SeqCst);
    ask(&mut pool, "/a", 1);
    world.may_start.store(false, Ordering::SeqCst);

    assert!(matches!(ask(&mut pool, "/a", 2), Answer::Value { .. }));
}

#[test]
fn changed_files_close_their_open_documents_and_notify_the_server() {
    let (mut pool, world) = host(3);
    let found = Doc {
        uri: "file:///a/lib.rs".into(),
        language_id: "rust".into(),
        text: "one".into(),
    };
    let request = Request {
        key: &key("/a"),
        doc: Some(&found),
        method: "q",
        params: &json!({}),
    };
    pool.query(&request, secs(1));

    assert!(pool.changed(&key("/a"), &["file:///a/lib.rs".to_owned()]));
    assert!(!pool.changed(&key("/nope"), &[]));
    pool.query(&request, secs(2));

    assert_eq!(
        log(&world),
        [
            "textDocument/didOpen",
            "q",
            "textDocument/didClose",
            "workspace/didChangeWatchedFiles",
            "textDocument/didOpen",
            "q"
        ]
    );
}

#[test]
fn diagnostics_show_the_file_first_and_carry_their_age() {
    let (mut pool, world) = host(3);
    let found = Doc {
        uri: "file:///a/lib.rs".into(),
        language_id: "rust".into(),
        text: "one".into(),
    };

    let heard = pool.diagnostics(&key("/a"), &found, Duration::from_millis(300), secs(1));
    let silent = pool.diagnostics(&key("/a"), &found, Duration::ZERO, secs(2));

    assert_eq!(
        heard,
        Answer::Value {
            value: json!({"items": [{"severity": 1}], "ageMs": 40}),
            ready_after: Duration::ZERO
        }
    );
    assert!(matches!(silent, Answer::Failed(_)));
    assert_eq!(
        log(&world),
        ["textDocument/didOpen", "diagnostics", "diagnostics"]
    );
}

#[test]
fn stop_where_stops_matching_servers_and_forgets_their_crashes() {
    let (mut pool, world) = host(3);
    ask(&mut pool, "/a/x", 0);
    ask(&mut pool, "/b", 0);

    let stopped = pool.stop_where(|item| item.root.starts_with("/a"));

    assert_eq!(stopped, [key("/a/x")]);
    assert_eq!(log(&world).iter().filter(|line| *line == "stop").count(), 1);
    assert!(pool.busy());
}
