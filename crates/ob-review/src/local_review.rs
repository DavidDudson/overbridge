//! `overbridge local-review clear`, which the GUI's drop control starts.

use ob_cmd::{Exit, Io};
use ob_env::Env;

fn clear_mark(env: &Env, now_ms: u64, flags: &[&str]) -> ob_localreview::Reply {
    let argv: Vec<String> = ["local-review", "clear"]
        .iter()
        .chain(flags)
        .map(|word| (*word).to_owned())
        .collect();

    ob_localreview::run(
        &argv,
        &ob_localreview::Env {
            vocabulary: env.vocabulary,
            root: &env.root,
            meta: &env.meta(),
            name: env.name.as_deref(),
            now_ms,
            alive: ob_fs::liveness::pid_alive,
        },
    )
}

/// Run `local-review clear`.
pub fn clear(env: &Env, flags: &[&str], io: &mut Io<'_>) -> Exit {
    let reply = clear_mark(env, io.now_ms, flags);
    drop(io.out.write_all(reply.stdout.as_bytes()));
    drop(io.err.write_all(reply.stderr.as_bytes()));

    Exit::Code(reply.code)
}
