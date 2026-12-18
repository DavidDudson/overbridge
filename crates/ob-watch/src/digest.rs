//! The digest the watch types into an agent's task (`src/watch-digest.ts`): what the cached PR context bundle holds about
//! the trigger, short enough that the round trips it saves are not spent on a long prompt. The task is typed as one line, so the
//! digest is one line too. Only a bot thread shows comment text, as quoted data: a human's words never ride in an automated prompt,
//! and no CI log text rides either (a failing check is named; `pr_context` has its tail).

use ob_gh::PrContext;

use crate::trigger::Wants;

/// The whole digest, in characters; longer is cut and says so. The full bundle stays on disk.
pub(crate) const MAX_DIGEST_CHARS: usize = 1800;

const MAX_THREADS: usize = 8;
const MAX_FAILING: usize = 4;
const MAX_FILES: usize = 8;
const SNIPPET_CHARS: usize = 100;
const NAME_CHARS: usize = 60;

/// A held bundle, where it is on disk and how old it is.
#[derive(Debug, Clone, Copy)]
pub struct DigestSource<'a> {
    /// The bundle.
    pub bundle: &'a PrContext,
    /// Where the full bundle is.
    pub file: &'a str,
    /// Milliseconds since it was read.
    pub age_ms: u64,
}

/// `ms` as the short age the digest names: seconds under 90 s, minutes under 90 min, else hours.
#[must_use]
pub fn age_text(ms: u64) -> String {
    let secs = ms.saturating_add(500) / 1000;
    if secs < 90 {
        format!("{secs}s")
    } else if secs < 5400 {
        format!("{}m", secs.saturating_add(30) / 60)
    } else {
        format!("{}h", secs.saturating_add(1800) / 3600)
    }
}

