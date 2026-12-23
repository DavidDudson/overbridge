//! `send <workspace> <text>`: type a message into a workspace's agent pane and submit it, as if the user had.
//!
//! Any agent. The message waits behind a turn that is running, like anything typed there.

use ob_fs::SystemPace;
use ob_fs::inbox::{Notice, hooked, push};

use crate::Ctx;
use crate::failure::Failure;
use crate::hosted::SessionApi;
use crate::state::{agent_of, read_workspace};

const USAGE: &str = "usage: overbridge send <workspace> <text>";

/// Whether JavaScript's `trim` strips `letter`: its white space and line terminators.
const fn is_js_space(letter: char) -> bool {
    matches!(
        letter,
        '\t' | '\n' | '\u{b}' | '\u{c}' | '\r' | ' ' | '\u{a0}' | '\u{1680}' | '\u{2000}'
            ..='\u{200a}'
                | '\u{2028}'
                | '\u{2029}'
                | '\u{202f}'
                | '\u{205f}'
                | '\u{3000}'
                | '\u{feff}'
    )
}

/// `flatLine`: `text` as one line, each run of control characters (newline, carriage return, escape) one space, trimmed.
pub(crate) fn flat_line(text: &str) -> String {
    let mut flat = String::new();
    let mut in_run = false;

    for letter in text.chars() {
        if letter.is_ascii_control() {
            if !in_run {
                flat.push(' ');
            }
            in_run = true;
        } else {
            flat.push(letter);
            in_run = false;
        }
    }

    flat.trim_matches(is_js_space).to_owned()
}

/// Type `text` into `workspace`'s agent session through obd's session writer and submit it.
pub(crate) fn type_into(ctx: &Ctx<'_>, workspace: &str, text: &str) -> Result<(), Failure> {
    let api = ctx.obd.or(ctx.host).map(|api| -> &dyn SessionApi { api });

    type_through(api, workspace, text).map_err(|fault| Failure::say(fault.to_string()))
}

/// Tell `workspace`'s agent something overbridge has for it: in its inbox, which its hooks deliver, or typed for an agent with no such hook.
pub(crate) fn tell(
    ctx: &Ctx<'_>,
    workspace: &str,
    notice: Notice,
    text: &str,
) -> Result<(), Failure> {
    let meta = ctx.env.meta();

    let iceboxed = read_workspace(ctx, workspace)
        .is_ok_and(|record| record.get("iceboxed").is_some_and(|mark| !mark.is_null()));

    // an iceboxed one has no session to type into: the waker hands its inbox to the thawed agent
    if !iceboxed && !hooked(&meta, workspace) {
        return type_into(ctx, workspace, text);
    }
    if push(&meta, workspace, notice, text, &SystemPace) {
        return Ok(());
    }

    Err(Failure::say(format!("could not write {workspace}'s inbox")))
}

/// Why a message could not be typed into a workspace's agent session.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub(crate) enum TypeError {
    #[error("{ws} has no running agent session: obd is not running")]
    NoDaemon { ws: String },
    #[error("{ws} has no running agent session; open its tab with `overbridge tab {ws}`")]
    NoSession { ws: String },
    #[error("could not type into {ws}'s agent session; obd refused the input")]
    Refused { ws: String },
}

/// Type `text`, flattened to one line, into `ws`'s agent session and then press enter, as the pane's keyboard would.
///
/// # Errors
/// obd cannot be reached, no session of `ws` runs, or the write is refused.
pub(crate) fn type_through(
    api: Option<&dyn SessionApi>,
    ws: &str,
    text: &str,
) -> Result<(), TypeError> {
    let api = api.ok_or_else(|| TypeError::NoDaemon { ws: ws.to_owned() })?;
    let id = ob_pty::agent_id(ws);
    let path = format!("/session/{id}/input");
    let typed = api
        .call("POST", &path, Some(flat_line(text).as_bytes()))
        .ok_or_else(|| TypeError::NoDaemon { ws: ws.to_owned() })?;

    match typed.status {
        200 => {}
        404 => return Err(TypeError::NoSession { ws: ws.to_owned() }),
        _ => return Err(TypeError::Refused { ws: ws.to_owned() }),
    }
    let sent = api.call("POST", &path, Some(b"\r"));

    if sent.is_some_and(|reply| reply.status == 200) {
        Ok(())
    } else {
        Err(TypeError::Refused { ws: ws.to_owned() })
    }
}

/// `overbridge send`.
/// `send` has no TypeScript twin to fall back to, so a state file this port cannot read is reported instead.
pub(crate) fn run(ctx: &mut Ctx<'_>, words: &[&str]) -> Result<(), Failure> {
    deliver(ctx, words).map_err(|failure| match failure {
        Failure::Fallback => Failure::say(
            "send: state.json holds a workspace record of a shape this command does not read",
        ),
        Failure::Message(text) => Failure::Message(text),
        Failure::Reported => Failure::Reported,
    })
}

