//! `overbridge ship prepare`: ship-pr's state as one JSON document.
//!
//! [`prepare`] shapes it over [`Run`](prepare::Run), [`Lookup`](prepare::Lookup) and [`Plain`](prepare::Plain); [`run`] does the real reads.

mod prepare;
mod real;
mod record;
#[cfg(test)]
mod tests;

use ob_cli::{Env, Git};
use ob_forge::Forge;
use ob_prlist::Bots;
use ob_provider::Registry;
use ob_workitem::ItemProviders;

use crate::{Exit, Io};

const USAGE: &str = "usage: overbridge ship prepare";

/// A failure: `overbridge: <message>` on stderr and exit 1.
fn refuse(io: &mut Io<'_>, message: &str) -> Exit {
    writeln!(io.err, "overbridge: {message}").unwrap_or_default();

    Exit::Code(1)
}

/// The positionals of `args` when they hold nothing but `--rebase` (the one option Node's parser was given), else none.
fn positionals<'arg>(args: &[&'arg str]) -> Option<Vec<&'arg str>> {
    let mut found = Vec::new();
    let mut rest = args.iter().copied();

    while let Some(arg) = rest.next() {
        match arg {
            "--rebase" => {}
            "--" => {
                found.extend(rest.by_ref());

                break;
            }
            other if other.starts_with('-') && other.len() > 1 => return None,
            other => found.push(other),
        }
    }

    Some(found)
}

/// `ship prepare`; `args` start after `ship`.
pub(crate) fn run(
    env: &Env,
    git: &dyn Git,
    (providers, bots, items, forge): (Registry, Bots, ItemProviders, Forge),
    args: &[&str],
    io: &mut Io<'_>,
) -> Exit {
    if positionals(args).is_none_or(|words| words.join(" ") != "prepare") {
        return refuse(io, USAGE);
    }

    match real::document(env, git, (providers, items, forge), bots) {
        Ok(text) => match writeln!(io.out, "{text}") {
            Ok(()) => Exit::Code(0),
            Err(_) => Exit::Code(1),
        },
        Err(message) => refuse(io, &message.0),
    }
}
