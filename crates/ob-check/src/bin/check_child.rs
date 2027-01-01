//! The check flow as a process: the args are the words after `check`. The signal tests stop it with
//! TERM or INT, so signals hit a process that runs `flow::run` and nothing else.

use std::io::Write as _;
use std::process::ExitCode;

use ob_check::{Exit, Sources, run};
use ob_env::Env;

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let Some(env) = Env::from_process(ob_provider::registry![].vocabulary()) else {
        return ExitCode::from(70);
    };
    let mut err = std::io::stderr();
    let mut out = std::io::stdout();
    let lookup = |key: &str| std::env::var(key).ok();
    let exit = run(
        &env,
        &args,
        Sources {
            providers: ob_provider::registry![],
            planners: &[],
            vars: &lookup,
            worklist: || None,
        },
        &mut |line| drop(writeln!(err, "{line}")),
        &mut out,
    );

    let Exit::Code(ch) = exit;

    ExitCode::from(u8::try_from(ch & 0xff).unwrap_or(1))
}
