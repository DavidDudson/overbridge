//! An agent asks for one command it may not run itself: the argv is judged, stored, run at once only if the user
//! already allowed exactly it, else the agent waits for the user.

use std::path::Path;

use ob_argv::{Opt, parse};
use ob_request_policy::{CLAIM_MAX, Verdict, WHY_MAX, within};
use serde_json::{Value, json};

use crate::error::CommandError;
use crate::outcome::{DEFAULT_WAIT_SECONDS, EXIT_REFUSED, outcome_reply, wait_for};
use crate::reply::{Facts, Reply, reply_owned};
use crate::run::{Decision, RunCtx, judge, resolve_program, run_now, safe_path};
use crate::store::{NewRequest, Record, audit_line, create_request, find_grant};
use ob_request::argv_key;

/// A handed command waits on a person at a browser, so it gets longer than one the agent asked to run itself. Under
/// the daemon's limit on an action's child.
const SIGN_IN_SECONDS: i64 = 540;

#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Submit {
    pub(crate) argv: Vec<String>,
    pub(crate) why: String,
    /// Set on `for-you`: why the user must be the one to run it.
    pub(crate) why_you: Option<String>,
    pub(crate) reaches: Option<String>,
    pub(crate) undo: Option<String>,
    pub(crate) cwd: Option<String>,
    pub(crate) timeout_seconds: Option<i64>,
    pub(crate) wait_seconds: Option<i64>,
}

const FLAGS: [&str; 8] = [
    "--why",
    "--why-you",
    "--reaches",
    "--undo",
    "--cwd",
    "--timeout",
    "--wait",
    "--no-wait",
];

/// C0 and DEL runs become one space.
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

/// JavaScript's `Number(text)` when whole (empty is 0; decimal, exponent, 0x, 0o, 0b); past 64 bits it saturates.
pub(crate) fn js_integer(text: &str) -> Option<i64> {
    let text = js_trim(text);

    if text.is_empty() {
        return Some(0);
    }
    let radix = ["0x", "0X", "0o", "0O", "0b", "0B"]
        .iter()
        .find_map(|prefix| text.strip_prefix(prefix).map(|digits| (prefix, digits)));

    if let Some((prefix, digits)) = radix {
        let base = match prefix.get(1..) {
            Some("x" | "X") => 16,
            Some("o" | "O") => 8,
            _ => 2,
        };

        return match i64::from_str_radix(digits, base) {
            Ok(count) => Some(count),
            Err(_) if !digits.is_empty() && digits.chars().all(|digit| digit.is_digit(base)) => {
                Some(i64::MAX)
            }
            Err(_) => None,
        };
    }

    if !text
        .chars()
        .all(|letter| letter.is_ascii_digit() || "+-.eE".contains(letter))
    {
        return None;
    }
    let number: f64 = text.parse().ok()?;

    if !number.is_finite() || number.fract() != 0.0 {
        return None;
    }

    Some(
        format!("{number:.0}")
            .parse()
            .unwrap_or(if number < 0.0 { i64::MIN } else { i64::MAX }),
    )
}

/// `min` or more seconds.
fn whole(name: &'static str, text: &str, min: i64) -> Result<i64, CommandError> {
    js_integer(text)
        .filter(|count| *count >= min)
        .ok_or_else(|| CommandError::Seconds {
            name,
            min,
            text: text.to_owned(),
        })
}

const OPTIONS: [Opt; 8] = [
    Opt {
        name: "--why",
        value: true,
    },
    Opt {
        name: "--why-you",
        value: true,
    },
    Opt {
        name: "--reaches",
        value: true,
    },
    Opt {
        name: "--undo",
        value: true,
    },
    Opt {
        name: "--cwd",
        value: true,
    },
    Opt {
        name: "--timeout",
        value: true,
    },
    Opt {
        name: "--wait",
        value: true,
    },
    Opt {
        name: "--no-wait",
        value: false,
    },
];

