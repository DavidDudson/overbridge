//! Whether a merged PR's change is on the default branch. A PR merged into another branch lands only once that
//! branch's own PR, holding it, lands.

use std::path::Path;
use std::process::Command;
use std::time::Duration;

use ob_armada::{Fact, PrState};
use serde_json::Value;

use super::read::{Merge, carriers, merged};
use crate::Ctx;
use crate::add::get_repo;
use crate::cleanup::root_limits;
use crate::failure::Failure;
use crate::light_read;

/// The most branches followed from one PR.
const MAX_HOPS: usize = 8;
const GIT_LIMIT: Duration = Duration::from_mins(1);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Landing {
    Landed,
    /// A branch on the way may still carry it.
    Waiting,
    Stranded,
}

fn git(ctx: &Ctx<'_>, bare: &Path, args: &[&str]) -> Result<ob_spawn::Captured, Failure> {
    let mut command = Command::new("git");

    command.arg("-C").arg(bare).args(args);
    ob_spawn::capture(&mut command, root_limits(&ctx.env.root).gh)
        .map_err(|fault| Failure::say(fault.to_string()))
}

/// Whether `commit` is on the default branch itself. A stack merge leaves each layer's commit there while the
/// PR's base still names its parent branch.
fn on_default(ctx: &Ctx<'_>, bare: &Path, default: &str, commit: &str) -> Result<bool, Failure> {
    if !git(ctx, bare, &["fetch", "--quiet", "origin", default])?.success {
        return Err(Failure::say("git could not fetch the default branch"));
    }
    let remote = format!("refs/remotes/origin/{default}");

    Ok(git(ctx, bare, &["merge-base", "--is-ancestor", commit, &remote])?.success)
}

/// Whether the history of `head`, the head of PR `number`, holds `commit` or, after a rebase, its patch.
fn holds(
    ctx: &Ctx<'_>,
    bare: &Path,
    (number, head): (u64, &str),
    commit: &str,
) -> Result<bool, Failure> {
    let git = |args: &[&str]| git(ctx, bare, args);

    let failed =
        |what: &str| Failure::say(format!("git could not {what} for pull request #{number}"));

    if !git(&["cat-file", "-e", head])?.success {
        let reference = format!("refs/overbridge/pull/{number}");

        ob_git::fetch_pull_head(bare, number, &reference, ob_git::Hooks::Run, GIT_LIMIT)
            .map_err(|fault| Failure::say(fault.to_string()))?;
    }

    // a squash onto a branch deleted since is in no ref the clone fetches
    if !git(&["cat-file", "-e", commit])?.success
        && !git(&["fetch", "--quiet", "origin", commit])?.success
    {
        return Err(failed("fetch the merged commit"));
    }

    if git(&["merge-base", "--is-ancestor", commit, head])?.success {
        return Ok(true);
    }
    // a rebase of the branch rewrote the commit; `-` marks a patch `head` already has
    let parent = format!("{commit}^");

    let compared = git(&["cherry", head, commit, &parent])?;

    if !compared.success {
        return Err(failed("compare the patch"));
    }
    let listed = compared.stdout;

    Ok(!listed.is_empty() && listed.lines().all(|line| line.starts_with('-')))
}

/// Follow every branch PR that holds the change: it landed if any route's commit or base reaches the default branch.
fn trace(
    ctx: &Ctx<'_>,
    (slug, bare, default): (&str, &Path, &str),
    from: Merge,
) -> Result<Landing, Failure> {
    let mut routes = vec![from];
    let mut waiting = false;
    let mut unfetched = None;

    for _ in 0..MAX_HOPS {
        let Some(at) = routes.pop() else {
            break;
        };

        if at.base == default {
            return Ok(Landing::Landed);
        }
        match on_default(ctx, bare, default, &at.commit) {
            Ok(true) => return Ok(Landing::Landed),
            Ok(false) => {}
            Err(why) => unfetched = Some(why),
        }
        let repository = light_read::read(ctx, slug, (&[], std::slice::from_ref(&at.base)), false)
            .map_err(|why| Failure::say(format!("could not read {slug}: {why}")))?;
        let (unsure, found) = carriers(&repository);

        waiting |= unsure;
        for carrier in found {
            if holds(ctx, bare, (carrier.number, &carrier.head), &at.commit)? {
                routes.push(carrier.merge);
            }
        }
    }

    if let Some(why) = unfetched {
        return Err(why);
    }

    Ok(if waiting || !routes.is_empty() {
        Landing::Waiting
    } else {
        Landing::Stranded
    })
}

/// What a pass learned of `repo`, and what it could not tell.
pub(super) type Checked = (Vec<(String, Fact)>, Vec<String>);

/// Rewrite each merged fact of `repo` whose change is not on the default branch. One whose reply does not say
/// where it merged is dropped, to be read again.
pub(super) fn check(
    ctx: &Ctx<'_>,
    (repo, slug): (&str, &str),
    repository: &Value,
    facts: Vec<(String, Fact)>,
) -> Result<Checked, Failure> {
    let is_merged = |fact: &Fact| {
        matches!(
            fact,
            Fact::Pr {
                state: PrState::Merged,
                ..
            }
        )
    };

    if !facts.iter().any(|(_, fact)| is_merged(fact)) {
        return Ok((facts, Vec::new()));
    }
    let spec = get_repo(ctx, repo)?;
    let default = ob_git::default_branch(&ctx.env.root, &spec, GIT_LIMIT)
        .map_err(|fault| Failure::say(fault.to_string()))?;
    let bare = ob_git::bare_path(&ctx.env.root, repo);
    let mut checked = Vec::with_capacity(facts.len());
    let mut unread = Vec::new();

    for (key, fact) in facts {
        let Fact::Pr {
            number,
            state: PrState::Merged,
            head,
        } = fact
        else {
            checked.push((key, fact));
            continue;
        };
        let Some(went) = merged(repository, number) else {
            continue;
        };
        let into = went.base.clone();
        // one unreadable landing waits; it does not stop the rest of the pass
        let landing = match trace(ctx, (slug, &bare, &default), went) {
            Ok(landing) => landing,
            Err(Failure::Message(why)) => {
                unread.push(format!("{key}: cannot tell whether it landed: {why}"));
                Landing::Waiting
            }
            Err(fault) => return Err(fault),
        };
        let stranded = match landing {
            Landing::Landed => {
                checked.push((
                    key,
                    Fact::Pr {
                        number,
                        state: PrState::Merged,
                        head,
                    },
                ));
                continue;
            }
            Landing::Waiting => false,
            Landing::Stranded => true,
        };

        checked.push((
            key,
            Fact::Aside {
                number,
                head,
                base: into,
                stranded,
            },
        ));
    }

    Ok((checked, unread))
}
