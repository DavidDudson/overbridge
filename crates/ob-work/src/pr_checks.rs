//! `overbridge pr checks [<repo>] [--pr <n>] [--ws <name>]`.
//!
//! A PR's checks as `gh pr checks --json name,state,bucket,link` prints them, from the server's shared PR
//! batch, so polling agents cost one batched read per repo per TTL.
//!
//! A PR this worktree does not hold, a missing server and a PR the batch cut short are read with `gh pr
//! checks`.

use std::io::Write;
use std::path::Path;
use std::process::{Command, Stdio};
use std::time::Duration;

use ob_cli::{Env, Git};
use ob_gh::{CheckRow, Context, bucket_of, newest_per_name, row_of};
use serde_json::Value;

use crate::pr_target::{Refusal, Target, parse_flags, resolve};
use crate::{Exit, Io, Server};

/// How long `gh pr checks` may run before it is killed and read as failed.
const GH_LIMIT: Duration = Duration::from_secs(60);

/// What the server's `GET /pr-checks` says about the PR.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum View {
    /// The reply has no `view`: the batch cut the PR short.
    Absent,
    /// GitHub has no such PR.
    Missing,
    /// The PR's view as the batch holds it.
    Found(Value),
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Reply {
    pub(crate) view: View,
    pub(crate) error: Option<String>,
}

pub(crate) fn parse_reply(body: &str) -> Option<Reply> {
    let value: Value = serde_json::from_str(body).ok()?;
    let object = value.as_object()?;
    let view = match object.get("view") {
        Some(Value::Null) => View::Missing,
        Some(found @ Value::Object(_)) => View::Found(found.clone()),
        _ => View::Absent,
    };

    Some(Reply {
        view,
        error: object
            .get("error")
            .and_then(Value::as_str)
            .map(str::to_owned),
    })
}

/// What one run prints and how it ends.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Printed {
    pub code: i32,
    pub out: String,
    pub err: Vec<String>,
    /// The read is `gh pr checks`'s to make: nothing was printed.
    pub use_gh: bool,
}

impl Printed {
    const fn gh() -> Self {
        Self {
            code: 0,
            out: String::new(),
            err: Vec::new(),
            use_gh: true,
        }
    }

    fn failed(message: String) -> Self {
        Self {
            code: 1,
            out: String::new(),
            err: vec![message],
            use_gh: false,
        }
    }
}

/// A PR view's rows (newest run per check) and staleness notes. While GitHub's PR head is not `local_head`, a
/// pending row says so, so a poll for no pending rows keeps waiting.
pub(crate) fn report(view: &Value, local_head: &str) -> (Vec<CheckRow>, Vec<String>) {
    let contexts: Vec<Context> = view
        .get("statusCheckRollup")
        .and_then(Value::as_array)
        .map_or_else(Vec::new, |nodes| {
            nodes.iter().map(Context::from_node).collect()
        });
    let mut rows: Vec<CheckRow> = newest_per_name(contexts).iter().map(row_of).collect();
    let mut notes = Vec::new();

    if let Some(remote) = view.get("headRefOid").and_then(Value::as_str)
        && remote != local_head
    {
        let name = format!(
            "GitHub's head {} is not local HEAD {}. Push it, or wait for the next read",
            short(remote),
            short(local_head)
        );

        rows.push(CheckRow {
            bucket: bucket_of("PENDING"),
            state: "PENDING".to_owned(),
            link: view
                .get("url")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_owned(),
            name: name.clone(),
        });
        notes.push(name);
    }

    (rows, notes)
}

fn short(sha: &str) -> &str {
    sha.get(..7).unwrap_or(sha)
}

/// What to print for `target` given the server's answer (none when no server answered).
pub(crate) fn print_checks(target: &Target, served: Option<(u16, &str)>) -> Printed {
    let Some(head) = target.head.as_deref() else {
        // a PR this worktree does not hold has no local HEAD to tell a stale read from a fresh one
        return Printed::gh();
    };
    let Some((status, body)) = served else {
        return Printed::gh();
    };
    let reply = parse_reply(body);
    let which = format!("{}#{}", target.slug, target.pr);

    if status == 200
        && reply
            == Some(Reply {
                view: View::Absent,
                error: None,
            })
    {
        return Printed::gh();
    }

    let Some(reply) = reply.filter(|found| status == 200 && found.view != View::Absent) else {
        let why = match parse_reply(body) {
            None => format!("server answered {status} with a body that is not JSON"),
            Some(found) => found
                .error
                .unwrap_or_else(|| format!("server answered {status}")),
        };

        return Printed::failed(format!(
            "overbridge pr checks: reading {which} failed: {why}"
        ));
    };
    let View::Found(view) = &reply.view else {
        return Printed::failed(format!(
            "overbridge pr checks: GitHub has no PR {which}, or this account cannot see it"
        ));
    };
    let (rows, notes) = report(view, head);
    let mut err = Vec::new();

    if let Some(error) = reply.error.filter(|text| !text.is_empty()) {
        err.push(format!("served from cache: {error}"));
    }
    err.extend(notes);

    if rows.is_empty() {
        err.push(format!(
            "overbridge pr checks: no checks reported on {which} yet"
        ));

        return Printed {
            code: 1,
            out: String::new(),
            err,
            use_gh: false,
        };
    }

    Printed {
        code: 0,
        out: serde_json::to_string(&rows)
            .map_or_else(|_| String::new(), |text| format!("{text}\n")),
        err,
        use_gh: false,
    }
}

