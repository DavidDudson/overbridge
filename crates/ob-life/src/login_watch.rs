//! The keep tick's part of a Claude login outage: tell the user once, and notice a login made outside any agent.

use std::path::Path;
use std::process::Command;
use std::time::Duration;

use ob_fs::{SystemPace, login};
use serde_json::Value;

use crate::Ctx;
use crate::journal;

const PROBE_LIMIT: Duration = Duration::from_secs(20);
const NOTICE_LIMIT: Duration = Duration::from_secs(5);
const TITLE: &str = "overbridge: Claude login expired";
const BODY: &str = "Run /login in any agent. The stopped workspaces then continue by themselves.";

/// What `claude auth status` says, without any of the account's details.
fn status_of(reply: &str) -> Option<(bool, String)> {
    let reply: Value = serde_json::from_str(reply).ok()?;
    let logged_in = reply.get("loggedIn")?.as_bool()?;
    let expires = reply
        .get("loginExpiresAt")
        .and_then(Value::as_str)
        .unwrap_or_default();

    Some((logged_in, format!("{logged_in} {expires}")))
}

fn probe() -> Option<String> {
    let mut command = Command::new("claude");
    command.args(["auth", "status", "--json"]);

    ob_spawn::capture(&mut command, PROBE_LIMIT)
        .ok()
        .map(|done| done.stdout)
}

fn notify() {
    let mut command = if cfg!(target_os = "macos") {
        let mut script = Command::new("osascript");
        script.arg("-e").arg(format!(
            "display notification \"{BODY}\" with title \"{TITLE}\""
        ));
        script
    } else {
        let mut send = Command::new("notify-send");
        send.args([TITLE, BODY]);
        send
    };

    drop(ob_spawn::capture(&mut command, NOTICE_LIMIT));
}

/// One look at an outage; true when it just ended. A status that differs from the first one seen, and is
/// logged in, is a new login: an expired one can still read as logged in.
fn look(meta: &Path, probe: impl FnOnce() -> Option<String>, notify: impl FnOnce()) -> bool {
    if !login::expired(meta) {
        return false;
    }
    if login::claim_notice(meta) {
        notify();
    }
    let Some((logged_in, status)) = probe().as_deref().and_then(status_of) else {
        return false;
    };
    let Some(first) = login::baseline(meta) else {
        drop(login::set_baseline(meta, &status));
        return false;
    };

    logged_in
        && first != status
        && !login::recover(meta, ob_inbox::Sender::Watch.key(), &SystemPace).is_empty()
}

pub(crate) fn turn(ctx: &Ctx<'_>) -> bool {
    let recovered = look(&ctx.env.meta(), probe, notify);

    if recovered {
        let why = "the Claude login works again";
        journal(ctx).note(&ob_automation::Note::done(("keep", "login"), why));
    }

    recovered
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;

    use super::*;

    const OLD: &str = r#"{"loggedIn":true,"loginExpiresAt":"2027-01-01T00:00:00Z"}"#;
    const NEW: &str = r#"{"loggedIn":true,"loginExpiresAt":"2027-02-01T00:00:00Z"}"#;
    const OUT: &str = r#"{"loggedIn":false}"#;

    #[test]
    fn an_outage_notifies_once_and_ends_only_on_a_new_login() {
        let meta = tempfile::tempdir().unwrap();
        let meta = meta.path();
        login::report(meta, "w1").unwrap();
        let mut notices = 0;

        let ended: Vec<bool> = [OLD, OLD, OUT, NEW]
            .into_iter()
            .map(|reply| look(meta, || Some(reply.to_owned()), || notices += 1))
            .collect();

        assert_eq!(ended, [false, false, false, true]);
        assert_eq!(notices, 1);
        assert!(!login::expired(meta));
    }
}
