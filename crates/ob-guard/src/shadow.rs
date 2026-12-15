//! The shadow run: `ob guard-shadow --version <v> --ts allow|block [--reason <text>]` reads the hook payload on stdin,
//! decides it as the Rust guard would, and appends a record to `<meta>/guard-shadow/<ws>.jsonl` when its answer
//! differs from the TypeScript guard's. Matches write nothing. Nothing is printed and the exit code is always 0:
//! the TypeScript guard has already answered.

use std::io::Write;
use std::path::{Path, PathBuf};

use ob_proto::hook::HookInput;
use serde_json::{Value, json};

use crate::config::{self, Sources};
use crate::paths::resolve;
use crate::tools::{Ctx, Verdict, check};

/// What the TypeScript guard answered, from the command line.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Reported {
    pub version: String,
    pub block: bool,
    pub reason: Option<String>,
}

/// Read `--version`, `--ts` and `--reason`.
///
/// # Errors
/// A missing or unknown flag.
pub fn parse_args(args: &[String]) -> Result<Reported, String> {
    let (mut version, mut ts, mut reason) = (None, None, None);
    let mut it = args.iter();

    while let Some(flag) = it.next() {
        let value = it.next().ok_or_else(|| format!("{flag} needs a value"))?;

        match flag.as_str() {
            "--version" => version = Some(value.clone()),
            "--ts" => ts = Some(value.clone()),
            "--reason" => reason = Some(value.clone()),
            other => return Err(format!("unknown flag {other}")),
        }
    }

    let block = match ts.as_deref() {
        Some("allow") => false,
        Some("block") => true,
        _ => return Err("--ts takes allow or block".to_owned()),
    };

    Ok(Reported {
        version: version.ok_or("--version is required")?,
        block,
        reason,
    })
}

/// Variable lookups, so a test needs no process environment.
pub trait Vars {
    fn get(&self, key: &str) -> Option<String>;
}

impl<F: Fn(&str) -> Option<String>> Vars for F {
    fn get(&self, key: &str) -> Option<String> {
        self(key)
    }
}

/// How one comparison ended.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Outcome {
    /// Rust does not judge this call (Bash, the orchestrator, the ship-ask rule, a legacy variable).
    Skipped(&'static str),
    Matched,
    /// The record to write.
    Mismatch(Value),
}

fn answer(block: bool, reason: Option<&str>) -> Value {
    if block {
        json!({ "verdict": "block", "reason": reason.unwrap_or_default() })
    } else {
        json!({ "verdict": "allow" })
    }
}

/// The workspaces root: `OVERBRIDGE_ROOT` or `~/workspaces`, symlinks resolved when it exists.
fn root_of(vars: &dyn Vars, home: &Path) -> PathBuf {
    let dir = vars
        .get("OVERBRIDGE_ROOT")
        .map_or_else(|| home.join("workspaces"), PathBuf::from);
    let dir = resolve(&std::env::current_dir().unwrap_or_default(), &dir);

    std::fs::canonicalize(&dir).unwrap_or(dir)
}

/// `workspaceOf`: the first folder of `dir` under `root`, unless it is hidden.
fn workspace_of(root: &Path, dir: &Path) -> Option<String> {
    let rel = resolve(Path::new("/"), dir)
        .strip_prefix(root)
        .ok()?
        .to_path_buf();
    let first = rel.components().next()?.as_os_str().to_str()?.to_owned();

    (!first.starts_with('.')).then_some(first)
}

/// Whether `ws` is a review environment: its state entry has a `review` key. A state file that cannot be used counts as
/// one for a workspace named like one, so the guard fails closed where it matters.
fn is_review(meta: &Path, ws: &str) -> bool {
    let by_name = ws.starts_with("review-");
    let text = match std::fs::read_to_string(meta.join("state.json")) {
        Ok(t) => t,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return false,
        Err(_) => return by_name,
    };
    let Ok(Value::Object(state)) = serde_json::from_str::<Value>(&text) else {
        return by_name;
    };
    let Some(Value::Object(workspaces)) = state.get("workspaces") else {
        return by_name;
    };

    workspaces
        .get(ws)
        .and_then(Value::as_object)
        .is_some_and(|w| w.contains_key("review"))
}

