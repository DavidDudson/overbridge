//! An agent asks for one command it may not run itself (`submit` in `src/request-cmd.ts`): the argv is judged, stored, run at once only if the
//! user already allowed exactly it, else the agent waits for the user.

use std::path::Path;

use ob_request_policy::{Verdict, WHY_MAX, within};
use serde_json::{Value, json};

use crate::outcome::{DEFAULT_WAIT_SECONDS, EXIT_REFUSED, outcome_reply, wait_for};
use crate::reply::{Facts, Reply, reply_owned};
use crate::run::{Decision, RunCtx, judge, resolve_program, run_now, safe_path};
use crate::store::{NewRequest, Record, argv_key_of, audit_line, create_request, find_grant};

/// What an agent asked for, from its command line.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Submit {
    pub(crate) argv: Vec<String>,
    pub(crate) why: String,
    pub(crate) cwd: Option<String>,
    pub(crate) timeout_seconds: Option<i64>,
    pub(crate) wait_seconds: Option<i64>,
}

const FLAGS: [&str; 5] = ["--why", "--cwd", "--timeout", "--wait", "--no-wait"];

/// Each run of control characters (C0 and DEL) becomes one space.
fn controls_to_space(text: &str) -> String {
    let mut out = String::new();
    let mut in_run = false;

    for letter in text.chars() {
        let control = letter <= '\u{1f}' || letter == '\u{7f}';

        if !control {
            out.push(letter);
        } else if !in_run {
            out.push(' ');
        }
        in_run = control;
    }

    out
}

/// A whole number of seconds in plain digits, `min` or more.
fn whole(text: &str, min: i64) -> Option<i64> {
    if text.is_empty() || !text.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }

    text.parse().ok().filter(|count| *count >= min)
}

/// The flags of a command line: the values given for each, the last one winning. None for any shape the TypeScript parser reads differently or
/// refuses (it then prints the message): an unknown flag, a stray word, a missing value, a value that starts with a dash.
fn read_flags(tokens: &[String]) -> Option<[Option<String>; 5]> {
    let mut found: [Option<String>; 5] = [None, None, None, None, None];
    let mut rest = tokens.iter();

    while let Some(token) = rest.next() {
        let (name, inline) = token
            .split_once('=')
            .map_or((token.as_str(), None), |(name, value)| (name, Some(value)));
        let at = FLAGS.iter().position(|flag| *flag == name)?;

        if name == "--no-wait" {
            if inline.is_some() {
                return None;
            }
            *found.get_mut(at)? = Some(String::new());

            continue;
        }
        let value = match inline {
            Some(value) => value.to_owned(),
            None => rest.next().filter(|next| !next.starts_with('-'))?.clone(),
        };

        *found.get_mut(at)? = Some(value);
    }

    Some(found)
}

/// `-- argv...` ends the flags. Without `--`, the argv is everything before the first flag, so a request can still read
/// `overbridge request git status --why x`.
pub(crate) fn parse_submit(args: &[String]) -> Option<Submit> {
    let dashes = args.iter().position(|arg| arg == "--");
    let first_flag = args.iter().position(|arg| {
        FLAGS.iter().any(|flag| {
            arg == flag
                || arg
                    .strip_prefix(flag)
                    .is_some_and(|rest| rest.starts_with('='))
        })
    });
    let flags_at = match dashes {
        Some(_) => 0,
        None => first_flag.unwrap_or(args.len()),
    };
    let flag_end = dashes.unwrap_or(args.len());
    let command: Vec<String> = match dashes {
        Some(at) => args.get(at.saturating_add(1)..)?.to_vec(),
        None => args.get(..flags_at)?.to_vec(),
    };
    let [why, cwd, timeout, wait, no_wait] = read_flags(args.get(flags_at..flag_end)?)?;
    let why = js_trim(&controls_to_space(&why?)).to_owned();

    if why.is_empty() || why.encode_utf16().count() > WHY_MAX || command.is_empty() {
        return None;
    }
    let timeout_seconds = match timeout {
        Some(text) => Some(whole(&text, 1)?),
        None => None,
    };
    let wait_seconds = match (no_wait, wait) {
        (Some(_), _) => Some(0),
        (None, Some(text)) => Some(whole(&text, 0)?),
        (None, None) => None,
    };

    Some(Submit {
        argv: command,
        why,
        cwd,
        timeout_seconds,
        wait_seconds,
    })
}

