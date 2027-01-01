//! The light read the pollers make: through obd's shared store (`POST /gh/read`), with `gh api graphql` only when
//! no server answers.

use ob_forge::{GhRequest, parse_reply};
use ob_gh::{GhCall, GhProcess, GhRunner as _, build_light_queries, light_repository};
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

/// Rows the server held because its own read failed are no read: a poller acts on what it is told.
fn served(reply: Option<Reply>) -> Served {
    match reply {
        Some(Reply { status: 200, body }) => match parse_reply(&body) {
            Ok(reply) => match (reply.error, reply.light) {
                (Some(why), _) => Served::Failed(why),
                (None, Some(found)) => Served::Found(found),
                (None, None) => Served::Failed("the server's reply holds no light read".to_owned()),
            },
            Err(why) => Served::Failed(why.to_string()),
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
        let args = [
            "api".to_owned(),
            "graphql".to_owned(),
            "-f".to_owned(),
            format!("query={query}"),
            "-f".to_owned(),
            format!("owner={owner}"),
            "-f".to_owned(),
            format!("name={name}"),
        ];
        let path = (ctx.var)("PATH");
        let call = GhCall::new(&args, root_limits(&ctx.env.root).gh)
            .in_dir(&ctx.env.root)
            .with_path(path.as_deref());
        let (stdout, stderr) = match GhProcess::default().run(&call) {
            Ok(out) => (out.stdout, out.stderr),
            Err(fault) => {
                let exit = fault.exit().ok_or_else(|| fault.to_string())?;

                (exit.stdout.clone(), exit.stderr.clone())
            }
        };
        // one missing number fails the call but still answers for the rest
        let reply = serde_json::from_str::<Value>(&stdout).map_err(|_unparsed| stderr)?;
        found.extend(light_repository(&reply)?);
    }

    Ok(Value::Object(found))
}

/// The most one request to the server may ask for.
const MAX_NUMBERS: usize = 200;
const MAX_BRANCHES: usize = 50;

/// The `repository` object holding `i<number>` for each of `numbers` and `h<index>` for each of `branches` of `slug`.
pub(crate) fn read(
    ctx: &Ctx<'_>,
    slug: &str,
    (numbers, branches): (&[u64], &[String]),
    fresh: bool,
) -> Result<Value, String> {
    let mut found = Map::new();
    let mut numbers = numbers.chunks(MAX_NUMBERS);
    let mut branches = branches.chunks(MAX_BRANCHES);
    let mut offset = 0_usize;

    loop {
        let (asked, named) = (numbers.next(), branches.next());

        if asked.is_none() && named.is_none() {
            return Ok(Value::Object(found));
        }
        let named = named.unwrap_or_default();
        let batch = request(ctx, slug, (asked.unwrap_or_default(), named), fresh)?;

        if let Value::Object(batch) = batch {
            found.extend(
                batch
                    .into_iter()
                    .map(|(key, value)| (renumbered(&key, offset), value)),
            );
        }
        offset = offset.saturating_add(named.len());
    }
}

/// `h<index>` counts from the first branch of all, not of its batch.
fn renumbered(key: &str, offset: usize) -> String {
    key.strip_prefix('h')
        .and_then(|index| index.parse::<usize>().ok())
        .map_or_else(
            || key.to_owned(),
            |index| format!("h{}", index.saturating_add(offset)),
        )
}

fn request(
    ctx: &Ctx<'_>,
    slug: &str,
    (numbers, branches): (&[u64], &[String]),
    fresh: bool,
) -> Result<Value, String> {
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

    match served(reply) {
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
    #[case::held_rows_with_an_error(
        Some(reply(200, r#"{"light":{},"error":"502"}"#)),
        Served::Failed("502".to_owned())
    )]
    fn only_an_absent_server_falls_back_to_gh(#[case] reply: Option<Reply>, #[case] want: Served) {
        assert_eq!(served(reply), want);
    }
}
