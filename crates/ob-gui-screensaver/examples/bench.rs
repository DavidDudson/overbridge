//! `cargo run --release -p ob-gui-screensaver --example bench` on a busy frame: every body and 40 craft in motion. Fails when
//! stepping, drawing and rasterising it does not fit the 16.7 ms frame.

use std::io::Write as _;
use std::time::{Duration, Instant};

use ob_gui_screensaver::body::Body;
use ob_gui_screensaver::craft::Race;
use ob_gui_screensaver::fleet::{Fleet, Place, Ship, Status};
use ob_gui_screensaver::sim::{Motion, Sim};
use ob_gui_screensaver::{DrawList, Image, Sprites};
use ob_state::Stage;

const RUNS: u32 = 200;
const FRAME_BUDGET_MS: f64 = 16.7;
const SIZE: (u32, u32) = (640, 360);

fn fleet() -> Fleet {
    let ships = (0..40)
        .zip(Race::ALL.into_iter().cycle())
        .zip(Body::ALL.into_iter().cycle())
        .map(|((index, race), body): ((u32, Race), Body)| Ship {
            ws: format!("w{index}"),
            label: format!("{}", index.saturating_add(4000)),
            race,
            pods: vec![race],
            chevrons: 1,
            stage: Stage::Implement,
            place: Place::At(body),
            status: Status::Working,
            load: Some(60.0),
            problems: 0,
        })
        .collect();
    Fleet {
        ships,
        mothers: Vec::new(),
        departures: Vec::new(),
    }
}

fn main() -> std::io::Result<()> {
    let mut sprites = Sprites::default();
    let mut sim = Sim::new(1, SIZE, Motion::Full);
    sim.sync(&fleet());
    let mut screen = Image::new(SIZE.0, SIZE.1);
    // Frames 33 ms apart, so bodies and craft keep turning and the cache sees new keys as it would live.
    let mut times: Vec<f64> = (0..RUNS)
        .map(|_| {
            let start = Instant::now();
            sim.step(Duration::from_millis(33));
            let mut list = DrawList::default();
            sim.paint(&mut list, &mut sprites);
            list.render(&mut screen);
            start.elapsed().as_secs_f64() * 1000.0
        })
        .collect();
    std::hint::black_box(&screen);
    times.sort_by(f64::total_cmp);
    let at = |index: usize| times.get(index).copied().unwrap_or(f64::NAN);
    let (p50, p95) = (
        at(times.len() / 2),
        at(times.len().saturating_mul(95) / 100),
    );
    let worst = at(times.len().saturating_sub(1));
    writeln!(
        std::io::stdout(),
        "frame p50 {p50:.2} ms, p95 {p95:.2} ms, worst {worst:.2} ms, budget {FRAME_BUDGET_MS} ms"
    )?;
    if p95 > FRAME_BUDGET_MS {
        return Err(std::io::Error::other("a frame does not fit the budget"));
    }
    Ok(())
}