/// JavaScript's `trim`: white space and line terminators, with the byte order mark and without U+0085.
fn js_trim(text: &str) -> &str {
    text.trim_matches(|letter: char| {
        letter == '\u{feff}' || (letter != '\u{85}' && letter.is_whitespace())
    })
}

/// The hook's record of the turn that is running: the reasons it is tainted, and which session and turn it is.
#[derive(Debug, PartialEq, Eq)]
struct Origin {
    session: Option<String>,
    turn: String,
    taint: Vec<String>,
}

/// `<meta>/agent/<ws>.origin.json`, or None when it is missing or not what the hook writes.
fn read_origin(meta: &Path, ws: &str) -> Option<Origin> {
    let text =
        std::fs::read_to_string(meta.join("agent").join(format!("{ws}.origin.json"))).ok()?;
    let raw: Value = serde_json::from_str(&text).ok()?;
    let object = raw.as_object()?;

    raw.get("startedAt")?.as_i64()?;

    Some(Origin {
        session: object
            .get("session")
            .and_then(Value::as_str)
            .map(str::to_owned),
        turn: object.get("turn")?.as_str()?.to_owned(),
        taint: object
            .get("taint")?
            .as_array()?
            .iter()
            .map(|reason| reason.as_str().map(str::to_owned))
            .collect::<Option<Vec<String>>>()?,
    })
}

/// A lexical `path.resolve(base, rel)`.
fn resolve_path(base: &str, rel: &str) -> String {
    let joined = if rel.starts_with('/') {
        rel.to_owned()
    } else {
        format!("{base}/{rel}")
    };
    let mut parts: Vec<&str> = Vec::new();

    for part in joined.split('/') {
        match part {
            "" | "." => {}
            ".." => {
                parts.pop();
            }
            other => parts.push(other),
        }
    }

    format!("/{}", parts.join("/"))
}

fn refused(text: String) -> Reply {
    reply_owned(EXIT_REFUSED, &[text])
}

/// A pre-approved argv runs here, in the agent's process, only on a turn with no outside text, and only after the same checks.
fn run_if_approved(record: &Record, cwd: &str, facts: &Facts<'_>) -> Option<Reply> {
    let ctx = facts.runner;
    let key = argv_key_of(&record.argv);
    let allowed = ctx.allow.iter().any(|argv| argv_key_of(argv) == key);

    if record.tainted
        || !(allowed || find_grant(facts.meta, (&record.ws, &key, cwd), (facts.now)()).is_some())
    {
        return None;
    }
    let decision = if allowed {
        Decision::Allowed
    } else {
        Decision::Workspace
    };

    Some(match run_now(record, decision, ctx, facts.now) {
        Ok(ran) => outcome_reply(&ran, (facts.now)()),
        Err(reason) => refused(format!("overbridge request: {reason}")),
    })
}

