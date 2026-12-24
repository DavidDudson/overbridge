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
    let mut tick = |listening| watch.tick(root, listening, &live);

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
    assert!(watch.tick(root, true, &live), "first look");

    put(
        &config,
        "apps:\n  - { id: site, dir: ., start: serve, ready: { tcp: 1 } }\n",
    );
    assert!(watch.tick(root, true, &live), "ready once it reads");
}
