//! Tests of the daemon shell, kept in their own file so `daemon.rs` stays under its line ceiling.

use super::*;
use bytes::Bytes;
use http_body_util::Full;
use serde_json::json;
use std::os::unix::fs::MetadataExt as _;
use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
use tokio::net::UnixStream;

/// A short path: a unix socket path must fit `sockaddr_un`, and the default temp dir may not.
fn short_tmp() -> tempfile::TempDir {
    tempfile::Builder::new()
        .prefix("obd")
        .tempdir_in("/tmp")
        .unwrap()
}

fn cfg(root: &Path, pid: u32, version: &str, build_time: Option<f64>) -> Config {
    Config {
        worker_file: None,
        passes: Vec::new(),
        watch: None,
        root: root.to_path_buf(),
        stem: "obd".to_owned(),
        id: BuildId {
            version: version.to_owned(),
            build_time,
        },
        pid,
        uid: 1000,
        runtime_dir: root.to_path_buf(),
        upstream: None,
    }
}

fn start(cfg: &Config, alive: bool) -> Option<Daemon> {
    Daemon::start(cfg, move |_| alive, SystemTime::now()).unwrap()
}

async fn get(sock: &Path, extra: &str) -> (u16, String) {
    let mut text = UnixStream::connect(sock).await.unwrap();
    let req = format!("GET /status HTTP/1.1\r\nhost: x\r\nconnection: close\r\n{extra}\r\n");
    text.write_all(req.as_bytes()).await.unwrap();
    let mut raw = String::new();
    text.read_to_string(&mut raw).await.unwrap();
    let status = raw.split(' ').nth(1).unwrap().parse().unwrap();
    (
        status,
        raw.split("\r\n\r\n").nth(1).unwrap_or_default().to_owned(),
    )
}

#[tokio::test]
async fn a_daemon_whose_clients_have_all_gone_exits_when_idle() {
    let dir = short_tmp();
    let item = cfg(dir.path(), 100, "v1", None);
    let entry = start(&item, true)
        .unwrap()
        .with_idle(Duration::from_millis(20), Duration::from_millis(500));
    let task = tokio::spawn(entry.run(std::future::pending()));

    let (status, _) = get(&item.sock(), "").await;
    assert_eq!(status, 200);
    let ended = tokio::time::timeout(Duration::from_secs(30), task).await;
    assert!(
        ended.is_ok(),
        "a finished connection no longer holds the daemon up"
    );
}

#[tokio::test]
async fn a_declared_schedule_keeps_an_idle_daemon_up() {
    let dir = short_tmp();
    let declared =
        "schedules:\n  jobs:\n    nightly: { cron: '0 3 * * *', repo: app, task: audit }\n";
    fs::write(dir.path().join("config.yml"), declared).unwrap();
    let item = cfg(dir.path(), 100, "v1", None);
    let entry = start(&item, true)
        .unwrap()
        .with_idle(Duration::from_millis(10), Duration::from_millis(50));
    entry
        .core()
        .set_schedules(ScheduleHandle::new(dir.path(), "true".into()));
    let mut task = tokio::spawn(entry.run(std::future::pending()));

    let early = tokio::time::timeout(Duration::from_millis(600), &mut task).await;

    assert!(
        early.is_err(),
        "nothing would start the daemon again when the schedule is due"
    );
    task.abort();
}

#[tokio::test]
async fn a_running_session_keeps_an_idle_daemon_up_until_it_ends() {
    let dir = short_tmp();
    let item = cfg(dir.path(), 100, "v1", None);
    let entry = start(&item, true)
        .unwrap()
        .with_idle(Duration::from_millis(10), Duration::from_millis(50));
    let handle = crate::session_run::SessionHandle::native();
    entry.core().set_sessions(handle.clone());
    let body = serde_json::json!({ "id": "w", "argv": ["cat"], "cwd": dir.path() }).to_string();
    let spawned =
        crate::session_run::answer(&handle, &crate::session_route::Call::Spawn, body.as_bytes());
    assert_eq!(spawned.status, 200);
    let mut task = tokio::spawn(entry.run(std::future::pending()));

    let early = tokio::time::timeout(Duration::from_millis(600), &mut task).await;
    assert!(early.is_err(), "a hosted session holds the daemon up");

    handle.stop_all();
    let ended = tokio::time::timeout(Duration::from_secs(30), task).await;
    assert!(ended.is_ok(), "the daemon idles out once no session runs");
}