/// Judge the argv, store the request, run it at once only if the user already allowed exactly it, else wait for the user. None when the
/// command line is not a shape this port reads.
pub(crate) fn submit(args: &[String], facts: &Facts<'_>) -> Option<Reply> {
    let asked = parse_submit(args)?;
    let ctx: &RunCtx<'_> = facts.runner;
    let Some(ws) = facts.ws else {
        return Some(refused(
            "overbridge request: run this from a workspace".to_owned(),
        ));
    };
    let ws_dir = (ctx.real)(&resolve_path(ctx.root, ws));
    let cwd = (ctx.real)(&resolve_path(ctx.cwd, asked.cwd.as_deref().unwrap_or(".")));

    if !within(&cwd, &ws_dir) {
        return Some(refused(format!(
            "overbridge request: {cwd} is not inside workspace {ws}"
        )));
    }
    let timeout_seconds = asked
        .timeout_seconds
        .map_or(ctx.timeout_seconds, |asked_for| {
            asked_for.min(ctx.timeout_seconds)
        });
    let first = asked.argv.first().map_or("", String::as_str);
    let dirs = safe_path((ctx.env)("PATH").as_deref(), ctx.root);
    let verdict = resolve_program(first, &dirs, ctx.real).map_or_else(
        || Verdict::Deny(format!("{first} is not an executable on a safe PATH")),
        |program| judge((ws, &cwd), &asked.argv, ctx, &program),
    );

    if let Verdict::Deny(reason) = &verdict {
        audit_line(
            facts.meta,
            ("rejected", "-", ws),
            (facts.now)(),
            &[
                ("program", json!(asked.argv.first())),
                ("argvKey", json!(argv_key_of(&asked.argv))),
                ("reason", json!(reason)),
            ],
        );

        return Some(refused(format!(
            "overbridge request: refused, this can never be requested: {reason}"
        )));
    }
    let origin = read_origin(facts.meta, ws);
    let taint = origin.as_ref().map_or_else(
        || vec!["no hook record of this turn, so it is treated as tainted".to_owned()],
        |found| found.taint.clone(),
    );
    let made = create_request(
        facts.meta,
        &NewRequest {
            argv: &asked.argv,
            cwd: &cwd,
            ws,
            session: origin.as_ref().and_then(|found| found.session.as_deref()),
            turn: origin.as_ref().map(|found| found.turn.as_str()),
            why: &asked.why,
            taint: &taint,
            timeout_ms: timeout_seconds.saturating_mul(1000),
            manual: matches!(verdict, Verdict::Manual(_)),
        },
        &ctx.limits,
        ctx.new_id,
        (facts.now)(),
    )
    .ok()?;
    let record = match made {
        Ok(record) => record,
        Err(reason) => return Some(refused(format!("overbridge request: {}", reason.0))),
    };

    if matches!(verdict, Verdict::Manual(_)) {
        return Some(outcome_reply(&record, (facts.now)()));
    }

    if let Some(ran) = run_if_approved(&record, &cwd, facts) {
        return Some(ran);
    }
    let waited = wait_for(
        facts,
        &record.id,
        asked.wait_seconds.unwrap_or(DEFAULT_WAIT_SECONDS),
    );

    Some(outcome_reply(&waited.unwrap_or(record), (facts.now)()))
}

#[cfg(test)]
mod flow_tests;

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;
    use serde_json::Value;

    use super::{Submit, parse_submit};

    fn expected(parsed: &Value) -> Submit {
        let words = |key: &str| -> Vec<String> {
            parsed[key]
                .as_array()
                .expect("a list")
                .iter()
                .map(|word| word.as_str().expect("a word").to_owned())
                .collect()
        };

        Submit {
            argv: words("argv"),
            why: parsed["why"].as_str().expect("why").to_owned(),
            cwd: parsed["cwd"].as_str().map(str::to_owned),
            timeout_seconds: parsed["timeoutSeconds"].as_i64(),
            wait_seconds: parsed["waitSeconds"].as_i64(),
        }
    }

    /// The TypeScript parser on 59 command lines. Where it refuses (25) this port returns nothing and the TypeScript CLI prints why; the plain
    /// forms JavaScript's number parser also reads (an exponent, hex, padding) are left to it the same way.
    #[test]
    fn every_recorded_command_line_parses_as_typescript_parsed_it() {
        let golden =
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/golden/submit-parse.json");
        let cases: Value =
            serde_json::from_str(&std::fs::read_to_string(golden).expect("golden")).expect("json");
        let list = cases.as_array().expect("cases");
        let left_to_typescript = ["1e2", "0x10", " 5 "];

        assert_eq!(list.len(), 59);
        for case in list {
            let args: Vec<String> = case["args"]
                .as_array()
                .expect("args")
                .iter()
                .map(|arg| arg.as_str().expect("arg").to_owned())
                .collect();
            let wanted = if case["error"].as_bool() == Some(true)
                || args
                    .iter()
                    .any(|arg| left_to_typescript.contains(&arg.as_str()))
            {
                None
            } else {
                Some(expected(&case["parsed"]))
            };

            assert_eq!(parse_submit(&args), wanted, "{args:?}");
        }
    }
}
