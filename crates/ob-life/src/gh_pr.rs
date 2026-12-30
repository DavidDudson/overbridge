//! `gh pr <create|edit|ready|merge> [--in <repo>] ...`: the real `gh pr` in the repo's worktree, metered. A write
//! drops what the server's cache holds, and a new PR is recorded against the workspace.

use std::path::{Path, PathBuf};
use std::time::Duration;

use ob_gh::{GhCall, GhProcess, RateGate, system_clock};
use ob_guard::gh_write::{Write, pr_write, takes_value};
use ob_ids::GithubRepo;
use ob_stacks::worktree_path;

use crate::Ctx;
use crate::failure::Failure;
use crate::hosted::SessionApi as _;
use crate::pr_record;
use crate::state::{read_state_value, repo_names, require_ws, workspace};

/// A merge waits on GitHub, and a create may push first.
const LIMIT: Duration = Duration::from_secs(600);
const GIT_LIMIT: Duration = Duration::from_secs(10);
/// The words for `gh`, and the repo `--in` names.
fn split_in(verb: &str, words: &[&str]) -> Result<(Vec<String>, Option<String>), Failure> {
    let mut kept = vec!["pr".to_owned(), verb.to_owned()];
    let mut named = None;
    let mut rest = words.iter();
    while let Some(&word) = rest.next() {
        if word == "--in" {
            let repo = rest
                .next()
                .ok_or_else(|| Failure::say("--in needs a repo name"))?;
            named = Some((*repo).to_owned());
        } else if let Some(repo) = word.strip_prefix("--in=") {
            named = Some(repo.to_owned());
        } else {
            kept.push(word.to_owned());
            if takes_value(verb, word) {
                kept.extend(rest.next().map(|value| (*value).to_owned()));
            }
        }
    }

    Ok((kept, named))
}

fn reads_stdin(words: &[String]) -> bool {
    words
        .iter()
        .any(|word| matches!(word.as_str(), "--body-file=-" | "-F-" | "-F=-"))
        || words.windows(2).any(|pair| {
            matches!(pair, [flag, value] if (flag == "--body-file" || flag == "-F") && value == "-")
        })
}

/// `gh` may run in another folder than the caller's, so the files it is told to read are made absolute.
fn absolute_files(verb: &str, words: Vec<String>, from: &Path) -> Vec<String> {
    let at = |file: &str| match file {
        "-" => file.to_owned(),
        _ => from.join(file).to_string_lossy().into_owned(),
    };
    let names_file = |flag: &str| matches!(flag, "-F" | "--body-file" | "--recover");

    words
        .into_iter()
        .scan(None, |value_of, word| {
            if let Some(file) = value_of.take() {
                return Some(if file { at(&word) } else { word });
            }
            *value_of = takes_value(verb, &word).then(|| names_file(&word));
            let joined = ["--body-file=", "--recover=", "-F=", "-F"]
                .iter()
                .find_map(|flag| {
                    word.strip_prefix(flag)
                        .filter(|file| !file.is_empty())
                        .map(|file| format!("{flag}{}", at(file)))
                });

            Some(joined.unwrap_or(word))
        })
        .collect()
}

/// The words that are not another flag's value.
fn unclaimed(words: &[String]) -> impl Iterator<Item = (usize, &str)> {
    let verb = words.get(1).map_or("", String::as_str);

    words
        .iter()
        .enumerate()
        .scan(false, move |value, (at, word)| {
            let is_value = std::mem::replace(value, false);
            *value = !is_value && takes_value(verb, word);

            Some((!is_value).then_some((at, word.as_str())))
        })
        .flatten()
}

/// The repo `-R` points `gh` at.
fn repo_flag(words: &[String]) -> Option<&str> {
    unclaimed(words).find_map(|(at, word)| match word {
        "-R" | "--repo" => words.get(at.saturating_add(1)).map(String::as_str),
        other => other.strip_prefix("--repo=").or_else(|| {
            other
                .strip_prefix("-R")
                .map(|slug| slug.trim_start_matches('='))
        }),
    })
}

/// The repo of a PR named by its URL, which `gh` puts before `-R` and the folder's origin.
fn url_repo(words: &[String]) -> Option<String> {
    unclaimed(words).find_map(|(_, word)| {
        let (slug, _) = word
            .strip_prefix("https://github.com/")?
            .split_once("/pull/")?;

        Some(slug.to_owned())
    })
}