fn flat(secs: &str) -> String {
    secs.chars()
        .map(|ch| if ch.is_control() { ' ' } else { ch })
        .collect::<String>()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

fn clip(text: &str, max: usize) -> String {
    if text.chars().count() <= max {
        text.to_owned()
    } else {
        let mut cut: String = text.chars().take(max.saturating_sub(1)).collect();
        cut.push('…');
        cut
    }
}

fn more(shown: usize, total: usize) -> String {
    if total > shown {
        format!(" (+{} more)", total.saturating_sub(shown))
    } else {
        String::new()
    }
}

/// The text before the first whitespace that follows `.`, `!` or `?`.
fn first_sentence(text: &str) -> &str {
    let mut prev = None;
    for (index, ch) in text.char_indices() {
        if ch.is_whitespace() && matches!(prev, Some('.' | '!' | '?')) {
            return text.get(..index).unwrap_or(text);
        }
        prev = Some(ch);
    }
    text
}

fn threads_part(context: &PrContext) -> String {
    if context.threads.is_empty() {
        return String::new();
    }
    let rows: Vec<String> = context
        .threads
        .iter()
        .take(MAX_THREADS)
        .map(|thread| {
            let line = thread
                .line
                .map_or_else(String::new, |line_no| format!(":{line_no}"));
            let outdated = if thread.outdated { " outdated" } else { "" };
            let first = if thread.bot {
                thread
                    .comments
                    .first()
                    .map_or_else(String::new, |ch| first_sentence(&flat(&ch.body)).to_owned())
            } else {
                String::new()
            };
            let kind = if thread.bot { "bot " } else { "human " };
            let quote = if first.is_empty() {
                String::new()
            } else {
                format!(" \"{}\"", clip(&first, SNIPPET_CHARS))
            };
            format!(
                "{} {}{line}{outdated} [{kind}{}]{quote}",
                thread.id, thread.path, thread.author
            )
        })
        .collect();
    format!(
        "Unresolved threads ({}): {}{}.",
        context.threads.len(),
        rows.join("; "),
        more(rows.len(), context.threads.len())
    )
}

fn failing_part(context: &PrContext) -> String {
    if context.failing.is_empty() {
        return String::new();
    }
    let rows: Vec<String> = context
        .failing
        .iter()
        .take(MAX_FAILING)
        .map(|file| clip(&flat(&file.name), NAME_CHARS))
        .collect();
    format!(
        "Failing checks ({}): {}{}.",
        context.failing.len(),
        rows.join("; "),
        more(rows.len(), context.failing.len())
    )
}

fn conflict_part(context: &PrContext, age_ms: u64) -> String {
    let ch = &context.conflict;
    if !ch.known {
        let why = ch
            .reason
            .as_deref()
            .filter(|reason| !reason.is_empty())
            .map_or_else(String::new, |reason| format!(": {}", flat(reason)));
        return format!("Conflicts not measured{why}.");
    }
    // the trigger says it conflicts now: a bundle that says otherwise is older than the base's move, not a contradiction to act on
    if ch.conflicts != Some(true) {
        return format!(
            "Bundle shows no conflict as of {} ago; read it again with `fresh`.",
            age_text(age_ms)
        );
    }
    let files = ch.files.as_deref().unwrap_or_default();
    let shown = files.len().min(MAX_FILES);
    format!(
        "Behind {}, conflicts in {}{}.",
        ch.behind
            .map_or_else(|| "undefined".to_owned(), |max| max.to_string()),
        files.get(..shown).unwrap_or_default().join(", "),
        more(shown, files.len())
    )
}

/// The digest of `src` for `wants`, or none when it has nothing to say. The bundle's age is in it, so a stale read is visible,
/// and so is the way to the rest.
#[must_use]
pub fn digest_of(src: DigestSource<'_>, wants: Wants) -> Option<String> {
    let context = src.bundle;
    let mut parts: Vec<String> = Vec::new();
    if wants.feedback {
        parts.push(threads_part(context));
    }
    if wants.feedback || wants.ci {
        parts.push(failing_part(context));
    }
    // a feedback digest names conflicts only when the bundle found some; a conflict trigger always says what the bundle holds
    if wants.conflict
        || (wants.feedback && context.conflict.known && context.conflict.conflicts == Some(true))
    {
        parts.push(conflict_part(context, src.age_ms));
    }
    let body = parts
        .into_iter()
        .filter(|part| !part.is_empty())
        .collect::<Vec<_>>()
        .join(" ");
    if body.is_empty() {
        return None;
    }
    let tail = format!(
        "Bundle read {} ago at {}; the rest, with log tails: `overbridge pr context` (the `pr_context` tool), `fresh` to read GitHub again.",
        age_text(src.age_ms),
        src.file
    );
    let room = MAX_DIGEST_CHARS.saturating_sub(tail.chars().count().saturating_add(1));
    let head = if body.chars().count() <= room {
        body
    } else {
        let mut cut: String = body.chars().take(room.saturating_sub(1)).collect();
        cut.push('…');
        cut
    };
    Some(format!("{head} {tail}"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use pretty_assertions::assert_eq;
    use rstest::rstest;
    use serde_json::{Value, json};

    fn bundle(threads: &Value, failing: &Value, conflict: &Value) -> PrContext {
        serde_json::from_value(json!({
            "v": 2, "slug": "o/r", "pr": 7, "title": "t", "state": "OPEN", "url": "u",
            "headSha": "abc", "baseRef": "main", "baseSha": "def", "mergeable": "MERGEABLE",
            "mergeStateStatus": "CLEAN", "checks": "FAILURE", "updatedAt": "2026-12-15T10:00:00Z",
            "builtAt": 0, "key": "k", "threads": threads, "reviews": [], "requested": [],
            "rows": [], "failing": failing, "conflict": conflict, "truncated": []
        }))
        .unwrap()
    }

    fn thread(bot: bool, body: &str) -> Value {
        json!({
            "id": "T1", "path": "src/a.ts", "line": 12, "outdated": false, "hunk": "",
            "author": if bot { "coderabbitai" } else { "dave" }, "bot": bot,
            "comments": [{ "id": "C1", "author": "x", "bot": bot, "body": body, "createdAt": "", "updatedAt": "" }]
        })
    }

    const FEEDBACK: Wants = Wants {
        feedback: true,
        conflict: false,
        ci: false,
    };
    const TAIL: &str = "Bundle read 2m ago at /m/ctx.json; the rest, with log tails: `overbridge pr context` (the `pr_context` tool), `fresh` to read GitHub again.";

    fn digest(context: &PrContext, wants: Wants) -> Option<String> {
        digest_of(
            DigestSource {
                bundle: context,
                file: "/m/ctx.json",
                age_ms: 120_000,
            },
            wants,
        )
    }

    #[rstest]
    #[case(0, "0s")]
    #[case(89_000, "89s")]
    #[case(90_000, "2m")]
    #[case(5_399_000, "90m")]
    #[case(5_400_000, "2h")]
    fn ages(#[case] ms: u64, #[case] want: &str) {
        assert_eq!(age_text(ms), want);
    }

    #[test]
    fn a_bot_thread_shows_its_first_sentence_and_a_human_one_never_shows_text() {
        let context = bundle(
            &json!([
                thread(true, "Use a\nconst here. And more."),
                thread(false, "secret words")
            ]),
            &json!([]),
            &json!({ "known": true, "conflicts": false }),
        );
        assert_eq!(
            digest(&context, FEEDBACK),
            Some(format!(
                "Unresolved threads (2): T1 src/a.ts:12 [bot coderabbitai] \"Use a const here.\"; T1 src/a.ts:12 [human dave].{}{TAIL}",
                " "
            ))
        );
    }

    #[test]
    fn failing_checks_are_named_and_capped() {
        let failing: Vec<Value> = (1..=6)
            .map(|index| json!({ "name": format!("job {index}"), "state": "FAILURE", "link": "" }))
            .collect();
        let context = bundle(
            &json!([]),
            &json!(failing),
            &json!({ "known": true, "conflicts": false }),
        );
        assert_eq!(
            digest(
                &context,
                Wants {
                    feedback: false,
                    conflict: false,
                    ci: true
                }
            ),
            Some(format!(
                "Failing checks (6): job 1; job 2; job 3; job 4 (+2 more). {TAIL}"
            ))
        );
    }

    #[rstest]
    #[case(json!({ "known": false, "reason": "no clone" }), "Conflicts not measured: no clone.")]
    #[case(json!({ "known": true, "conflicts": false }), "Bundle shows no conflict as of 2m ago; read it again with `fresh`.")]
    #[case(json!({ "known": true, "conflicts": true, "behind": 3, "files": ["a", "b"] }), "Behind 3, conflicts in a, b.")]
    fn a_conflict_trigger_always_says_what_the_bundle_holds(
        #[case] conflict: Value,
        #[case] body: &str,
    ) {
        let context = bundle(&json!([]), &json!([]), &conflict);
        assert_eq!(
            digest(
                &context,
                Wants {
                    feedback: false,
                    conflict: true,
                    ci: false
                }
            ),
            Some(format!("{body} {TAIL}"))
        );
    }

    #[test]
    fn nothing_to_say_is_no_digest() {
        let context = bundle(
            &json!([]),
            &json!([]),
            &json!({ "known": true, "conflicts": false }),
        );
        assert_eq!(digest(&context, FEEDBACK), None);
    }

    #[test]
    fn a_long_body_is_cut_to_the_cap_and_keeps_the_tail() {
        let many: Vec<Value> = (0..8).map(|_| thread(true, &"x".repeat(400))).collect();
        let context = bundle(
            &json!(many),
            &json!([]),
            &json!({ "known": true, "conflicts": false }),
        );
        let got = digest(&context, FEEDBACK).unwrap();
        assert_eq!(got.chars().count() <= MAX_DIGEST_CHARS, true);
        assert_eq!(got.ends_with(TAIL), true);
    }
}
