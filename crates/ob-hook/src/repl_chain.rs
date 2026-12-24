//! A REPL script that makes many Bash calls: `src/repl-chain-nudge.ts`. A REPL call starting opens a chain, an empty file each finished Bash call appends one byte
//! to (an append is atomic, so `$` run in parallel from separate hook processes loses no count). The call that sees the `CHAIN_AT`th byte claims an
//! exclusive marker, so exactly one advises, whichever of TypeScript and Rust it is.

use std::fs::{self, OpenOptions};
use std::io::Write as _;
use std::path::Path;
use std::time::UNIX_EPOCH;

use crate::util::plain_dir;

/// How many Bash calls inside one REPL call before the advice.
const CHAIN_AT: u64 = 30;

/// A chain with no call for this long is a REPL call that never reported its end.
const STALE_MS: u64 = 10 * 60_000;

const CHAIN_ADVICE: &str = "This REPL script has made 30 Bash calls. A loop of Bash calls pays a process and a hook round trip each. One bulk tool call answers the same question. Use mcp__overbridge__gh_issues for several issues or PRs, mcp__overbridge__item_brief for one item, mcp__overbridge__pr_status for a PR and mcp__overbridge__status (all: true) for every workspace. Example: mcp__overbridge__gh_issues {\"numbers\":[12,34],\"repo\":\"acme/app\"}. This is advice only. The script keeps running.";

fn mtime_ms(path: &Path) -> Option<u64> {
    let modified = fs::metadata(path).ok()?.modified().ok()?;

    u64::try_from(modified.duration_since(UNIX_EPOCH).ok()?.as_millis()).ok()
}

/// The hook's decision for one event; `now` is epoch milliseconds. Any file error means no advice.
pub(crate) fn chain_advice_for(
    event: &str,
    tool: Option<&str>,
    dir: &Path,
    ws: &str,
    now: u64,
) -> Option<String> {
    let chain = dir.join(format!("{ws}.chain"));
    let advised = dir.join(format!("{ws}.advised"));
    let after_call = matches!(event, "PostToolUse" | "PostToolUseFailure");

    if tool == Some("REPL") && event == "PreToolUse" {
        plain_dir(dir).ok()?;
        fs::write(&chain, "").ok()?;
        drop(fs::remove_file(&advised));
    } else if (tool == Some("REPL") && after_call) || matches!(event, "UserPromptSubmit" | "Stop") {
        drop(fs::remove_file(&chain));
    } else if tool == Some("Bash") && after_call {
        if now.saturating_sub(mtime_ms(&chain)?) > STALE_MS {
            return None;
        }

        OpenOptions::new()
            .append(true)
            .open(&chain)
            .ok()?
            .write_all(b"x")
            .ok()?;

        if fs::metadata(&chain).ok()?.len() < CHAIN_AT {
            return None;
        }

        OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&advised)
            .ok()?;

        return Some(CHAIN_ADVICE.to_owned());
    }

    None
}