fn invalidate_path(slug: &str, ws: Option<&str>, write: &Write) -> String {
    let numbers: Vec<String> = write.numbers.iter().map(u64::to_string).collect();
    let numbers = if write.wide || numbers.is_empty() {
        String::new()
    } else {
        format!("&numbers={}", numbers.join(","))
    };

    // `ws` also refreshes the workspace's card
    let ws = ws.map_or_else(String::new, |ws| format!("&ws={ws}"));

    format!("/gh/invalidate?repo={slug}{ws}{numbers}")
}

/// Where `gh` runs, and the workspace and repo that is: `--in`, else the worktree the caller is in, else the
/// workspace's only repo.
fn target(
    ctx: &Ctx<'_>,
    named: Option<&str>,
) -> Result<(PathBuf, Option<(String, String)>), Failure> {
    let here = ctx.env.cwd.clone();

    if ctx.env.name.is_none() && named.is_none() {
        return Ok((here, None));
    }
    let ws = require_ws(ctx, None)?;
    let mut state = read_state_value(ctx)?.ok_or(Failure::Fallback)?;
    let repos = repo_names(workspace(&mut state, &ws)?)?;
    let tree = |repo: &str| worktree_path(&ctx.env.root, &ws, repo);
    let inside = || repos.iter().find(|repo| here.starts_with(tree(repo)));
    let repo = match named {
        Some(name) => Some(
            repos
                .iter()
                .find(|repo| *repo == name)
                .ok_or_else(|| Failure::say(format!("workspace {ws} holds no repo '{name}'")))?,
        ),
        None => inside().or(match repos.as_slice() {
            [only] => Some(only),
            _ => None,
        }),
    };
    let Some(repo) = repo else {
        return Err(Failure::say("name the repo with --in <repo>"));
    };
    let dir = if here.starts_with(tree(repo)) {
        here
    } else {
        tree(repo)
    };

    Ok((dir, Some((ws.clone(), repo.clone()))))
}

fn slug_of(dir: &Path) -> Option<String> {
    ob_git::git_text(dir, &["remote", "get-url", "origin"], GIT_LIMIT)?
        .trim()
        .parse::<GithubRepo>()
        .ok()
        .map(|repo| repo.to_string())
}

