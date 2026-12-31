//! `overbridge gh api`: which `gh api` calls are reads, and the cached run of one.
//!
//! The call is `gh`'s own, so its flags and output stay `gh`'s. Only a call proven to read is cached: an unknown
//! flag, a file or stdin value or a body sent with a write method runs straight through.

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::api::GhReply;
use crate::bulk::{GhBulk, GraphQl, ListValue};
use crate::cli::{GhCall, GhProcess};
use crate::is_rate_limited;

/// A larger response is returned but not held.
const MAX_HELD_BYTES: usize = 1 << 20;
/// Under the client's 60s wait for the server, so a slow call is not run twice.
const LIMIT: std::time::Duration = std::time::Duration::from_secs(50);
/// Flags that only shape the output, taking no value.
const SWITCHES: [&str; 6] = [
    "--include",
    "-i",
    "--paginate",
    "--slurp",
    "--silent",
    "--verbose",
];
/// Endpoints whose answer is a file.
const DOWNLOADS: [&str; 4] = ["/logs", "/zip", "/zipball", "/tarball"];

/// What one `gh api` run said.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ApiOut {
    /// The exit code.
    pub code: i32,
    /// Standard output, byte for byte.
    pub stdout: String,
    /// Standard error.
    pub stderr: String,
}

/// A call that only reads.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ApiRead {
    /// Whether its answer may be held and shared.
    pub cacheable: bool,
}

#[derive(Default)]
struct Parsed<'a> {
    endpoint: Option<&'a str>,
    method: Option<&'a str>,
    fields: Vec<(&'a str, bool)>,
    reads_env: bool,
}

fn names_env(jq: &str) -> bool {
    jq.split(|ch: char| !(ch.is_ascii_alphanumeric() || ch == '_'))
        .any(|word| word == "env" || word == "ENV")
}

/// The flag and the value attached to it: `--jq=.a`, `-q.a`, `-XGET`.
fn split_flag(word: &str) -> (&str, Option<&str>) {
    if word.starts_with("--") {
        return word
            .split_once('=')
            .map_or((word, None), |(flag, value)| (flag, Some(value)));
    }

    match word.split_at_checked(2) {
        Some((flag, rest)) if !rest.is_empty() => {
            (flag, Some(rest.strip_prefix('=').unwrap_or(rest)))
        }
        _ => (word, None),
    }
}

/// `None` for a flag not known here.
fn parse(args: &[String]) -> Option<Parsed<'_>> {
    let mut parsed = Parsed::default();
    let mut words = args.iter().map(String::as_str);

    while let Some(word) = words.next() {
        if SWITCHES.contains(&word) {
            continue;
        }
        if !word.starts_with('-') {
            if parsed.endpoint.replace(word).is_some() {
                return None;
            }
            continue;
        }
        let (flag, attached) = split_flag(word);
        let value = attached.or_else(|| words.next())?;

        match flag {
            "--jq" | "-q" => parsed.reads_env |= names_env(value),
            "--template" | "-t" | "--header" | "-H" | "--preview" | "-p" => {}
            "--method" | "-X" => parsed.method = Some(value),
            "--raw-field" | "-f" => parsed.fields.push((value, false)),
            "--field" | "-F" => parsed.fields.push((value, true)),
            _ => return None,
        }
    }

    Some(parsed)
}

fn says_mutation(text: &str) -> bool {
    text.split(|ch: char| !(ch.is_ascii_alphanumeric() || ch == '_'))
        .any(|word| word == "mutation")
}

/// `gh` fills these in a typed field from the directory it runs in.
fn filled_by_gh((field, typed): &(&str, bool)) -> bool {
    *typed
        && ["{owner}", "{repo}", "{branch}"]
            .iter()
            .any(|name| field.contains(name))
}

