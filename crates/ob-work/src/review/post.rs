//! `overbridge review post|approve [--ws <name>] [--dry-run] [--force] [--request-changes] [--with-comments]`:
//! send held feedback to GitHub as one review.
//!
//! A refusal before sending (not held, already sent, PR moved on, unknown flag) or a failed send is
//! `overbridge: <message>`, exit 1. Both are refused under an agent.

use std::convert::Infallible;
use std::io::Write as _;
use std::process::{Command, Stdio};
use std::time::Duration;

use ob_cli::Env;
use ob_cli::worklist_board::js_trim;
use ob_fs::{LockPolicy, SystemPace, update_json};
use serde_json::{Value, json};

use super::{fail, print, review_value, target, usage};
use crate::{Exit, Io};
use ob_findings::held::{Finding, Held, Read, read_held};

const GH_LIMIT: Duration = Duration::from_secs(30);

/// What one `gh` call said.
pub(super) struct Sent {
    pub(super) ok: bool,
    pub(super) stdout: String,
    pub(super) stderr: String,
}

/// `gh` with arguments and, when given, what to feed it on stdin.
pub(super) type Gh<'run> = &'run dyn Fn(&[&str], Option<&str>) -> Sent;

fn drain<Pipe: std::io::Read + Send + 'static>(
    pipe: Option<Pipe>,
) -> std::thread::JoinHandle<String> {
    std::thread::spawn(move || {
        let mut buf = Vec::new();

        if let Some(mut pipe) = pipe {
            drop(pipe.read_to_end(&mut buf));
        }
        String::from_utf8_lossy(&buf).into_owned()
    })
}

/// The real `gh`, stopped after thirty seconds so a hung network cannot freeze the pane that posts.
pub(super) fn process(args: &[&str], input: Option<&str>) -> Sent {
    let none = |why: &str| Sent {
        ok: false,
        stdout: String::new(),
        stderr: why.to_owned(),
    };
    let stdin = if input.is_some() {
        Stdio::piped()
    } else {
        Stdio::null()
    };
    let Ok(mut child) = Command::new("gh")
        .args(args)
        .stdin(stdin)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
    else {
        return none("gh could not start");
    };
    let feed = input.zip(child.stdin.take()).map(|(text, mut pipe)| {
        let bytes = text.as_bytes().to_vec();

        std::thread::spawn(move || drop(pipe.write_all(&bytes)))
    });
    let out = drain(child.stdout.take());
    let err = drain(child.stderr.take());
    let status = ob_spawn::wait_within(&mut child, GH_LIMIT);

    if let Some(feeding) = feed {
        drop(feeding.join());
    }

    let sent = Sent {
        ok: status.is_some_and(|done| done.success()),
        stdout: out.join().unwrap_or_default(),
        stderr: err.join().unwrap_or_default(),
    };
    ob_meter::gh::ran(args, (!sent.ok).then_some(sent.stderr.as_str()));
    sent
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Event {
    Comment,
    RequestChanges,
    Approve,
}

impl Event {
    const fn name(self) -> &'static str {
        match self {
            Self::Comment => "COMMENT",
            Self::RequestChanges => "REQUEST_CHANGES",
            Self::Approve => "APPROVE",
        }
    }
}

struct Opts<'a> {
    ws: Option<&'a str>,
    at: Option<&'a str>,
    flags: Vec<&'a str>,
}

impl Opts<'_> {
    fn has(&self, flag: &str) -> bool {
        self.flags.contains(&flag)
    }
}

/// The flags of the command line. None for any other flag, a `--ws` with no value, or a word.
fn parse<'a>(args: &[&'a str]) -> Option<Opts<'a>> {
    let mut found = Opts {
        ws: None,
        at: None,
        flags: Vec::new(),
    };
    let mut rest = args.iter().copied();

    while let Some(arg) = rest.next() {
        match arg {
            "--ws" => found.ws = Some(rest.next().filter(|value| !value.starts_with('-'))?),
            "--at" => found.at = Some(rest.next().filter(|value| !value.starts_with('-'))?),
            flag @ ("--dry-run" | "--force" | "--request-changes" | "--with-comments") => {
                found.flags.push(flag);
            }
            inline if inline.starts_with("--ws=") => found.ws = inline.strip_prefix("--ws="),
            _ => return None,
        }
    }

    Some(found)
}

/// The review as GitHub takes it.
struct Payload {
    commit_id: String,
    body: String,
    event: Event,
    comments: Vec<(String, i64, String)>,
}

