//! `gh pr <create|edit|ready|merge> [--in <repo>] ...`: the real `gh pr` in the repo's worktree, metered. A write
//! drops what the server's cache holds, and a new PR is recorded against the workspace. From the next major, a PR
//! is not opened, readied or merged while a finding of its head branch is undecided, or while review feedback, a
//! base conflict or a failing check blocks it.

use std::path::{Path, PathBuf};
use std::time::Duration;

use ob_forge::Forge;
use ob_ghcli::{GhCall, GhProcess, GhRunner as _, RateGate, system_clock};
use ob_guard::gh_write::{Write, pr_write, takes_value};
use ob_ids::GithubRepo;
use ob_prlist::Bots;
use ob_stacks::{current_branch, worktree_path};
use ob_work::Undecided;
use ob_work::ship_block::{self, At, GitTree, PR_FIELDS, ReadError, Reads};

use crate::Ctx;
use crate::failure::Failure;
use crate::hosted::SessionApi as _;
use crate::pr_record;
use crate::state::{read_state_value, record_in, repo_names, require_ws, workspace};

/// A merge waits on GitHub, and a create may push first.
const LIMIT: Duration = Duration::from_secs(600);
/// The words for `gh`, and the repo `--in` names.
pub(crate) fn split_in(
    verb: &str,
    words: &[&str],
) -> Result<(Vec<String>, Option<String>), Failure> {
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

/// The branch these words ship (`--head`, else the one checked out); none for `edit`, `--undo` or `--disable-auto`.
fn shipped_branch(words: &[String], checked_out: Option<String>) -> Option<String> {
    let takes_back = unclaimed(words).any(|(_, word)| matches!(word, "--undo" | "--disable-auto"));
    let head = unclaimed(words).find_map(|(at, word)| match word {
        "-H" | "--head" => words.get(at.saturating_add(1)).map(String::as_str),
        other => other.strip_prefix("--head=").or_else(|| {
            other
                .strip_prefix("-H")
                .map(|branch| branch.trim_start_matches('='))
        }),
    });
    let ships = !takes_back && words.get(1).is_some_and(|verb| verb != "edit");

    // `owner:branch` names a fork's branch
    ships.then(|| {
        head.map(|named| named.rsplit(':').next().unwrap_or(named).to_owned())
            .or(checked_out)
    })?
}

/// The `gh pr view` that names the head branch of the PR these words ready or merge, when they name one.
fn named_view(words: &[String]) -> Option<Vec<String>> {
    let verb = words.get(1)?;
    let takes_back = unclaimed(words).any(|(_, word)| matches!(word, "--undo" | "--disable-auto"));
    let (_, selector) = unclaimed(words)
        .skip(2)
        .find(|(_, word)| !word.starts_with('-'))?;
    let repo = repo_flag(words).map(|slug| ["-R", slug]);

    (!takes_back && matches!(verb.as_str(), "ready" | "merge")).then(|| {
        ["pr", "view", selector, "--json", "headRefName,number"]
            .into_iter()
            .chain(repo.into_iter().flatten())
            .map(str::to_owned)
            .collect()
    })
}

/// The head branch and number in that view's reply.
fn head_of(reply: &str) -> Option<(String, u64)> {
    let pr: serde_json::Value = serde_json::from_str(reply).ok()?;

    Some((
        pr.get("headRefName")?.as_str()?.to_owned(),
        pr.get("number")?.as_u64()?,
    ))
}

/// What is shipped: a PR the words name, else a branch of the workspace's own.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Shipped {
    Named { branch: String, number: u64 },
    Own(String),
}

impl Shipped {
    fn branch(&self) -> &str {
        match self {
            Self::Named { branch, .. } | Self::Own(branch) => branch,
        }
    }
}