/// `-- argv...` ends the flags. Without `--`, the argv is everything before the first flag. The error is the parser's
/// message.
pub(crate) fn parse_submit(args: &[String]) -> Result<Submit, CommandError> {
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
    let command: Vec<String> = dashes.map_or_else(
        || args.iter().take(flags_at).cloned().collect(),
        |at| args.iter().skip(at.saturating_add(1)).cloned().collect(),
    );
    let flags: Vec<String> = args.iter().take(flag_end).skip(flags_at).cloned().collect();
    let parsed = parse(&flags, &OPTIONS)?;

    if let Some(stray) = parsed.positionals().first() {
        return Err(CommandError::Stray(stray.clone()));
    }
    let why = js_trim(&controls_to_space(
        parsed.value("--why").unwrap_or_default(),
    ))
    .to_owned();

    if why.is_empty() {
        return Err(CommandError::WhyMissing);
    }

    if why.encode_utf16().count() > WHY_MAX {
        return Err(CommandError::WhyLong);
    }

    if command.is_empty() {
        return Err(CommandError::NoCommand);
    }
    let claim = |name: &'static str| {
        let text = js_trim(&controls_to_space(parsed.value(name).unwrap_or_default())).to_owned();

        if text.encode_utf16().count() > CLAIM_MAX {
            return Err(CommandError::ClaimLong { name });
        }

        Ok((!text.is_empty()).then_some(text))
    };
    let why_you = claim("--why-you")?;
    let (reaches, undo) = (claim("--reaches")?, claim("--undo")?);
    let timeout_seconds = parsed
        .value("--timeout")
        .map(|text| whole("timeout", text, 1))
        .transpose()?;
    let wait_seconds = if parsed.flag("--no-wait") {
        Some(0)
    } else {
        parsed
            .value("--wait")
            .map(|text| whole("wait", text, 0))
            .transpose()?
    };

    Ok(Submit {
        argv: command,
        why,
        why_you,
        reaches,
        undo,
        cwd: parsed.value("--cwd").map(str::to_owned),
        timeout_seconds,
        wait_seconds,
    })
}

/// JavaScript's `trim`: includes the BOM, not U+0085.
fn js_trim(text: &str) -> &str {
    text.trim_matches(|letter: char| {
        letter == '\u{feff}' || (letter != '\u{85}' && letter.is_whitespace())
    })
}

#[derive(Debug, PartialEq, Eq)]
struct Origin {
    session: Option<String>,
    turn: String,
    taint: Vec<String>,
}

/// `<meta>/agent/<ws>.origin.json`; none when missing or not what the hook writes.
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

/// Lexical `path.resolve(base, rel)`.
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

