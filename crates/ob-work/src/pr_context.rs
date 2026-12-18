//! `overbridge pr context [<repo>] [--pr <n>] [--ws <name>] [--fresh] [--full] [--json]`: the PR's context bundle, read-only.
//!
//! The server's bundle and rate-limit gate answer when it is up (`GET /pr-context`); otherwise this process reads GitHub through a
//! throwaway item store. The files under `<meta>/pr-context` are shared, so what it builds the server serves next.

use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use ob_cli::{Env, Git};
use ob_gh::{
    CONTEXT_VERSION, ClientConfig, ConflictFacts, ContextDeps, ContextProbe, ContextReply,
    ContextThread, GhBulk, GhBulkPolicy, GhClient, GitResult, LOG_LINES, LogTarget, Parsed,
    PrContext, PrContextStore, RateGate, RawContext, ReadError, StoreError, context_query,
    list_stored, parse_context, read_stored, system_clock, write_stored,
};
use serde::Serialize;
use serde_json::{Value, json};

use crate::ci_logs::{LogStore, fetch_logs, render_sections};
use crate::git::run_out;
use crate::pr_target::{Refusal, parse_flags, resolve};
use crate::{Exit, Io, Server};

/// Characters of a comment or review body shown unless `--full`.
const BODY_CUT: usize = 600;
/// Lines of a diff hunk shown unless `--full`.
const HUNK_LINES: usize = 8;
/// Lines of a log tail shown unless `--full`.
const TAIL_LINES: usize = 40;

/// How a bundle is shown.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct RenderOptions {
    /// Everything: whole comment bodies, hunks and log tails.
    pub(crate) full: bool,
    pub(crate) age_ms: u64,
    /// Why the bundle may be older than it looks (a rate-limit pause, a failed read).
    pub(crate) note: Option<String>,
}

/// `text` cut to `keep` UTF-16 units, as JavaScript counts them, with how much was left out.
fn cut(text: &str, keep: usize) -> String {
    let total = text.encode_utf16().count();

    if total <= keep {
        return text.to_owned();
    }
    let mut kept = String::new();
    let mut units = 0_usize;

    for part in text.chars() {
        units = units.saturating_add(part.len_utf16());
        if units > keep {
            break;
        }
        kept.push(part);
    }

    format!(
        "{kept}… ({} more characters; --full)",
        total.saturating_sub(keep)
    )
}

/// The last `count` lines of `text`.
fn last_lines(text: &str, count: usize) -> String {
    let lines: Vec<&str> = text.split('\n').collect();

    lines
        .get(lines.len().saturating_sub(count)..)
        .unwrap_or_default()
        .join("\n")
}

fn body_of(text: &str, options: &RenderOptions) -> String {
    if options.full {
        text.to_owned()
    } else {
        cut(text, BODY_CUT)
    }
}

#[derive(Serialize)]
struct CommentView {
    author: String,
    bot: bool,
    body: String,
}

#[derive(Serialize)]
struct ThreadView {
    id: String,
    path: String,
    line: Option<u64>,
    outdated: bool,
    bot: bool,
    hunk: String,
    comments: Vec<CommentView>,
}

#[derive(Serialize)]
struct ReviewView {
    author: String,
    bot: bool,
    state: String,
    body: String,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct FailingView {
    name: String,
    state: String,
    link: String,
    log_tail: Option<String>,
    log_error: Option<String>,
}

/// What `pr context --json` prints, keys in the order the recorded output has them.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct View {
    pr: String,
    title: String,
    state: String,
    url: String,
    head: String,
    base: String,
    merge_state_status: String,
    checks: String,
    age_seconds: u64,
    threads: Vec<ThreadView>,
    reviews: Vec<ReviewView>,
    requested: Vec<String>,
    failing: Vec<FailingView>,
    conflict: ConflictFacts,
    truncated: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    note: Option<String>,
}