impl Payload {
    fn json(&self) -> Value {
        let comments: Vec<Value> = self
            .comments
            .iter()
            .map(|(path, line, body)| json!({"path": path, "line": line, "side": "RIGHT", "body": body}))
            .collect();

        json!({
            "commit_id": self.commit_id,
            "body": self.body,
            "event": self.event.name(),
            "comments": comments,
        })
    }
}

/// The review comment text GitHub shows for `found`.
fn comment_body(found: &Finding) -> String {
    let suggestion = js_trim(&found.suggestion);
    let suggested = if suggestion.is_empty() {
        String::new()
    } else {
        format!("Suggestion: {suggestion}")
    };

    [
        format!("**{}** · {}", found.severity.label(), found.summary),
        js_trim(&found.detail).to_owned(),
        suggested,
    ]
    .into_iter()
    .filter(|part| !part.is_empty())
    .collect::<Vec<_>>()
    .join("\n\n")
}

fn inline(held: &Held, with_comments: bool) -> Vec<&Finding> {
    if with_comments {
        held.findings.iter().filter(|found| found.keep).collect()
    } else {
        Vec::new()
    }
}

/// Each kept finding a line comment on the head commit.
fn built(held: &Held, event: Event, with_comments: bool) -> Payload {
    Payload {
        commit_id: held.head.clone(),
        body: held.summary.clone(),
        event,
        comments: inline(held, with_comments)
            .into_iter()
            .map(|found| (found.file.clone(), found.line, comment_body(found)))
            .collect(),
    }
}

/// The same review with every comment folded into the body: what is sent when GitHub rejects a line that is not in the diff.
fn folded(held: &Held, event: Event, with_comments: bool) -> Payload {
    let list = inline(held, with_comments).into_iter().map(|found| {
        format!(
            "- `{}:{}` {}",
            found.file,
            found.line,
            comment_body(found).replace("\n\n", "\n  ")
        )
    });
    let body = std::iter::once(held.summary.clone())
        .chain(list)
        .filter(|part| !part.is_empty())
        .collect::<Vec<_>>()
        .join("\n\n");

    Payload {
        commit_id: held.head.clone(),
        body,
        event,
        comments: Vec::new(),
    }
}

/// Whether GitHub's reply says it refused a line comment, not the whole review.
fn line_comment_refused(reply: &str) -> bool {
    let lower = reply.to_lowercase();

    (lower.contains("http 422") || lower.contains("unprocessable"))
        && ["line", "position", "path", "diff"]
            .iter()
            .any(|word| lower.contains(word))
}

/// The target environment's held feedback, if sendable: unsent and the PR still at its prepared commit (`--force` waives either).
fn sendable(env: &Env, opts: &Opts<'_>, gh: Gh<'_>) -> Result<(String, Held), String> {
    let ws = target(env, opts.ws).ok_or("name a review environment with --ws <name>")?;
    let held = match read_held(&env.meta(), &ws) {
        Read::Held(held) => *held,
        Read::NotHeld => {
            return Err(format!(
                "nothing is held for {ws}. The review has not been prepared yet"
            ));
        }
        Read::Declined => return Err(format!("the feedback held for {ws} cannot be read")),
    };
    if opts.at.is_some_and(|at| at != held.at) {
        return Err(format!(
            "the feedback held for {ws} was refreshed since you read it. Read it again"
        ));
    }
    let review =
        review_value(env, &ws).ok_or_else(|| format!("{ws} is not a review environment"))?;
    let sent = matches!(
        review.get("status").and_then(Value::as_str),
        Some("posted" | "approved")
    );

    if sent && !opts.has("--force") {
        let status = review
            .get("status")
            .and_then(Value::as_str)
            .unwrap_or_default();

        return Err(format!(
            "{ws} was already {status}. Check the PR before you send again, or pass --force"
        ));
    }
    let number = held.pr.to_string();
    let reply = gh(
        &[
            "pr",
            "view",
            &number,
            "-R",
            &held.slug,
            "--json",
            "headRefOid",
            "-q",
            ".headRefOid",
        ],
        None,
    );

    if !reply.ok {
        return Err(format!(
            "could not read {}#{}: {}",
            held.slug,
            held.pr,
            js_trim(&reply.stderr)
        ));
    }
    let current = js_trim(&reply.stdout);

    if current != held.head && !opts.has("--force") {
        return Err(format!(
            "{}#{} has new commits since the feedback was prepared ({} -> {}). Wait for the refresh, or pass --force",
            held.slug,
            held.pr,
            held.head.chars().take(8).collect::<String>(),
            current.chars().take(8).collect::<String>()
        ));
    }

    Ok((ws, held))
}

