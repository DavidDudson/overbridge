//! Where a check goes when the queue view moves it (`movedIndex` and `spreadKeys` of `src/check-priority.ts`).

/// How the queue view moves a waiting check.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Move {
    Up,
    Down,
    Top,
    Bottom,
}

/// Where `index` lands after `step` in a list of `length`, or none when it is already there.
#[must_use]
pub fn moved_index(length: usize, index: usize, step: Move) -> Option<usize> {
    let last = length.checked_sub(1)?;

    if index > last {
        return None;
    }

    let target = match step {
        Move::Up => index.checked_sub(1)?,
        Move::Down => index.saturating_add(1),
        Move::Top => 0,
        Move::Bottom => last,
    };

    (target <= last && target != index).then_some(target)
}

/// `keys` in ascending order with each tie nudged above the key before it, so every check keeps a distinct key.
#[must_use]
pub fn spread_keys(keys: &[f64]) -> Vec<f64> {
    let mut sorted = keys.to_vec();
    sorted.sort_by(f64::total_cmp);

    let mut out: Vec<f64> = Vec::with_capacity(sorted.len());

    for key in sorted {
        out.push(match out.last() {
            Some(prev) if key <= *prev => prev + 1.0,
            _ => key,
        });
    }

    out
}