/// Decide `payload` as the Rust guard would and compare it with `reported`.
///
/// # Errors
/// A payload that is not a hook input; the caller records nothing for it.
pub fn compare(
    payload: &str,
    reported: &Reported,
    vars: &dyn Vars,
    now_ms: u128,
) -> Result<Outcome, String> {
    let input: HookInput = serde_json::from_str(payload).map_err(|e| format!("payload: {e}"))?;
    let legacy_only = |new: &str, old: &str| vars.get(new).is_none() && vars.get(old).is_some();

    if legacy_only("OVERBRIDGE_ROOT", "WS_ROOT") || legacy_only("OVERBRIDGE_NAME", "WS_NAME") {
        return Ok(Outcome::Skipped("legacy variable"));
    }

    let named = vars.get("OVERBRIDGE_NAME").filter(|n| !n.is_empty());

    if vars.get("OVERBRIDGE_TAB").is_some_and(|t| !t.is_empty()) && named.is_none() {
        return Ok(Outcome::Skipped("orchestrator"));
    }

    let home = PathBuf::from(vars.get("HOME").ok_or("HOME is not set")?);
    let root = root_of(vars, &home);
    let cwd = input
        .agent_cwd
        .clone()
        .or_else(|| input.cwd.clone())
        .map(PathBuf::from)
        .or_else(|| std::env::current_dir().ok());
    let Some(ws) = named.or_else(|| cwd.as_deref().and_then(|c| workspace_of(&root, c))) else {
        return Ok(compared(&input, reported, &Verdict::Allow, "", now_ms));
    };
    let meta = root.join(".overbridge");
    let cache = meta.join("guard-config.json");
    let config_file = root.join("config.yml");
    let sources = Sources {
        cache: &cache,
        config: &config_file,
        version: &reported.version,
        no_cache: vars
            .get("OVERBRIDGE_NO_GUARD_CACHE")
            .is_some_and(|v| !v.is_empty()),
    };

    // an unreadable config fails closed, as the TypeScript guard does
    let verdict = match config::load(&sources) {
        Ok(cfg) => {
            let ctx = Ctx {
                root,
                ws: ws.clone(),
                home,
                read_paths: cfg.read_paths,
                read_root_config: cfg.read_root_config,
                review: is_review(&meta, &ws),
            };

            check(&input, &ctx)
        }
        Err(e) => Verdict::Block(format!("internal error, blocking to be safe: {e}")),
    };

    Ok(compared(&input, reported, &verdict, &ws, now_ms))
}

fn compared(
    input: &HookInput,
    reported: &Reported,
    verdict: &Verdict,
    ws: &str,
    now_ms: u128,
) -> Outcome {
    let (block, reason) = match verdict {
        Verdict::Deferred(why) => return Outcome::Skipped(why),
        Verdict::Allow => (false, None),
        Verdict::Block(r) => (true, Some(r.as_str())),
    };
    let kind = if block != reported.block {
        "verdict"
    } else if block && reason != reported.reason.as_deref() {
        "reason"
    } else {
        return Outcome::Matched;
    };

    Outcome::Mismatch(json!({
        "at": u64::try_from(now_ms).unwrap_or(u64::MAX),
        "ws": ws,
        "tool": input.tool_name.as_deref().unwrap_or(""),
        "kind": kind,
        "ts": answer(reported.block, reported.reason.as_deref()),
        "rust": answer(block, reason),
    }))
}