/// Why these words may not run yet.
fn gate(
    next_major: bool,
    words: &[String],
    checked_out: impl FnOnce() -> Option<String>,
    view: impl FnOnce(&[String]) -> Result<String, String>,
    held: impl FnOnce(&Shipped) -> Result<Vec<Undecided>, Failure>,
) -> Result<Option<String>, Failure> {
    if !next_major {
        return Ok(None);
    }
    let shipped = match named_view(words) {
        Some(args) => {
            let read = view(&args)
                .and_then(|reply| head_of(&reply).ok_or_else(|| "gh named no branch".to_owned()));
            let (branch, number) = match read {
                Ok(found) => found,
                Err(why) => {
                    return Ok(Some(format!(
                        "could not read the head branch of that PR, so its findings cannot be checked: {why}"
                    )));
                }
            };

            Some(Shipped::Named { branch, number })
        }
        None => shipped_branch(words, checked_out()).map(Shipped::Own),
    };
    let Some(shipped) = shipped else {
        return Ok(None);
    };

    Ok(ob_work::refusal(shipped.branch(), &held(&shipped)?))
}

/// A review thread names the repo as GitHub does, which the registered name may differ from. A named PR may be
/// another workspace's, and `-R` may point it at another repo.
fn held_findings(
    ctx: &Ctx<'_>,
    dir: &Path,
    claim: Option<&(String, String)>,
    words: &[String],
    shipped: &Shipped,
) -> Result<Vec<Undecided>, Failure> {
    let elsewhere = url_repo(words).or_else(|| repo_flag(words).map(str::to_owned));
    let own = elsewhere.is_none();
    let slug = elsewhere.or_else(|| slug_of(dir));
    let remote = slug.as_deref().and_then(|slug| slug.rsplit('/').next());
    let registered: Vec<String> = ob_config::registry(&ctx.env.root)
        .into_iter()
        .filter(|(_, known)| {
            slug.as_deref()
                .is_some_and(|slug| known.eq_ignore_ascii_case(slug))
        })
        .map(|(name, _)| name)
        .collect();
    let names: Vec<&str> = claim
        .filter(|_| own)
        .map(|(_, repo)| repo.as_str())
        .into_iter()
        .chain(registered.iter().map(String::as_str))
        .chain(remote)
        .collect();
    let meta = ctx.env.root.join(".overbridge");

    Ok(match shipped {
        Shipped::Named { branch, number } => {
            ob_work::undecided_anywhere(&meta, &names, branch, Some(*number))
                .map_err(|fault| Failure::say(fault.to_string()))?
        }
        Shipped::Own(branch) => {
            let Some((ws, repo)) = claim else {
                return Ok(Vec::new());
            };
            let pr = read_state_value(ctx)?.and_then(|state| {
                record_in(&state, ws)?
                    .get("repos")?
                    .get(repo)?
                    .get("pr")?
                    .as_u64()
            });

            ob_work::undecided(&meta, ws, &names, branch, pr)
        }
    })
}

/// The base `create` names.
fn base_flag(words: &[String]) -> Option<&str> {
    unclaimed(words).find_map(|(at, word)| match word {
        "-B" | "--base" => words.get(at.saturating_add(1)).map(String::as_str),
        other => other.strip_prefix("--base=").or_else(|| {
            other
                .strip_prefix("-B")
                .map(|branch| branch.trim_start_matches('='))
        }),
    })
}

/// Why these words may not ship for the review feedback, conflicts or failing checks of what they ship.
/// `--undo`, `--disable-auto` and `edit` ship nothing. `heads` is the repo the worktree's origin is.
fn ship_hold(
    words: &[String],
    reads: Reads<'_>,
    (at, heads): (Option<&At>, Option<&str>),
    checked_out: impl FnOnce() -> Option<String>,
) -> Option<String> {
    let verb = words.get(1).map(String::as_str)?;
    let takes_back = unclaimed(words).any(|(_, word)| matches!(word, "--undo" | "--disable-auto"));

    if takes_back || !matches!(verb, "create" | "ready" | "merge") {
        return None;
    }
    let blockers = if verb == "create" {
        match (shipped_branch(words, checked_out()), at, heads) {
            (Some(branch), Some(at), Some(heads)) => {
                ship_block::branch_blockers(reads, at, heads, &branch, base_flag(words))
            }
            _ => return Some("could not tell which branch this ships, or where".to_owned()),
        }
    } else {
        let selector = unclaimed(words)
            .skip(2)
            .map(|(_, word)| word)
            .find(|word| !word.starts_with('-'))
            .map(str::to_owned)
            .or_else(checked_out);
        let Some(selector) = selector else {
            return Some("could not tell which PR this ships".to_owned());
        };
        let read = (reads.gh)(&[
            "pr", "view", &selector, "-R", reads.repo, "--json", PR_FIELDS,
        ])
        .and_then(|reply| {
            serde_json::from_str(&reply).map_err(|err| ReadError::Reply(err.to_string()))
        });

        match read {
            Ok(pr) => ship_block::pr_blockers(reads, at, &pr),
            Err(why) => return Some(format!("could not read that PR to check it: {why}")),
        }
    };

    ship_block::blocked(&blockers)
}

