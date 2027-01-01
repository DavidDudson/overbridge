//! `overbridge pr reply|resolve <thread-id>`: answers or resolves a bot-opened review thread on a PR this
//! workspace claims; ids come from the pickup skill's GraphQL listing.
//!
//! Threads any other person wrote in are refused, as are review-environment workspaces, which post nothing.
//! Every run, refusals too, is in the workspace's history; the reply text is not.

mod facts;
pub(crate) mod proposed;
mod real;
pub(crate) use self::facts::Held;
pub(crate) use self::real::{Real, registered_slug, repo_by_slug, shadowed};
#[cfg(test)]
mod tests;

use ob_forge::{CiRuns, Forge};
use ob_prlist::Bots;
use ob_proto::state_view::StateError;
use ob_tickets::Said;
use std::io::Read as _;
use std::path::Path;

use ob_cli::{Env, Git};
use ob_refresh::worklist_board::js_trim;
use serde_json::Value;

use self::facts::{Op, REPLY_MARKER, Thread, refusal, thread_from};
use crate::audited::{Audit, bound_workspace, comment_refusal, fail, real_path, resolve};
use crate::pr_target::Refusal;
use crate::{Exit, Io, Server};
use ob_ghcli::GhOut;

/// GitHub's limit on a comment body.
const MAX_BODY: usize = 65_536;
/// What sits between the reply text and the audit marker in the posted body.
const SEPARATOR: &str = "\n\n";
/// The largest: four times a comment.
const BODY_FILE_MAX: u64 = 262_144;
const USAGE: &str = "usage: overbridge pr reply <thread-id> (--body <text> | --body-file <file|->)\n       overbridge pr resolve <thread-id>";

const THREAD_QUERY: &str = "query($id:ID!){ viewer{ login } node(id:$id){ __typename ... on PullRequestReviewThread{ id isResolved
  pullRequest{ number headRefName isCrossRepository repository{ nameWithOwner } }
  comments(first:100){ totalCount nodes{ body author{ login __typename } } } } } }";
const REPLY: &str = "mutation($id:ID!,$body:String!){ addPullRequestReviewThreadReply(input:{pullRequestReviewThreadId:$id,body:$body}){ comment{ url } } }";
const RESOLVE: &str =
    "mutation($id:ID!){ resolveReviewThread(input:{threadId:$id}){ thread{ isResolved } } }";

/// What a thread action reads and writes outside this process.
pub(crate) trait Host {
    fn gh(&self, args: &[&str]) -> GhOut;
    /// A `gh` call that uploads files, so it gets longer than a read.
    fn upload(&self, args: &[&str]) -> GhOut {
        self.gh(args)
    }
    /// Whether these (field, text) pairs may be posted to `slug`.
    fn publishable(&self, _slug: &str, _fields: &[(&str, &str)]) -> Result<(), String> {
        Ok(())
    }
    /// Run a tracker's program, the first word.
    fn tracker(&self, _argv: &[&str]) -> Said {
        Said {
            stderr: "the tracker is not available here".to_owned(),
            ..Said::default()
        }
    }
    /// Whether the file at `path` may be uploaded to `slug`.
    fn publishable_file(&self, _slug: &str, _path: &str) -> Result<(), String> {
        Ok(())
    }
    fn held(&self, ws: &str) -> Result<Vec<Held>, Refusal>;
    fn is_review(&self, ws: &str) -> Result<bool, StateError>;
    /// The line printed after a thread changed: the PR's bundle, read again.
    fn refresh(&self, slug: &str, pr: u64) -> String;
}

/// One thread action: who asks, what, and the reply text.
pub(crate) struct Request<'req> {
    pub ws: &'req str,
    pub op: Op,
    pub id: &'req str,
    pub body: Option<&'req str>,
}

/// What a thread action did, and the PR it changed.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Done {
    pub message: String,
    pub touched: (String, u64),
}

/// Writes one audit record: the target, whether it was allowed and a detail.
pub(crate) type Record<'rec> = &'rec mut dyn FnMut(&str, bool, Option<&str>);

fn refused(record: &mut dyn FnMut(&str, bool, Option<&str>), target: &str, why: String) -> Refusal {
    record(target, false, Some(&why));

    Refusal(why)
}

fn first_line(out: &GhOut) -> String {
    let text = if out.stderr.is_empty() {
        &out.stdout
    } else {
        &out.stderr
    };

    text.trim()
        .lines()
        .next()
        .filter(|line| !line.is_empty())
        .unwrap_or("gh failed")
        .to_owned()
}

