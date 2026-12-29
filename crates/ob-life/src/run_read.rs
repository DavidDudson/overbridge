//! The read of one workflow's runs: through obd's cached `gh api` read, with `gh` itself only when no server answers.

use ob_gh::{ApiOut, GhCall, GhProcess, GhRequest, GhRunner as _, parse_reply};
use ob_watch::{Runs, parse_runs};

use crate::Ctx;
use crate::cleanup::root_limits;
use crate::hosted::SessionApi as _;

/// A branch or tag as one query value.
fn encoded(text: &str) -> String {
    text.bytes()
        .map(|byte| {
            if byte.is_ascii_alphanumeric() || b"-_./".contains(&byte) {
                char::from(byte).to_string()
            } else {
                format!("%{byte:02X}")
            }
        })
        .collect()
}

/// `None` when the read failed, so nothing is known.
///
/// GitHub answers 404 for a repo the token lost too, so a workflow is missing only while `repo_reads`.
fn judged(out: &ApiOut, slug: &str, repo_reads: impl FnOnce() -> bool) -> Option<Runs> {
    if out.code == 0 {
        return parse_runs(&out.stdout, slug).map(Runs::Finished);
    }

    (out.stderr.contains("HTTP 404") && repo_reads()).then_some(Runs::NoWorkflow)
}

fn spawned(ctx: &Ctx<'_>, args: &[String]) -> Option<ApiOut> {
    let words: Vec<String> = std::iter::once("api".to_owned())
        .chain(args.iter().cloned())
        .collect();
    let path = (ctx.var)("PATH");
    let call = GhCall::new(&words, root_limits(&ctx.env.root).gh)
        .in_dir(&ctx.env.root)
        .with_path(path.as_deref());

    match GhProcess::default().run(&call) {
        Ok(out) => Some(ApiOut {
            code: 0,
            stdout: out.stdout,
            stderr: out.stderr,
        }),
        Err(fault) => fault.exit().map(|exit| ApiOut {
            code: 1,
            stdout: exit.stdout.clone(),
            stderr: exit.stderr.clone(),
        }),
    }
}

/// The newest finished runs of `workflow` of `slug` on `branch`.
pub(crate) fn read_runs(
    ctx: &Ctx<'_>,
    slug: &str,
    (workflow, branch): (&str, &str),
    fresh: bool,
) -> Option<Runs> {
    let out = api(
        ctx,
        format!(
            "repos/{slug}/actions/workflows/{workflow}/runs?branch={}&status=completed&per_page=20",
            encoded(branch)
        ),
        fresh,
    )?;

    judged(&out, slug, || {
        api(ctx, format!("repos/{slug}"), fresh).is_some_and(|repo| repo.code == 0)
    })
}

fn api(ctx: &Ctx<'_>, path: String, fresh: bool) -> Option<ApiOut> {
    let args = vec![path];
    let body = GhRequest::Api {
        args: args.clone(),
        fresh,
    }
    .to_body();
    let reply = ctx
        .obd
        .and_then(|api| api.call("POST", "/gh/read", Some(body.as_bytes())));
    match reply {
        Some(reply) if reply.status == 200 => {
            let parsed = parse_reply(&reply.body).ok()?;

            if parsed.direct {
                spawned(ctx, &args)
            } else {
                parsed.api
            }
        }
        // the server tried and could not: a second read would get past its rate gate
        Some(reply) if reply.status == 500 => None,
        _ => spawned(ctx, &args),
    }
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;

    use super::*;

    #[test]
    fn a_branch_is_sent_as_one_query_value() {
        assert_eq!(encoded("feat/a&b#c"), "feat/a%26b%23c");
    }

    #[test]
    fn only_a_404_from_a_readable_repo_says_the_workflow_is_missing() {
        let failed = |stderr: &str, repo_reads: bool| {
            let out = ApiOut {
                code: 1,
                stdout: String::new(),
                stderr: stderr.to_owned(),
            };

            judged(&out, "o/app", || repo_reads)
        };

        assert_eq!(
            failed("gh: Not Found (HTTP 404)", true),
            Some(Runs::NoWorkflow)
        );
        assert_eq!(failed("gh: Not Found (HTTP 404)", false), None);
        assert_eq!(failed("gh: Bad Gateway (HTTP 502)", true), None);
    }
}
