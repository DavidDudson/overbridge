//! Time the worklist rows on a synthetic list: `cargo run --release -p ob-gui-views --example bench`.
//! The budget is the 16.7 ms frame the panes draw in (#590 spike); the model must add a small part of it.

use std::io::Write as _;
use std::time::Instant;

use ob_gui_views::{Query, Sort, rows};
use ob_proto::gui::{WorkRow, WorkStatus, Worklist};

const RUNS: usize = 50;
const TICKETS: usize = 1000;
const FRAME_BUDGET_MS: f64 = 16.7;

fn ticket(index: usize) -> WorkRow {
    WorkRow {
        repo: "app".to_owned(),
        repos: None,
        id: format!("ENG-{index}"),
        title: format!("ticket number {index} with a title of ordinary length"),
        url: format!("https://example.test/ENG-{index}"),
        status: WorkStatus::Todo,
        labels: vec!["bug".to_owned()],
        blocked_by: Vec::new(),
        parent: None,
        epic: Some(format!("EPIC-{}", index % 20)),
        epic_title: Some(format!("epic {}", index % 20)),
        priority: u8::try_from(index % 4).ok(),
        kind: None,
        updated_at: String::new(),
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
        rows: (0..TICKETS).map(ticket).collect(),
        notes: Vec::new(),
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
        };
        let ms = p50_ms(&query, &list);
        worst = worst.max(ms);
        writeln!(out, "{name:<9} {TICKETS} rows p50 {ms:.3} ms")?;
    }
    if worst > FRAME_BUDGET_MS {
        return Err(std::io::Error::other("over the frame budget"));
    }

    Ok(())
}