/// Read a thread through `gh`; the message when GitHub did not return a review thread by that id.
fn read_thread(host: &dyn Host, id: &str) -> Result<Thread, Refusal> {
    let query = format!("query={THREAD_QUERY}");
    let said = host.gh(&["api", "graphql", "-f", &query, "-f", &format!("id={id}")]);

    if !said.ok {
        return Err(Refusal(format!(
            "could not read the thread: {}",
            first_line(&said)
        )));
    }
    let parsed: Value = serde_json::from_str(&said.stdout)
        .map_err(|_unreadable| Refusal::new("could not read the thread: gh printed no JSON"))?;

    thread_from(&parsed).ok_or_else(|| Refusal(format!("{id} is not a PR review thread id")))
}

fn id_ok(id: &str) -> bool {
    (8..=200).contains(&id.len())
        && id
            .chars()
            .all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '_' | '=' | '-'))
}

/// JavaScript's `length`: UTF-16 units.
fn js_length(text: &str) -> usize {
    text.encode_utf16().count()
}

/// The trimmed reply text; the reason when a reply has none or too much.
fn reply_text(op: Op, body: Option<&str>) -> Result<Option<String>, Refusal> {
    let text =
        (op == Op::Reply).then(|| body.map_or_else(String::new, |raw| js_trim(raw).to_owned()));

    match text {
        Some(text) if text.is_empty() => {
            Err(Refusal::new("a reply needs text: --body or --body-file"))
        }
        Some(text)
            if js_length(&text)
                > MAX_BODY
                    .saturating_sub(REPLY_MARKER.len())
                    .saturating_sub(SEPARATOR.len()) =>
        {
            Err(Refusal(format!(
                "the reply is longer than GitHub's {MAX_BODY} characters"
            )))
        }
        other => Ok(other),
    }
}

/// Reply to (a body given) or resolve a bot's review thread. The refusal when it may not; what it did when it did.
pub(crate) fn act(host: &dyn Host, req: &Request<'_>, record: Record<'_>) -> Result<Done, Refusal> {
    let id = req.id;

    if !id_ok(id) {
        return Err(refused(
            record,
            id,
            "expected a review thread id (the `threadId` of the pickup listing)".to_owned(),
        ));
    }
    if host
        .is_review(req.ws)
        .map_err(|why| refused(record, id, why.to_string()))?
    {
        return Err(refused(record, id, "this is a review environment: nothing is posted to GitHub from here. Hold the feedback. The user posts it".to_owned()));
    }
    let text = reply_text(req.op, req.body).map_err(|Refusal(why)| refused(record, id, why))?;
    let thread = read_thread(host, id).map_err(|Refusal(why)| refused(record, id, why))?;
    let target = format!("{}#{} {id}", thread.slug, thread.pr);

    if let Some(why) = refusal(&thread, &host.held(req.ws)?, req.op) {
        return Err(refused(record, &target, why));
    }
    if let Some(text) = &text
        && let Err(why) = host.publishable(&thread.slug, &[("body", text)])
    {
        // the finding stays out of the audit record
        record(&target, false, Some(ob_private::gate::recorded(&why)));

        return Err(Refusal(why));
    }
    let sent = text.as_ref().map_or_else(
        || {
            host.gh(&[
                "api",
                "graphql",
                "-f",
                &format!("query={RESOLVE}"),
                "-f",
                &format!("id={id}"),
            ])
        },
        |text| {
            host.gh(&[
                "api",
                "graphql",
                "-f",
                &format!("query={REPLY}"),
                "-f",
                &format!("id={id}"),
                "-f",
                &format!("body={text}{SEPARATOR}{REPLY_MARKER}"),
            ])
        },
    );

    if !sent.ok {
        return Err(refused(
            record,
            &target,
            format!("GitHub refused: {}", first_line(&sent)),
        ));
    }
    let detail = text
        .as_deref()
        .map(|text| format!("{} characters", js_length(text)));

    record(&target, true, detail.as_deref());

    Ok(Done {
        message: format!(
            "{} {target}",
            if text.is_some() {
                "replied on"
            } else {
                "resolved"
            }
        ),
        touched: (thread.slug, thread.pr),
    })
}

/// Where a `--body-file` may be read from: this workspace's folder and its scratch folder, never anywhere else, so the command cannot post a file the guard keeps from the agent.
fn body_file_refusal(env: &Env, ws: &str, path: &str) -> Option<String> {
    let Some(file) = real_path(&resolve(&env.cwd, Path::new(path))) else {
        return Some(format!("{path} cannot be read"));
    };
    let roots = [env.root.join(ws), env.meta().join("tmp").join(ws)];

    if !roots
        .iter()
        .filter_map(|root| real_path(root))
        .any(|root| file.starts_with(root))
    {
        return Some(format!(
            "--body-file must be inside this workspace's folder or its scratch folder. {path} is not"
        ));
    }
    let Ok(meta) = std::fs::metadata(&file) else {
        return Some(format!("{path} cannot be read"));
    };

    if !meta.is_file() {
        return Some(format!("{path} is not a file"));
    }

    (meta.len() > BODY_FILE_MAX).then(|| format!("{path} is larger than a comment can be"))
}

