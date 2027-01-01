//! `overbridge review post|approve [--ws <name>] [--dry-run] [--force] [--request-changes] [--with-comments]`:
//! send held feedback to GitHub as one review.
//!
//! A refusal before sending (not held, already sent, PR moved on, unknown flag) or a failed send is
//! `overbridge: <message>`, exit 1. Both are refused under an agent.

use std::convert::Infallible;
use std::time::Duration;

use ob_env::Env;
use ob_forge::{Forge, ForgeError, Graphql, LineComment, PendingNote};
use ob_fs::{LockPolicy, SystemPace, update_json};
use ob_ghcli::{CliError, GhCall, GhProcess, GhRunner as _};
use ob_refresh::worklist_board::js_trim;
use serde_json::{Value, json};

use super::{fail, hold, print, review_value, target, usage};
use ob_cmd::{Exit, Io};
use ob_findings::drafts::{self, Draft, Drafts};
use ob_findings::held::{Finding, Held, Read, read_held};
use ob_findings::human::{Note as Comment, record_notes};

const GH_LIMIT: Duration = Duration::from_secs(30);

/// What one `gh` call said.
pub(super) struct Sent {
    pub(super) ok: bool,
    pub(super) stdout: String,
    pub(super) stderr: String,
}

/// `gh` with arguments and, when given, what to feed it on stdin.
pub(super) type Gh<'run> = &'run dyn Fn(&[&str], Option<&str>) -> Sent;

/// The real `gh`, stopped after thirty seconds so a hung network cannot freeze the pane that posts.
pub(super) fn process(args: &[&str], input: Option<&str>) -> Sent {
    let sent = |ok: bool, stdout: String, stderr: String| Sent { ok, stdout, stderr };
    let call = GhCall::new(args, GH_LIMIT).with_input(input);

    match GhProcess::default().run(&call) {
        Ok(out) => sent(true, out.stdout, out.stderr),
        Err(CliError::Spawn(_)) => sent(false, String::new(), "gh could not start".to_owned()),
        Err(fault @ CliError::TimedOut(_)) => sent(false, String::new(), fault.to_string()),
        Err(CliError::NoPullRequest(exit) | CliError::Failed(exit)) => {
            sent(false, exit.stdout, exit.stderr)
        }
    }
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
    rev: Option<&'a str>,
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
        rev: None,
        flags: Vec::new(),
    };
    let mut rest = args.iter().copied();

    while let Some(arg) = rest.next() {
        match arg {
            "--ws" => found.ws = Some(rest.next().filter(|value| !value.starts_with('-'))?),
            "--at" => found.at = Some(rest.next().filter(|value| !value.starts_with('-'))?),
            "--rev" => found.rev = Some(rest.next().filter(|value| !value.starts_with('-'))?),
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
    comments: Vec<Note>,
}

/// One line comment.
struct Note {
    file: String,
    line: i64,
    left: bool,
    body: String,
}

impl Payload {
    fn json(&self) -> Value {
        let comments: Vec<Value> = self
            .comments
            .iter()
            .map(|note| {
                let side = if note.left { "LEFT" } else { "RIGHT" };

                json!({"path": note.file, "line": note.line, "side": side, "body": note.body})
            })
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
        ob_findings::proof::without_mark(js_trim(&found.detail)).to_owned(),
        suggested,
    ]
    .into_iter()
    .filter(|part| !part.is_empty())
    .collect::<Vec<_>>()
    .join("\n\n")
}

/// What a review sends: the held feedback and the user's own comments.
struct Parts<'a> {
    held: &'a Held,
    drafts: &'a Drafts,
}

impl Parts<'_> {
    fn summary(&self) -> &str {
        self.drafts.summary.as_deref().unwrap_or(&self.held.summary)
    }

    /// The kept findings no comment replaces, then the user's comments; `false` marks one
    /// whose line numbers are of another commit.
    fn notes(&self, with_findings: bool) -> Vec<(Note, bool)> {
        let found = self
            .held
            .findings
            .iter()
            .filter(|found| with_findings && found.keep && !self.drafts.replaces(found))
            .map(|found| {
                let note = Note {
                    file: found.file.clone(),
                    line: found.line,
                    left: false,
                    body: comment_body(found),
                };

                (note, true)
            });
        let own = self.drafts.drafts.iter().map(|draft: &Draft| {
            let note = Note {
                file: draft.file.clone(),
                line: draft.line,
                left: draft.left,
                body: draft.body.clone(),
            };

            (note, draft.head == self.held.head)
        });

        found.chain(own).collect()
    }
}

