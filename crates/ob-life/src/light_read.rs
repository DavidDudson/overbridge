//! The light read the pollers make: through obd's shared store (`POST /gh/read`), with `gh api graphql` only when
//! no server answers.

use std::process::Command;

use ob_gh::{GhRequest, build_light_queries, light_repository, parse_reply};
use serde_json::{Map, Value};

use crate::Ctx;
use crate::cleanup::root_limits;
use crate::hosted::{Reply, SessionApi as _};

/// What the server's answer means for the read.
#[derive(Debug, PartialEq)]
enum Served {
    Found(Value),
    /// The server tried and could not: a second read beside it would get past its rate gate.
    Failed(String),
    /// Nothing here answers light reads.
    Absent,
}

/// A `fresh` read is never answered by rows the server held because its own read failed.
fn served(reply: Option<Reply>, fresh: bool) -> Served {
    match reply {
        Some(Reply { status: 200, body }) => match parse_reply(&body) {
            Ok(reply) => match (reply.error.filter(|_| fresh), reply.light) {
                (Some(why), _) => Served::Failed(why),
                (None, Some(found)) => Served::Found(found),
                (None, None) => Served::Failed("the server's reply holds no light read".to_owned()),
            },
            Err(why) => Served::Failed(why),
        },
        Some(Reply { status: 500, body }) => Served::Failed(
            serde_json::from_str::<Value>(&body)
                .ok()
                .and_then(|body| body.get("error")?.as_str().map(str::to_owned))
                .unwrap_or(body),
        ),
        _ => Served::Absent,
    }
}

fn spawned(
    ctx: &Ctx<'_>,
    slug: &str,
    numbers: &[u64],
    branches: &[String],
) -> Result<Value, String> {
    let (owner, name) = slug.split_once('/').unwrap_or((slug, ""));
    let mut found = Map::new();

    for query in build_light_queries(numbers, branches) {
        let mut gh = Command::new("gh");

        gh.args(["api", "graphql", "-f"])
            .arg(format!("query={query}"))
            .arg("-f")
            .arg(format!("owner={owner}"))
            .arg("-f")
            .arg(format!("name={name}"))
            .current_dir(&ctx.env.root);

        if let Some(path) = (ctx.var)("PATH") {
            gh.env("PATH", path);
        }
        let done = ob_spawn::capture(&mut gh, root_limits(&ctx.env.root).gh)
            .map_err(|fault| fault.to_string())?;
        ob_meter::gh::ran(
            &["api", "graphql"],
            (!done.success).then_some(done.stderr.as_str()),
        );
        // one missing number fails the call but still answers for the rest
        let reply = serde_json::from_str::<Value>(&done.stdout)
            .map_err(|_unparsed| done.stderr.trim().to_owned())?;
        found.extend(light_repository(&reply)?);
    }

    Ok(Value::Object(found))
}

/// The `repository` object holding `i<number>` for each of `numbers` and `h<index>` for each of `branches` of `slug`.
pub(crate) fn read(
    ctx: &Ctx<'_>,
    slug: &str,
    (numbers, branches): (&[u64], &[String]),
    fresh: bool,
) -> Result<Value, String> {
    if numbers.is_empty() && branches.is_empty() {
        return Ok(Value::Object(Map::new()));
    }
    let body = GhRequest::Light {
        repo: slug.to_owned(),
        numbers: numbers.to_vec(),
        branches: branches.to_vec(),
        fresh,
    }
    .to_body();
    let reply = ctx
        .obd
        .and_then(|api| api.call("POST", "/gh/read", Some(body.as_bytes())));

    match served(reply, fresh) {
        Served::Found(found) => Ok(found),
        Served::Failed(why) => Err(why),
        Served::Absent => spawned(ctx, slug, numbers, branches),
    }
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;
    use rstest::rstest;
    use serde_json::json;

    use super::*;

    fn reply(status: u16, body: &str) -> Reply {
        Reply {
            status,
            body: body.to_owned(),
        }
    }

    #[rstest]
    #[case::found(Some(reply(200, r#"{"light":{"i4":null}}"#)), Served::Found(json!({"i4": null})))]
    #[case::paused(Some(reply(500, r#"{"error":"paused"}"#)), Served::Failed("paused".to_owned()))]
    #[case::older_server(
        Some(reply(400, r#"{"error":"body must be a JSON request"}"#)),
        Served::Absent
    )]
    #[case::no_token_yet(Some(reply(404, "")), Served::Absent)]
    #[case::no_server(None, Served::Absent)]
    fn only_an_absent_server_falls_back_to_gh(#[case] reply: Option<Reply>, #[case] want: Served) {
        assert_eq!(served(reply, false), want);
    }

    #[rstest]
    #[case::a_poller_takes_held_rows(false, Served::Found(json!({})))]
    #[case::a_live_read_does_not(true, Served::Failed("502".to_owned()))]
    fn held_rows_with_an_error(#[case] fresh: bool, #[case] want: Served) {
        let held = reply(200, r#"{"light":{},"error":"502"}"#);

        assert_eq!(served(Some(held), fresh), want);
    }
}
