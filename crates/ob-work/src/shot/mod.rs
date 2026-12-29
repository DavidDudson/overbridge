//! `overbridge shot gui|diff`: capture the window on a stub scenario, and compare two captures.

mod capture;
mod compare;
#[cfg(test)]
mod tests;

use std::path::PathBuf;

use ob_argv::Opt;
use ob_cli::Env;

use self::capture::{Host, Shot};
use self::compare::Picture;
use crate::audited::{bound_workspace, fail};
use crate::pr_receipts::evidence::Folder;
use crate::pr_target::Refusal;
use crate::registry::Failed;
use crate::{Exit, Io};

const USAGE: &str = "usage: overbridge shot gui <scenario> [--size WxH] [--bin path] [--out file.png] | overbridge shot diff <before.png> <after.png>";
const SIZE: &str = "1280x720";
const BIN: &str = "target/debug/ob-gui";

const OPTIONS: [Opt; 3] = [
    Opt {
        name: "--size",
        value: true,
    },
    Opt {
        name: "--bin",
        value: true,
    },
    Opt {
        name: "--out",
        value: true,
    },
];

fn is_scenario(name: &str) -> bool {
    !name.is_empty() && name.chars().all(|ch| ch.is_ascii_lowercase() || ch == '-')
}

fn is_size(size: &str) -> bool {
    let is_side = |side: &str| side.parse::<u16>().is_ok_and(|pixels| pixels > 0);

    size.split_once('x')
        .is_some_and(|(width, height)| is_side(width) && is_side(height))
}

fn gui(
    env: &Env,
    host: &dyn Host,
    scenario: &str,
    parsed: &ob_argv::Parsed,
) -> Result<String, String> {
    let size = parsed.value("--size").unwrap_or(SIZE);

    if !is_scenario(scenario) {
        return Err(format!("'{scenario}' is not a scenario name"));
    }
    if !is_size(size) {
        return Err(format!("'{size}' is not a size such as {SIZE}"));
    }
    let out = match parsed.value("--out") {
        Some(path) => env.cwd.join(path),
        None => shots(env)?.join(format!("{scenario}-{size}.png")),
    };
    let bin: PathBuf = env.cwd.join(parsed.value("--bin").unwrap_or(BIN));

    host.capture(&Shot {
        scenario,
        out: &out,
        size,
        bin: &bin,
    })?;

    Ok(out.display().to_string())
}

fn shots(env: &Env) -> Result<PathBuf, String> {
    let ws = bound_workspace(env).map_err(|Failed(why)| why)?;

    Ok(env.meta().join("tmp").join(ws).join("shots"))
}

fn diff(env: &Env, before: &str, after: &str) -> Result<String, String> {
    let ws = bound_workspace(env).map_err(|Failed(why)| why)?;
    let folder = Folder::within(env, ws);
    let read = |path: &str| {
        let bytes = folder.picture(path).map_err(|Refusal(why)| why)?;

        Picture::decode(&bytes).map_err(|why| format!("{path} cannot be read as a PNG: {why}"))
    };

    Ok(compare::report(&read(before)?, &read(after)?))
}

fn execute(env: &Env, host: &dyn Host, args: &[&str]) -> Result<String, String> {
    let words: Vec<String> = args.iter().map(|&word| word.to_owned()).collect();
    let parsed = ob_argv::parse(&words, &OPTIONS).map_err(|why| why.to_string())?;
    let positionals: Vec<&str> = parsed.positionals().iter().map(String::as_str).collect();
    let flagged = OPTIONS.iter().any(|opt| parsed.value(opt.name).is_some());

    match positionals.as_slice() {
        ["gui", scenario] => gui(env, host, scenario, &parsed),
        ["diff", before, after] if !flagged => diff(env, before, after),
        _ => Err(USAGE.to_owned()),
    }
}

pub(crate) fn run(env: &Env, args: &[&str], io: &mut Io<'_>) -> Exit {
    match execute(env, &capture::System, args) {
        Ok(said) => match writeln!(io.out, "{said}") {
            Ok(()) => Exit::Code(0),
            Err(why) => fail(io, &why.to_string()),
        },
        Err(why) => fail(io, &why),
    }
}