/// `gh pr checks <pr> --json name,state,bucket,link` in `dir` with this process's streams; its exit code.
fn gh_checks(dir: &Path, pr: u64, err: &mut dyn Write) -> i32 {
    let spawned = Command::new("gh")
        .args([
            "pr",
            "checks",
            &pr.to_string(),
            "--json",
            "name,state,bucket,link",
        ])
        .current_dir(dir)
        .stdin(Stdio::null())
        .spawn();
    let mut child = match spawned {
        Ok(child) => child,
        Err(error) => {
            writeln!(err, "overbridge pr checks: could not run gh: {error}").unwrap_or_default();

            return 1;
        }
    };

    let Some(status) = ob_spawn::wait_within(&mut child, GH_LIMIT) else {
        writeln!(
            err,
            "overbridge pr checks: gh did not finish within {}s",
            GH_LIMIT.as_secs()
        )
        .unwrap_or_default();

        return 1;
    };
    // its streams are this process's, so a failure's text is not seen here
    ob_meter::gh::ran(&["pr", "checks"], None);

    status.code().unwrap_or(1)
}

/// The server's answer when this command reads it: an older server (404) or another build (409) cannot serve it.
fn readable(answer: Option<(u16, String)>) -> Option<(u16, String)> {
    answer.filter(|(status, _)| matches!(status, 200 | 502))
}

/// `pr checks` with its arguments after the two command words.
pub(crate) fn run(
    env: &Env,
    git: &dyn Git,
    server: &dyn Server,
    args: &[&str],
    io: &mut Io<'_>,
) -> Exit {
    let target = parse_flags(args, &[]).and_then(|flags| resolve(env, git, &flags));
    let target = match target {
        Ok(found) => found,
        Err(Refusal(message)) => {
            return if writeln!(io.err, "overbridge: {message}").is_ok() {
                Exit::Code(1)
            } else {
                Exit::Code(2)
            };
        }
    };
    let answered = target.head.as_deref().and_then(|head| {
        let path = format!(
            "/pr-checks?repo={}&pr={}&head={head}",
            target.slug.replace('/', "%2F"),
            target.pr
        );

        readable(server.get(&path))
    });
    let printed = print_checks(
        &target,
        answered
            .as_ref()
            .map(|(status, body)| (*status, body.as_str())),
    );

    if printed.use_gh {
        return Exit::Code(gh_checks(&target.dir, target.pr, io.err));
    }

    let wrote = io.out.write_all(printed.out.as_bytes()).is_ok()
        && printed
            .err
            .iter()
            .all(|line| writeln!(io.err, "{line}").is_ok());

    Exit::Code(if wrote { printed.code } else { 1 })
}

#[cfg(test)]
mod tests {
    use super::*;
    use pretty_assertions::assert_eq;
    use rstest::rstest;
    use std::path::PathBuf;

    fn golden(file: &str) -> String {
        std::fs::read_to_string(
            Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("tests/golden")
                .join(file),
        )
        .unwrap_or_default()
    }

    fn target(head: Option<&str>) -> Target {
        Target {
            slug: "o/r".to_owned(),
            pr: 7,
            dir: PathBuf::from("/wt"),
            head: head.map(str::to_owned),
        }
    }

    /// The golden output of the case.
    fn rendered(printed: &Printed) -> String {
        let gh = if printed.use_gh { "7" } else { "" };
        let code = if printed.use_gh { 8 } else { printed.code };
        let err: String = printed.err.iter().fold(String::new(), |mut text, line| {
            text.push_str(line);
            text.push('\n');
            text
        });

        format!(
            "exit {code}\ngh {gh}\n--- out\n{}--- err\n{err}",
            printed.out
        )
    }

    #[rstest]
    #[case("ok")]
    #[case("rerun")]
    #[case("stale")]
    #[case("cached")]
    #[case("cut")]
    #[case("failed")]
    #[case("garbled")]
    #[case("gone")]
    #[case("none")]
    fn served_replies_print_what_typescript_prints(#[case] name: &str) {
        let served: Value = serde_json::from_str(&golden(&format!("pr-checks-{name}.served.json")))
            .unwrap_or_default();
        let status = served
            .get("status")
            .and_then(Value::as_u64)
            .unwrap_or_default();
        let text = served
            .get("body")
            .and_then(Value::as_str)
            .unwrap_or_default();

        assert_eq!(
            rendered(&print_checks(
                &target(Some(&"a".repeat(40))),
                Some((u16::try_from(status).unwrap_or_default(), text))
            )),
            golden(&format!("pr-checks-{name}.txt")),
            "{name}"
        );
    }

    #[test]
    fn no_server_and_no_local_head_read_github() {
        let head = "a".repeat(40);

        assert_eq!(
            rendered(&print_checks(&target(Some(&head)), None)),
            golden("pr-checks-noserver.txt")
        );
        assert_eq!(
            rendered(&print_checks(&target(None), Some((200, "{}")))),
            golden("pr-checks-noserver.txt")
        );
    }

    #[test]
    fn only_a_served_or_bad_gateway_answer_is_read() {
        for (status, kept) in [
            (200, true),
            (502, true),
            (404, false),
            (409, false),
            (500, false),
        ] {
            assert_eq!(
                readable(Some((status, "{}".to_owned()))).is_some(),
                kept,
                "{status}"
            );
        }
        assert_eq!(readable(None), None);
    }
}
