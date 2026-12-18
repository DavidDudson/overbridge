//! `send <workspace> <text>`: type a message into a workspace's agent pane and submit it, as if the user had.
//!
//! Only for agy, which has no `SendMessage`. The message waits behind a turn that is running, like anything typed there.

use serde_json::Value;

use crate::Ctx;
use crate::failure::Failure;
use crate::state::read_workspace;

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
fn flat_line(text: &str) -> String {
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

/// The agent a record runs; Claude for one with none.
fn agent_of(record: &serde_json::Map<String, Value>) -> Result<String, Failure> {
    match record.get("agent") {
        None | Some(Value::Null) => Ok("claude".to_owned()),
        Some(Value::String(agent)) => Ok(agent.clone()),
        Some(Value::Bool(_) | Value::Number(_) | Value::Array(_) | Value::Object(_)) => {
            Err(Failure::Fallback)
        }
    }
}

/// Type `text` into `workspace`'s agent pane and submit it.
fn type_into(ctx: &Ctx<'_>, workspace: &str, text: &str) -> Result<(), Failure> {
    let title = format!("{workspace} · claude");
    let pane = ctx
        .mux
        .list_panes()
        .into_iter()
        .find(|pane| !pane.exited && pane.tab == workspace && pane.title == title)
        .ok_or_else(|| {
            Failure::say(format!(
                "{workspace} has no running agent pane in this tmux session; open its tab with `overbridge tab {workspace}`"
            ))
        })?;

    if ctx.mux.send_text(&pane.id, &flat_line(text)) {
        Ok(())
    } else {
        Err(Failure::say(format!(
            "could not type into {workspace}'s agent pane ({}); tmux refused the input",
            pane.id
        )))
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

    if agent != "agy" {
        return Err(Failure::say(format!(
            "{name} runs {agent}; message it with SendMessage, not overbridge send"
        )));
    }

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

    use super::flat_line;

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
