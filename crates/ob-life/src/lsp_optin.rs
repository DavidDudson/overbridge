//! `lsp enable [--ws <name>]` and `lsp disable [--ws <name>]`: a workspace's opt-in to language servers.
//!
//! The flag is `workspaces.<ws>.lsp` in `state.json` and nothing else decides whether a server may run for the workspace: the
//! daemon refuses every query of a workspace without it and stops its servers when it goes. Enabling starts nothing; the first
//! `lsp_*` query starts the server. The hook reads the marker file `<meta>/lsp-optin/<ws>` (a stat, no state parse), which
//! this command writes and removes with the flag and the daemon's sweep reconciles with the state.

use std::fs;

use serde_json::{Map, Value, json};

use crate::Ctx;
use crate::args::parse;
use crate::failure::Failure;
use crate::state::{require_ws, with_state, workspace};

const USAGE: &str = "usage: overbridge lsp enable|disable [--ws <name>]";

/// The folder of per-workspace opt-in markers under the metadata folder.
pub(crate) const MARKER_DIR: &str = "lsp-optin";

/// Why a workspace cannot opt in, or none when it can.
fn refusal(name: &str, record: &Map<String, Value>) -> Option<&'static str> {
    if ob_proc::tree::is_orchestration_tab(name) {
        Some("an orchestration tab has no language server")
    } else if record.contains_key("admin") {
        Some("an admin workspace has no language server")
    } else if record.contains_key("review") {
        Some("a review workspace has no language server")
    } else if record.contains_key("removing") {
        Some("the workspace is being removed")
    } else if record.contains_key("iceboxed") {
        Some("the workspace is iceboxed; thaw it first")
    } else {
        None
    }
}

/// Set or clear the flag on `record`; whether it changed.
fn apply(
    name: &str,
    record: &mut Map<String, Value>,
    on: bool,
    since: &str,
) -> Result<bool, Failure> {
    if !on {
        return Ok(record.remove("lsp").is_some());
    }
    if let Some(why) = refusal(name, record) {
        return Err(Failure::say(format!("{name}: {why}")));
    }
    if record.contains_key("lsp") {
        return Ok(false);
    }
    record.insert("lsp".to_owned(), json!({"since": since}));

    Ok(true)
}

/// `lsp enable` and `lsp disable`; any other `lsp` word is the daemon query command's.
pub(crate) fn run(ctx: &mut Ctx<'_>, words: &[&str]) -> Result<(), Failure> {
    let (on, rest) = match words {
        ["enable", rest @ ..] => (true, rest),
        ["disable", rest @ ..] => (false, rest),
        _ => return Err(Failure::Fallback),
    };
    let parsed = parse(rest, &["ws"], &[])?;

    if !parsed.positionals.is_empty() {
        return Err(Failure::say(USAGE));
    }
    let name = require_ws(ctx, parsed.value("ws"))?;
    let since = i64::try_from(ctx.now_ms)
        .ok()
        .and_then(ob_cli::prlist_rows::iso)
        .ok_or(Failure::Fallback)?;
    let changed = with_state(ctx, |_ctx, state| {
        apply(&name, workspace(state, &name)?, on, &since)
    })?;
    let marker = ctx.env.meta().join(MARKER_DIR).join(&name);

    if on {
        fs::create_dir_all(ctx.env.meta().join(MARKER_DIR))
            .and_then(|()| fs::write(&marker, since.as_bytes()))
            .map_err(|fault| Failure::say(format!("{}: {fault}", marker.display())))?;
    } else if let Err(fault) = fs::remove_file(&marker)
        && fault.kind() != std::io::ErrorKind::NotFound
    {
        return Err(Failure::say(format!("{}: {fault}", marker.display())));
    }
    let words = match (on, changed) {
        (true, true) => {
            "opted in: a server starts on the first lsp_* query, only while lsp.enabled is true in the root config"
        }
        (true, false) => "already opted in",
        (false, true) => "opted out: the daemon stops its servers on its next sweep",
        (false, false) => "was not opted in",
    };
    drop(writeln!(ctx.err, "{name}: language servers {words}"));

    Ok(())
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;
    use rstest::rstest;

    use super::*;

    fn record(text: &str) -> Map<String, Value> {
        serde_json::from_str(text).unwrap_or_default()
    }

    #[rstest]
    #[case::fresh("w", r#"{"repos":{}}"#, true, Ok(true))]
    #[case::again("w", r#"{"repos":{},"lsp":{"since":"x"}}"#, true, Ok(false))]
    #[case::off("w", r#"{"repos":{},"lsp":{"since":"x"}}"#, false, Ok(true))]
    #[case::off_when_off("w", r#"{"repos":{}}"#, false, Ok(false))]
    #[case::iceboxed(
        "w",
        r#"{"repos":{},"iceboxed":{"since":"x"}}"#,
        true,
        Err("w: the workspace is iceboxed; thaw it first")
    )]
    #[case::removing(
        "w",
        r#"{"repos":{},"removing":{"since":"x"}}"#,
        true,
        Err("w: the workspace is being removed")
    )]
    #[case::admin(
        "w",
        r#"{"repos":{},"admin":{"since":"x"}}"#,
        true,
        Err("w: an admin workspace has no language server")
    )]
    #[case::review(
        "w",
        r#"{"repos":{},"review":{}}"#,
        true,
        Err("w: a review workspace has no language server")
    )]
    #[case::orchestration(
        "@perf",
        r#"{"repos":{}}"#,
        true,
        Err("@perf: an orchestration tab has no language server")
    )]
    #[case::iceboxed_may_still_opt_out(
        "w",
        r#"{"repos":{},"iceboxed":{"since":"x"},"lsp":{"since":"x"}}"#,
        false,
        Ok(true)
    )]
    fn the_flag_follows_the_workspace(
        #[case] name: &str,
        #[case] before: &str,
        #[case] on: bool,
        #[case] want: Result<bool, &str>,
    ) {
        let mut item = record(before);

        let got = apply(name, &mut item, on, "2026-01-01T00:00:00.000Z");

        assert_eq!(
            got.map_err(|failure| failure.to_string()),
            want.map_err(str::to_owned)
        );
        if on && want.is_ok() {
            assert_eq!(item["lsp"], json!({"since": before_since(before)}));
        } else if want.is_ok() {
            assert!(!item.contains_key("lsp"));
        }
    }

    fn before_since(before: &str) -> &'static str {
        if before.contains("\"lsp\"") {
            "x"
        } else {
            "2026-01-01T00:00:00.000Z"
        }
    }
}
