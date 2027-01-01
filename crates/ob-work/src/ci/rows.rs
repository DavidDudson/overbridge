//! A PR's checks as `ci` reads them: the server's shared read when it can answer, else `gh pr checks`.

use ob_forge::{CheckRow, Forge};
use serde_json::{Value, json};

use super::Unreadable;
use crate::pr_checks::{View, parse_reply};
use crate::pr_target::Target;
use ob_ghcli::GhOut;

/// The PR's checks. `served` is the server's answer to `GET /pr-checks`; `gh` runs `gh <args>` in the PR's worktree.
pub(super) fn read_rows(
    forge: Forge,
    target: &Target,
    served: Option<&(u16, String)>,
    gh: &dyn Fn(&[&str]) -> GhOut,
) -> Result<Vec<CheckRow>, Unreadable> {
    if let (Some(head), Some((200, body))) = (target.head.as_deref(), served)
        && let Some(reply) = parse_reply(body)
        && let View::Found(view) = &reply.view
    {
        return Ok((forge.check_report)(view, head).0);
    }
    let number = target.pr.to_string();
    // `gh pr checks` exits 8 while checks are pending, but still prints the rows
    let out = gh(&["pr", "checks", &number, "--json", "name,state,bucket,link"]);

    if out.stdout.is_empty() {
        return Err(Unreadable(if out.stderr.is_empty() {
            format!(
                "gh pr checks exited {} with no output",
                out.code
                    .map_or_else(|| "null".to_owned(), |code| code.to_string())
            )
        } else {
            out.stderr
        }));
    }
    let Ok(parsed) = serde_json::from_str::<Value>(&out.stdout) else {
        return Err(Unreadable(
            "gh pr checks printed something that is not JSON".to_owned(),
        ));
    };
    let Some(list) = parsed.as_array() else {
        return Err(Unreadable("gh pr checks did not print a list".to_owned()));
    };
    let Ok(mut rows) = list
        .iter()
        .map(|row| serde_json::from_value::<CheckRow>(row.clone()))
        .collect::<Result<Vec<_>, _>>()
    else {
        return Err(Unreadable(
            "gh pr checks printed something that is not JSON".to_owned(),
        ));
    };
    let Some(head) = target.head.as_deref() else {
        return Ok(rows);
    };
    // the served path rejects checks of another commit; so must this one, or a wait for HEAD B passes on A's green checks
    let view = gh(&[
        "pr",
        "view",
        &number,
        "--json",
        "headRefOid",
        "--jq",
        ".headRefOid",
    ]);
    let remote = view.stdout.trim();

    if !view.ok || remote.is_empty() {
        return Err(Unreadable(if view.stderr.is_empty() {
            "gh pr view could not read the PR head, so the checks cannot be tied to this commit"
                .to_owned()
        } else {
            view.stderr
        }));
    }
    rows.extend((forge.check_report)(&json!({"headRefOid": remote}), head).0);

    Ok(rows)
}