/// The body with `notes` listed under it.
fn listed(summary: &str, notes: Vec<Note>) -> String {
    let list = notes.into_iter().map(|note| {
        let side = if note.left { " (removed line)" } else { "" };

        format!(
            "- `{}:{}`{side} {}",
            note.file,
            note.line,
            note.body.replace("\n\n", "\n").replace('\n', "\n  ")
        )
    });

    std::iter::once(summary.to_owned())
        .chain(list)
        .filter(|part| !part.is_empty())
        .collect::<Vec<_>>()
        .join("\n\n")
}

/// Each comment a line comment on the head commit; one written at another commit is listed in the body.
fn built(parts: &Parts<'_>, event: Event, with_findings: bool) -> Payload {
    let (comments, stale): (Vec<_>, Vec<_>) = parts
        .notes(with_findings)
        .into_iter()
        .partition(|(_, current)| *current);
    let notes = |all: Vec<(Note, bool)>| all.into_iter().map(|(note, _)| note).collect::<Vec<_>>();

    Payload {
        commit_id: parts.held.head.clone(),
        body: listed(parts.summary(), notes(stale)),
        event,
        comments: notes(comments),
    }
}

/// The same review with every comment folded into the body: what is sent when GitHub rejects a line that is not in the diff.
fn folded(parts: &Parts<'_>, event: Event, with_findings: bool) -> Payload {
    let all = parts.notes(with_findings).into_iter().map(|(note, _)| note);

    Payload {
        commit_id: parts.held.head.clone(),
        body: listed(parts.summary(), all.collect()),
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
fn sendable(env: &Env, opts: &Opts<'_>, gh: Gh<'_>) -> Result<(String, Held, Drafts), String> {
    let ws = target(env, opts.ws)?;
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
    let drafts = drafts::read(&env.meta(), &ws, &held.slug, held.pr)
        .ok_or_else(|| format!("the comments drafted for {ws} cannot be read"))?;
    if opts.rev.is_some_and(|rev| rev.parse() != Ok(drafts.rev)) {
        return Err(format!(
            "your comments for {ws} changed since you read them. Read them again"
        ));
    }
    let review = review_value(env, &ws)
        .map_err(|fault| fault.to_string())?
        .ok_or_else(|| format!("{ws} is not a review environment"))?;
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

    Ok((ws, held, drafts))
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
    drafts: &'a Drafts,
    event: Event,
    with_comments: bool,
}

/// Drop what was sent, so a later round does not send it again.
fn forget(env: &Env, send: &Outgoing<'_>) {
    let meta = env.meta();
    let Some(_held) = hold::lock(&meta) else {
        return;
    };
    if let Some(drafts) = drafts::read(&meta, send.ws, &send.held.slug, send.held.pr)
        && (drafts.asked || !drafts.drafts.is_empty() || drafts.summary.is_some())
    {
        let _best_effort = drafts::write(&meta, send.ws, drafts.without_sent(send.drafts));
    }
}

fn post_once(gh: Gh<'_>, url: &str, payload: &Payload) -> Sent {
    gh(
        &["api", "-X", "POST", url, "--input", "-"],
        Some(&payload.json().to_string()),
    )
}

/// A send that GitHub did not take, worded for the user.
struct NotSent(String);

/// Whether GitHub refused the review because the viewer already has a pending one.
fn pending_refused(reply: &str) -> bool {
    reply.to_lowercase().contains("one pending review")
}

/// One GraphQL request through `gh`.
fn graphql(gh: Gh<'_>, query: &str, variables: &Value) -> Result<Value, String> {
    let body = json!({ "query": query, "variables": variables }).to_string();
    let reply = gh(&["api", "graphql", "--input", "-"], Some(&body));
    // gh exits non-zero on a GraphQL error but still prints the reply that names it
    let answer: Value = serde_json::from_str(&reply.stdout)
        .map_err(|_unparsed| js_trim(&reply.stderr).to_owned())?;
    if reply.ok || answer.pointer("/errors/0").is_some() {
        return Ok(answer);
    }

    Err(answer
        .pointer("/message")
        .and_then(Value::as_str)
        .map_or_else(|| js_trim(&reply.stderr).to_owned(), str::to_owned))
}

/// Takes the added comments out again, and says which send failed and what stayed behind.
fn taken_back(forge: Forge, run: Graphql<'_>, added: &[String], why: &str) -> NotSent {
    let left = (forge.pending_withdraw)(run, added);
    let stayed = if left == 0 {
        String::new()
    } else {
        format!(". {left} added comments are still in your pending review")
    };

    NotSent(format!(
        "the review may not have been sent ({why}){stayed}. Check the PR before you try again"
    ))
}

/// Add the comments to the viewer's pending review and submit that, their own pending comments with it.
/// A comment GitHub cannot place is listed in the body. Nothing added here stays pending when the submit fails.
fn join_pending(
    send: &Outgoing<'_>,
    payload: Payload,
    (gh, forge): (Gh<'_>, Forge),
) -> Result<(Payload, bool, Vec<PendingNote>, u64), NotSent> {
    let run = |query: &str, variables: Value| graphql(gh, query, &variables);
    let not_sent = |why: String| {
        NotSent(format!(
            "the review may not have been sent ({why}). Check the PR before you try again"
        ))
    };
    let pending = (forge.pending_find)(
        &run,
        &send.held.slug,
        send.held.pr.try_into().unwrap_or_default(),
    )
    .map_err(|why| not_sent(why.to_string()))?
    .review
    .ok_or_else(|| not_sent("the pending review is gone".to_owned()))?;
    let (mut placed, mut unplaced, mut added) = (Vec::new(), Vec::new(), Vec::new());

    for note in payload.comments {
        let comment = LineComment {
            path: &note.file,
            body: &note.body,
            line: u64::try_from(note.line).unwrap_or_default(),
            start: None,
            start_left: note.left,
            left: note.left,
        };
        match (forge.pending_add_to)(&run, &pending.id, comment) {
            Ok(id) => {
                added.push(id);
                placed.push(note);
            }
            Err(ForgeError::Unplaceable(_)) => unplaced.push(note),
            Err(why) => return Err(taken_back(forge, &run, &added, &why.to_string())),
        }
    }
    let was_folded = !unplaced.is_empty();
    let body = listed(&payload.body, unplaced);

    if let Err(why) = (forge.pending_submit)(&run, &pending.id, payload.event.name(), &body) {
        // the submit may have landed with its reply lost, and a delete then removes published comments
        let still_pending = (forge.pending_find)(
            &run,
            &send.held.slug,
            send.held.pr.try_into().unwrap_or_default(),
        )
        .is_ok_and(|found| found.review.is_some_and(|review| review.id == pending.id));
        let why = why.to_string();
        return Err(if still_pending {
            taken_back(forge, &run, &added, &why)
        } else {
            not_sent(why)
        });
    }

    Ok((
        Payload {
            body,
            comments: placed,
            ..payload
        },
        was_folded,
        pending.notes,
        pending.comments,
    ))
}

/// Send the review, again with everything folded into the body when GitHub refuses a line comment.
fn deliver(
    send: &Outgoing<'_>,
    (gh, forge): (Gh<'_>, Forge),
) -> Result<(Payload, bool, Vec<PendingNote>, u64), NotSent> {
    let url = format!("repos/{}/pulls/{}/reviews", send.held.slug, send.held.pr);
    let parts = Parts {
        held: send.held,
        drafts: send.drafts,
    };
    let payload = built(&parts, send.event, send.with_comments);
    let first = post_once(gh, &url, &payload);
    if !first.ok && pending_refused(&format!("{}{}", first.stderr, first.stdout)) {
        return join_pending(send, payload, (gh, forge));
    }
    let refused = !first.ok
        && !payload.comments.is_empty()
        && line_comment_refused(&format!("{}{}", first.stderr, first.stdout));
    let (used, reply, was_folded) = if refused {
        let again = folded(&parts, send.event, send.with_comments);
        let reply = post_once(gh, &url, &again);

        (again, reply, true)
    } else {
        (payload, first, false)
    };

    if reply.ok {
        return Ok((used, was_folded, Vec::new(), 0));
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

pub(super) fn run(
    env: &Env,
    approve: bool,
    args: &[&str],
    io: &mut Io<'_>,
    (gh, forge): (Gh<'_>, Forge),
) -> Exit {
    let Some(opts) = parse(args) else {
        return usage(io);
    };
    let (ws, held, drafts) = match sendable(env, &opts, gh) {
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
        drafts: &drafts,
        event,
        with_comments: !approve || opts.has("--with-comments"),
    };

    if opts.has("--dry-run") {
        let parts = Parts {
            held: &held,
            drafts: &drafts,
        };
        let payload = built(&parts, event, send.with_comments);
        let shown = serde_json::to_string_pretty(&payload.json()).unwrap_or_default();

        return print(
            io,
            &format!("would post to {}#{}\n{shown}", held.slug, held.pr),
        );
    }

    let payload = built(
        &Parts {
            held: &held,
            drafts: &drafts,
        },
        event,
        send.with_comments,
    );
    let texts: Vec<(&str, &str)> = core::iter::once(("body", payload.body.as_str()))
        .chain(
            payload
                .comments
                .iter()
                .map(|note| ("comment", note.body.as_str())),
        )
        .collect();
    if let Err(why) = ob_cmd::private::fields(&env.root, Some(&held.slug), &texts) {
        return fail(io, &why);
    }

    match deliver(&send, (gh, forge)) {
        Err(NotSent(why)) => ob_cmd::fail(io, &why),
        Ok((used, was_folded, pending, mine)) => {
            remember(env, &send, pending, io);
            finish(env, &send, &used, (was_folded, mine), io)
        }
    }
}

/// Keeps the user's posted comments as findings. The review is sent by now, so a failure only warns.
fn remember(env: &Env, send: &Outgoing<'_>, pending: Vec<PendingNote>, io: &mut Io<'_>) {
    let repo = send.held.slug.rsplit('/').next().map(str::to_owned);
    let notes: Vec<Comment> = send
        .drafts
        .drafts
        .iter()
        .map(|draft| Comment {
            file: draft.file.clone(),
            line: u64::try_from(draft.line).unwrap_or_default(),
            body: draft.body.clone(),
            sha: (!draft.left).then(|| draft.head.clone()),
            repo: repo.clone(),
            pr: u64::try_from(send.held.pr).ok(),
        })
        .chain(send.drafts.summary.as_ref().map(|summary| Comment {
            file: String::new(),
            line: 0,
            body: summary.clone(),
            sha: Some(send.held.head.clone()),
            repo: repo.clone(),
            pr: u64::try_from(send.held.pr).ok(),
        }))
        .chain(pending.into_iter().map(|note| Comment {
            file: note.path,
            line: note.line,
            body: note.body,
            sha: note.sha,
            repo: repo.clone(),
            pr: u64::try_from(send.held.pr).ok(),
        }))
        .collect();

    if let Err(why) = record_notes(&env.meta(), send.ws, io.now_ms, &notes) {
        drop(writeln!(
            io.err,
            "overbridge: your comments were not recorded: {why}"
        ));
    }
}

fn finish(
    env: &Env,
    send: &Outgoing<'_>,
    used: &Payload,
    (was_folded, mine): (bool, u64),
    io: &mut Io<'_>,
) -> Exit {
    if !record(env, send.ws, send.event) {
        return ob_cmd::fail(
            io,
            "the review was sent but its status could not be recorded",
        );
    }
    forget(env, send);
    let how = if !used.comments.is_empty() {
        format!("{} comment(s)", used.comments.len())
    } else if was_folded {
        "everything folded into the summary".to_owned()
    } else {
        "the summary".to_owned()
    };
    let how = if mine == 0 {
        how
    } else {
        format!("{how} and your {mine} pending comment(s)")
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

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;

    use super::*;

    #[test]
    fn a_listed_comment_on_a_removed_line_says_so() {
        let note = |left| Note {
            file: "a.rs".to_owned(),
            line: 12,
            left,
            body: "why".to_owned(),
        };

        assert_eq!(
            listed("s", vec![note(true), note(false)]),
            "s\n\n- `a.rs:12` (removed line) why\n\n- `a.rs:12` why"
        );
    }
}
