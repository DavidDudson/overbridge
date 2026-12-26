//! The receiver over a real loopback socket: what a delivery does to the files and to the
//! upstream's caches, and the secret source's timing. Secrets are test values; signatures below are
//! literals computed outside this crate.
use ob_automation::{AutomationSection, Log, Query};
use std::path::Path;
use std::sync::atomic::{AtomicI64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use obd::webhook_run::{CommandRunner, Effects, Receiver, SecretSource, WebhookConfig, Wiring};
use pretty_assertions::assert_eq;
use serde_json::Number;
use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
use tokio::net::TcpStream;

const BODY: &str = r#"{"number":7,"repository":{"full_name":"o/r"},"pull_request":{"number":7}}"#;
const SIG: &str = "sha256=7eea54e2b4ca072dd13a09c55f5f4cfa4dd27623a129128c623d55be7338c73e";
const OTHER_BODY: &str = r#"{"repository":{"full_name":"x/y"},"pull_request":{"number":1}}"#;
const OTHER_SIG: &str = "sha256=86cbe594383f5782ce2ef2fd80f191a7c0905ac621aee3ff88b5369514d0fbdd";

type Res<T = ()> = Result<T, Box<dyn std::error::Error>>;

/// A lock whose holder panicked still holds a usable value in a test.
fn locked<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

#[derive(Default)]
struct Recorded(Mutex<Vec<String>>, tokio::sync::Notify);

impl Recorded {
    fn lines(&self) -> Vec<String> {
        locked(&self.0).clone()
    }
}

impl Effects for Recorded {
    fn invalidate(&self, repo: &str, numbers: &[Number]) {
        let count: Vec<String> = numbers.iter().map(ToString::to_string).collect();
        locked(&self.0).push(format!("invalidate {repo} {}", count.join(",")));
    }
    fn expire_list(&self) {
        locked(&self.0).push("expire".into());
    }
    fn wake(&self) {
        locked(&self.0).push("wake".into());
        self.1.notify_one();
    }
}

fn config() -> WebhookConfig {
    WebhookConfig {
        port: 47821,
        secret_env: "SECRET".into(),
        secret_command: vec![],
        max_body_kb: 1,
        events: std::collections::HashSet::from(["pull_request".to_owned()]),
    }
}

fn wiring(meta: &Path, effects: Arc<Recorded>, secret: Option<&'static str>) -> Wiring {
    let mut item = Wiring::live(meta.to_path_buf(), vec![], effects);
    item.lists.open(meta);
    item.env = Arc::new(move |_| secret.map(str::to_owned));
    item.port = Some(0);
    item.wake_wait = Some(Duration::from_millis(1_000));
    item.read_limit = Duration::from_millis(300);
    item.bind_attempts = 1;
    item
}

fn meta_with_listed(repo: &str) -> Res<tempfile::TempDir> {
    let dir = tempfile::tempdir()?;
    std::fs::write(
        dir.path().join("prlist-state.json"),
        format!(r#"{{"prs":{{"at":1,"rows":[{{"repo":"{repo}"}}]}}}}"#),
    )?;
    Ok(dir)
}

/// One request on its own connection; the status and body.
async fn post(
    port: u16,
    delivery: &str,
    signature: &str,
    event: &str,
    body: &str,
) -> Res<(u16, String)> {
    let mut text = TcpStream::connect(("127.0.0.1", port)).await?;
    let req = format!(
        "POST /webhook HTTP/1.1\r\nhost: localhost\r\nconnection: close\r\ncontent-length: {}\r\nx-hub-signature-256: {signature}\r\nx-github-delivery: {delivery}\r\nx-github-event: {event}\r\n\r\n{body}",
        body.len()
    );
    text.write_all(req.as_bytes()).await?;
    let mut raw = String::new();
    text.read_to_string(&mut raw).await?;
    let status = raw
        .split(' ')
        .nth(1)
        .and_then(|item| item.parse().ok())
        .ok_or("a status line")?;
    Ok((
        status,
        raw.split("\r\n\r\n").nth(1).unwrap_or_default().to_owned(),
    ))
}

#[tokio::test]
async fn a_listed_delivery_writes_a_hint_and_tells_the_ts_server_once_per_burst() -> Res {
    let meta = meta_with_listed("O/R")?;
    let fx = Arc::new(Recorded::default());
    let rx = Receiver::start(
        config(),
        wiring(meta.path(), Arc::clone(&fx), Some("s3cret")),
    )
    .await
    .expect("bound");

    let first = post(rx.port(), "11111111-aaaa", SIG, "pull_request", BODY).await?;
    let second = post(rx.port(), "22222222-bbbb", SIG, "pull_request", BODY).await?;
    assert_eq!(
        (first, second),
        ((202, "accepted".to_owned()), (202, "accepted".to_owned()))
    );

    let hints = std::fs::read_to_string(meta.path().join("watch-hints.jsonl")).expect("hints file");
    let lines: Vec<&str> = hints.lines().collect();
    assert_eq!(lines.len(), 2);
    let log = Log::new(meta.path(), AutomationSection::default());
    tokio::time::timeout(Duration::from_secs(10), async {
        while log.page(&Query::default()).entries.is_empty() {
            tokio::task::yield_now().await;
        }
    })
    .await
    .expect("the delivery is recorded");
    let noted: Vec<(String, Option<String>, String)> = log
        .page(&Query::default())
        .entries
        .into_iter()
        .map(|entry| (entry.action, entry.target, entry.reason))
        .collect();
    assert_eq!(
        noted.first(),
        Some(&(
            "refresh".to_owned(),
            Some("o/r".to_owned()),
            "a delivery asked for a refresh".to_owned()
        ))
    );
    assert!(
        lines[0].starts_with(
            r#"{"repo":"o/r","numbers":[7],"event":"pull_request","delivery":"11111111-aaaa","at":"#
        ),
        "{}",
        lines[0]
    );
    assert_eq!(
        fx.lines(),
        ["invalidate o/r 7", "expire", "invalidate o/r 7", "expire"],
        "the wake waits out its delay"
    );

    tokio::time::timeout(Duration::from_secs(10), fx.1.notified())
        .await
        .expect("the wake fires");
    assert_eq!(
        fx.lines().iter().filter(|line| *line == "wake").count(),
        1,
        "one wake for the burst"
    );
    rx.stop();
    Ok(())
}

#[tokio::test]
async fn refusals_leave_no_trace() -> Res {
    let meta = meta_with_listed("o/r")?;
    let fx = Arc::new(Recorded::default());
    let rx = Receiver::start(
        config(),
        wiring(meta.path(), Arc::clone(&fx), Some("s3cret")),
    )
    .await
    .expect("bound");

    assert_eq!(
        post(rx.port(), "11111111-aaaa", OTHER_SIG, "pull_request", BODY)
            .await?
            .0,
        401
    );
    assert_eq!(
        post(
            rx.port(),
            "11111111-aaaa",
            SIG,
            "pull_request",
            &"x".repeat(1025)
        )
        .await?
        .0,
        413
    );
    // a repo nobody lists is accepted and dropped, so GitHub does not retry it
    assert_eq!(
        post(
            rx.port(),
            "33333333-cccc",
            OTHER_SIG,
            "pull_request",
            OTHER_BODY
        )
        .await?,
        (202, "accepted".to_owned())
    );

    assert!(!meta.path().join("watch-hints.jsonl").exists());
    assert_eq!(fx.lines(), Vec::<String>::new());
    rx.stop();
    Ok(())
}

#[tokio::test]
async fn with_no_secret_every_delivery_is_a_503() -> Res {
    let meta = meta_with_listed("o/r")?;
    let rx = Receiver::start(
        config(),
        wiring(meta.path(), Arc::new(Recorded::default()), None),
    )
    .await
    .expect("bound");
    assert_eq!(
        post(rx.port(), "11111111-aaaa", SIG, "pull_request", BODY).await?,
        (503, "no secret configured".to_owned())
    );
    rx.stop();
    Ok(())
}

#[tokio::test]
async fn a_delivery_seen_before_a_restart_is_a_duplicate() -> Res {
    let meta = meta_with_listed("o/r")?;
    let rx = Receiver::start(
        config(),
        wiring(meta.path(), Arc::new(Recorded::default()), Some("s3cret")),
    )
    .await
    .expect("bound");
    assert_eq!(
        post(rx.port(), "11111111-aaaa", SIG, "pull_request", BODY)
            .await?
            .0,
        202
    );
    rx.stop();

    let saved =
        std::fs::read_to_string(meta.path().join("webhook-deliveries.json")).expect("ring file");
    assert!(saved.starts_with(r#"{"11111111-aaaa":"#), "{saved}");

    let again = Receiver::start(
        config(),
        wiring(meta.path(), Arc::new(Recorded::default()), Some("s3cret")),
    )
    .await
    .expect("bound");
    assert_eq!(
        post(again.port(), "11111111-aaaa", SIG, "pull_request", BODY).await?,
        (200, "duplicate".to_owned())
    );
    again.stop();
    Ok(())
}

#[tokio::test]
async fn a_port_in_use_leaves_the_receiver_off() -> Res {
    let taken = std::net::TcpListener::bind(("127.0.0.1", 0)).expect("bind");
    let mut item = wiring(
        Path::new("/nonexistent"),
        Arc::new(Recorded::default()),
        Some("s"),
    );
    item.port = Some(taken.local_addr().expect("addr").port());
    assert!(Receiver::start(config(), item).await.is_none());
    Ok(())
}

#[tokio::test]
async fn a_port_held_for_a_moment_is_bound_once_it_is_free() -> Res {
    let taken = std::net::TcpListener::bind(("127.0.0.1", 0)).expect("bind");
    let mut item = wiring(
        Path::new("/nonexistent"),
        Arc::new(Recorded::default()),
        Some("s"),
    );
    let port = taken.local_addr().expect("addr").port();
    item.port = Some(port);
    item.bind_attempts = 20;
    let start = tokio::spawn(Receiver::start(config(), item));
    drop(taken);
    let rx = start
        .await
        .expect("joined")
        .expect("bound after the old holder left");
    assert_eq!(rx.port(), port);
    rx.stop();
    Ok(())
}

#[tokio::test]
async fn a_peer_that_stops_sending_the_body_is_cut_off() -> Res {
    let meta = meta_with_listed("o/r")?;
    let rx = Receiver::start(
        config(),
        wiring(meta.path(), Arc::new(Recorded::default()), Some("s3cret")),
    )
    .await
    .expect("bound");
    let mut text = TcpStream::connect(("127.0.0.1", rx.port()))
        .await
        .expect("connect");
    text.write_all(b"POST /webhook HTTP/1.1\r\nhost: localhost\r\ncontent-length: 100\r\n\r\n{")
        .await
        .expect("send");
    let mut raw = String::new();
    text.read_to_string(&mut raw).await.expect("read");
    assert!(raw.starts_with("HTTP/1.1 408"), "{raw}");
    rx.stop();
    Ok(())
}

fn source(
    command: &[&str],
    clock: &Arc<AtomicI64>,
    calls: &Arc<AtomicUsize>,
    answers: Vec<Option<&'static str>>,
) -> SecretSource {
    let (clock, calls) = (Arc::clone(clock), Arc::clone(calls));
    let answers = Arc::new(Mutex::new(answers.into_iter()));
    let runner: CommandRunner = Arc::new(move |_argv| {
        calls.fetch_add(1, Ordering::SeqCst);
        let next = locked(&answers).next().flatten();
        Box::pin(async move {
            // a slow command, so concurrent callers overlap it
            tokio::time::sleep(Duration::from_millis(20)).await;
            next.map(str::to_owned)
        })
    });
    let now = Arc::clone(&clock);
    SecretSource::new(
        "SECRET".into(),
        command.iter().map(ToString::to_string).collect(),
        Arc::new(|_| None),
        Arc::new(move || now.load(Ordering::SeqCst)),
        runner,
    )
}

#[tokio::test]
async fn the_secret_command_is_kept_for_five_minutes_and_shared_by_concurrent_callers() -> Res {
    let clock = Arc::new(AtomicI64::new(1_000_000));
    let calls = Arc::new(AtomicUsize::new(0));
    let text = source(
        &["op", "read"],
        &clock,
        &calls,
        vec![Some("one"), Some("two")],
    );

    let (left, right) = tokio::join!(text.get(), text.get());
    assert_eq!(
        (
            left.as_deref(),
            right.as_deref(),
            calls.load(Ordering::SeqCst)
        ),
        (Some("one"), Some("one"), 1)
    );

    clock.fetch_add(299_999, Ordering::SeqCst);
    assert_eq!(text.get().await.as_deref(), Some("one"));
    clock.fetch_add(1, Ordering::SeqCst);
    assert_eq!(text.get().await.as_deref(), Some("two"));
    assert_eq!(calls.load(Ordering::SeqCst), 2);
    Ok(())
}

#[tokio::test]
async fn a_failed_secret_command_is_not_run_again_for_thirty_seconds() -> Res {
    let clock = Arc::new(AtomicI64::new(1_000_000));
    let calls = Arc::new(AtomicUsize::new(0));
    let text = source(&["op", "read"], &clock, &calls, vec![None, Some("late")]);

    assert_eq!(text.get().await, None);
    clock.fetch_add(29_999, Ordering::SeqCst);
    assert_eq!(text.get().await, None);
    assert_eq!(calls.load(Ordering::SeqCst), 1);
    clock.fetch_add(1, Ordering::SeqCst);
    assert_eq!(text.get().await.as_deref(), Some("late"));
    Ok(())
}

#[tokio::test]
async fn the_env_var_wins_over_the_command() -> Res {
    let text = SecretSource::new(
        "SECRET".into(),
        vec!["op".into()],
        Arc::new(|_| Some("from-env".into())),
        Arc::new(|| 0),
        Arc::new(|_| Box::pin(async { Some("from-command".to_owned()) })),
    );
    assert_eq!(text.get().await.as_deref(), Some("from-env"));
    Ok(())
}