/// A bundle as the JSON `pr context --json` prints: compact unless `full`.
fn view_of(bundle: &PrContext, options: &RenderOptions) -> View {
    View {
        pr: format!("{}#{}", bundle.slug, bundle.pr),
        title: bundle.title.clone(),
        state: bundle.state.clone(),
        url: bundle.url.clone(),
        head: bundle.head_sha.clone(),
        base: bundle.base_ref.clone(),
        merge_state_status: bundle.merge_state_status.clone(),
        checks: bundle.checks.clone(),
        age_seconds: options.age_ms.saturating_add(500).div_euclid(1000),
        threads: bundle
            .threads
            .iter()
            .map(|thread| ThreadView {
                id: thread.id.clone(),
                path: thread.path.clone(),
                line: thread.line,
                outdated: thread.outdated,
                bot: thread.bot,
                hunk: if options.full {
                    thread.hunk.clone()
                } else {
                    last_lines(&thread.hunk, HUNK_LINES)
                },
                comments: thread
                    .comments
                    .iter()
                    .map(|comment| CommentView {
                        author: comment.author.clone(),
                        bot: comment.bot,
                        body: body_of(&comment.body, options),
                    })
                    .collect(),
            })
            .collect(),
        reviews: bundle
            .reviews
            .iter()
            .map(|review| ReviewView {
                author: review.author.clone(),
                bot: review.bot,
                state: review.state.clone(),
                body: body_of(&review.body, options),
            })
            .collect(),
        requested: bundle
            .requested
            .iter()
            .map(|reviewer| reviewer.login.clone())
            .collect(),
        failing: bundle
            .failing
            .iter()
            .map(|check| FailingView {
                name: check.name.clone(),
                state: check.state.clone(),
                link: check.link.clone(),
                log_tail: check.log_tail.as_ref().map(|tail| {
                    if options.full {
                        tail.clone()
                    } else {
                        last_lines(tail, TAIL_LINES)
                    }
                }),
                log_error: check.log_error.clone(),
            })
            .collect(),
        conflict: bundle.conflict.clone(),
        truncated: bundle.truncated.clone(),
        note: options.note.clone().filter(|note| !note.is_empty()),
    }
}

/// One unresolved thread: its heading, then each comment.
fn thread_lines(thread: &ContextThread, options: &RenderOptions) -> Vec<String> {
    let mut lines = vec![format!(
        "- {} {}{}{}{}",
        thread.id,
        thread.path,
        thread
            .line
            .map_or_else(String::new, |line| format!(":{line}")),
        if thread.outdated { " (outdated)" } else { "" },
        if thread.bot { " [bot]" } else { "" }
    )];

    for comment in &thread.comments {
        lines.push(format!(
            "    {}{}: {}",
            comment.author,
            if comment.bot { " [bot]" } else { "" },
            body_of(&comment.body, options).replace('\n', "\n      ")
        ));
    }

    lines
}

/// How long ago the read was, in seconds under 90 s and minutes after.
fn age_of(age_ms: u64) -> String {
    if age_ms < 90_000 {
        format!("{}s", age_ms.saturating_add(500).div_euclid(1000))
    } else {
        format!("{}m", age_ms.saturating_add(30_000).div_euclid(60_000))
    }
}

/// The header line on how the branch sits against its base.
fn conflict_line(conflict: &ConflictFacts) -> String {
    if !conflict.known {
        return format!(
            "conflicts not measured{}",
            conflict
                .reason
                .as_deref()
                .filter(|reason| !reason.is_empty())
                .map_or_else(String::new, |reason| format!(": {reason}"))
        );
    }

    let tail = if conflict.conflicts == Some(true) {
        format!(
            ", CONFLICTS in {}",
            conflict.files.clone().unwrap_or_default().join(", ")
        )
    } else {
        ", merges cleanly".to_owned()
    };

    format!(
        "behind {}, ahead {}{tail}",
        conflict.behind.unwrap_or_default(),
        conflict.ahead.unwrap_or_default()
    )
}

/// The text `pr context` prints: a header, then what needs doing.
fn render_context(bundle: &PrContext, options: &RenderOptions) -> String {
    let age = age_of(options.age_ms);
    let note = options
        .note
        .as_deref()
        .filter(|text| !text.is_empty())
        .map_or_else(String::new, |text| format!("  ({text})"));
    let mut lines = vec![
        format!("{}#{} {}", bundle.slug, bundle.pr, bundle.title),
        bundle.url.clone(),
        format!(
            "state {}  merge {}  checks {}  head {}  read {age} ago{note}",
            bundle.state,
            bundle.merge_state_status,
            bundle.checks,
            bundle.head_sha.get(..8).unwrap_or(&bundle.head_sha),
        ),
    ];

    lines.push(conflict_line(&bundle.conflict));

    lines.push(String::new());
    lines.push(format!("unresolved threads: {}", bundle.threads.len()));

    for thread in &bundle.threads {
        lines.extend(thread_lines(thread, options));
    }

    if !bundle.reviews.is_empty() {
        lines.push(String::new());
        lines.push("reviews:".to_owned());
    }
    for review in &bundle.reviews {
        let body = if review.body.is_empty() {
            String::new()
        } else {
            format!(
                ": {}",
                body_of(&review.body, options).replace('\n', "\n    ")
            )
        };

        lines.push(format!("- {} {}{body}", review.author, review.state));
    }

    lines.push(String::new());
    lines.push(format!("failing checks: {}", bundle.failing.len()));

    for check in &bundle.failing {
        lines.push(format!("- {} ({}) {}", check.name, check.state, check.link));

        if let Some(tail) = &check.log_tail {
            let shown = if options.full {
                tail.clone()
            } else {
                last_lines(tail, TAIL_LINES)
            };

            lines.extend(shown.split('\n').map(|line| format!("    {line}")));
        } else if let Some(error) = check.log_error.as_deref().filter(|text| !text.is_empty()) {
            lines.push(format!("    log unavailable: {error}"));
        }
    }

    if !bundle.truncated.is_empty() {
        lines.push(String::new());
        lines.push(format!(
            "cut short by GitHub's page size: {}",
            bundle.truncated.join(", ")
        ));
    }

    format!("{}\n", lines.join("\n"))
}