#[tokio::test]
async fn closing_the_last_window_ends_the_daemon_and_its_sessions() {
    let dir = short_tmp();
    let item = cfg(dir.path(), 100, "v1", None);
    let entry = start(&item, true).unwrap();
    let handle = crate::session_run::SessionHandle::native();
    entry.core().set_sessions(handle.clone());
    let body = serde_json::json!({ "id": "w", "argv": ["cat"], "cwd": dir.path() }).to_string();
    let spawned =
        crate::session_run::answer(&handle, &crate::session_route::Call::Spawn, body.as_bytes());
    assert_eq!(spawned.status, 200);
    let task = tokio::spawn(entry.run(std::future::pending()));

    let mut window = UnixStream::connect(item.sock()).await.unwrap();
    let req = format!(
        "GET /events HTTP/1.1\r\nhost: x\r\n{}: 1\r\n\r\n",
        window::HEADER
    );
    window.write_all(req.as_bytes()).await.unwrap();
    let mut head = [0_u8; 16];
    window.read_exact(&mut head).await.unwrap();
    // killed or closed, the socket drops the same way
    drop(window);

    let ended = tokio::time::timeout(Duration::from_secs(30), task).await;
    assert!(ended.is_ok(), "the daemon follows its window");
    assert!(!handle.running("w"));
}

