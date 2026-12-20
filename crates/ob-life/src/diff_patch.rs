//! `overbridge diff patch <workspace> <repo> <stage|unstage|revert> --patch <text>`: one hunk of a workspace repo's diff, applied
//! with `git apply`. The daemon runs it for the `diff-patch` action, so a frontend never runs git itself.

use std::io::Write as _;
use std::time::Duration;

use ob_action::{DiffHost, PatchArgs, PatchKind, SystemGit};

use crate::Ctx;
use crate::failure::Failure;

const USAGE: &str =
    "usage: overbridge diff patch <workspace> <repo> <stage|unstage|revert> --patch <text>";

/// How long one `git` call may take.
const GIT_LIMIT: Duration = Duration::from_secs(10);

/// The largest patch: the action API's request body, halved for the escaping of the text.
const MAX_PATCH: usize = ob_action::BODY_MAX / 2;

fn kind_of(word: &str) -> Option<PatchKind> {
    match word {
        "stage" => Some(PatchKind::Stage),
        "unstage" => Some(PatchKind::Unstage),
        "revert" => Some(PatchKind::Revert),
        _unknown => None,
    }
}

/// The arguments of `words`, or none when they are not the usage.
fn parse(words: &[&str]) -> Option<PatchArgs> {
    let [ws, repo, kind, "--patch", patch] = words else {
        return None;
    };

    Some(PatchArgs {
        ws: (*ws).to_owned(),
        repo: (*repo).to_owned(),
        action: kind_of(kind)?,
        patch: (*patch).to_owned(),
    })
}

/// `overbridge diff patch`.
pub(crate) fn run(ctx: &mut Ctx<'_>, words: &[&str]) -> Result<(), Failure> {
    let args = parse(words).ok_or_else(|| Failure::say(USAGE))?;
    let host = DiffHost::new(ctx.env.root.clone(), SystemGit::new(GIT_LIMIT), MAX_PATCH);

    host.patch(&args)
        .map_err(|fault| Failure::say(fault.to_string()))?;
    drop(writeln!(ctx.out, "patched {}/{}", args.ws, args.repo));

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use pretty_assertions::assert_eq;

    #[test]
    fn the_words_are_a_workspace_a_repo_a_kind_and_the_patch() {
        assert_eq!(
            parse(&["w1", "app", "unstage", "--patch", "--- a/f\n"]),
            Some(PatchArgs {
                ws: "w1".to_owned(),
                repo: "app".to_owned(),
                action: PatchKind::Unstage,
                patch: "--- a/f\n".to_owned(),
            })
        );
        assert_eq!(parse(&["w1", "app", "squash", "--patch", "x"]), None);
        assert_eq!(parse(&["w1", "app", "stage", "x"]), None);
    }
}