/// What the server or the local store answers.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Answer {
    Bundle {
        bundle: Box<PrContext>,
        age_ms: u64,
        stale: Option<bool>,
        note: Option<String>,
    },
    Missing {
        reason: String,
    },
}

impl From<ContextReply> for Answer {
    fn from(reply: ContextReply) -> Self {
        match reply {
            ContextReply::Ok(found) => Self::Bundle {
                bundle: Box::new(found.bundle),
                age_ms: found.age_ms,
                stale: found.stale,
                note: found.note,
            },
            ContextReply::Failed(failed) => Self::Missing {
                reason: failed.reason,
            },
        }
    }
}

/// The body of `GET /pr-context`, or none when it is not a reply.
pub(crate) fn parse_answer(body: &str) -> Option<Answer> {
    let value: Value = serde_json::from_str(body).ok()?;
    let object = value.as_object()?;

    if object.get("ok")?.as_bool()? {
        let bundle: PrContext = serde_json::from_value(object.get("bundle")?.clone()).ok()?;

        (bundle.version == CONTEXT_VERSION).then(|| Answer::Bundle {
            bundle: Box::new(bundle),
            age_ms: object
                .get("ageMs")
                .and_then(Value::as_u64)
                .unwrap_or_default(),
            stale: object.get("stale").and_then(Value::as_bool),
            note: object
                .get("note")
                .and_then(Value::as_str)
                .map(str::to_owned),
        })
    } else {
        Some(Answer::Missing {
            reason: object.get("reason")?.as_str()?.to_owned(),
        })
    }
}

/// The server's answer when this command reads it: an older server (404) or another build (409) cannot serve it.
fn readable(answer: Option<(u16, String)>) -> Option<(u16, String)> {
    answer.filter(|(status, _)| matches!(status, 200 | 502))
}

/// Git inside the bare clone of a registered repo.
struct BareGit {
    dir: PathBuf,
}

impl ob_gh::Git for BareGit {
    fn run(&self, args: &[&str]) -> impl Future<Output = GitResult> + Send {
        let out = run_out(&self.dir, args);

        std::future::ready(GitResult {
            ok: out.ok,
            stdout: out.stdout,
        })
    }
}

/// The reads behind the store when no server answers: GitHub through a throwaway item store, the shared files, the bare clones.
struct LocalDeps {
    bulk: GhBulk<GhClient>,
    meta: PathBuf,
    root: PathBuf,
}

impl ContextDeps for LocalDeps {
    type Clone = BareGit;

    async fn graphql(&self, slug: &str, pr: u64) -> Result<Parsed<RawContext>, ReadError> {
        let (owner, name) = slug.split_once('/').unwrap_or((slug, ""));
        let slug_text = slug.to_owned();

        self.bulk
            .query(
                &context_query(),
                &json!({ "owner": owner, "name": name, "pr": pr }),
                false,
                |reply| parse_context(reply, &slug_text, pr),
            )
            .await
    }

    fn probe(&self, _slug: &str, _pr: u64) -> Option<ContextProbe> {
        None
    }

    fn logs(
        &self,
        slug: &str,
        target: &LogTarget,
    ) -> impl Future<Output = Result<String, ReadError>> + Send {
        std::future::ready(
            fetch_logs(&LogStore::new(&self.meta), slug, target)
                .map(|sections| render_sections(&sections, LOG_LINES))
                .map_err(|err| ReadError::Reported(err.0)),
        )
    }

    fn git(&self, slug: &str) -> Option<BareGit> {
        let lowered = slug.to_lowercase();
        let (name, _) = ob_config::registry(&self.root)
            .into_iter()
            .find(|(_, found)| *found == lowered)?;
        let dir = self.root.join(".bare").join(format!("{name}.git"));

        dir.exists().then_some(BareGit { dir })
    }

