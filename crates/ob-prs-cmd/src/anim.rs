//! Animation frames as functions of the clock, so a frame costs no timer (`src/anim.ts`).

const SPINNER: [&str; 10] = ["⠋", "⠙", "⠹", "⠸", "⠼", "⠴", "⠦", "⠧", "⠇", "⠏"];

/// One braille spinner frame, one column wide, turning every 100 ms.
pub(crate) fn spinner(now_ms: i64) -> &'static str {
    let step = usize::try_from(now_ms.div_euclid(100)).unwrap_or(0);

    step.checked_rem(SPINNER.len())
        .and_then(|at| SPINNER.get(at))
        .copied()
        .unwrap_or("⠋")
}

/// `first` and `second` taking turns every half second.
pub(crate) const fn alternate<'frame>(
    first: &'frame str,
    second: &'frame str,
    now_ms: i64,
) -> &'frame str {
    if now_ms.div_euclid(500).rem_euclid(2) == 0 {
        first
    } else {
        second
    }
}
