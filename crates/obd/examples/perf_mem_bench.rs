//! `cargo run --release -p obd --example perf_mem_bench`: the memory one Perf rebuild keeps, on synthetic history that all
//! falls in the last 7 days. Linux only: it reads `/proc/self/status`.

use std::fmt::Write as _;
use std::io::Write as _;
use std::path::Path;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use ob_history::record::Record;
use ob_history::store::{Files, Logs, Stamp};
use ob_history_native::{Parts, fold_perf_held};

#[cfg(all(target_os = "linux", target_env = "gnu"))]
#[global_allocator]
static ALLOCATOR: tikv_jemallocator::Jemalloc = tikv_jemallocator::Jemalloc;

const WORKSPACES: usize = 60;
const BYTES_EACH: usize = 169_000_000 / WORKSPACES;
const SPAN_MS: u64 = 6 * 86_400_000;

fn history(ws: usize, now: u64) -> Result<String, std::fmt::Error> {
    let mut text = String::with_capacity(BYTES_EACH + 1024);
    let session = format!("0f8fad5b-d9cb-469f-a165-{ws:012}");
    let tools = ["Bash", "Read", "Edit", "Grep", "mcp__overbridge__status"];
    let mut call: u64 = 0;
    while text.len() < BYTES_EACH {
        let at = now
            .saturating_sub(SPAN_MS)
            .saturating_add(call.saturating_mul(20_000) % SPAN_MS);
        let tool = tools
            .iter()
            .cycle()
            .nth(usize::try_from(call % 97).unwrap_or_default())
            .unwrap_or(&"Read");
        let head = format!(
            r#""kind":"claude","session":"{session}","tool":"{tool}","id":"toolu_01{ws:04}{call:018}""#
        );
        let shell = if *tool == "Bash" {
            r#","cls":"git","label":"git status","pattern":"git status","segs":2,"pipes":1"#
        } else {
            ""
        };
        writeln!(text, r#"{{"at":{at},"event":"PreToolUse",{head}{shell}}}"#)?;
        writeln!(
            text,
            r#"{{"at":{},"event":"PostToolUse",{head},"out":4142,"err":0,"lines":82}}"#,
            at.saturating_add(900)
        )?;
        if call.is_multiple_of(25) {
            writeln!(
                text,
                r#"{{"at":{at},"kind":"claude","event":"UserPromptSubmit","session":"{session}","chars":400}}"#
            )?;
            writeln!(
                text,
                r#"{{"at":{at},"kind":"check","repo":"overbridge","command":"cargo test -p ob-history","cls":"test","queued_ms":10,"run_ms":4000,"exit":0}}"#
            )?;
            writeln!(
                text,
                r#"{{"at":{at},"kind":"usage","usage":{{"input":10,"output":900,"cache_read":90000,"calls":1,"models":{{"claude-sonnet-5-6":1}},"last_context":90000,"peak_context":90000,"session":"{session}"}}}}"#
            )?;
        }
        call = call.saturating_add(1);
    }
    Ok(text)
}

/// The files with a stamp, as the analytics database gives one, so the parts are held.
#[derive(Debug)]
struct Stamped<'a>(Files<'a>);

impl Logs for Stamped<'_> {
    fn workspaces(&self, dir: &str) -> Vec<String> {
        self.0.workspaces(dir)
    }

    fn lines(&self, dir: &str, ws: &str) -> Vec<u8> {
        self.0.lines(dir, ws)
    }

    fn stamp(&self, _dir: &str, _ws: &str) -> Option<Stamp> {
        Some(Stamp { last: 1, rows: 1 })
    }
}

fn resident_mb() -> Result<u64, Box<dyn std::error::Error>> {
    let status = std::fs::read_to_string("/proc/self/status")?;
    let kb: u64 = status
        .lines()
        .find_map(|line| line.strip_prefix("VmRSS:"))
        .and_then(|rest| rest.split_whitespace().next())
        .ok_or("no VmRSS")?
        .parse()?;
    Ok(kb / 1024)
}

fn generate(meta: &Path, now: u64) -> Result<(), Box<dyn std::error::Error>> {
    let dir = meta.join("history");
    std::fs::create_dir_all(&dir)?;
    for ws in 0..WORKSPACES {
        std::fs::write(dir.join(format!("ws-{ws}.jsonl")), history(ws, now)?)?;
    }
    Ok(())
}

#[expect(
    clippy::disallowed_methods,
    reason = "a bench waits for the allocator's decay, which no event reports"
)]
fn main() -> Result<(), Box<dyn std::error::Error>> {
    let now = u64::try_from(SystemTime::now().duration_since(UNIX_EPOCH)?.as_millis())?;
    let meta = std::env::temp_dir().join(format!("perf-mem-bench-{}", std::process::id()));
    generate(&meta, now)?;
    let start = resident_mb()?;
    let parts = Parts::default();
    let clock = Instant::now();
    let views = fold_perf_held(
        &meta,
        &Stamped(Files(&meta)),
        &parts,
        &|_| None,
        obd::providers::PROVIDERS.vocabulary(),
    )
    .map_err(|why| why.0)?;
    let took = clock.elapsed();
    let bytes = views.len();
    drop(views);
    // jemalloc returns dirty pages after its decay, on the next allocator activity
    for _ in 0..30 {
        std::thread::sleep(Duration::from_millis(100));
        drop(std::hint::black_box(vec![0_u8; 1 << 20]));
    }
    let held = resident_mb()?;
    std::fs::remove_dir_all(&meta)?;
    let mut out = std::io::stdout();
    writeln!(out, "record {} bytes inline", size_of::<Record>())?;
    writeln!(
        out,
        "views {bytes} bytes, first rebuild {} ms",
        took.as_millis()
    )?;
    writeln!(
        out,
        "resident {start} MB before, {held} MB holding the parts"
    )?;
    drop(parts);
    Ok(())
}
