//! Plays the steps: the pointer through the compositor, keys through `wtype`, pictures through `grim`.

use std::path::{Path, PathBuf};
use std::process::{Child, Command};
use std::time::Duration;

use crate::pointer::Pointer;
use crate::script::{Button, Point, Step, path};
use crate::stub::advance;
use crate::wait::{HOVER_DWELL, Watch, expect, last_state, settle};

/// The pace of pointer travel, so a recording shows it. It synchronises nothing.
const FRAME: Duration = Duration::from_millis(16);

/// Keeps a virtual keyboard on the seat while the steps play. The headless seat has none until `wtype` makes one, and the window
/// loses the modifiers of a chord sent by the keyboard that first appears.
struct Seat(Child);

impl Seat {
    fn hold() -> Result<Self, String> {
        Command::new("wtype")
            .args(["-s", "3600000"])
            .spawn()
            .map(Self)
            .map_err(|why| format!("wtype could not run: {why}"))
    }
}

impl Drop for Seat {
    fn drop(&mut self) {
        self.0
            .kill()
            .and_then(|()| self.0.wait())
            .map_or_default(drop);
    }
}

/// The window's log: each render's `state` lines, then one `frame` line.
struct Log(PathBuf);

impl Watch for Log {
    fn frames(&mut self) -> Result<u64, String> {
        let text = std::fs::read(&self.0).map_err(|why| format!("{}: {why}", self.0.display()))?;
        let frames = text
            .split(|byte| *byte == b'\n')
            .filter(|line| *line == b"frame");
        Ok(u64::try_from(frames.count()).unwrap_or(u64::MAX))
    }

    fn state(&mut self) -> Result<Vec<String>, String> {
        std::fs::read(&self.0)
            .map(|text| last_state(&String::from_utf8_lossy(&text)))
            .map_err(|why| format!("{}: {why}", self.0.display()))
    }

    #[expect(
        clippy::disallowed_methods,
        reason = "the poll of a tool's own bounded wait"
    )]
    fn pause(&mut self, time: Duration) {
        std::thread::sleep(time);
    }
}

pub(crate) struct Run<'a> {
    pub(crate) steps: &'a [(usize, Step)],
    pub(crate) size: (u32, u32),
    pub(crate) log: &'a Path,
    pub(crate) shots: &'a Path,
    /// The step file, to name a failed step by its line.
    pub(crate) source: &'a str,
}

fn run(program: &str, args: &[&str]) -> Result<(), String> {
    let status = Command::new(program)
        .args(args)
        .status()
        .map_err(|why| format!("{program} could not run: {why}"))?;
    status
        .success()
        .then_some(())
        .ok_or_else(|| format!("{program} failed: {status}"))
}

#[expect(
    clippy::disallowed_methods,
    reason = "paces the travel a recording shows"
)]
fn travel(pointer: &mut Pointer, from: Point, to: Point) -> Result<(), String> {
    path(from, to).try_for_each(|point| {
        std::thread::sleep(FRAME);
        pointer.motion(point)
    })
}

#[expect(
    clippy::disallowed_methods,
    reason = "the hold a recording shows, after the window has settled"
)]
fn hold(millis: u64) {
    std::thread::sleep(Duration::from_millis(millis));
}

/// Where the pointer is after the step.
fn act(
    pointer: &mut Pointer,
    log: &mut Log,
    at: Point,
    step: &Step,
    shots: &Path,
) -> Result<Point, String> {
    match step {
        Step::Expect(want) => expect(log, want).map(|()| at),
        Step::Advance(name) => advance(name).map(|()| at),
        Step::Move(to) => travel(pointer, at, *to).map(|()| *to),
        Step::Click(button) => {
            pointer.button(*button, true)?;
            pointer.button(*button, false).map(|()| at)
        }
        Step::Drag(to) => {
            pointer.button(Button::Left, true)?;
            travel(pointer, at, *to)?;
            pointer.button(Button::Left, false).map(|()| *to)
        }
        Step::Scroll(notches) => pointer.scroll(*notches).map(|()| at),
        Step::Text(text) => run("wtype", &["--", text]).map(|()| at),
        Step::Key { modifiers, key } => {
            let args: Vec<&str> = modifiers
                .iter()
                .flat_map(|held| ["-M", held.as_str()])
                .chain(["-k", key.as_str()])
                .chain(
                    modifiers
                        .iter()
                        .rev()
                        .flat_map(|held| ["-m", held.as_str()]),
                )
                .collect();
            run("wtype", &args).map(|()| at)
        }
        Step::Wait(millis) => {
            hold(*millis);
            Ok(at)
        }
        Step::Shot(name) => {
            let out = shots.join(format!("{name}.png"));
            run("grim", &["-c", &out.to_string_lossy()]).map(|()| at)
        }
    }
}

impl Run<'_> {
    pub(crate) fn play(&self) -> Result<(), String> {
        let _seat = Seat::hold()?;
        let mut pointer = Pointer::connect(self.size)?;
        let mut log = Log(self.log.to_path_buf());
        let start = Point {
            x: self.size.0 / 2,
            y: self.size.1 / 2,
        };
        pointer.motion(start)?;
        settle(&mut log, 0, true, Duration::ZERO)?;
        self.steps
            .iter()
            .try_fold(start, |at, (line, step)| {
                let before = log.frames()?;
                let failed = |why: String| {
                    let text = self.source.lines().nth(line.saturating_sub(1));
                    format!("line {line} `{}`: {why}", text.unwrap_or_default().trim())
                };
                let next = act(&mut pointer, &mut log, at, step, self.shots).map_err(failed)?;
                // a move may cross nothing that reacts, a shot and a wait only read, and `expect` waits for what `advance` draws
                let redraw = !matches!(
                    step,
                    Step::Move(_)
                        | Step::Shot(_)
                        | Step::Wait(_)
                        | Step::Expect(_)
                        | Step::Advance(_)
                );
                let dwell = match step {
                    Step::Move(_) | Step::Drag(_) => HOVER_DWELL,
                    Step::Click(_)
                    | Step::Scroll(_)
                    | Step::Text(_)
                    | Step::Key { .. }
                    | Step::Shot(_)
                    | Step::Wait(_)
                    | Step::Expect(_)
                    | Step::Advance(_) => Duration::ZERO,
                };
                settle(&mut log, before, redraw, dwell)
                    .map(|()| next)
                    .map_err(failed)
            })
            .map(drop)
    }
}
