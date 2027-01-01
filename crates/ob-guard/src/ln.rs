//! `ln -s` reads a relative target from the folder the link lives in, not the working directory.

use ob_shellview::Vocabulary;
use std::path::{Path, PathBuf};

use ob_shellview::{Invocation, command_invocations};

use crate::paths::named_in;
use crate::tools::Scope;

/// Where the links of one `ln -s` go and what they point at.
struct Links {
    /// The link, or the folder the links go into.
    place: PathBuf,
    /// The folder a relative target is read from.
    from: PathBuf,
    /// The relative targets, as written.
    targets: Vec<String>,
}

#[derive(Default)]
struct Args<'a> {
    /// The flags that change what the operands mean, by short letter.
    flags: String,
    into: Option<&'a str>,
    operands: Vec<&'a str>,
}

impl Args<'_> {
    fn has(&self, flag: char) -> bool {
        self.flags.contains(flag)
    }
}

/// Every path an `ln -s` in `piece` names, run from each of `dirs`. While `settled`, its relative targets leave
/// `tokens`, so they are not read from the working directory too.
pub(crate) fn named(
    piece: &str,
    scope: &Scope<'_>,
    dirs: &[PathBuf],
    tokens: &mut Vec<&str>,
    settled: &mut bool,
) -> Vec<PathBuf> {
    let links: Vec<Links> = dirs
        .iter()
        .filter_map(|dir| links(piece, scope, dir, scope.vocabulary))
        .collect();

    if *settled {
        // once for each time the target is written
        for target in links.first().iter().flat_map(|link| &link.targets) {
            if let Some(at) = tokens.iter().position(|token| token == target) {
                tokens.remove(at);
            }
        }
    }
    // another command can hide behind a pipe, `&` or substitution
    *settled &= !piece.contains(['|', '&', '`', '$', '('])
        && matches!(piece.split_whitespace().next(), None | Some("cd" | "mkdir"));

    links
        .iter()
        .flat_map(|link| {
            std::iter::once(link.place.clone()).chain(
                link.targets
                    .iter()
                    .map(|target| scope.expand_in(&link.from, target)),
            )
        })
        .collect()
}

/// `None` for anything but a plain `ln -s`, alone or behind `overbridge shell|request ... --`, so every word of it is
/// then read from the working directory.
fn links(piece: &str, scope: &Scope<'_>, dir: &Path, vocabulary: Vocabulary) -> Option<Links> {
    // a redirect, pipe or substitution changes which words are operands
    if piece.contains([
        '<', '>', '|', '&', '`', '$', '(', ')', '{', '}', '*', '?', '[', '\\',
    ]) {
        return None;
    }

    let [call] = <[_; 1]>::try_from(command_invocations(piece, vocabulary)).ok()?;
    let first = program(piece.split_whitespace().next()?);

    let (cwd, argv) = match first {
        "ln" if call.program == "ln" => (dir.to_path_buf(), call.args.as_slice()),
        "overbridge" | "ob" | "ws" => wrapped(piece, &call, scope, dir)?,
        // an unwrapped `bash -c '...'` may `cd` first
        _ => return None,
    };

    place(&parse(argv)?, scope, &cwd)
}

/// The program a word names, unquoted and without its folder.
fn program(word: &str) -> &str {
    let bare = word.trim_matches(['"', '\'']);

    bare.rsplit_once('/').map_or(bare, |(_, name)| name)
}

/// The folder and argv of an `ln` run through `shell` or `request`.
fn wrapped<'a>(
    piece: &str,
    call: &'a Invocation,
    scope: &Scope<'_>,
    dir: &Path,
) -> Option<(PathBuf, &'a [String])> {
    // `overbridge shell` is read as the command it runs, `request` is not
    let argv = if call.program == "ln" {
        // a wrapper such as `env -C` may change folders before `ln`
        let mut after = piece.split_whitespace().skip_while(|word| *word != "--");

        (after.nth(1).map(program) == Some("ln")).then_some(call.args.as_slice())?
    } else {
        let split = call.args.iter().position(|arg| arg == "--")?;
        let (inner, argv) = call.args.get(split.checked_add(1)?..)?.split_first()?;

        (program(inner) == "ln").then_some(argv)?
    };
    let own: Vec<&str> = piece
        .split_whitespace()
        .skip(1)
        .take_while(|word| *word != "--")
        .map(|word| word.trim_matches(['"', '\'']))
        .collect();
    // as the CLI reads it: `--flag value` or `--flag=value`, the last one winning
    let value = |flag: &str| {
        own.iter().enumerate().rev().find_map(|(at, word)| {
            let rest = word.strip_prefix(flag)?;

            if rest.is_empty() {
                own.get(at.checked_add(1)?).copied()
            } else {
                rest.strip_prefix('=')
                    .map(|attached| attached.trim_matches(['"', '\'']))
            }
        })
    };
    let cwd = match (own.first()?, own.get(1)) {
        (&"shell", Some(repo)) if !repo.starts_with('-') => {
            let worktree = scope.ws_path.join(repo);

            value("--dir").map_or_else(|| worktree.clone(), |sub| scope.expand_in(&worktree, sub))
        }
        (&"request", _) => {
            value("--cwd").map_or_else(|| dir.to_path_buf(), |sub| scope.expand_in(dir, sub))
        }
        _ => return None,
    };

    Some((cwd, argv))
}

