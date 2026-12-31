//! First-call cost of `shell_view` and `bash_pattern` in a fresh process (patterns compile lazily).
use std::hint::black_box;
use std::io::{self, Write as _};
use std::time::Instant;

fn main() -> io::Result<()> {
    let heredoc = "python3 - <<'PY'\nimport json\nopen('a','w').write(json.dumps(1))\nPY\ngit commit -m \"uses `x`\" && echo 'hi' | bash";
    let cmd = "cd /tmp/x && git add -A && git commit -m 'fix: thing' | tee out.log; overbridge check repo -- bunx nx run web:test";
    let parser = Instant::now();
    black_box(ob_shellview::split_command(cmd).ok());
    let parsed = parser.elapsed();
    let start = Instant::now();
    let view = ob_shellview::shell_view(cmd);
    let pattern = ob_shellview::bash_pattern(cmd, ob_provider_all::PROVIDERS.vocabulary());
    let first = start.elapsed();
    let worst = Instant::now();
    black_box((
        ob_shellview::shell_view(heredoc),
        ob_shellview::bash_pattern(heredoc, ob_provider_all::PROVIDERS.vocabulary()),
        ob_shellview::script_profile(heredoc),
        ob_shellview::backticked_data(heredoc),
        ob_shellview::path_view(heredoc),
        ob_shellview::cd_target(cmd),
    ));
    let rest = worst.elapsed();
    let again = Instant::now();
    black_box((
        ob_shellview::shell_view(cmd),
        ob_shellview::bash_pattern(cmd, ob_provider_all::PROVIDERS.vocabulary()),
    ));

    writeln!(
        io::stdout(),
        "parser first call {:.3} ms, first call {:.3} ms, then every other family {:.3} ms, warm {:.3} ms ({} / {})",
        parsed.as_secs_f64() * 1e3,
        first.as_secs_f64() * 1e3,
        rest.as_secs_f64() * 1e3,
        again.elapsed().as_secs_f64() * 1e3,
        view.len(),
        pattern.pattern
    )
}
