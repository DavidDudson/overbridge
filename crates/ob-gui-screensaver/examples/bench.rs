//! `cargo run --release -p ob-gui-screensaver --example bench` on a busy frame: every body and 40 craft. Fails when
//! drawing and rasterising it does not fit the 16.7 ms frame.

use std::io::Write as _;
use std::time::Instant;

use ob_gui_screensaver::body::{Body, Scene};
use ob_gui_screensaver::craft::{self, Craft, Hull, Race, Stride};
use ob_gui_screensaver::{DrawList, Image, Point, Sprites, palette, sky};

const RUNS: u32 = 200;
const FRAME_BUDGET_MS: f64 = 16.7;
const SIZE: (u32, u32) = (640, 360);

fn frame(sprites: &mut Sprites, clock: f64) -> DrawList {
    let (width, height) = SIZE;
    let mut list = DrawList::default();
    let backdrop = sky::backdrop(sprites, width, height);
    ob_gui_screensaver::Surface::sprite(&mut list, &backdrop, 0, 0, u8::MAX);
    sky::stars(&mut list, width, height, clock);
    sky::orbits(&mut list, Point::new(320.0, 175.0), SIZE, clock);
    for (index, body) in (0_u8..).zip(Body::ALL) {
        let at = Point::new(
            f64::from(index % 8).mul_add(76.0, 50.0),
            if index < 8 { 110.0 } else { 250.0 },
        );
        let scene = Scene {
            clock,
            busy: true,
            failing: false,
            away: 0.5,
        };
        body.draw(&mut list, sprites, at, &scene);
    }
    for (index, race) in (0_u8..40).zip(Race::ALL.into_iter().cycle()) {
        let hull = if index < 2 {
            Hull::Mother(Stride::Fore)
        } else {
            Hull::Scout
        };
        let craft = Craft {
            race,
            hull,
            at: Point::new(
                f64::from(index % 10).mul_add(60.0, 40.0),
                f64::from(index / 10).mul_add(85.0, 50.0),
            ),
            angle: f64::from(index).mul_add(0.31, clock),
            load: Some(60.0),
            light: palette::SKY_BLUE,
            phase: f64::from(index),
            pods: &[],
        };
        craft::draw(&mut list, sprites, &craft, clock);
    }
    list
}

fn main() -> std::io::Result<()> {
    let mut sprites = Sprites::default();
    let mut screen = Image::new(SIZE.0, SIZE.1);
    // Frames 33 ms apart, so bodies and craft keep turning and the cache sees new keys as it would live.
    let mut times: Vec<f64> = (0..RUNS)
        .map(|run| {
            let start = Instant::now();
            frame(&mut sprites, f64::from(run) / 30.0).render(&mut screen);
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
