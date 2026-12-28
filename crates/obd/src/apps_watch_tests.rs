use std::cell::Cell;
use std::path::Path;

use ob_apps::Ready;
use pretty_assertions::assert_eq;

use super::{Live, Watch};

#[derive(Default)]
struct Fake {
    alive: Cell<bool>,
    ready: Cell<bool>,
    asked: Cell<u32>,
}

impl Live for Fake {
    fn alive(&self, _pid: u32) -> bool {
        self.alive.get()
    }

    fn ready(&self, _ready: &Ready, _port: Option<u16>) -> bool {
        self.asked.set(self.asked.get().saturating_add(1));
        self.ready.get()
    }
}

fn put(path: &Path, text: &str) {
    std::fs::create_dir_all(path.parent().expect("a parent")).expect("folder");
    std::fs::write(path, text).expect("write");
}

#[test]
fn a_start_a_ready_an_exit_and_a_stop_each_publish_once() {
    let dir = tempfile::tempdir().expect("tmp");
    let root = dir.path();
    let record = root.join("@explore/.overbridge/apps/web/site.json");
    let live = Fake::default();
    let mut watch = Watch::default();
    let mut tick = |listening| watch.tick(root, listening, &live).apps;

    put(
        &root.join("@explore/web/overbridge.yml"),
        "apps:\n  - { id: site, dir: ., start: serve, ready: { tcp: 1 } }\n",
    );
    assert_eq!(
        [tick(true), tick(true)],
        [true, false],
        "a new stream re-reads once"
    );

    put(&record, r#"{"pid":42,"startedAt":1}"#);
    live.alive.set(true);
    assert_eq!([tick(true), tick(true)], [true, false], "start");

    live.ready.set(true);
    assert_eq!([tick(true), tick(true)], [true, false], "ready");
    assert_eq!(live.asked.get(), 3, "a ready app is not asked again");

    live.alive.set(false);
    assert_eq!([tick(true), tick(true)], [true, false], "exit");

    std::fs::remove_file(&record).expect("stop");
    assert_eq!([tick(true), tick(true)], [true, false], "stop");

    put(&record, r#"{"pid":43,"startedAt":2}"#);
    assert_eq!(tick(false), false, "nobody listens");
}

#[test]
fn an_app_is_not_ready_while_its_config_cannot_be_read() {
    let dir = tempfile::tempdir().expect("tmp");
    let root = dir.path();
    let config = root.join("@explore/web/overbridge.yml");
    let live = Fake::default();
    let mut watch = Watch::default();

    live.alive.set(true);
    live.ready.set(true);
    put(&config, "apps: [");
    put(
        &root.join("@explore/.overbridge/apps/web/site.json"),
        r#"{"pid":42,"startedAt":1}"#,
    );
    assert!(watch.tick(root, true, &live).apps, "first look");

    put(
        &config,
        "apps:\n  - { id: site, dir: ., start: serve, ready: { tcp: 1 } }\n",
    );
    assert!(watch.tick(root, true, &live).apps, "ready once it reads");
}

#[test]
fn a_log_that_grows_publishes_the_logs_and_not_the_apps() {
    let dir = tempfile::tempdir().expect("tmp");
    let root = dir.path();
    let apps = root.join("@explore/.overbridge/apps/web");
    let log = ob_apps::log_path(root, "@explore", "web", "site");
    let live = Fake::default();
    let mut watch = Watch::default();

    live.alive.set(true);
    put(&apps.join("site.json"), r#"{"pid":42,"startedAt":1}"#);
    put(&log, "one\n");
    watch.tick(root, true, &live);
    let quiet = watch.tick(root, true, &live);
    put(&log, "one\ntwo\n");
    let grown = watch.tick(root, true, &live);

    assert_eq!(
        [(quiet.apps, quiet.logs), (grown.apps, grown.logs)],
        [(false, false), (false, true)]
    );
}

#[test]
fn a_declared_app_publishes_once_without_a_restart() {
    let dir = tempfile::tempdir().expect("tmp");
    let root = dir.path();
    let config = root.join("w1/web/overbridge.yml");
    let live = Fake::default();
    let mut watch = Watch::default();
    let mut tick = || watch.tick(root, true, &live).apps;

    put(
        &root.join(".overbridge/state.json"),
        r#"{"workspaces":{"w1":{"repos":{"web":{}}}}}"#,
    );
    put(&config, "apps: []\n");
    assert_eq!([tick(), tick()], [true, false], "a new stream");

    put(&config, "apps:\n  - { id: site, dir: ., start: serve }\n");
    assert_eq!([tick(), tick()], [true, false], "the app is declared");
}
