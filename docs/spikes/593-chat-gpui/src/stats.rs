//! Process measurements read from /proc, and frame statistics.

/// User plus system CPU time of this process, in milliseconds.
pub fn cpu_ms() -> f64 {
    let stat = std::fs::read_to_string("/proc/self/stat").unwrap_or_default();
    let tail = stat.rsplit(')').next().unwrap_or("");
    let fields: Vec<&str> = tail.split_whitespace().collect();
    let ticks = |index: usize| fields.get(index).and_then(|raw| raw.parse::<f64>().ok()).unwrap_or(0.0);
    (ticks(11) + ticks(12)) * 10.0
}

fn kilobytes(file: &str, key: &str) -> f64 {
    let text = std::fs::read_to_string(file).unwrap_or_default();
    text.lines()
        .find_map(|line| line.strip_prefix(key))
        .and_then(|rest| rest.split_whitespace().next())
        .and_then(|raw| raw.parse::<f64>().ok())
        .unwrap_or(0.0)
}

pub fn pss_mb() -> f64 {
    kilobytes("/proc/self/smaps_rollup", "Pss:") / 1024.0
}

pub fn rss_mb() -> f64 {
    kilobytes("/proc/self/status", "VmRSS:") / 1024.0
}

pub fn percentile(sorted: &[f64], share: f64) -> f64 {
    let last = sorted.len().saturating_sub(1);
    let index = ((sorted.len() as f64 * share) as usize).min(last);
    sorted.get(index).copied().unwrap_or(0.0)
}

/// One line per phase: frame interval percentiles, frames that missed a 60 Hz vsync (over 25 ms, a frame and a half),
/// the position of the worst frame and CPU per frame. Intervals sit on the 16.7 ms vsync, so CPU per frame is the
/// real cost of a frame.
pub fn report(name: &str, frames: &[f64], cpu_ms_used: f64) {
    let worst = frames.iter().enumerate().max_by(|left, right| left.1.total_cmp(right.1)).map_or(0, |(index, _)| index);
    let mut sorted = frames.to_vec();
    sorted.sort_by(f64::total_cmp);
    eprintln!(
        "{name}: frames={} p50_ms={:.2} p99_ms={:.2} max_ms={:.2} worst_frame={worst} missed_vsync={} cpu_ms_per_frame={:.2}",
        sorted.len(),
        percentile(&sorted, 0.5),
        percentile(&sorted, 0.99),
        sorted.last().copied().unwrap_or(0.0),
        sorted.iter().filter(|ms| **ms > 25.0).count(),
        cpu_ms_used / sorted.len().max(1) as f64,
    );
}
