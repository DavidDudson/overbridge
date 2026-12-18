//! Model build cost: the p50 of parse, build and serialize over a fixed input, for a sidebar of 25 workspaces, a
//! list of 50 PRs and a ring of 50 turns. The TypeScript builders it was measured against are deleted; the figures are in docs/architecture.md.
use std::io::Write as _;
use std::time::Instant;

use ob_view::prs::{self, prs};
use ob_view::sidebar::{self, sidebar};
use ob_view::turns::{self, turns};
use serde::{Serialize, de::DeserializeOwned};

const WORKSPACES: usize = 25;
const RUNS: usize = 2000;
const ROWS: usize = 50;

fn object(entry: impl Fn(usize) -> String) -> String {
    let body: Vec<String> = (0..WORKSPACES)
        .map(|name| format!(r#""ws{name}":{}"#, entry(name)))
        .collect();
    format!("{{{}}}", body.join(","))
}

fn input_text() -> String {
    let state = object(|name| {
        format!(
            r#"{{"created":"2026-01-01T00:00:00.000Z","repos":{{"app":{{"branch":"feat/{name}-x","pr":{name}}},"lib":{{}}}}}}"#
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

fn prs_text() -> String {
    let rows: Vec<String> = (0..ROWS)
        .map(|name| {
            format!(
                r#"{{"repo":"app","number":{name},"title":"feat: x {name}","url":"https://example.test/app/pull/{name}","author":"dev","draft":false,"updatedAt":"2026-01-04T00:00:00Z","mergeable":"MERGEABLE","humanThreads":1,"branch":"feat/b","base":"main","ci":"success","decision":"APPROVED"}}"#
            )
        })
        .collect();
    format!(
        r#"{{"kind":"prs","at":1760000000000,"rows":[{}]}}"#,
        rows.join(",")
    )
}

fn turns_text() -> String {
    let files = r#"[{"repo":"app","path":"src/a.ts","added":3,"deleted":1},{"repo":"app","path":"src/b.ts","added":9,"deleted":2},{"repo":"lib","path":"x.ts","added":1,"deleted":0},{"repo":"lib","path":"y.ts","added":4,"deleted":4},{"repo":"app","path":"z.ts","added":2,"deleted":2}]"#;
    let ring: Vec<String> = (0..ROWS)
        .map(|name| {
            format!(
                r#"{{"at":{name},"start":{{"app":"abc","lib":"def"}},"end":{{"app":"123","lib":"456"}},"prompt":"fix the bug {name}","endedAt":{name},"files":{files}}}"#
            )
        })
        .collect();
    format!(r#"{{"ws":"ws1","ring":[{}]}}"#, ring.join(","))
}

/// The p50 and p95 in microseconds of parsing `text` as `In`, building and serializing, and the bytes written.
fn measure<In: DeserializeOwned, Out: Serialize>(
    text: &str,
    build: impl Fn(In) -> Out,
) -> (u128, u128, usize) {
    let mut micros: Vec<u128> = Vec::with_capacity(RUNS);
    let mut bytes = 0;
    for _ in 0..RUNS {
        let start = Instant::now();
        let out =
            serde_json::from_str::<In>(text).map(|input| serde_json::to_string(&build(input)));
        micros.push(start.elapsed().as_micros());
        bytes = out.map_or(0, |text| text.map_or(0, |string| string.len()));
    }
    micros.sort_unstable();
    (
        micros.get(RUNS / 2).copied().unwrap_or_default(),
        micros.get(RUNS * 95 / 100).copied().unwrap_or_default(),
        bytes,
    )
}

fn main() -> std::io::Result<()> {
    let rows = [
        (
            "sidebar, 25 workspaces",
            measure(&input_text(), |index: sidebar::Input| sidebar(&index)),
        ),
        ("prs, 50 rows", measure(&prs_text(), prs_of)),
        ("turns, 50 turns", measure(&turns_text(), turns_of)),
    ];
    let mut out = std::io::stdout().lock();
    for (label, (p50, p95, bytes)) in rows {
        writeln!(
            out,
            "{label}: p50 {p50} us, p95 {p95} us, {bytes} bytes out"
        )?;
    }
    Ok(())
}

fn prs_of(input: prs::Input) -> ob_proto::gui::Prs {
    prs(input)
}

fn turns_of(input: turns::Input) -> ob_proto::gui::Turns {
    turns(input)
}
