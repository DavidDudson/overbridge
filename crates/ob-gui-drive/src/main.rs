//! `ob-gui-drive <steps> <WIDTHxHEIGHT> <window log> <shot dir>`, run inside the compositor of `gui-shot.sh`.

#[cfg(target_os = "linux")]
mod play;
#[cfg(target_os = "linux")]
mod pointer;
#[cfg(any(target_os = "linux", test))]
mod script;
#[cfg(target_os = "linux")]
mod stub;
#[cfg(any(target_os = "linux", test))]
mod wait;

use std::io::Write as _;
use std::process::ExitCode;

#[cfg(target_os = "linux")]
const USAGE: &str = "usage: ob-gui-drive <steps> <WIDTHxHEIGHT> <window log> <shot dir>";

#[cfg(target_os = "linux")]
fn drive(args: &[String]) -> Result<(), String> {
    // the steps move a real pointer: only the headless compositor of `gui-shot.sh` may take them
    if std::env::var("WLR_BACKENDS").as_deref() != Ok("headless") {
        return Err(
            "refused: WLR_BACKENDS is not headless, so this may be your own desktop".into(),
        );
    }
    let [steps, size_arg, log, shots] = args else {
        return Err(USAGE.into());
    };
    let size = size_arg
        .split_once('x')
        .and_then(|(width, height)| Some((width.parse().ok()?, height.parse().ok()?)))
        .ok_or(USAGE)?;
    let source = std::fs::read_to_string(steps).map_err(|why| format!("{steps}: {why}"))?;
    play::Run {
        steps: &script::parse(&source)?,
        size,
        log: std::path::Path::new(log),
        shots: std::path::Path::new(shots),
        source: &source,
    }
    .play()
}

#[cfg(not(target_os = "linux"))]
fn drive(_: &[String]) -> Result<(), String> {
    Err("input steps run on Linux only".into())
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match drive(&args) {
        Ok(()) => ExitCode::SUCCESS,
        Err(why) => {
            writeln!(std::io::stderr(), "ob-gui-drive: {why}").unwrap_or_default();
            ExitCode::FAILURE
        }
    }
}
