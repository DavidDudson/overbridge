//! The check flow as a process, as the real binary runs it: the args are the words after `check`.
//! The signal tests start it and stop it with TERM or INT, so the signals hit a process that runs `flow::run` and nothing else.

use std::io::Write as _;
use std::process::ExitCode;

use ob_check::{Exit, run};
use ob_cli::Env;

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let Some(env) = Env::from_process() else {
        return ExitCode::from(70);
    };
    let mut err = std::io::stderr();
    let mut out = std::io::stdout();
    let lookup = |key: &str| std::env::var(key).ok();
    let exit = run(
        &env,
        &args,
        &lookup,
        &mut |line| drop(writeln!(err, "{line}")),
        &mut out,
    );

    match exit {
        Exit::Fallback => ExitCode::from(99),
        Exit::Code(ch) => ExitCode::from(u8::try_from(ch & 0xff).unwrap_or(1)),
    }
}
