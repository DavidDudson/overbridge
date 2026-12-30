//! The detached holder of an agent's check: the env it runs with, the command line that starts it, and how a later call finds and joins it.

use serde_json::Value;

use crate::ticket::{Hold, Ticket};

/// Set in the holder's environment: the stamp it waits for, as JSON.
pub const HOLD_ENV: &str = "OVERBRIDGE_CHECK_HOLD";
/// One Bash call of an agent ends at this many seconds.
const BASH_TOOL_TIMEOUT_SECONDS: u64 = 600;
/// How long before that a joining call gives up.
const JOIN_MARGIN_SECONDS: u64 = 30;
/// How long an agent's call joins a detached run before it says so and ends.
pub const AGENT_JOIN_SECONDS: u64 = BASH_TOOL_TIMEOUT_SECONDS - JOIN_MARGIN_SECONDS;

/// What a holder was started for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Stamped {
    pub queued_at_ms: i64,
    pub hold: Hold,
    /// The asking run's mode, which the holder's own argv does not carry.
    pub mode: Option<String>,
}

/// `None` for a missing or malformed value.
#[must_use]
pub fn parse(raw: Option<&str>) -> Option<Stamped> {
    let value: Value = serde_json::from_str(raw.filter(|text| !text.is_empty())?).ok()?;

    Some(Stamped {
        mode: value.get("mode").and_then(Value::as_str).map(str::to_owned),
        queued_at_ms: value.get("queuedAtMs").and_then(Value::as_i64)?,
        hold: Hold {
            stamp: value.get("stamp")?.as_str()?.to_owned(),
            pass_dir: value.get("passDir")?.as_str()?.to_owned(),
        },
    })
}

impl Stamped {
    /// The value of [`HOLD_ENV`].
    #[must_use]
    pub fn to_env(&self) -> String {
        let mut value = serde_json::json!({
            "queuedAtMs": self.queued_at_ms,
            "stamp": self.hold.stamp,
            "passDir": self.hold.pass_dir,
        });

        if let (Some(fields), Some(mode)) = (value.as_object_mut(), &self.mode) {
            fields.insert("mode".to_owned(), Value::from(mode.as_str()));
        }
        value.to_string()
    }
}

/// Who a holder is for.
#[derive(Debug, Clone, Copy)]
pub struct Who<'a> {
    pub ws: &'a str,
    pub repo: &'a str,
    pub command: &'a str,
}

/// The live ticket of a detached run of this check on this content.
#[must_use]
pub fn holder_for<'a>(live: &'a [Ticket], who: Who<'_>, hold: &Hold) -> Option<&'a Ticket> {
    live.iter().find(|ticket| {
        ticket.hold.as_ref() == Some(hold)
            && ticket.ws == who.ws
            && ticket.repo == who.repo
            && ticket.command == who.command
    })
}

/// What a detached run is started with.
#[derive(Debug, Clone)]
pub struct Launch<'a> {
    pub repo: &'a str,
    pub ws: &'a str,
    /// The caller's `--dir`; without it the holder runs from the folder it was started in.
    pub dir: Option<&'a str>,
    pub cmd: &'a [String],
    pub timeout_seconds: Option<u64>,
    pub fresh: bool,
    pub force: bool,
}

/// `self` is the command that runs overbridge.
#[must_use]
pub fn holder_argv(this: &[String], launch: &Launch<'_>) -> Vec<String> {
    let mut argv: Vec<String> = this.to_vec();

    argv.extend(["check", launch.repo, "--ws", launch.ws].map(str::to_owned));
    if let Some(dir) = launch.dir {
        argv.extend(["--dir", dir].map(str::to_owned));
    }
    if let Some(seconds) = launch.timeout_seconds {
        argv.extend(["--timeout-seconds".to_owned(), seconds.to_string()]);
    }
    if launch.fresh {
        argv.push("--fresh".to_owned());
    }
    if launch.force {
        argv.push("--force".to_owned());
    }
    argv.push("--".to_owned());
    argv.extend(launch.cmd.iter().cloned());

    argv
}

#[must_use]
pub fn detached_message(command: &str) -> String {
    format!(
        "overbridge check: this check keeps its place in the queue and runs detached on its turn. To get its result, change no file and run the same command again. It waits for the run, or replays a finished one: {command}"
    )
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;

    use super::*;

    fn hold() -> Hold {
        Hold {
            stamp: "tree".to_owned(),
            pass_dir: "web".to_owned(),
        }
    }

    #[test]
    fn a_hold_round_trips_through_the_env() {
        let held = Stamped {
            queued_at_ms: 1700,
            hold: hold(),
            mode: Some("changed".to_owned()),
        };

        assert_eq!(
            held.to_env(),
            r#"{"queuedAtMs":1700,"stamp":"tree","passDir":"web","mode":"changed"}"#
        );
        assert_eq!(parse(Some(&held.to_env())), Some(held));
    }

    #[test]
    fn a_malformed_hold_is_none() {
        for raw in [
            None,
            Some(""),
            Some("x"),
            Some("{}"),
            Some(r#"{"queuedAtMs":1,"stamp":"a"}"#),
        ] {
            assert_eq!(parse(raw), None, "{raw:?}");
        }
    }

    #[test]
    fn the_holder_is_the_live_ticket_for_this_check_and_content() {
        let ticket = |ws: &str, command: &str, pass_dir: &str| Ticket {
            pid: 1,
            ws: ws.to_owned(),
            repo: "app".to_owned(),
            command: command.to_owned(),
            queued_at_ms: 1,
            priority: None,
            rank: None,
            icon: None,
            heavy: None,
            peak_bytes: None,
            run_pid: None,
            running_since_ms: None,
            hold: Some(Hold {
                stamp: "tree".to_owned(),
                pass_dir: pass_dir.to_owned(),
            }),
            lane: None,
            requeued_at_ms: None,
            armada: None,
            behind: None,
            kind: None,
        };
        let live = [
            ticket("a", "lint", "web"),
            ticket("a", "lint", "api"),
            ticket("b", "lint", "web"),
        ];
        let who = Who {
            ws: "b",
            repo: "app",
            command: "lint",
        };

        assert_eq!(
            holder_for(&live, who, &hold()).map(|found| found.ws.as_str()),
            Some("b")
        );
        assert_eq!(
            holder_for(
                &live,
                Who {
                    command: "test",
                    ..who
                },
                &hold()
            ),
            None
        );
    }

    #[test]
    fn the_holder_command_line_names_the_check_and_its_flags() {
        let cmd = ["nx".to_owned(), "lint".to_owned()];
        let launch = Launch {
            repo: "app",
            ws: "w",
            dir: Some("libs/ui"),
            cmd: &cmd,
            timeout_seconds: Some(90),
            fresh: true,
            force: false,
        };

        assert_eq!(
            holder_argv(&["ob".to_owned()], &launch).join(" "),
            "ob check app --ws w --dir libs/ui --timeout-seconds 90 --fresh -- nx lint"
        );
        assert_eq!(AGENT_JOIN_SECONDS, 570);
    }
}