pub(crate) fn run(ctx: &mut Ctx<'_>, args: &[&str]) -> Result<i32, Failure> {
    let Some((&verb @ ("create" | "edit" | "ready" | "merge"), rest)) = args.split_first() else {
        return Err(Failure::say(
            "usage: overbridge gh pr <create|edit|ready|merge> [--in <repo>] [gh pr arguments]",
        ));
    };
    let (words, named) = split_in(verb, rest)?;
    let (dir, held) = target(ctx, named.as_deref())?;

    if let Some(hold) = RateGate::for_process(system_clock())
        .hold(0)
        .filter(|hold| hold.hard)
    {
        return Err(Failure::say(hold.reason));
    }
    let words = absolute_files(verb, words, &ctx.env.cwd);
    let input = reads_stdin(&words).then(|| (ctx.stdin)());
    let line: Vec<&str> = words.iter().map(String::as_str).collect();
    ob_work::private::gh(&ctx.env.root, &line, &dir, input.as_deref()).map_err(Failure::say)?;
    let path = (ctx.var)("PATH");
    let call = GhCall::new(&words, LIMIT)
        .in_dir(&dir)
        .with_path(path.as_deref())
        .with_input(input.as_deref());
    let done = GhProcess::default().run_bytes(&call);

    // a failed write may still have changed something
    let slug = url_repo(&words)
        .or_else(|| repo_flag(&words).map(str::to_owned))
        .or_else(|| slug_of(&dir));
    if let (Some(obd), Some(slug), Some(write)) = (ctx.obd, slug, pr_write(&words)) {
        drop(obd.call(
            "POST",
            &invalidate_path(&slug, held.as_ref().map(|(ws, _)| ws.as_str()), &write),
            None,
        ));
    }
    let done = done.map_err(|err| Failure::say(err.to_string()))?;
    let wrote = ctx
        .out
        .write_all(&done.stdout)
        .and_then(|()| ctx.err.write_all(&done.stderr));
    let code = done.code.unwrap_or(1);

    if code == 0
        && verb == "create"
        && let Some((ws, repo)) = &held
        && let Err(failure) = pr_record::run(ctx, &[repo, "--ws", ws])
    {
        let why = match failure {
            Failure::Message(why) => why,
            Failure::Reported | Failure::Fallback => "the workspace state was not read".to_owned(),
        };
        drop(writeln!(
            ctx.err,
            "overbridge: the PR is open but not recorded: {why}. Run `overbridge pr {repo}`"
        ));
    }

    Ok(if wrote.is_ok() { code } else { 1 })
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;
    use rstest::rstest;

    use super::*;

    fn owned(words: &[&str]) -> Vec<String> {
        words.iter().map(|word| (*word).to_owned()).collect()
    }

    #[rstest]
    #[case::named("create", &["--in", "app", "--fill"], &["pr", "create", "--fill"], Some("app"))]
    #[case::joined("ready", &["12", "--in=app"], &["pr", "ready", "12"], Some("app"))]
    #[case::a_value("create", &["--title", "--in"], &["pr", "create", "--title", "--in"], None)]
    #[case::merge_flag("merge", &["-m", "--in", "app"], &["pr", "merge", "-m"], Some("app"))]
    fn takes_its_own_flag(
        #[case] verb: &str,
        #[case] words: &[&str],
        #[case] kept: &[&str],
        #[case] named: Option<&str>,
    ) {
        let (got, repo) = split_in(verb, words).ok().unwrap();

        assert_eq!((got, repo.as_deref()), (owned(kept), named));
    }

    #[rstest]
    #[case::separate("pr merge -R o/r 1", Some("o/r"))]
    #[case::equals("pr merge -R=o/r 1", Some("o/r"))]
    #[case::a_title("pr edit --title -Rother/x --repo o/r", Some("o/r"))]
    #[case::url("pr merge -R a/b https://github.com/o/r/pull/12", Some("o/r"))]
    #[case::url_in_a_body("pr edit --body https://github.com/o/r/pull/5", None)]
    fn names_the_repo_the_write_goes_to(#[case] line: &str, #[case] want: Option<&str>) {
        let words: Vec<String> = line.split(' ').map(str::to_owned).collect();
        let got = url_repo(&words).or_else(|| repo_flag(&words).map(str::to_owned));

        assert_eq!(got.as_deref(), want);
    }

    #[rstest]
    #[case::equals(&["-F=-"], true)]
    #[case::joined(&["-F-"], true)]
    #[case::pair(&["--body-file", "-"], true)]
    #[case::file(&["-F", "pr.md"], false)]
    fn forwards_stdin_for_a_body_read_from_it(#[case] words: &[&str], #[case] want: bool) {
        assert_eq!(reads_stdin(&owned(words)), want);
    }

    #[rstest]
    #[case::numbered("pr merge 12 --squash", "/gh/invalidate?repo=o/r&ws=w&numbers=12")]
    #[case::current_branch("pr ready", "/gh/invalidate?repo=o/r&ws=w")]
    #[case::number_in_a_title("pr edit --title 2026 12", "/gh/invalidate?repo=o/r&ws=w&numbers=12")]
    #[case::url_in_a_body(
        "pr edit --body https://github.com/o/r/issues/5",
        "/gh/invalidate?repo=o/r&ws=w"
    )]
    #[case::rebase_flag("pr merge -r 12", "/gh/invalidate?repo=o/r&ws=w&numbers=12")]
    #[case::created("pr create --fill", "/gh/invalidate?repo=o/r&ws=w")]
    fn drops_what_the_write_changed(#[case] line: &str, #[case] want: &str) {
        let words: Vec<String> = line.split(' ').map(str::to_owned).collect();
        let got = pr_write(&words).map(|write| invalidate_path("o/r", Some("w"), &write));

        assert_eq!(got.as_deref(), Some(want));
    }

    #[rstest]
    #[case::pair(&["--body-file", "pr.md"], &["--body-file", "/c/pr.md"])]
    #[case::joined(&["--body-file=pr.md", "-Fn.md"], &["--body-file=/c/pr.md", "-F/c/n.md"])]
    #[case::equals(&["-F=pr.md", "-F=-"], &["-F=/c/pr.md", "-F=-"])]
    #[case::a_body_that_looks_joined(&["--body", "-Fixes it"], &["--body", "-Fixes it"])]
    #[case::stdin_and_rooted(&["-F", "-", "--recover", "/r"], &["-F", "-", "--recover", "/r"])]
    fn reads_files_from_the_callers_folder(#[case] words: &[&str], #[case] want: &[&str]) {
        assert_eq!(
            absolute_files("create", owned(words), Path::new("/c")),
            owned(want)
        );
    }
}