    fn read(&self, slug: &str, pr: u64) -> Option<PrContext> {
        read_stored(&self.meta, slug, pr)
    }

    fn write(&self, bundle: &PrContext) -> Result<(), StoreError> {
        write_stored(&self.meta, bundle)
    }

    fn list(&self, slug: &str) -> Vec<u64> {
        list_stored(&self.meta, slug)
    }

    fn paused(&self) -> Option<String> {
        None
    }

    fn now(&self) -> u64 {
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |since| {
                u64::try_from(since.as_millis()).unwrap_or_default()
            })
    }
}

/// One read by this process, with no server: the bundle files are shared, so what it builds the server serves next.
fn read_here(env: &Env, slug: &str, pr: u64, fresh: bool) -> Answer {
    let missing = |reason: String| Answer::Missing { reason };
    let Ok(runtime) = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
    else {
        return missing("could not start a runtime".to_owned());
    };

    runtime.block_on(async {
        let gate = Arc::new(RateGate::new(system_clock()));
        let client = match GhClient::connect(ClientConfig::default(), Arc::clone(&gate)).await {
            Ok(connected) => connected,
            Err(error) => return missing(error.to_string()),
        };
        let bulk = GhBulk::new(
            client,
            gate,
            system_clock(),
            GhBulkPolicy::default(),
            Duration::from_millis(100),
        );
        let store = PrContextStore::new(LocalDeps {
            bulk,
            meta: env.meta(),
            root: env.root.clone(),
        });

        store.get(slug, pr, fresh).await.into()
    })
}

/// The bundle of `slug#pr`: the server's answer when it gives one, else a read by this process.
pub(crate) fn answer_for(
    env: &Env,
    server: &dyn Server,
    slug: &str,
    pr: u64,
    fresh: bool,
) -> Answer {
    let path = format!(
        "/pr-context?repo={}&pr={pr}{}",
        slug.replace('/', "%2F"),
        if fresh { "&fresh=1" } else { "" }
    );

    readable(server.get(&path))
        .and_then(|(_, body)| parse_answer(&body))
        .unwrap_or_else(|| read_here(env, slug, pr, fresh))
}

/// What one run prints and how it ends.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Printed {
    pub(crate) code: i32,
    pub(crate) out: String,
    pub(crate) err: String,
}

/// The switches of the command line.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct Switches {
    /// Read GitHub again instead of serving the held bundle.
    pub(crate) fresh: bool,
    /// Whole bodies, hunks and log tails.
    pub(crate) full: bool,
    /// The bundle as JSON.
    pub(crate) json: bool,
}

/// What to print for the PR given an answer.
pub(crate) fn print_answer(slug: &str, pr: u64, answer: &Answer, shown: Switches) -> Printed {
    let Answer::Bundle {
        bundle,
        age_ms,
        note,
        ..
    } = answer
    else {
        let Answer::Missing { reason } = answer else {
            return Printed {
                code: 1,
                out: String::new(),
                err: String::new(),
            };
        };

        return Printed {
            code: 1,
            out: String::new(),
            err: format!("no context for {slug}#{pr}: {reason}\n"),
        };
    };
    let options = RenderOptions {
        full: shown.full,
        age_ms: *age_ms,
        note: note.as_ref().map(|text| format!("stale: {text}")),
    };
    let out = if shown.json {
        serde_json::to_string(&view_of(bundle, &options))
            .map_or_else(|_| String::new(), |text| format!("{text}\n"))
    } else {
        render_context(bundle, &options)
    };

    Printed {
        code: 0,
        out,
        err: String::new(),
    }
}

/// `pr context` with its arguments after the two command words.
pub(crate) fn run(
    env: &Env,
    git: &dyn Git,
    server: &dyn Server,
    args: &[&str],
    io: &mut Io<'_>,
) -> Exit {
    let flags = parse_flags(args, &["--fresh", "--full", "--json"]);
    let target = flags
        .as_ref()
        .map_err(|refusal| Refusal::new(refusal.0.clone()))
        .and_then(|found| resolve(env, git, found));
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
    let switches = flags.as_ref().map_or_else(
        |_| Switches::default(),
        |found| Switches {
            fresh: found.has("--fresh"),
            full: found.has("--full"),
            json: found.has("--json"),
        },
    );
    let answer = answer_for(env, server, &target.slug, target.pr, switches.fresh);
    let printed = print_answer(&target.slug, target.pr, &answer, switches);
    let wrote = io.out.write_all(printed.out.as_bytes()).is_ok()
        && io.err.write_all(printed.err.as_bytes()).is_ok();

    Exit::Code(if wrote { printed.code } else { 1 })
}