/// Set the review environment's `status` once its feedback is sent, under the state lock.
fn record(env: &Env, ws: &str, event: Event) -> bool {
    let meta = env.meta();
    let status = if event == Event::Approve {
        "approved"
    } else {
        "posted"
    };

    update_json(
        &meta.join("state.json"),
        (&meta.join("state.lock"), LockPolicy::default()),
        &SystemPace,
        || json!({"version": 1, "workspaces": {}}),
        |state: &mut Value| -> Result<(), Infallible> {
            let review = state
                .get_mut("workspaces")
                .and_then(|all| all.get_mut(ws))
                .and_then(|found| found.get_mut("review"))
                .and_then(Value::as_object_mut);

            if let Some(review) = review {
                review.insert("status".to_owned(), json!(status));
            }

            Ok(())
        },
    )
    .is_ok()
}

/// What to send and how: the held feedback of `ws`.
struct Outgoing<'a> {
    ws: &'a str,
    held: &'a Held,
    event: Event,
    with_comments: bool,
}

fn post_once(gh: Gh<'_>, url: &str, payload: &Payload) -> Sent {
    gh(
        &["api", "-X", "POST", url, "--input", "-"],
        Some(&payload.json().to_string()),
    )
}

/// A send that GitHub did not take, worded for the user.
struct NotSent(String);

/// Send the review, again with everything folded into the body when GitHub refuses a line comment.
fn deliver(send: &Outgoing<'_>, gh: Gh<'_>) -> Result<(Payload, bool), NotSent> {
    let url = format!("repos/{}/pulls/{}/reviews", send.held.slug, send.held.pr);
    let payload = built(send.held, send.event, send.with_comments);
    let first = post_once(gh, &url, &payload);
    let refused = !first.ok
        && !payload.comments.is_empty()
        && line_comment_refused(&format!("{}{}", first.stderr, first.stdout));
    let (used, reply, was_folded) = if refused {
        let again = folded(send.held, send.event, send.with_comments);
        let reply = post_once(gh, &url, &again);

        (again, reply, true)
    } else {
        (payload, first, false)
    };

    if reply.ok {
        return Ok((used, was_folded));
    }
    let said = if reply.stderr.is_empty() {
        &reply.stdout
    } else {
        &reply.stderr
    };
    let said = js_trim(said);

    Err(NotSent(format!(
        "the review may not have been sent ({}). Check the PR before you try again",
        if said.is_empty() {
            "no reply from gh"
        } else {
            said
        }
    )))
}

pub(super) fn run(env: &Env, approve: bool, args: &[&str], io: &mut Io<'_>, gh: Gh<'_>) -> Exit {
    let Some(opts) = parse(args) else {
        return usage(io);
    };
    let (ws, held) = match sendable(env, &opts, gh) {
        Ok(found) => found,
        Err(why) => return fail(io, &why),
    };
    let event = if approve {
        Event::Approve
    } else if opts.has("--request-changes") {
        Event::RequestChanges
    } else {
        Event::Comment
    };
    let send = Outgoing {
        ws: &ws,
        held: &held,
        event,
        with_comments: !approve || opts.has("--with-comments"),
    };

    if opts.has("--dry-run") {
        let payload = built(&held, event, send.with_comments);
        let shown = serde_json::to_string_pretty(&payload.json()).unwrap_or_default();

        return print(
            io,
            &format!("would post to {}#{}\n{shown}", held.slug, held.pr),
        );
    }

    match deliver(&send, gh) {
        Err(NotSent(why)) => crate::audited::fail(io, &why),
        Ok((used, was_folded)) => finish(env, &send, &used, was_folded, io),
    }
}

fn finish(
    env: &Env,
    send: &Outgoing<'_>,
    used: &Payload,
    was_folded: bool,
    io: &mut Io<'_>,
) -> Exit {
    if !record(env, send.ws, send.event) {
        return crate::audited::fail(
            io,
            "the review was sent but its status could not be recorded",
        );
    }
    let how = if !used.comments.is_empty() {
        format!("{} comment(s)", used.comments.len())
    } else if was_folded {
        "everything folded into the summary".to_owned()
    } else {
        "the summary".to_owned()
    };

    print(
        io,
        &format!(
            "posted {} to {}#{} with {how}",
            send.event.name(),
            send.held.slug,
            send.held.pr
        ),
    )
}