/// A pre-approved argv runs here, in the agent's process, only on a turn with no outside text, after the same checks.
fn run_if_approved(record: &Record, cwd: &str, facts: &Facts<'_>) -> Option<Reply> {
    let ctx = facts.runner;
    let key = argv_key(&record.argv);
    let allowed = ctx.allow.iter().any(|argv| argv_key(argv) == key);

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

/// The error is a command line the parser refuses or a store that cannot be written.
pub(crate) fn submit(args: &[String], facts: &Facts<'_>) -> Result<Reply, CommandError> {
    let asked = parse_submit(args)?;

    if asked.why_you.is_some() {
        return Err(CommandError::Stray("--why-you".to_owned()));
    }

    file_request(&asked, facts)
}

/// `for-you`: a command the agent hands to the user. It never runs on a standing approval, and the agent waits
/// until it is settled.
pub(crate) fn hand_over(args: &[String], facts: &Facts<'_>) -> Result<Reply, CommandError> {
    let asked = parse_submit(args)?;

    if asked.why_you.is_none() {
        return Err(CommandError::WhyYouMissing);
    }

    file_request(&asked, facts)
}

fn file_request(asked: &Submit, facts: &Facts<'_>) -> Result<Reply, CommandError> {
    let ctx: &RunCtx<'_> = facts.runner;
    let Some(ws) = facts.ws else {
        return Ok(refused(
            "overbridge request: run this from a workspace".to_owned(),
        ));
    };
    let ws_dir = (ctx.real)(&resolve_path(ctx.root, ws));
    let cwd = (ctx.real)(&resolve_path(ctx.cwd, asked.cwd.as_deref().unwrap_or(".")));

    if !within(&cwd, &ws_dir) {
        return Ok(refused(format!(
            "overbridge request: {cwd} is not inside workspace {ws}"
        )));
    }
    let longest = if asked.why_you.is_some() {
        ctx.timeout_seconds.max(SIGN_IN_SECONDS)
    } else {
        ctx.timeout_seconds
    };
    let timeout_seconds = asked
        .timeout_seconds
        .map_or(longest, |asked_for| asked_for.min(longest));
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
                ("argvKey", json!(argv_key(&asked.argv))),
                ("reason", json!(reason)),
            ],
        );

        return Ok(refused(format!(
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
            why_you: asked.why_you.as_deref(),
            reaches: asked.reaches.as_deref(),
            undo: asked.undo.as_deref(),
            taint: &taint,
            timeout_ms: timeout_seconds.saturating_mul(1000),
            manual: matches!(verdict, Verdict::Manual(_)),
        },
        &ctx.limits,
        ctx.new_id,
        (facts.now)(),
    )?;
    let record = match made {
        Ok(record) => record,
        Err(reason) => return Ok(refused(format!("overbridge request: {}", reason.0))),
    };

    if matches!(verdict, Verdict::Manual(_)) {
        return Ok(outcome_reply(&record, (facts.now)()));
    }

    let patience = if asked.why_you.is_some() {
        // until it expires unanswered, or the run it got times out
        (ctx.limits.expiry_ms / 1000).saturating_add(timeout_seconds)
    } else if let Some(ran) = run_if_approved(&record, &cwd, facts) {
        return Ok(ran);
    } else {
        DEFAULT_WAIT_SECONDS
    };
    let waited = wait_for(facts, &record.id, asked.wait_seconds.unwrap_or(patience));

    Ok(outcome_reply(&waited.unwrap_or(record), (facts.now)()))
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
            why_you: None,
            reaches: None,
            undo: None,
            cwd: parsed["cwd"].as_str().map(str::to_owned),
            timeout_seconds: parsed["timeoutSeconds"].as_i64(),
            wait_seconds: parsed["waitSeconds"].as_i64(),
        }
    }

    #[test]
    fn claims_are_optional_cleaned_and_capped() {
        let parse = |words: &[&str]| {
            let args: Vec<String> = words.iter().map(|word| (*word).to_owned()).collect();

            parse_submit(&args)
                .map(|asked| (asked.reaches, asked.undo))
                .map_err(|err| err.to_string())
        };
        let long = "x".repeat(201);

        assert_eq!(
            parse(&["--why", "w", "--reaches", " staging\nonly ", "--", "ls"]),
            Ok((Some("staging only".to_owned()), None))
        );
        assert_eq!(
            parse(&["--why", "w", "--undo", &long, "--", "ls"]),
            Err("--undo is longer than 200 characters".to_owned())
        );
    }

    /// Each recorded line gives what the parser returns or the message it throws.
    #[test]
    fn every_recorded_command_line_parses_as_typescript_parsed_it() {
        let golden =
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/golden/submit-parse.json");
        let cases: Value =
            serde_json::from_str(&std::fs::read_to_string(golden).expect("golden")).expect("json");
        let list = cases.as_array().expect("cases");

        assert_eq!(list.len(), 79);
        for case in list {
            let args: Vec<String> = case["args"]
                .as_array()
                .expect("args")
                .iter()
                .map(|arg| arg.as_str().expect("arg").to_owned())
                .collect();
            let wanted = case["error"].as_str().map_or_else(
                || Ok(expected(&case["parsed"])),
                |message| Err(message.to_owned()),
            );

            assert_eq!(
                parse_submit(&args).map_err(|err| err.to_string()),
                wanted,
                "{args:?}"
            );
        }
    }
}
