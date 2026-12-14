//! First-call cost: how long a fresh process spends on its first `shell_view` and `bash_pattern` (every pattern compiles lazily on first use).
#![allow(clippy::print_stdout, reason = "a command-line example")]

use std::time::Instant;

fn main() {
    let cmd = "cd /tmp/x && git add -A && git commit -m 'fix: thing' | tee out.log; overbridge check repo -- bunx nx run web:test";
    let start = Instant::now();
    let view = ob_shellview::shell_view(cmd);
    let pattern = ob_shellview::bash_pattern(cmd);
    let first = start.elapsed();
    let again = Instant::now();
    let _ = (
        ob_shellview::shell_view(cmd),
        ob_shellview::bash_pattern(cmd),
    );

    println!(
        "first call {:.3} ms, warm {:.3} ms ({} / {})",
        first.as_secs_f64() * 1e3,
        again.elapsed().as_secs_f64() * 1e3,
        view.len(),
        pattern.pattern
    );
}