/// The parsed command line: the words and the text options.
struct Words<'args> {
    positionals: Vec<&'args str>,
    body: Option<&'args str>,
    body_file: Option<&'args str>,
}

fn parse<'args>(args: &[&'args str]) -> Result<Words<'args>, Refusal> {
    let mut words = Words {
        positionals: Vec::new(),
        body: None,
        body_file: None,
    };
    let mut rest = args.iter().copied();
    let mut literal = false;

    while let Some(word) = rest.next() {
        let (name, inline) = match word.split_once('=') {
            Some((name, value)) if name.starts_with("--") && !literal => (name, Some(value)),
            _ => (word, None),
        };

        if literal || !word.starts_with('-') || word == "-" {
            words.positionals.push(word);
        } else if word == "--" {
            literal = true;
        } else if name == "--body" || name == "--body-file" {
            let value = inline
                .or_else(|| rest.next())
                .ok_or_else(|| Refusal::new(format!("Option '{name} <value>' argument missing")))?;

            if name == "--body" {
                words.body = Some(value);
            } else {
                words.body_file = Some(value);
            }
        } else {
            return Err(Refusal::new(format!(
                "Unknown option '{word}'. To specify a positional argument starting with a '-', place it at the end of the command after '--', as in '-- \"{word}\""
            )));
        }
    }

    Ok(words)
}

/// `overbridge pr reply|resolve <thread-id>`; `sub` is the word after `pr`.
pub(crate) fn run(
    (env, bots): (&Env, Bots),
    git: &dyn Git,
    (server, runs, forge): (&dyn Server, CiRuns, Forge),
    (sub, args): (&str, &[&str]),
    io: &mut Io<'_>,
) -> Exit {
    let reply = sub == "reply";
    let words = match parse(args) {
        Ok(words) => words,
        Err(Refusal(why)) => return fail(io, &why),
    };

    if words.positionals.len() != 1
        || (!reply && (words.body.is_some() || words.body_file.is_some()))
        || (words.body.is_some() && words.body_file.is_some())
    {
        return fail(io, USAGE);
    }
    let ws = match bound_workspace(env) {
        Ok(ws) => match crate::state::exists(&env.meta(), ws) {
            Ok(true) => ws,
            Ok(false) => return fail(io, &format!("no workspace '{ws}'")),
            Err(why) => return fail(io, &why.to_string()),
        },
        Err(crate::registry::Failed(why)) => return fail(io, &why),
    };

    if reply && let Some(why) = comment_refusal(env, ob_proc::under_agent()) {
        return fail(io, why);
    }
    if let Some(why) = words
        .body_file
        .filter(|path| *path != "-")
        .and_then(|path| body_file_refusal(env, ws, path))
    {
        return fail(io, &why);
    }
    let body = match text_of(&words) {
        Ok(body) => body,
        Err(Refusal(why)) => return fail(io, &why),
    };
    let audit = Audit {
        history: env.meta().join("history"),
        ws,
        now_ms: io.now_ms,
        action: if reply { "pr-reply" } else { "pr-resolve" },
    };
    let host = Real {
        bots,
        env,
        git,
        server,
        runs,
        forge,
    };
    let request = Request {
        ws,
        op: if reply { Op::Reply } else { Op::Resolve },
        id: words.positionals.first().copied().unwrap_or_default(),
        body: body.as_deref(),
    };
    let mut err = Vec::new();
    let mut record =
        |target: &str, ok: bool, detail: Option<&str>| audit.record(target, ok, detail, &mut err);
    let outcome = act(&host, &request, &mut record);

    drop(io.err.write_all(&err));
    match outcome {
        Ok(done) => {
            drop(writeln!(io.out, "{}", done.message));
            // the thread changed: read the PR's bundle again now, so the next `pr context` answers with no GitHub call
            drop(writeln!(
                io.out,
                "{}",
                host.refresh(&done.touched.0, done.touched.1)
            ));
            Exit::Code(0)
        }
        Err(Refusal(why)) => fail(io, &why),
    }
}

/// The reply text: `--body`, else the file (or standard input for `-`).
fn text_of(words: &Words<'_>) -> Result<Option<String>, Refusal> {
    if let Some(body) = words.body {
        return Ok(Some(body.to_owned()));
    }
    let Some(path) = words.body_file else {
        return Ok(None);
    };
    let mut text = String::new();
    let read = if path == "-" {
        std::io::stdin().read_to_string(&mut text).map(drop)
    } else {
        std::fs::read_to_string(path).map(|file| text = file)
    };

    read.map(|()| Some(text))
        .map_err(|why| Refusal(format!("{path} cannot be read: {why}")))
}
