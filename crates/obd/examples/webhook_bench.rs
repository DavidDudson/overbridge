//! Per-delivery latency of the receiver over loopback, and the process's resident memory with it listening. The TypeScript twin is
//! `tools/bench-webhook.ts`; both send the same signed requests, one connection each, and write a hint and the replay ring per
//! delivery. Run: `cargo run --release -p obd --example webhook_bench`.
use std::fmt::Write as _;
use std::io::Write as _;
use std::sync::Arc;
use std::time::Instant;

use hmac::{Hmac, Mac as _};
use num_traits::ToPrimitive as _;
use obd::webhook_run::{Effects, Receiver, WebhookConfig, Wiring};
use serde_json::Number;
use sha2::Sha256;
use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
use tokio::net::TcpStream;

const WARMUP: usize = 200;
const COUNT: usize = 2_000;
const BODY: &str = r#"{"number":7,"repository":{"full_name":"o/r"},"pull_request":{"number":7}}"#;

struct Quiet;

impl Effects for Quiet {
    fn invalidate(&self, _repo: &str, _numbers: &[Number]) {}
    fn expire_list(&self) {}
    fn wake(&self) {}
}

fn rss_kib() -> u64 {
    std::fs::read_to_string("/proc/self/status")
        .ok()
        .and_then(|text| {
            text.lines()
                .find_map(|line| line.strip_prefix("VmRSS:"))
                .and_then(|value| value.split_whitespace().next().map(str::to_owned))
        })
        .and_then(|count| count.parse().ok())
        .unwrap_or(0)
}

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let meta = tempfile_dir()?;
    std::fs::write(
        meta.join("prlist-prs.json"),
        r#"{"at":1,"rows":[{"repo":"o/r"}]}"#,
    )?;
    let before = rss_kib();
    let cfg = WebhookConfig {
        port: 0,
        secret_env: "BENCH_SECRET".into(),
        secret_command: vec![],
        max_body_kb: 256,
        events: std::collections::HashSet::from(["pull_request".to_owned()]),
    };
    let mut wiring = Wiring::live(meta.clone(), vec![], Arc::new(Quiet));
    wiring.env = Arc::new(|_| Some("s3cret".to_owned()));
    wiring.port = Some(0);
    let rx = Receiver::start(cfg, wiring)
        .await
        .ok_or("the receiver did not bind")?;
    let mut mac = Hmac::<Sha256>::new_from_slice(b"s3cret").map_err(|err| err.to_string())?;
    mac.update(BODY.as_bytes());
    let sig = mac
        .finalize()
        .into_bytes()
        .iter()
        .fold(String::new(), |mut text, right| {
            let _written = write!(text, "{right:02x}").is_ok();
            text
        });

    let mut times = Vec::with_capacity(COUNT);
    for index in 0..WARMUP + COUNT {
        let started = Instant::now();
        let mut text = TcpStream::connect(("127.0.0.1", rx.port())).await?;
        let req = format!(
            "POST /webhook HTTP/1.1\r\nhost: localhost\r\nconnection: close\r\ncontent-length: {}\r\nx-hub-signature-256: sha256={sig}\r\nx-github-delivery: bench-{index:08}\r\nx-github-event: pull_request\r\n\r\n{BODY}",
            BODY.len()
        );
        text.write_all(req.as_bytes()).await?;
        let mut raw = Vec::new();
        text.read_to_end(&mut raw).await?;
        assert!(
            raw.starts_with(b"HTTP/1.1 202"),
            "{}",
            String::from_utf8_lossy(&raw)
        );

        if index >= WARMUP {
            times.push(started.elapsed().as_secs_f64() * 1000.0);
        }
    }
    times.sort_by(f64::total_cmp);
    let count = times.len();
    let count_f = f64::from(u32::try_from(count)?);
    let pct = |item: f64| {
        let at = (count_f * item)
            .to_usize()
            .unwrap_or(0)
            .min(count.saturating_sub(1));
        times.get(at).copied().unwrap_or(f64::NAN)
    };
    writeln!(
        std::io::stdout().lock(),
        "rust obd receiver: {COUNT} deliveries, p50 {:.3} ms, p99 {:.3} ms, mean {:.3} ms; rss {} KiB idle-with-listener {} KiB after",
        pct(0.5),
        pct(0.99),
        times.iter().sum::<f64>() / count_f,
        before,
        rss_kib()
    )?;
    rx.stop();
    Ok(())
}

fn tempfile_dir() -> std::io::Result<std::path::PathBuf> {
    let dir = std::env::temp_dir().join(format!("webhook-bench-{}", std::process::id()));
    std::fs::create_dir_all(&dir)?;
    Ok(dir)
}