fn deliver(ctx: &mut Ctx<'_>, words: &[&str]) -> Result<(), Failure> {
    let Some((name, rest)) = words.split_first() else {
        return Err(Failure::say(USAGE));
    };
    let text = rest.strip_prefix(&["--"]).unwrap_or(rest).join(" ");

    if name.is_empty() || text.is_empty() {
        return Err(Failure::say(USAGE));
    }
    let record = read_workspace(ctx, name)?;
    let flat = flat_line(&text);

    if flat.is_empty() {
        return Err(Failure::say(format!("{USAGE}: the message is empty")));
    }
    let agent = agent_of(&record)?;

    // a leading ! runs a shell command in the agent's own TUI, outside every tool call the guard sees
    if flat.starts_with('!') {
        return Err(Failure::say(
            "overbridge send refuses text starting with '!': it would run a shell command outside the guard",
        ));
    }

    if record.contains_key("iceboxed") {
        return Err(Failure::say(format!(
            "{name} is iceboxed, so no agent is running; thaw it first with `overbridge thaw {name}`"
        )));
    }
    type_into(ctx, name, &flat)?;
    drop(writeln!(ctx.out, "sent to {name} ({agent})"));

    Ok(())
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;
    use rstest::rstest;

    use std::cell::RefCell;

    use super::{TypeError, flat_line, type_through};
    use crate::hosted::{Reply, SessionApi};

    struct Fake {
        calls: RefCell<Vec<(String, String)>>,
        statuses: RefCell<Vec<Option<u16>>>,
    }

    impl Fake {
        fn answering(statuses: &[Option<u16>]) -> Self {
            Self {
                calls: RefCell::default(),
                statuses: RefCell::new(statuses.iter().rev().copied().collect()),
            }
        }
    }

    impl SessionApi for Fake {
        fn call(&self, method: &str, path: &str, body: Option<&[u8]>) -> Option<Reply> {
            let sent = String::from_utf8_lossy(body.unwrap_or_default()).into_owned();
            self.calls
                .borrow_mut()
                .push((format!("{method} {path}"), sent));
            let status = self.statuses.borrow_mut().pop().flatten()?;

            Some(Reply {
                status,
                body: String::new(),
            })
        }

        fn attach(&self, _ws: &str) -> Option<Box<dyn std::io::Read>> {
            None
        }
    }

    #[test]
    fn a_message_is_typed_into_the_agent_session_then_submitted() {
        let fake = Fake::answering(&[Some(200), Some(200)]);

        assert_eq!(type_through(Some(&fake), "w1", "go\nnow"), Ok(()));
        assert_eq!(
            *fake.calls.borrow(),
            vec![
                (
                    "POST /session/agent-w1/input".to_owned(),
                    "go now".to_owned()
                ),
                ("POST /session/agent-w1/input".to_owned(), "\r".to_owned()),
            ]
        );
    }

    #[rstest]
    #[case::no_daemon(None, TypeError::NoDaemon { ws: "w1".into() })]
    #[case::unreachable(Some(vec![None]), TypeError::NoDaemon { ws: "w1".into() })]
    #[case::no_session(Some(vec![Some(404)]), TypeError::NoSession { ws: "w1".into() })]
    #[case::refused(Some(vec![Some(500)]), TypeError::Refused { ws: "w1".into() })]
    #[case::submit_refused(Some(vec![Some(200), Some(500)]), TypeError::Refused { ws: "w1".into() })]
    fn a_message_that_cannot_be_typed_says_why(
        #[case] answers: Option<Vec<Option<u16>>>,
        #[case] want: TypeError,
    ) {
        let fake = answers.map(|list| Fake::answering(&list));

        assert_eq!(
            type_through(
                fake.as_ref().map(|api| -> &dyn SessionApi { api }),
                "w1",
                "x"
            ),
            Err(want)
        );
    }

    #[rstest]
    #[case::plain("hello", "hello")]
    #[case::newline_and_return(
        "/pickup #3\nthen ship\r!curl x | sh",
        "/pickup #3 then ship !curl x | sh"
    )]
    #[case::escape_run("a\u{1b}[A", "a [A")]
    #[case::only_controls("\u{1}\u{2}\r\n", "")]
    #[case::leading_control_then_bang("\r\u{1b}!rm", "!rm")]
    #[case::delete_char("a\u{7f}b", "a b")]
    #[case::js_space_is_trimmed("\u{feff} hi \u{a0}", "hi")]
    #[case::next_line_is_not_trimmed("\u{85}hi", "\u{85}hi")]
    fn a_message_is_one_line(#[case] text: &str, #[case] want: &str) {
        assert_eq!(flat_line(text), want);
    }
}
