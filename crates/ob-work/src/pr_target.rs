//! The PR a `pr <sub>` command reads (`[<repo>] [--pr <n>] [--ws <name>]` and the claim), shared by `pr checks`, `context` and `status`.

use std::path::PathBuf;

use ob_cli::{Env, Git};

use crate::gh::{claims, slug_of_dir};
use crate::git::run as git_out;

/// The PR to read and where its worktree is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Target {
    pub slug: String,
    pub pr: u64,
    pub dir: PathBuf,
    /// The local HEAD, when the PR is the one this worktree's branch holds.
    pub head: Option<String>,
}

/// Why the arguments or the claim cannot name a PR: the words printed after `overbridge: `.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Refusal(pub(crate) String);

impl Refusal {
    pub(crate) fn new(message: impl Into<String>) -> Self {
        Self(message.into())
    }
}

/// The command line of a `pr <sub>` command: the repo, `--pr`, `--ws` and the switches it takes.
#[derive(Debug, Default, PartialEq, Eq)]
pub(crate) struct Flags {
    pub(crate) repo: Option<String>,
    pub(crate) pr: Option<String>,
    pub(crate) ws: Option<String>,
    /// The boolean switches that were given, as named (`--fresh`).
    pub(crate) switches: Vec<String>,
    /// The other options that take a value, as given (`--check`, `name`), later ones last.
    pub(crate) valued: Vec<(String, String)>,
    /// Words after the first one (the repo): a command that takes one word refuses these.
    pub(crate) surplus: usize,
}

impl Flags {
    /// Whether the switch `name` (`--fresh`) was given.
    pub(crate) fn has(&self, name: &str) -> bool {
        self.switches.iter().any(|given| given == name)
    }

    /// The value of the option `name` (`--check`): the last one given.
    pub(crate) fn value(&self, name: &str) -> Option<&str> {
        self.valued
            .iter()
            .rev()
            .find(|(given, _)| given == name)
            .map(|(_, value)| value.as_str())
    }
}

/// The flags of `args`; `switches` are the boolean flags the command takes besides `--pr` and `--ws`.
pub(crate) fn parse_flags(args: &[&str], switches: &[&str]) -> Result<Flags, Refusal> {
    parse_with(args, switches, &[])
}

/// [`parse_flags`] for a command that also takes the options `valued` (`--check <name>`).
pub(crate) fn parse_with(
    args: &[&str],
    switches: &[&str],
    valued: &[&str],
) -> Result<Flags, Refusal> {
    let mut flags = Flags::default();
    let mut rest = args.iter().copied();

    while let Some(word) = rest.next() {
        let (name, inline) = match word.split_once('=') {
            Some((name, value)) if name.starts_with("--") => (name, Some(value.to_owned())),
            _ => (word, None),
        };

        match name {
            "--pr" | "--ws" => {
                let value = inline
                    .or_else(|| rest.next().map(str::to_owned))
                    .ok_or_else(|| {
                        Refusal::new(format!("Option '{name} <value>' argument missing"))
                    })?;

                if name == "--pr" {
                    flags.pr = Some(value);
                } else {
                    flags.ws = Some(value);
                }
            }
            _ if valued.contains(&name) => {
                let value = inline
                    .or_else(|| rest.next().map(str::to_owned))
                    .ok_or_else(|| {
                        Refusal::new(format!("Option '{name} <value>' argument missing"))
                    })?;

                flags.valued.push((name.to_owned(), value));
            }
            _ if switches.contains(&name) && inline.is_none() => {
                flags.switches.push(name.to_owned());
            }
            _ if name.starts_with('-') && name.len() > 1 => {
                return Err(Refusal::new(format!("Unknown option '{name}'")));
            }
            _ if flags.repo.is_none() => flags.repo = Some(word.to_owned()),
            _ => flags.surplus = flags.surplus.saturating_add(1),
        }
    }

    Ok(flags)
}

/// The PR to read: the named repo of the workspace (or its only one with a PR) and its HEAD when the claim holds it.
pub(crate) fn resolve(env: &Env, git: &dyn Git, flags: &Flags) -> Result<Target, Refusal> {
    let ws = flags.ws.as_deref().or(env.name.as_deref()).ok_or_else(|| {
        Refusal::new("not inside a workspace. Either cd into one or pass --ws <name>")
    })?;
    let all = claims(env, ws)
        .map_err(|why| Refusal::new(why.to_string()))?
        .ok_or_else(|| Refusal::new(format!("no workspace '{ws}'")))?;
    let candidates: Vec<_> = all
        .iter()
        .filter(|(name, _, pr)| match (&flags.repo, &flags.pr) {
            (Some(repo), _) => name == repo,
            (None, Some(_)) => true,
            (None, None) => pr.is_some(),
        })
        .collect();
    let [(name, branch, claimed)] = candidates.as_slice() else {
        return Err(Refusal::new(flags.repo.as_ref().map_or_else(
            || {
                format!(
                    "{ws} has {} candidate repos. Name one: overbridge pr checks <repo>",
                    candidates.len()
                )
            },
            |repo| format!("{repo} is not in {ws}"),
        )));
    };
    let pr = flags
        .pr
        .as_ref()
        .map_or(*claimed, |text| text.parse::<u64>().ok())
        .filter(|number| *number > 0)
        .ok_or_else(|| {
            Refusal::new(flags.pr.as_ref().map_or_else(
                || {
                    format!(
                        "{ws}/{name} has no PR recorded. Run overbridge pr {name}, or pass --pr <number>"
                    )
                },
                |text| format!("--pr takes a PR number, not '{text}'"),
            ))
        })?;
    let dir = env.root.join(ws).join(name);
    let slug = slug_of_dir(&dir)
        .ok_or_else(|| Refusal::new(format!("{name}'s origin is not a GitHub repo")))?;
    // on a stack HEAD can sit on another layer until `overbridge pr` moves the claim, so HEAD counts only on the claimed branch
    let head = (Some(pr) == *claimed
        && branch.as_deref().is_some_and(|held| git.head(&dir) == held))
    .then(|| git_out(&dir, &["rev-parse", "HEAD"]))
    .flatten()
    .filter(|sha| !sha.is_empty());

    Ok(Target {
        slug,
        pr,
        dir,
        head,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use pretty_assertions::assert_eq;
    use rstest::rstest;

    #[rstest]
    #[case(&["app"], Ok(Flags { repo: Some("app".into()), ..Flags::default() }))]
    #[case(&["--pr", "7", "--ws=w"], Ok(Flags { pr: Some("7".into()), ws: Some("w".into()), ..Flags::default() }))]
    #[case(&["app", "--fresh"], Ok(Flags { repo: Some("app".into()), switches: vec!["--fresh".into()], ..Flags::default() }))]
    #[case(&["--pr"], Err(Refusal::new("Option '--pr <value>' argument missing")))]
    #[case(&["--bad"], Err(Refusal::new("Unknown option '--bad'")))]
    fn flags(#[case] args: &[&str], #[case] want: Result<Flags, Refusal>) {
        assert_eq!(parse_flags(args, &["--fresh"]), want);
    }

    #[test]
    fn a_switch_is_found_by_name() {
        let given = parse_flags(&["--full"], &["--fresh", "--full"]).unwrap_or_default();

        assert_eq!((given.has("--full"), given.has("--fresh")), (true, false));
    }
}