/// Append `record` to `<meta>/guard-shadow/<ws>.jsonl`.
///
/// # Errors
/// The folder or the file cannot be written.
pub fn append(meta: &Path, record: &Value) -> Result<(), String> {
    let ws = record
        .get("ws")
        .and_then(Value::as_str)
        .filter(|w| !w.is_empty())
        .unwrap_or("unbound");
    let dir = meta.join("guard-shadow");

    std::fs::create_dir_all(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;

    let file = dir.join(format!("{ws}.jsonl"));
    let mut out = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(&file)
        .map_err(|e| format!("{}: {e}", file.display()))?;

    // one write, so concurrent shadow runs interleave whole lines
    out.write_all(format!("{record}\n").as_bytes())
        .map_err(|e| format!("{}: {e}", file.display()))
}

/// The whole run for this process: `args` after `guard-shadow`, the payload from `stdin`.
///
/// # Errors
/// Bad arguments or payload, or a record that cannot be written; the caller exits 0 whatever happens.
pub fn run(args: &[String], stdin: &str, vars: &dyn Vars, now_ms: u128) -> Result<Outcome, String> {
    let reported = parse_args(args)?;
    let outcome = compare(stdin, &reported, vars, now_ms)?;

    if let Outcome::Mismatch(record) = &outcome {
        let home = PathBuf::from(vars.get("HOME").ok_or("HOME is not set")?);

        append(&root_of(vars, &home).join(".overbridge"), record)?;
    }

    Ok(outcome)
}

#[cfg(test)]
mod tests {
    use super::*;
    use pretty_assertions::assert_eq;

    fn vars(root: &Path, extra: &[(&str, &str)]) -> impl Fn(&str) -> Option<String> {
        let mut all: Vec<(String, String)> = vec![
            ("OVERBRIDGE_ROOT".into(), root.display().to_string()),
            ("HOME".into(), "/home/u".into()),
            ("OVERBRIDGE_NAME".into(), "ws1".into()),
        ];
        all.extend(
            extra
                .iter()
                .map(|(k, v)| ((*k).to_owned(), (*v).to_owned())),
        );

        move |k| {
            all.iter()
                .rev()
                .find(|(n, _)| n == k)
                .map(|(_, v)| v.clone())
        }
    }

    fn read_of(path: &str) -> String {
        serde_json::json!({ "hook_event_name": "PreToolUse", "cwd": "/x", "tool_name": "Read", "tool_input": { "file_path": path } }).to_string()
    }

    fn args(ts: &[&str]) -> Vec<String> {
        ["--version", "dev", "--ts"]
            .iter()
            .chain(ts)
            .map(|s| (*s).to_owned())
            .collect()
    }

    fn root() -> (tempfile::TempDir, PathBuf) {
        let dir = tempfile::tempdir().unwrap();
        let root = std::fs::canonicalize(dir.path()).unwrap();
        std::fs::create_dir_all(root.join("ws1")).unwrap();
        std::fs::write(root.join("config.yml"), "version: 1\n").unwrap();

        (dir, root)
    }

    fn records(root: &Path) -> Vec<Value> {
        let text = std::fs::read_to_string(root.join(".overbridge/guard-shadow/ws1.jsonl"))
            .unwrap_or_default();

        text.lines()
            .map(|l| serde_json::from_str(l).unwrap())
            .collect()
    }

    #[test]
    fn agreement_writes_nothing() {
        let (_dir, root) = root();
        let outside = read_of(&format!("{}/ws2/a", root.display()));
        let reason = format!(
            "{0}/ws2/a is outside workspace ws1; only {0}/ws1 is accessible",
            root.display()
        );

        let blocked = run(
            &args(&["block", "--reason", &reason]),
            &outside,
            &vars(&root, &[]),
            5,
        )
        .unwrap();
        let allowed = run(
            &args(&["allow"]),
            &read_of(&format!("{}/ws1/a", root.display())),
            &vars(&root, &[]),
            5,
        )
        .unwrap();

        assert_eq!(
            (blocked, allowed, records(&root)),
            (Outcome::Matched, Outcome::Matched, vec![])
        );
    }

    #[test]
    fn a_different_verdict_or_reason_is_recorded_in_the_meta_dir() {
        let (_dir, root) = root();
        let outside = read_of(&format!("{}/ws2/a", root.display()));

        run(&args(&["allow"]), &outside, &vars(&root, &[]), 7).unwrap();
        run(
            &args(&["block", "--reason", "other words"]),
            &outside,
            &vars(&root, &[]),
            8,
        )
        .unwrap();

        let got = records(&root);
        let reason = format!(
            "{0}/ws2/a is outside workspace ws1; only {0}/ws1 is accessible",
            root.display()
        );

        assert_eq!(
            got,
            vec![
                serde_json::json!({ "at": 7, "ws": "ws1", "tool": "Read", "kind": "verdict", "ts": { "verdict": "allow" }, "rust": { "verdict": "block", "reason": reason } }),
                serde_json::json!({ "at": 8, "ws": "ws1", "tool": "Read", "kind": "reason", "ts": { "verdict": "block", "reason": "other words" }, "rust": { "verdict": "block", "reason": reason } }),
            ]
        );
    }

    #[test]
    fn an_invalid_root_config_blocks_so_a_ts_allow_is_a_mismatch() {
        let (_dir, root) = root();
        std::fs::write(root.join("config.yml"), "guard: [broken").unwrap();

        run(&args(&["allow"]), &read_of("/x/a"), &vars(&root, &[]), 1).unwrap();

        let got = records(&root);

        assert_eq!(got.len(), 1, "{got:?}");
        assert_eq!(
            got.first().and_then(|r| r["rust"]["verdict"].as_str()),
            Some("block")
        );
    }

    #[test]
    fn calls_rust_does_not_judge_are_skipped() {
        let (_dir, root) = root();
        let bash = serde_json::json!({ "cwd": "/x", "tool_name": "Bash", "tool_input": { "command": "ls" } }).to_string();
        let skipped = |payload: &str, extra: &[(&str, &str)]| {
            compare(
                payload,
                &parse_args(&args(&["allow"])).unwrap(),
                &vars(&root, extra),
                1,
            )
            .unwrap()
        };

        assert_eq!(skipped(&bash, &[]), Outcome::Skipped("bash rules"));
        assert_eq!(
            skipped(
                &read_of("/x"),
                &[("OVERBRIDGE_NAME", ""), ("OVERBRIDGE_TAB", "orch")]
            ),
            Outcome::Skipped("orchestrator")
        );
    }

    #[test]
    fn a_call_outside_any_workspace_is_allowed() {
        let (_dir, root) = root();
        let got = compare(
            &read_of("/x"),
            &parse_args(&args(&["allow"])).unwrap(),
            &vars(&root, &[("OVERBRIDGE_NAME", "")]),
            1,
        )
        .unwrap();

        assert_eq!(got, Outcome::Matched);
    }

    #[test]
    fn a_review_workspace_is_read_from_the_state_file() {
        let (_dir, root) = root();
        std::fs::create_dir_all(root.join(".overbridge")).unwrap();
        let meta = root.join(".overbridge");

        assert!(!is_review(&meta, "ws1"), "no state file");

        std::fs::write(
            meta.join("state.json"),
            r#"{"version":1,"workspaces":{"ws1":{"review":{}},"ws2":{}}}"#,
        )
        .unwrap();
        assert_eq!(
            (is_review(&meta, "ws1"), is_review(&meta, "ws2")),
            (true, false)
        );

        std::fs::write(meta.join("state.json"), "{broken").unwrap();
        assert_eq!(
            (is_review(&meta, "review-x"), is_review(&meta, "ws1")),
            (true, false)
        );
    }

    #[test]
    fn bad_arguments_are_errors() {
        assert!(parse_args(&[]).is_err(), "no flags");
        assert!(
            parse_args(&[
                "--ts".into(),
                "maybe".into(),
                "--version".into(),
                "v".into()
            ])
            .is_err(),
            "bad verdict"
        );
        assert!(
            parse_args(&["--nope".into(), "x".into()]).is_err(),
            "unknown flag"
        );
    }
}