/// `Some` only when the call is proven to read and reads nothing from this machine.
#[must_use]
pub fn api_read(args: &[String]) -> Option<ApiRead> {
    let parsed = parse(args)?;
    let endpoint = parsed.endpoint?;
    let from_file = |(field, typed): &(&str, bool)| {
        *typed
            && field
                .split_once('=')
                .is_some_and(|(_, value)| value.starts_with('@'))
    };

    // a full URL names another host, and jq's `env` answers with the runner's environment
    if endpoint.contains("://") || endpoint.starts_with("//") || parsed.reads_env {
        return None;
    }
    if parsed.fields.iter().any(from_file) {
        return None;
    }
    let get = parsed
        .method
        .map(|method| method.eq_ignore_ascii_case("GET") || method.eq_ignore_ascii_case("HEAD"));
    let reads = if endpoint.trim_start_matches('/') == "graphql" {
        !parsed.fields.iter().any(|(field, _)| says_mutation(field))
    } else {
        get.unwrap_or(parsed.fields.is_empty())
    };
    let path = endpoint.split('?').next().unwrap_or(endpoint);

    reads.then(|| ApiRead {
        cacheable: !endpoint.contains('{')
            && !parsed.fields.iter().any(filled_by_gh)
            && !path.contains("/assets/")
            && !DOWNLOADS.iter().any(|end| path.ends_with(end)),
    })
}

/// The endpoint word, when every flag is known.
#[must_use]
pub fn api_endpoint(args: &[String]) -> Option<&str> {
    parse(args)?.endpoint
}

/// Run the real `gh api`.
///
/// # Errors
/// `gh` could not run, ran past its limit, or answered with bytes that are not text.
pub(crate) fn run_gh(args: &[String]) -> Result<ApiOut, String> {
    let words: Vec<&str> = std::iter::once("api")
        .chain(args.iter().map(String::as_str))
        .collect();
    let done = GhProcess::default()
        .run_bytes(&GhCall::new(&words, LIMIT))
        .map_err(|err| err.to_string())?;
    let stdout = String::from_utf8(done.stdout).map_err(|_binary| NOT_TEXT.to_owned())?;

    Ok(ApiOut {
        code: done.code.unwrap_or(1),
        stdout,
        stderr: String::from_utf8_lossy(&done.stderr).into_owned(),
    })
}

const NOT_TEXT: &str = "the response is not text";

fn failed(text: &str) -> Option<ApiOut> {
    serde_json::from_str(text).ok()
}

