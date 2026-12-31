//! What the change signal and the reuse of diffs cost:
//! `cargo run --release -p ob-worktree --example watches -- <worktree>...`. Naming a worktree again watches it again.
#![expect(
    clippy::print_stdout,
    clippy::use_debug,
    reason = "a measurement printed for a person"
)]

use std::path::Path;
use std::time::{Duration, Instant};

use ob_proto::gui::Scope;
use ob_worktree::{DiffHost, Git as _, Signal, SystemGit};

const LIMIT: Duration = Duration::from_secs(30);

fn slab_kib() -> Option<i64> {
    let text = std::fs::read_to_string("/proc/meminfo").ok()?;
    let line = text.lines().find(|line| line.starts_with("Slab:"))?;
    line.split_whitespace().nth(1)?.parse().ok()
}

fn timed<T>(read: impl FnOnce() -> T) -> (T, Duration) {
    let began = Instant::now();
    (read(), began.elapsed())
}

/// The diff view of the workspace that holds `tree`, read twice.
fn views(tree: &Path) -> Option<()> {
    let workspace = tree.parent()?;
    let root = workspace.parent()?.to_path_buf();
    let name = workspace.file_name()?.to_str()?;
    let host = DiffHost::new(root, SystemGit::new(LIMIT), 0).with_reuse(|dir| {
        SystemGit::new(LIMIT)
            .run(dir, &["rev-parse", "HEAD"], "")
            .ok()
    });
    for run in ["first", "second", "third", "fourth"] {
        let (view, took) = timed(|| host.view(name, Scope::Uncommitted));
        println!("{run} diff view: {took:?}, read {}", view.is_ok());
    }
    Some(())
}

fn main() {
    let git = SystemGit::new(LIMIT);
    let trees: Vec<String> = std::env::args().skip(1).collect();
    let before = slab_kib();
    let signals: Vec<Signal> = trees
        .iter()
        .map(|tree| {
            let signal = Signal::default();
            let (stamp, arm) = timed(|| signal.stamp(&git, Path::new(tree)));
            let (again, ask) = timed(|| signal.stamp(&git, Path::new(tree)));
            println!(
                "armed {} in {arm:?}, asked again in {ask:?} (same: {}), {} watches",
                stamp.is_some(),
                stamp == again,
                signal.watches()
            );
            signal
        })
        .collect();
    let grown = slab_kib()
        .zip(before)
        .map(|(after, before)| after.saturating_sub(before));
    println!(
        "{} trees, {} watches, kernel slab grew {grown:?} KiB (machine-wide, so noisy)",
        signals.len(),
        signals.iter().map(Signal::watches).sum::<usize>()
    );
    if let Some(tree) = trees.first() {
        views(Path::new(tree));
    }
}
