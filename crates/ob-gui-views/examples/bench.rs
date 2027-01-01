//! Times the worklist rows on a synthetic list: `cargo run --release -p ob-gui-views --example bench`.
//! The model must take a small part of the 16.7 ms frame the panes draw in.

use std::io::Write as _;
use std::time::Instant;

use ob_gui_api::{Key, Modifiers, Pane as _};
use ob_gui_views::{Fetch, FetchError, PerfPane, PerfView, Query, Sort, TurnsPane, rows};
use ob_proto::gui::{LevelMapping, WorkRow, WorkStatus, Worklist};

const RUNS: usize = 50;
const TICKETS: usize = 1000;
const FRAME_BUDGET_MS: f64 = 16.7;
const TURNS: usize = 2000;
const FILES: usize = 30;
const SCREEN: usize = 60;
const STAT_ROWS: usize = 300;
const CALLS: usize = 500;
const PERF: &str = include_str!("../../../proto/fixtures/gui/gui-perf.full.json");

struct Body(String);

impl Fetch for Body {
    fn get(&self, _path: &str) -> Result<String, FetchError> {
        Ok(self.0.clone())
    }
}

fn turns_body() -> String {
    let turns: Vec<String> = (0..TURNS)
        .map(|at| {
            let files: Vec<String> = (0..FILES)
                .map(|file| {
                    format!(
                        r#"{{"repo":"r{}","path":"src/file{file}.rs","added":3,"deleted":1}}"#,
                        file % 3
                    )
                })
                .collect();
            format!(
                r#"{{"at":{at},"endedAt":{},"prompt":"turn {at}","files":[{}]}}"#,
                at.saturating_add(5),
                files.join(",")
            )
        })
        .collect();

    format!(r#"{{"ws":"ws1","turns":[{}]}}"#, turns.join(","))
}

fn stats_body() -> String {
    let row = |index: usize| {
        format!(
            r#"{{"key":"k{index}","findings":10,"actioned":4,"notActioned":4,"pending":2,"left":0,"duplicates":0,"byReason":{{}},"overlapping":0,"unique":0,"ignored":0,"noise":3,"decided":8,"uniqueActioned":0}}"#
        )
    };
    let rows: Vec<String> = (0..STAT_ROWS).map(row).collect();

    format!(
        r#"{{"at":0,"idleDays":7,"idle":[],"findings":{{"total":0,"crossSource":0,"sources":[{}],"reviewers":[],"categories":[],"reasons":[]}}}}"#,
        rows.join(",")
    )
}

fn calls_body() -> Result<String, std::io::Error> {
    let mut perf: serde_json::Value = serde_json::from_str(PERF)?;
    let missing = || std::io::Error::other("the fixture has no call");
    let call = perf
        .get("calls")
        .and_then(|calls| calls.get(0))
        .and_then(serde_json::Value::as_object)
        .cloned()
        .ok_or_else(missing)?;
    let calls: Vec<serde_json::Value> = (0..CALLS)
        .map(|at| {
            let mut call = call.clone();
            call.insert("id".to_owned(), format!("c{at}").into());
            call.insert(
                "ms".to_owned(),
                at.wrapping_mul(7919).checked_rem(CALLS).into(),
            );
            call.into()
        })
        .collect();
    *perf.get_mut("calls").ok_or_else(missing)? = calls.into();

    Ok(perf.to_string())
}

/// The reads one sort click makes of the pane: the key handler, then a render.
fn sort_click(pane: &mut PerfPane) {
    std::hint::black_box(pane.table().map(|table| table.sort));
    pane.sort_by(1);
    std::hint::black_box(pane.table());
    std::hint::black_box((pane.notes(), pane.footer(), pane.limits()));
    std::hint::black_box(pane.table());
}

fn press(pane: &mut impl ob_gui_api::Pane<Vec<ob_gui_views::ViewLine>>, name: &str) {
    pane.key(&Key {
        name: name.to_owned(),
        modifiers: Modifiers::NONE,
    });
}

fn p50(mut run: impl FnMut()) -> f64 {
    let mut times: Vec<f64> = (0..RUNS)
        .map(|_run| {
            let start = Instant::now();
            run();
            start.elapsed().as_secs_f64() * 1000.0
        })
        .collect();
    times.sort_by(f64::total_cmp);

    times.get(RUNS / 2).copied().unwrap_or_default()
}

fn ticket(index: usize) -> WorkRow {
    WorkRow {
        repo: "app".to_owned(),
        repos: None,
        id: format!("ENG-{index}"),
        title: format!("ticket number {index} with a title of ordinary length"),
        url: format!("https://example.test/ENG-{index}"),
        status: WorkStatus::Todo,
        state: None,
        labels: vec!["bug".to_owned()],
        blocked_by: Vec::new(),
        finished_blockers: Vec::new(),
        subtask_progress: None,
        parent: None,
        epic: Some(format!("EPIC-{}", index % 20)),
        epic_title: Some(format!("epic {}", index % 20)),
        epic_progress: None,
        level: None,
        initiative: None,
        initiative_title: None,
        links: Vec::new(),
        guesses: Vec::new(),
        priority: u8::try_from(index % 4).ok(),
        place: None,
        kind: None,
        updated_at: String::new(),
        owner: None,
        pr: None,
        frees: None,
        decor: None,
        ranking: None,
    }
}

fn p50_ms(query: &Query, list: &Worklist) -> f64 {
    let mut times: Vec<f64> = (0..RUNS)
        .map(|_run| {
            let start = Instant::now();
            let built = rows(list, query);
            std::hint::black_box(&built);
            start.elapsed().as_secs_f64() * 1000.0
        })
        .collect();
    times.sort_by(f64::total_cmp);

    times.get(RUNS / 2).copied().unwrap_or_default()
}

fn main() -> Result<(), std::io::Error> {
    let list = Worklist {
        at: 0,
        columns: Vec::new(),
        viewers: Vec::new(),
        rows: (0..TICKETS).map(ticket).collect(),
        scope: None,
        notes: Vec::new(),
        levels: LevelMapping::default(),
    };
    let mut out = std::io::stdout();
    let mut worst: f64 = 0.0;
    for (name, sort, filter) in [
        ("ranked", Sort::Ranked, ""),
        ("epic", Sort::Epic, ""),
        ("priority", Sort::Priority, ""),
        ("item", Sort::Item, ""),
        ("filter", Sort::Ranked, "epic 7 bug"),
    ] {
        let query = Query {
            sort,
            filter: filter.to_owned(),
            project: None,
        };
        let ms = p50_ms(&query, &list);
        worst = worst.max(ms);
        writeln!(out, "{name:<9} {TICKETS} rows p50 {ms:.3} ms")?;
    }

    let mut turns = TurnsPane::new("ws1");
    turns.refresh(&Body(turns_body()));
    let turns_all_ms = p50(|| {
        std::hint::black_box(turns.view());
    });
    // What the window does for one frame: size the list, follow the cursor and draw the rows on screen.
    let turns_ms = p50(|| {
        std::hint::black_box((
            turns.line_count(),
            turns.selected_line(),
            turns.lines_in(0..SCREEN),
        ));
    });
    writeln!(
        out,
        "turns     {TURNS} turns of {FILES} files all open, every line p50 {turns_all_ms:.3} ms, one frame p50 {turns_ms:.3} ms"
    )?;
    let mut stats = PerfPane::default();
    stats.show(PerfView::Findings);
    stats.refresh(&Body(stats_body()), &ob_gui_views::ViewKey::Stats);
    press(&mut stats, ">");
    press(&mut stats, "S");
    let stats_ms = p50(|| {
        std::hint::black_box(stats.view());
    });
    writeln!(
        out,
        "stats     {STAT_ROWS} rows sorted, view p50 {stats_ms:.3} ms"
    )?;
    let mut calls = PerfPane::default();
    calls.show(PerfView::Calls);
    calls.refresh(
        &Body(calls_body()?),
        &ob_gui_views::ViewKey::Perf(calls.window()),
    );
    let calls_ms = p50(|| sort_click(&mut calls));
    writeln!(
        out,
        "calls     {CALLS} rows, sort click p50 {calls_ms:.3} ms"
    )?;
    worst = worst.max(turns_ms).max(stats_ms).max(calls_ms);
    if worst > FRAME_BUDGET_MS {
        return Err(std::io::Error::other("over the frame budget"));
    }

    Ok(())
}