fn parse(words_of_ln: &[String]) -> Option<Args<'_>> {
    let mut args = Args::default();
    let mut words = words_of_ln.iter().map(String::as_str);

    while let Some(word) = words.next() {
        if word == "--" {
            args.operands.extend(words.by_ref());
        } else if let Some(option) = word.strip_prefix("--") {
            long(&mut args, option, &mut words)?;
        } else if let Some(cluster) = word.strip_prefix('-').filter(|rest| !rest.is_empty()) {
            short(&mut args, cluster, &mut words);
        } else {
            args.operands.push(word);
        }
    }

    // `-r` reads the target from the working directory and writes the relative form itself
    (args.has('s') && !args.has('r')).then_some(args)
}

/// The long options of GNU `ln`, which also takes any unambiguous start of one.
const LONG: [&str; 14] = [
    "backup",
    "directory",
    "force",
    "help",
    "interactive",
    "logical",
    "no-dereference",
    "no-target-directory",
    "physical",
    "relative",
    "suffix",
    "symbolic",
    "target-directory",
    "verbose",
];

/// `None` for a name `ln` would refuse.
fn long<'a>(
    args: &mut Args<'a>,
    option: &'a str,
    words: &mut impl Iterator<Item = &'a str>,
) -> Option<()> {
    let (start, value) = option
        .split_once('=')
        .map_or((option, None), |(start, value)| (start, Some(value)));
    let mut matching = LONG.iter().filter(|name| name.starts_with(start));
    let (Some(name), None) = (matching.next(), matching.next()) else {
        return None;
    };

    match *name {
        "target-directory" => args.into = value.or_else(|| words.next()),
        "suffix" if value.is_none() => {
            words.next();
        }
        "symbolic" => args.flags.push('s'),
        "relative" => args.flags.push('r'),
        "no-target-directory" => args.flags.push('T'),
        "no-dereference" => args.flags.push('n'),
        _ => {}
    }
    Some(())
}

fn short<'a>(args: &mut Args<'a>, cluster: &'a str, words: &mut impl Iterator<Item = &'a str>) {
    // `-t` and `-S` take the rest of the cluster, or the next word
    let (flags, valued) = cluster
        .find(['t', 'S'])
        .and_then(|at| cluster.split_at_checked(at))
        .unwrap_or((cluster, ""));
    args.flags.push_str(flags);

    let mut rest = valued.chars();
    let Some(taker) = rest.next() else { return };
    let value = Some(rest.as_str())
        .filter(|attached| !attached.is_empty())
        .or_else(|| words.next());

    if taker == 't' {
        args.into = value;
    }
}

fn place(args: &Args<'_>, scope: &Scope<'_>, cwd: &Path) -> Option<Links> {
    let (place, from, targets) = if let Some(into) = args.into {
        let folder = scope.expand_in(cwd, into);

        (folder.clone(), folder, args.operands.as_slice())
    } else {
        match args.operands.as_slice() {
            [] => return None,
            [_] => (
                cwd.to_path_buf(),
                cwd.to_path_buf(),
                args.operands.as_slice(),
            ),
            [targets @ .., last] => {
                let link = scope.expand_in(cwd, last);
                let linked_dir = args.has('n') && named_in(&scope.ctx.home, cwd, last).is_symlink();
                let into = targets.len() > 1
                    || (!args.has('T') && !linked_dir && (last.ends_with('/') || link.is_dir()));
                let from = if into {
                    link.clone()
                } else {
                    let parent = Path::new(last).parent()?.to_str()?;

                    scope.expand_in(cwd, parent)
                };

                (link, from, targets)
            }
        }
    };

    Some(Links {
        place,
        from,
        targets: targets
            .iter()
            .filter(|target| !target.starts_with(['/', '~']))
            .map(|target| (*target).to_owned())
            .collect(),
    })
}
