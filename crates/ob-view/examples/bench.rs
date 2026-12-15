//! Model build cost for a sidebar of 25 workspaces: the p50 of parse, build and serialize, over a fixed input. The
//! TypeScript figure for the same input comes from `bun tools/bench-gui-model.ts`.
#![allow(clippy::print_stdout, reason = "a command-line example")]

use std::time::Instant;

use ob_view::sidebar::{SidebarInput, sidebar};

const WORKSPACES: usize = 25;
const RUNS: usize = 2000;

fn object(entry: impl Fn(usize) -> String) -> String {
    let body: Vec<String> = (0..WORKSPACES)
        .map(|n| format!(r#""ws{n}":{}"#, entry(n)))
        .collect();
    format!("{{{}}}", body.join(","))
}

fn input_text() -> String {
    let state = object(|n| {
        format!(
            r#"{{"created":"2026-01-01T00:00:00.000Z","repos":{{"app":{{"branch":"feat/{n}-x","pr":{n}}},"lib":{{}}}}}}"#
        )
    });
    let agents = object(|_| {
        r#"{"state":"busy","since":1760000000000,"goal":"fixing a bug","action":"Edit","actionSince":1760000004000,"agents":0}"#.to_owned()
    });
    let turns = object(|_| {
        r#"{"startedAt":1760000000000,"endedAt":1760000003000,"edits":3,"errors":0}"#.to_owned()
    });
    format!(r#"{{"state":{{"version":1,"workspaces":{state}}},"agents":{agents},"turns":{turns}}}"#)
}

fn main() {
    let text = input_text();
    let mut micros: Vec<u128> = Vec::with_capacity(RUNS);
    let mut bytes = 0;
    for _ in 0..RUNS {
        let start = Instant::now();
        let built = serde_json::from_str::<SidebarInput>(&text)
            .map(|input| serde_json::to_string(&sidebar(&input)));
        micros.push(start.elapsed().as_micros());
        bytes = built.map_or(0, |out| out.map_or(0, |s| s.len()));
    }
    micros.sort_unstable();
    let p50 = micros.get(RUNS / 2).copied().unwrap_or_default();
    let p95 = micros.get(RUNS * 95 / 100).copied().unwrap_or_default();
    println!("sidebar, {WORKSPACES} workspaces: p50 {p50} us, p95 {p95} us, {bytes} bytes out");
}
