//! Latency of `notify_refresh` against a server that answers 202: `cargo run --release -p obd-client --example notify_bench`.
//! Fails when the median passes the hook's budget.
use std::error::Error;
use std::io::{Read as _, Write as _};
use std::os::unix::net::UnixListener;
use std::path::Path;
use std::time::{Duration, Instant, SystemTime};

use obd_client::{Client, NotifyOptions};

/// Calls made before timing starts.
const WARMUP: usize = 200;
/// Calls timed.
const SAMPLES: usize = 3000;
const MICROS_PER_SEC: f64 = 1e6;
/// The most a notification may add to a hook, at the median.
const BUDGET_US: f64 = 500.0;

fn main() -> Result<(), Box<dyn Error>> {
    // under /tmp: a socket path must fit sockaddr_un, and the temp dir may be deep
    let dir = tempfile::Builder::new().prefix("onb").tempdir_in("/tmp")?;
    std::fs::create_dir_all(dir.path().join(".overbridge"))?;
    let listener = UnixListener::bind(dir.path().join(".overbridge/server.sock"))?;
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let Ok(mut stream) = stream else { return };
            let mut buf = [0_u8; 2048];
            if stream.read(&mut buf).is_err() {
                return;
            }
            if stream
                .write_all(b"HTTP/1.1 202 Accepted\r\ncontent-length: 0\r\n\r\n")
                .is_err()
            {
                return;
            }
        }
    });
    let root = dir.path().to_string_lossy().into_owned();
    let env = |key: &str| (key == "OVERBRIDGE_ROOT").then(|| root.clone());
    let client = Client::from_env(env, 1000, Path::new("/tmp"), vec![], SystemTime::now());
    let opts = NotifyOptions {
        start: false,
        timeout: Some(Duration::from_millis(500)),
        ..NotifyOptions::default()
    };
    for _ in 0..WARMUP {
        assert!(
            client.notify_refresh("w1", &opts),
            "warmup notification failed"
        );
    }
    let mut latencies_us: Vec<f64> = (0..SAMPLES)
        .map(|_| {
            let began = Instant::now();
            assert!(client.notify_refresh("w1", &opts), "notification failed");
            began.elapsed().as_secs_f64() * MICROS_PER_SEC
        })
        .collect();
    latencies_us.sort_by(f64::total_cmp);
    let at = |index: usize| latencies_us.get(index).copied().ok_or("no samples");
    let p50 = at(SAMPLES / 2)?;
    writeln!(
        std::io::stdout().lock(),
        "notify_refresh p50 {p50:.0} us  p99 {:.0} us",
        at(SAMPLES * 99 / 100)?
    )?;
    assert!(
        p50 < BUDGET_US,
        "median {p50:.0} us is over the {BUDGET_US} us budget"
    );
    Ok(())
}