/// [`ship_hold`] over the real `gh` and `git`.
fn live_ship_hold(
    (bots, forge): (Bots, Forge),
    root: &Path,
    dir: &Path,
    words: &[String],
    path: Option<&str>,
) -> Option<String> {
    let gh = |args: &[&str]| {
        let call = GhCall::new(args, LIMIT).in_dir(dir).with_path(path);

        GhProcess::default()
            .run(&call)
            .map(|out| out.stdout)
            .map_err(|failure| ReadError::Gh(failure.to_string()))
    };
    // the repo `gh` itself picks, which in a fork is not the origin
    let slug = url_repo(words)
        .or_else(|| repo_flag(words).map(str::to_owned))
        .or_else(|| ship_block::base_repo(&gh));
    let Some(slug) = slug else {
        return Some("could not tell which repo this ships to".to_owned());
    };
    // a new PR's head is in the worktree, which the base repo's own clone lacks
    let creates = words.get(1).is_some_and(|verb| verb == "create");
    let at =
        ship_block::locate(&GitTree, root, Some(dir), &slug).filter(|at| !creates || at.dir == dir);
    let reads = Reads {
        bots,
        forge,
        gh: &gh,
        tree: &GitTree,
        repo: &slug,
    };

    ship_hold(words, reads, (at.as_ref(), slug_of(dir).as_deref()), || {
        current_branch(dir)
    })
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

pub(crate) fn invalidate_path(slug: &str, ws: Option<&str>, write: &Write) -> String {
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
pub(crate) fn target(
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

pub(crate) fn slug_of(dir: &Path) -> Option<String> {
    ob_git::Git::default()
        .remote_url(dir)?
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
    if verb == "merge"
        && !words.iter().any(|word| word == "--disable-auto")
        && held
            .as_ref()
            .is_some_and(|(ws, _)| ob_fs::has_workspace_draft(&ctx.env.meta(), ws))
    {
        return Err(Failure::say(ob_fs::DRAFT_HOLD));
    }
    let words = absolute_files(verb, words, &ctx.env.cwd);
    let path = (ctx.var)("PATH");

    if let Some(why) = gate(
        crate::next_major(ctx),
        &words,
        || current_branch(&dir),
        |args| {
            let call = GhCall::new(args, LIMIT)
                .in_dir(&dir)
                .with_path(path.as_deref());

            GhProcess::default()
                .run(&call)
                .map(|out| out.stdout)
                .map_err(|failure| failure.to_string())
        },
        |shipped| held_findings(ctx, &dir, held.as_ref(), &words, shipped),
    )? {
        return Err(Failure::say(why));
    }
    if crate::next_major(ctx)
        && let Some(why) = live_ship_hold(
            (ctx.bots, ctx.forge),
            &ctx.env.root,
            &dir,
            &words,
            path.as_deref(),
        )
    {
        return Err(Failure::say(why));
    }
    let input = reads_stdin(&words).then(|| (ctx.stdin)());
    let line: Vec<&str> = words.iter().map(String::as_str).collect();
    ob_work::private::gh(&ctx.env.root, &line, &dir, input.as_deref()).map_err(Failure::say)?;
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
    use ob_work::ship_block::Tree;

    /// Conflicts with every base; `git` is the process boundary.
    struct Conflicted;

    impl Tree for Conflicted {
        fn remote_of(&self, _: &Path, _: &str) -> Result<Option<String>, ReadError> {
            Ok(None)
        }

        fn conflicts(
            &self,
            _: &Path,
            _: Option<&str>,
            _: &str,
            _: &str,
        ) -> Result<bool, ReadError> {
            Ok(true)
        }

        fn remote_tip(&self, _: &Path, _: &str, _: &str) -> Result<Option<String>, ReadError> {
            Ok(None)
        }

        fn local_tip(&self, _: &Path, branch: &str) -> Result<String, ReadError> {
            Ok(branch.to_owned())
        }
    }

    #[rstest::rstest]
    #[case::create("pr create -B main", Some("conflicts with its base `main`"))]
    #[case::ready("pr ready 7", Some("conflicts with its base `main`"))]
    #[case::merge("pr merge --squash", Some("conflicts with its base `main`"))]
    #[case::undo("pr ready 7 --undo", None)]
    #[case::disarm("pr merge 7 --disable-auto", None)]
    #[case::edit("pr edit 7", None)]
    fn only_words_that_ship_are_blocked(#[case] line: &str, #[case] want: Option<&str>) {
        let words: Vec<String> = line.split(' ').map(str::to_owned).collect();
        let gh = |args: &[&str]| {
            Ok(if args.first() == Some(&"pr") {
                r#"{"number":7,"state":"OPEN","headRefOid":"abc","baseRefName":"main","statusCheckRollup":[]}"#
            } else {
                r#"{"data":{"repository":{"pullRequest":{"reviewThreads":{"pageInfo":{"hasNextPage":false},"nodes":[]}}}}}"#
            }
            .to_owned())
        };

        let reads = Reads {
            bots: crate::testkit_bots::BOTS,
            forge: ob_provider_github_run::FORGE,
            gh: &gh,
            tree: &Conflicted,
            repo: "o/r",
        };
        let at = At {
            dir: ".".into(),
            remote: "origin".to_owned(),
        };

        let said = ship_hold(&words, reads, (Some(&at), Some("o/r")), || {
            Some("feat".to_owned())
        });

        assert_eq!(
            said,
            want.map(|why| format!("not shipped: {why}. Fix this first; pushing a fix is allowed"))
        );
    }

    use pretty_assertions::assert_eq;
    use rstest::rstest;

    use super::*;

    fn owned(words: &[&str]) -> Vec<String> {
        words.iter().map(|word| (*word).to_owned()).collect()
    }

    #[rstest]
    #[case::opened(&["pr", "create", "--fill"], Some("here"))]
    #[case::head(&["pr", "create", "--head", "me:other"], Some("other"))]
    #[case::merged(&["pr", "merge", "12", "-s"], Some("here"))]
    #[case::edited(&["pr", "edit", "--title", "x"], None)]
    #[case::back_to_draft(&["pr", "ready", "--undo"], None)]
    fn ships_a_branch(#[case] words: &[&str], #[case] branch: Option<&str>) {
        assert_eq!(
            shipped_branch(&owned(words), Some("here".to_owned())).as_deref(),
            branch
        );
    }

    #[rstest]
    #[case::stable(false, "pr merge 12", None)]
    #[case::by_number(true, "pr merge 12 -s", Some("theirs has 1"))]
    #[case::by_url(true, "pr ready https://github.com/o/r/pull/12", Some("theirs has 1"))]
    #[case::by_branch(true, "pr merge --squash theirs", Some("theirs has 1"))]
    #[case::checked_out(true, "pr ready", Some("here has 1"))]
    #[case::created(true, "pr create --fill", Some("here has 1"))]
    #[case::back_to_draft(true, "pr ready 12 --undo", None)]
    fn refuses_the_branch_it_ships(
        #[case] next_major: bool,
        #[case] line: &str,
        #[case] want: Option<&str>,
    ) {
        let words: Vec<String> = line.split(' ').map(str::to_owned).collect();
        let found = Undecided {
            id: "a1b2c3d4".to_owned(),
            file: "a.rs".to_owned(),
            line: 3,
        };

        let got = gate(
            next_major,
            &words,
            || Some("here".to_owned()),
            |_| Ok(r#"{"headRefName":"theirs","number":12}"#.to_owned()),
            |_| Ok(vec![found]),
        )
        .ok()
        .unwrap();

        assert_eq!(
            got.as_deref()
                .and_then(|why| why.split(" undecided").next()),
            want
        );
    }

    #[test]
    fn a_named_pr_that_cannot_be_read_is_refused() {
        let words = owned(&["pr", "merge", "12"]);
        let got = gate(
            true,
            &words,
            || None,
            |_| Err("no such PR".to_owned()),
            |_| Ok(Vec::new()),
        )
        .ok()
        .unwrap();

        assert_eq!(got.map(|why| why.ends_with(": no such PR")), Some(true));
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