#[tokio::test]
async fn serves_status_on_a_0600_socket() {
    let dir = short_tmp();
    let item = cfg(dir.path(), 100, "v1", None);
    let entry = start(&item, true).unwrap();
    let task = tokio::spawn(entry.run(std::future::pending()));

    let (status, body) = get(&item.sock(), "").await;
    assert_eq!(status, 200);
    assert!(
        body.contains(r#""pid":100"#) && body.contains(r#""version":"v1""#),
        "{body}"
    );
    assert_eq!(fs::metadata(item.sock()).unwrap().mode() & 0o777, 0o600);
    task.abort();
}

#[tokio::test]
async fn a_second_start_with_a_live_holder_gets_none_and_leaves_the_files() {
    let dir = short_tmp();
    let first = start(&cfg(dir.path(), 100, "v1", None), true);
    assert!(first.is_some());
    assert!(start(&cfg(dir.path(), 200, "v1", None), true).is_none());
    assert_eq!(
        fs::read_to_string(cfg(dir.path(), 0, "v1", None).pid_file()).unwrap(),
        "100"
    );
}

#[tokio::test]
async fn a_stale_socket_and_pid_file_from_a_crash_are_replaced() {
    let dir = short_tmp();
    let item = cfg(dir.path(), 200, "v1", None);
    fs::create_dir_all(meta_dir(dir.path())).unwrap();
    fs::write(item.sock(), "").unwrap();
    fs::write(item.pid_file(), "999999999").unwrap();

    let entry = start(&item, false).unwrap();
    let task = tokio::spawn(entry.run(std::future::pending()));
    assert_eq!(get(&item.sock(), "").await.0, 200);
    assert_eq!(fs::read_to_string(item.pid_file()).unwrap(), "200");
    task.abort();
}

#[tokio::test]
async fn only_a_client_of_a_newer_build_makes_it_exit_and_it_cleans_up() {
    let dir = short_tmp();
    let item = cfg(dir.path(), 100, "v1", Some(1000.0));
    let entry = start(&item, true).unwrap();
    let core = entry.core();
    let task = tokio::spawn(entry.run(std::future::pending()));

    for extra in [
        "x-overbridge-version: v2\r\nx-overbridge-build: 999\r\n",
        "x-overbridge-version: v2\r\nx-overbridge-build: 1000\r\n",
        "x-overbridge-version: v2\r\n",
    ] {
        assert_eq!(get(&item.sock(), extra).await.0, 409, "{extra}");
    }
    assert!(!core.draining() && !task.is_finished());

    assert_eq!(
        get(
            &item.sock(),
            "x-overbridge-version: v2\r\nx-overbridge-build: 1001\r\n"
        )
        .await
        .0,
        409
    );
    task.await.unwrap();
    assert_eq!(
        (item.sock().exists(), item.pid_file().exists()),
        (false, false)
    );
}

#[tokio::test]
async fn a_stop_signal_ends_the_run_and_releases_the_files() {
    let dir = short_tmp();
    let item = cfg(dir.path(), 100, "v1", None);
    let entry = start(&item, true).unwrap();
    entry.run(std::future::ready(())).await;
    assert_eq!(
        (item.sock().exists(), item.pid_file().exists()),
        (false, false)
    );
}

async fn published(changes: &mut crate::events::EventStream, key: &str) -> bool {
    let wanted = format!("\"{key}\"");
    while let Some(frame) = changes.next().await {
        if String::from_utf8_lossy(&frame).contains(&wanted) {
            return true;
        }
    }
    false
}

#[tokio::test]
async fn the_thread_view_answers_over_the_socket() {
    let dir = short_tmp();
    let item = cfg(dir.path(), std::process::id(), "v1", None);
    fs::write(
        dir.path().join("config.yml"),
        "gui-chat:\n  enabled: true\n",
    )
    .unwrap();
    let entry = start(&item, true).unwrap();
    entry
        .core()
        .set_diffs(crate::diff_run::DiffHandle::new(dir.path().to_path_buf()));
    let (stop, stopped) = tokio::sync::oneshot::channel::<()>();
    let run = tokio::spawn(entry.run(async move {
        drop(stopped.await);
    }));

    let answer = call(&item.sock(), "GET", "/view/thread", "", "").await;
    stop.send(()).unwrap();
    run.await.unwrap();

    assert_eq!(answer, (200, r#"{"events":[]}"#.to_owned()));
}

#[tokio::test]
async fn an_owning_daemon_samples_usage() {
    let dir = short_tmp();
    let mut item = cfg(dir.path(), std::process::id(), "v1", None);
    item.passes = vec![ob_machine::pass::Name::Usage];
    let meta = meta_dir(dir.path());
    let entry = start(&item, true).unwrap();
    entry
        .core()
        .set_view(crate::view_run::ViewHandle::new(dir.path()));
    let mut changes = entry.core().events().subscribe(HEARTBEAT, None);
    let (stop, stopped) = tokio::sync::oneshot::channel::<()>();
    let run = tokio::spawn(entry.run(async move {
        drop(stopped.await);
    }));

    let mut usage = String::new();
    let mut waited = 0;
    while !usage.contains("\"at\"") && waited < 500 {
        tokio::time::sleep(Duration::from_millis(20)).await;
        usage = call(&item.sock(), "GET", "/view/usage", "", "").await.1;
        waited += 1;
    }
    let published = tokio::time::timeout(Duration::from_secs(5), published(&mut changes, "procs"))
        .await
        .unwrap_or(false);
    stop.send(()).unwrap();
    run.await.unwrap();

    assert!(published, "the usage pass publishes procs");
    assert!(
        usage.contains("\"at\""),
        "the first tick samples usage: {usage}"
    );
    assert!(!meta.join("usage.json").exists());
}

#[test]
fn config_reads_the_ts_servers_environment() {
    let env = |key: &str| match key {
        "OVERBRIDGE_ROOT" => Some("/nonexistent/root".to_owned()),
        "OVERBRIDGE_VERSION" => Some("v1.2.3".to_owned()),
        "OVERBRIDGE_BUILD_TIME" => Some("1763200000".to_owned()),
        "XDG_RUNTIME_DIR" => Some("/run/user/1000".to_owned()),
        _ => None,
    };
    let item = Config::from_env(env, "obd", 7, 1000, Path::new("/tmp"));
    assert_eq!(
        (
            item.root.as_path(),
            item.id.version.as_str(),
            item.id.build_time,
            item.runtime_dir.as_path()
        ),
        (
            Path::new("/nonexistent/root"),
            "v1.2.3",
            Some(1_763_200_000.0),
            Path::new("/run/user/1000")
        )
    );
}

/// Answers `/status` with counters and echoes every other request's method, path and version
/// header.
fn fake_upstream(sock: &Path) -> tokio::task::JoinHandle<()> {
    let listener = UnixListener::bind(sock).unwrap();
    tokio::spawn(async move {
        while let Ok((stream, _)) = listener.accept().await {
            tokio::spawn(serve_fake(stream));
        }
    })
}

fn fake_body(req: &Request<Incoming>) -> String {
    if req.uri().path() == "/status" {
        return r#"{"version":"v0","pid":7,"hits":3}"#.to_owned();
    }
    let value = req
        .headers()
        .get("x-overbridge-version")
        .and_then(|value| value.to_str().ok())
        .unwrap_or("-");
    format!(
        r#"{{"echo":"{} {}","v":"{value}"}}"#,
        req.method(),
        req.uri().path_and_query().map_or("", |item| item.as_str())
    )
}

async fn serve_fake(stream: UnixStream) {
    let svc = service_fn(|req: Request<Incoming>| async move {
        let body = fake_body(&req);
        Ok::<_, std::convert::Infallible>(Response::new(Full::new(Bytes::from(body))))
    });
    let _served = http1::Builder::new()
        .serve_connection(TokioIo::new(stream), svc)
        .await
        .is_ok();
}

async fn wait_for_path(path: &Path) {
    while !path.exists() {
        tokio::task::yield_now().await;
    }
}

fn front_cfg(root: &Path, pid: u32) -> Config {
    Config {
        worker_file: None,
        passes: Vec::new(),
        watch: None,
        upstream: Some(UpstreamConfig {
            stem: "server-ts".to_owned(),
            start: vec![],
        }),
        ..cfg(root, pid, "v1", None)
    }
}

async fn call(sock: &Path, method: &str, path: &str, extra: &str, body: &str) -> (u16, String) {
    let mut text = UnixStream::connect(sock).await.unwrap();
    let req = format!(
        "{method} {path} HTTP/1.1\r\nhost: x\r\nconnection: close\r\ncontent-length: {}\r\n{extra}\r\n{body}",
        body.len()
    );
    text.write_all(req.as_bytes()).await.unwrap();
    let mut raw = String::new();
    text.read_to_string(&mut raw).await.unwrap();
    let status = raw.split(' ').nth(1).unwrap().parse().unwrap();
    (
        status,
        raw.split("\r\n\r\n").nth(1).unwrap_or_default().to_owned(),
    )
}

#[tokio::test]
async fn every_other_route_is_proxied_unchanged_to_the_upstream() {
    let dir = short_tmp();
    let item = front_cfg(dir.path(), 100);
    let up = item.upstream.as_ref().unwrap();
    let up_sock = socket_path(&item.root, &up.stem, item.uid, &item.runtime_dir);
    fs::create_dir_all(meta_dir(dir.path())).unwrap();
    let fake = fake_upstream(&up_sock);
    let task = tokio::spawn(start(&item, true).unwrap().run(std::future::pending()));

    let (status, body) = call(
        &item.sock(),
        "POST",
        "/refresh/top/w1?async=1",
        "x-overbridge-version: v1\r\n",
        "",
    )
    .await;
    assert_eq!(
        (status, body.as_str()),
        (200, r#"{"echo":"POST /refresh/top/w1?async=1","v":"v1"}"#)
    );
    task.abort();
    fake.abort();
}

#[tokio::test]
async fn status_is_the_upstreams_counters_under_the_daemons_identity() {
    let dir = short_tmp();
    let item = front_cfg(dir.path(), 100);
    let up_sock = socket_path(&item.root, "server-ts", item.uid, &item.runtime_dir);
    fs::create_dir_all(meta_dir(dir.path())).unwrap();
    let fake = fake_upstream(&up_sock);
    let task = tokio::spawn(start(&item, true).unwrap().run(std::future::pending()));

    let (status, body) = call(&item.sock(), "GET", "/status", "", "").await;
    let value: serde_json::Value = serde_json::from_str(&body).unwrap();
    assert_eq!(
        (
            status,
            value["hits"].clone(),
            value["pid"].clone(),
            value["version"].clone()
        ),
        (200, 3.into(), 100.into(), "v1".into())
    );
    assert!(
        value["rssBytes"].as_u64().is_some_and(|rss| rss > 0),
        "{body}"
    );
    assert_eq!(value["inFlight"], serde_json::json!([]), "{body}");
    task.abort();
    fake.abort();
}

#[tokio::test]
async fn a_down_upstream_is_a_502_and_status_still_answers() {
    let dir = short_tmp();
    let item = front_cfg(dir.path(), 100);
    let task = tokio::spawn(start(&item, true).unwrap().run(std::future::pending()));

    let (status, body) = call(&item.sock(), "POST", "/refresh/top/w1", "", "").await;
    assert_eq!(status, 502);
    assert!(body.contains("upstream unavailable"), "{body}");
    let (status, body) = call(&item.sock(), "GET", "/status", "", "").await;
    assert!(status == 200 && body.contains(r#""pid":100"#), "{body}");
    task.abort();
}

#[tokio::test]
async fn a_status_call_with_the_upstream_down_starts_it() {
    let dir = short_tmp();
    let marker = dir.path().join("started");
    let item = Config {
        upstream: Some(UpstreamConfig {
            stem: "server-ts".to_owned(),
            start: vec!["touch".to_owned(), marker.to_string_lossy().into_owned()],
        }),
        ..cfg(dir.path(), 100, "v1", None)
    };
    let entry = start(&item, true).unwrap();
    let core = entry.core();
    let task = tokio::spawn(entry.run(std::future::pending()));

    let (status, _) = call(&item.sock(), "GET", "/status", "", "").await;
    assert_eq!(status, 200);
    assert!(core.upstream().is_some(), "fronted");
    let seen = tokio::time::timeout(Duration::from_secs(10), wait_for_path(&marker)).await;
    assert!(seen.is_ok(), "the start command ran");
    task.abort();
}

#[tokio::test]
async fn a_client_of_another_build_is_refused_before_the_upstream_sees_it() {
    let dir = short_tmp();
    let item = front_cfg(dir.path(), 100);
    // no upstream listening: a proxied request would be a 502, so a 409 proves the gate answered
    let task = tokio::spawn(start(&item, true).unwrap().run(std::future::pending()));
    let (status, _) = call(
        &item.sock(),
        "POST",
        "/refresh/top/w1",
        "x-overbridge-version: v2\r\n",
        "",
    )
    .await;
    assert_eq!(status, 409);
    task.abort();
}

#[tokio::test]
async fn events_stream_a_published_key_to_subscribers() {
    let dir = short_tmp();
    let item = front_cfg(dir.path(), 100);
    let entry = start(&item, true).unwrap();
    let core = entry.core();
    let task = tokio::spawn(entry.run(std::future::pending()));

    let mut sub = UnixStream::connect(item.sock()).await.unwrap();
    sub.write_all(b"GET /events HTTP/1.1\r\nhost: x\r\naccept: text/event-stream\r\n\r\n")
        .await
        .unwrap();
    let mut seen = String::new();
    let mut buf = [0_u8; 512];
    while !seen.contains(": connected") {
        let count = sub.read(&mut buf).await.unwrap();
        seen.push_str(&String::from_utf8_lossy(buf.get(..count).unwrap()));
    }
    assert!(
        seen.starts_with("HTTP/1.1 200") && seen.contains("text/event-stream"),
        "{seen}"
    );

    core.events().publish("top:w1");
    while !seen.contains("event: changed") {
        let count = sub.read(&mut buf).await.unwrap();
        seen.push_str(&String::from_utf8_lossy(buf.get(..count).unwrap()));
    }
    assert!(seen.contains(r#"data: {"key":"top:w1","seq":"#), "{seen}");
    assert!(seen.contains("\nid: "), "{seen}");

    let (_, status_body) = call(&item.sock(), "GET", "/status", "", "").await;
    assert!(status_body.contains(r#""subscribers":1"#), "{status_body}");
    task.abort();
}

#[tokio::test]
async fn no_client_can_publish_an_event_over_the_socket() {
    let dir = short_tmp();
    let item = cfg(dir.path(), 100, "v1", None);
    let task = tokio::spawn(start(&item, true).unwrap().run(std::future::pending()));
    let (status, _) = call(
        &item.sock(),
        "POST",
        "/events/publish",
        "",
        r#"{"key":"top:w1"}"#,
    )
    .await;
    assert_eq!(status, 404);
    task.abort();
}

#[tokio::test]
async fn exit_ends_event_streams_and_asks_the_upstream_to_go() {
    let dir = short_tmp();
    let item = front_cfg(dir.path(), 100);
    let mut child = tokio::process::Command::new("sleep")
        .arg("60")
        .spawn()
        .unwrap();
    fs::create_dir_all(meta_dir(dir.path())).unwrap();
    fs::write(
        meta_dir(dir.path()).join("server-ts.pid"),
        child.id().unwrap().to_string(),
    )
    .unwrap();
    let entry = start(&item, true).unwrap();
    let core = entry.core();
    let stream = core.events().subscribe(HEARTBEAT, None);
    entry.run(std::future::ready(())).await;

    assert_eq!(core.events().count(), 0);
    drop(stream);
    let status = child.wait().await.unwrap();
    assert!(
        !status.success(),
        "sleep was terminated, not finished: {status:?}"
    );
}

#[tokio::test]
async fn a_daemon_that_lost_its_pid_file_leaves_the_upstream_to_its_successor() {
    let dir = short_tmp();
    let item = front_cfg(dir.path(), 100);
    let mut child = tokio::process::Command::new("sleep")
        .arg("60")
        .spawn()
        .unwrap();
    fs::create_dir_all(meta_dir(dir.path())).unwrap();
    fs::write(
        meta_dir(dir.path()).join("server-ts.pid"),
        child.id().unwrap().to_string(),
    )
    .unwrap();
    let entry = start(&item, true).unwrap();
    fs::write(item.pid_file(), "777").unwrap();
    entry.run(std::future::ready(())).await;

    assert!(
        child.try_wait().unwrap().is_none(),
        "the upstream still runs"
    );
    child.kill().await.unwrap();
}

#[rstest::rstest]
#[case(false, Hold::Held, None)]
#[case(true, Hold::Held, Some("daemon code was removed by an upgrade"))]
#[case(true, Hold::PidTaken, Some("daemon code was removed by an upgrade"))]
#[case(false, Hold::PidTaken, Some("lost the pid file to another start"))]
#[case(false, Hold::SocketReplaced, Some("lost the socket to another start"))]
fn the_sweep_tick_ends_the_daemon_for_gone_code_or_a_lost_hold(
    #[case] gone: bool,
    #[case] hold: Hold,
    #[case] want: Option<&str>,
) {
    assert_eq!(sweep_exit(gone, hold), want);
}

#[tokio::test(start_paused = true)]
async fn a_removed_worker_file_ends_the_run_on_the_next_sweep_and_releases_the_files() {
    let tmp = short_tmp();
    let worker = tmp.path().join("obd-bin");
    fs::write(&worker, b"x").unwrap();
    let mut item = cfg(tmp.path(), 4242, "v1", None);
    item.worker_file = Some(worker.clone());
    let entry = start(&item, true).unwrap();
    let task = tokio::spawn(entry.run(std::future::pending()));
    tokio::time::sleep(SWEEP_TICK * 2).await;
    assert!(!task.is_finished());

    fs::remove_file(&worker).unwrap();
    tokio::time::sleep(SWEEP_TICK * 2).await;
    task.await.unwrap();
    assert!(!item.sock().exists() && !item.pid_file().exists());
}

#[tokio::test(start_paused = true)]
async fn another_start_taking_the_pid_file_ends_the_run_after_two_readings_and_leaves_its_file() {
    let tmp = short_tmp();
    let item = cfg(tmp.path(), 4242, "v1", None);
    let entry = start(&item, true).unwrap();
    let task = tokio::spawn(entry.run(std::future::pending()));
    tokio::time::sleep(SWEEP_TICK * 2 + Duration::from_secs(1)).await;
    assert!(!task.is_finished());

    fs::write(item.pid_file(), "777").unwrap();
    tokio::time::sleep(SWEEP_TICK).await;
    assert!(!task.is_finished(), "one reading proves nothing");
    tokio::time::sleep(SWEEP_TICK).await;
    task.await.unwrap();
    assert_eq!(fs::read_to_string(item.pid_file()).unwrap(), "777");
    assert!(!item.sock().exists());
}

#[test]
fn an_async_perf_refresh_carries_the_last_failure() {
    let reply = queued(
        &Route::Perf,
        "/refresh/perf",
        Some("async=1"),
        Some("no state".to_owned()),
    )
    .unwrap();
    assert_eq!(
        (
            reply.status,
            serde_json::from_str::<serde_json::Value>(&reply.body).unwrap()
        ),
        (
            202,
            serde_json::json!({ "queued": "perf", "error": "no state" })
        )
    );
}

#[tokio::test]
async fn the_perf_views_are_read_over_the_socket() {
    let dir = short_tmp();
    let item = cfg(dir.path(), 100, "v1", None);
    let entry = start(&item, true).unwrap();
    entry
        .core()
        .set_perf(crate::perf_run::PerfHandle::new(dir.path()));
    entry
        .core()
        .set_view(crate::view_run::ViewHandle::new(dir.path()));
    let task = tokio::spawn(entry.run(std::future::pending()));

    let mut statuses = Vec::new();
    for path in [
        "/view/perf/all",
        "/view/procs",
        "/view/perf/2h",
        "/view/stats",
        "/view/usage",
        "/view/machine",
    ] {
        statuses.push(call(&item.sock(), "GET", path, "", "").await.0);
    }
    task.abort();

    assert_eq!(statuses, [200, 200, 404, 200, 200, 200]);
}

#[tokio::test]
async fn a_handed_work_list_is_read_back_over_the_socket() {
    let dir = short_tmp();
    let item = cfg(dir.path(), 100, "v1", None);
    let entry = start(&item, true).unwrap();
    entry
        .core()
        .set_view(crate::view_run::ViewHandle::new(dir.path()));
    let task = tokio::spawn(entry.run(std::future::pending()));
    let batch = r#"{"at":7,"notes":["n"],"reads":[]}"#;

    let empty = call(&item.sock(), "GET", "/view/worklist/rows", "", "").await;
    let handed = call(&item.sock(), "POST", "/refresh/worklist/result", "", batch).await;
    let rows = call(&item.sock(), "GET", "/view/worklist/rows", "", "").await;
    let view = call(&item.sock(), "GET", "/view/worklist", "", "").await;
    task.abort();

    let at = |body: &str| serde_json::from_str::<serde_json::Value>(body).unwrap()["at"].clone();
    assert_eq!(
        (empty.0, handed, rows.0, at(&rows.1), at(&view.1)),
        (
            404,
            (200, r#"{"served":7,"rows":0}"#.to_owned()),
            200,
            serde_json::json!(7),
            serde_json::json!(7)
        )
    );
}

#[tokio::test]
async fn with_no_sidebar_open_a_beat_records_stages_and_starts_due_decorators() {
    let dir = short_tmp();
    let root = dir.path();
    let meta = meta_dir(root);
    fs::create_dir_all(&meta).unwrap();
    let going = json!({ "since": "2000-01-01T00:00:00Z", "pid": std::process::id() });
    let left = json!({ "since": "2000-01-01T00:00:00Z" });
    fs::write(
        meta.join("state.json"),
        json!({ "version": 1, "workspaces": {
            "w": { "repos": {} },
            "gone": { "repos": {}, "removing": going },
            "back": { "repos": {}, "removing": left },
        } })
        .to_string(),
    )
    .unwrap();
    fs::write(
        root.join("config.yml"),
        "decorators:\n  - id: rank\n    run: \"true\"\n    timeout-seconds: 10\n    refresh-seconds: 60\n",
    )
    .unwrap();
    let entry = start(&cfg(root, 100, "v1", None), true).unwrap();
    let core = entry.core();
    core.set_view(crate::view_run::ViewHandle::new(root));
    core.set_pane(PaneHandle::new(root, "true".as_ref()));
    core.tops().offer("w", serde_json::json!({ "at": 1 }));

    pane_turn(&core, core.pane().unwrap()).await;

    let mark = fs::read_to_string(meta.join("progress").join("w.stage.json")).unwrap();
    assert!(mark.contains(r#""held":true"#), "{mark}");
    let history = fs::read_to_string(meta.join("history").join("w.jsonl")).unwrap();
    assert!(history.contains(r#""kind":"stage""#), "{history}");
    assert!(!meta.join("history").join("gone.jsonl").exists());
    assert!(meta.join("history").join("back.jsonl").exists());
    let input: serde_json::Value =
        serde_json::from_slice(&fs::read(meta.join("decorators").join("rank.input.json")).unwrap())
            .unwrap();
    assert_eq!(input["input"]["workspaces"][0]["name"], "back");
}