#[cfg(test)]
mod tests {
    use super::*;
    use pretty_assertions::assert_eq;
    use rstest::rstest;
    use std::path::Path;

    fn golden(file: &str) -> String {
        std::fs::read_to_string(
            Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("tests/golden")
                .join(file),
        )
        .unwrap_or_default()
    }

    /// The recorded bundle and options for the case.
    fn case(name: &str) -> (PrContext, RenderOptions) {
        let bundle = serde_json::from_str(&golden(&format!("pr-context-{name}.bundle.json")))
            .unwrap_or_else(|error| panic!("{name}: {error}"));
        let options: Value =
            serde_json::from_str(&golden(&format!("pr-context-{name}.options.json")))
                .unwrap_or_default();

        (
            bundle,
            RenderOptions {
                full: options
                    .get("full")
                    .and_then(Value::as_bool)
                    .unwrap_or_default(),
                age_ms: options
                    .get("ageMs")
                    .and_then(Value::as_u64)
                    .unwrap_or_default(),
                note: options
                    .get("note")
                    .and_then(Value::as_str)
                    .map(str::to_owned),
            },
        )
    }

    #[rstest]
    #[case("rich-short")]
    #[case("rich-full")]
    #[case("rich-note")]
    #[case("plain")]
    #[case("unmeasured")]
    fn a_bundle_renders_to_its_golden_text_and_json(#[case] name: &str) {
        let (bundle, options) = case(name);

        assert_eq!(
            render_context(&bundle, &options),
            golden(&format!("pr-context-{name}.txt")),
            "{name}"
        );
        assert_eq!(
            serde_json::to_string(&view_of(&bundle, &options))
                .map_or_else(|_| String::new(), |text| format!("{text}\n")),
            golden(&format!("pr-context-{name}.json")),
            "{name} --json"
        );
    }

    #[rstest]
    #[case("short", 600, "short")]
    #[case("abcdef", 3, "abc… (3 more characters; --full)")]
    #[case("😀😀😀", 4, "😀😀… (2 more characters; --full)")]
    #[case("😀😀😀", 3, "😀… (3 more characters; --full)")]
    fn a_long_body_is_cut_by_utf16_units_like_javascript(
        #[case] text: &str,
        #[case] keep: usize,
        #[case] want: &str,
    ) {
        assert_eq!(cut(text, keep), want);
    }

    #[test]
    fn a_missing_bundle_says_why_on_stderr_and_exits_one() {
        let printed = print_answer(
            "o/r",
            7,
            &Answer::Missing {
                reason: "rate limit reached".to_owned(),
            },
            Switches::default(),
        );

        assert_eq!(
            printed,
            Printed {
                code: 1,
                out: String::new(),
                err: "no context for o/r#7: rate limit reached\n".to_owned()
            }
        );
    }

    #[test]
    fn a_stale_note_is_shown_with_its_prefix() {
        let (bundle, options) = case("plain");
        let answer = Answer::Bundle {
            bundle: Box::new(bundle),
            age_ms: options.age_ms,
            stale: Some(true),
            note: Some("rate limit reached".to_owned()),
        };
        let printed = print_answer("o/r", 7, &answer, Switches::default());

        assert!(
            printed
                .out
                .contains("read 2m ago  (stale: rate limit reached)"),
            "{}",
            printed.out
        );
    }

    #[rstest]
    #[case(r#"{"ok":false,"reason":"paused","paused":true}"#, Some("paused"))]
    #[case(r#"{"ok":false}"#, None)]
    #[case(r#"{"ok":true,"bundle":{"v":1}}"#, None)]
    #[case("not json", None)]
    #[case("[]", None)]
    fn a_server_body_is_read_only_when_it_is_a_reply(
        #[case] body: &str,
        #[case] reason: Option<&str>,
    ) {
        let got = parse_answer(body).map(|answer| match answer {
            Answer::Missing { reason: why } => why,
            Answer::Bundle { .. } => "bundle".to_owned(),
        });

        assert_eq!(got.as_deref(), reason);
    }

    #[test]
    fn a_served_bundle_keeps_its_age_and_note() {
        let (bundle, _) = case("plain");
        let body = serde_json::json!({ "ok": true, "bundle": bundle, "ageMs": 4400, "stale": true, "note": "slow" });
        let Some(Answer::Bundle {
            age_ms,
            stale,
            note,
            ..
        }) = parse_answer(&body.to_string())
        else {
            panic!("not a bundle");
        };

        assert_eq!(
            (age_ms, stale, note.as_deref()),
            (4400, Some(true), Some("slow"))
        );
    }
}
