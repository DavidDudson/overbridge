//! Latency of `notify_refresh` against a server that answers 202: `cargo run --release -p obd-client --example notify_bench`.
#![allow(
    clippy::print_stdout,
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::indexing_slicing,
    clippy::missing_assert_message,
    reason = "a bench binary: it prints, and a failed assert is its error report"
)]

use std::io::{Read, Write};
use std::os::unix::net::UnixListener;
use std::time::{Duration, Instant, SystemTime};

use obd_client::{Client, NotifyOptions};

fn main() {
    let dir = std::path::PathBuf::from("/tmp").join(format!("onb{}", std::process::id()));
    std::fs::create_dir_all(dir.join(".overbridge")).unwrap();
    let sock = dir.join(".overbridge/server.sock");
    let listener = UnixListener::bind(&sock).unwrap();
    std::thread::spawn(move || {
        for s in listener.incoming() {
            let mut s = s.unwrap();
            let mut buf = [0_u8; 2048];
            let _n = s.read(&mut buf).unwrap();
            s.write_all(b"HTTP/1.1 202 Accepted\r\ncontent-length: 0\r\n\r\n")
                .unwrap();
        }
    });
    let env = |k: &str| (k == "OVERBRIDGE_ROOT").then(|| dir.to_string_lossy().into_owned());
    let c = Client::from_env(
        env,
        1000,
        std::path::Path::new("/tmp"),
        vec![],
        SystemTime::now(),
    );
    let o = NotifyOptions {
        start: false,
        timeout: Some(Duration::from_millis(500)),
        ..NotifyOptions::default()
    };
    for _ in 0..200 {
        assert!(c.notify_refresh("w1", &o));
    }
    let mut xs: Vec<f64> = (0..3000)
        .map(|_| {
            let t = Instant::now();
            assert!(c.notify_refresh("w1", &o));
            t.elapsed().as_secs_f64() * 1e6
        })
        .collect();
    xs.sort_by(f64::total_cmp);
    println!(
        "notify_refresh p50 {:.0} us  p99 {:.0} us",
        xs[xs.len() / 2],
        xs[xs.len() * 99 / 100]
    );
    std::fs::remove_dir_all(&dir).unwrap();
}