/// One cached read. A failed or oversized answer travels as the load's error, so it is never held.
pub(crate) async fn read_api<Transport, Run>(
    bulk: &GhBulk<Transport>,
    args: &[String],
    fresh: bool,
    run: Run,
) -> Result<GhReply, String>
where
    Transport: GraphQl,
    Run: FnOnce(&[String]) -> Result<ApiOut, String> + Send + 'static,
{
    let key = format!("raw:api:{}", json!(args));
    let words = args.to_vec();
    let got = bulk
        .list(&key, fresh, || async move {
            if let Some(hold) = bulk.hold().filter(|hold| hold.hard) {
                return Err(hold.reason.into());
            }
            let out = tokio::task::spawn_blocking(move || run(&words))
                .await
                .map_err(|err| err.to_string())??;

            if out.code == 0 && out.stdout.len() <= MAX_HELD_BYTES {
                Ok(ListValue::Raw(Value::String(out.stdout)))
            } else {
                Err(json!(out).to_string().into())
            }
        })
        .await;
    let reply = |api| {
        Ok(GhReply {
            api: Some(api),
            ..GhReply::default()
        })
    };

    match got.map_err(|error| error.to_string()) {
        Ok(got) => {
            // a refusal of GitHub's own replaces what was held; only a rate limit leaves it standing
            if let Some(out) = got.error.as_deref().and_then(failed)
                && !is_rate_limited(&out.stderr)
            {
                return reply(out);
            }
            let ListValue::Raw(Value::String(stdout)) = got.value else {
                return Err("list read returned another kind".into());
            };

            Ok(GhReply {
                api: Some(ApiOut {
                    stdout,
                    ..ApiOut::default()
                }),
                age_ms: Some(got.age_ms),
                error: got
                    .error
                    .map(|error| failed(&error).map_or(error, |out| out.stderr)),
                ..GhReply::default()
            })
        }
        Err(error) if error == NOT_TEXT => Ok(GhReply {
            direct: true,
            ..GhReply::default()
        }),
        // answered as a failed call: a refused request would make the client run `gh` itself
        Err(error) => reply(failed(&error).unwrap_or_else(|| ApiOut {
            code: 1,
            stdout: String::new(),
            stderr: format!("overbridge: {error}\n"),
        })),
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::time::Duration;

    use pretty_assertions::assert_eq;
    use rstest::rstest;

    use super::*;
    use crate::bulk::GhBulkPolicy;
    use crate::{Clock, GhError, RateGate};

    fn words(line: &str) -> Vec<String> {
        line.split(' ').map(str::to_owned).collect()
    }

    /// `gh api` never goes through the store's own transport.
    struct NoGraphQl;

    impl GraphQl for NoGraphQl {
        fn query(
            &self,
            _: &str,
            _: &Value,
            _: bool,
        ) -> impl Future<Output = Result<Value, GhError>> + Send {
            std::future::ready(Ok(Value::Null))
        }
    }

    #[rstest]
    #[case::answer_is_held(0, 1)]
    #[case::failure_is_not(1, 2)]
    #[tokio::test]
    async fn two_reads_of_one_call(#[case] code: i32, #[case] runs: usize) {
        let clock: Clock = Arc::new(|| 1_000);
        let bulk = GhBulk::new(
            NoGraphQl,
            Arc::new(RateGate::new(Arc::clone(&clock))),
            clock,
            GhBulkPolicy::default(),
            Duration::ZERO,
        );
        let ran = Arc::new(AtomicUsize::new(0));

        for _ in 0..2 {
            let ran = Arc::clone(&ran);
            let reply = read_api(&bulk, &words("repos/o/r"), false, move |_| {
                ran.fetch_add(1, Ordering::Relaxed);
                Ok(ApiOut {
                    code,
                    stdout: "{}".into(),
                    stderr: String::new(),
                })
            })
            .await
            .unwrap();
            let api = reply.api.unwrap();
            assert_eq!((api.code, api.stdout.as_str()), (code, "{}"));
        }

        assert_eq!(ran.load(Ordering::Relaxed), runs);
    }

    #[rstest]
    #[case::get("repos/o/r/pulls/5 --jq .title", Some(true))]
    #[case::joined("repos/o/r/pulls -q.[] -XGET -f state=open", Some(true))]
    #[case::query("graphql -f query={viewer{login}}", Some(true))]
    #[case::paginate("--paginate repos/o/r/issues -H Accept:x", Some(true))]
    #[case::placeholder("repos/o/r/commits/{branch}", Some(false))]
    #[case::download("repos/o/r/actions/runs/1/logs", Some(false))]
    #[case::method("-X DELETE repos/o/r/labels/x", None)]
    #[case::joined_method("--method=patch repos/o/r/issues/1", None)]
    #[case::field_posts("repos/o/r/issues -f title=x", None)]
    #[case::mutation("graphql -f query=mutation{x}", None)]
    #[case::file_value("graphql -F query=@q.graphql", None)]
    #[case::input("repos/o/r/issues --input body.json", None)]
    #[case::unknown_cluster("-iXPOST repos/o/r/issues", None)]
    #[case::two_endpoints("repos/o/r extra", None)]
    #[case::full_url("https://example.com/x", None)]
    #[case::jq_env("repos/o/r --jq env.GH_TOKEN", None)]
    #[case::jq_env_variable("repos/o/r -q $ENV", None)]
    #[case::typed_placeholder("graphql -F owner={owner} -f query={x}", Some(false))]
    fn only_a_proven_read_is_one(#[case] line: &str, #[case] cacheable: Option<bool>) {
        assert_eq!(api_read(&words(line)).map(|read| read.cacheable), cacheable);
    }
}
