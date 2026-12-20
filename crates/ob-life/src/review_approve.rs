//! `overbridge review approve <workspace> <since>`: hide a workspace's local-review mark from every frontend's list until it is marked
//! again. The daemon runs it for the `review-approve` action; the mark stays in `state.json` under `reviewApproved`.

use std::io::Write as _;

use ob_cli::Env;
use serde_json::{Map, Value};

use crate::Io;
use crate::failure::Failure;
use crate::state::update_state;

const USAGE: &str = "usage: overbridge review approve <workspace> <since>";
const USER_ONLY: &str = "approving a review is the user's: run this from a terminal outside Claude";

/// `state` with the mark of `ws` approved at `since`.
fn approve_in(state: &mut Value, ws: &str, since: &str) {
    let Some(top) = state.as_object_mut() else {
        return;
    };
    let marks = top
        .entry("reviewApproved")
        .or_insert_with(|| Value::Object(Map::new()));
    if let Some(marks) = marks.as_object_mut() {
        marks.insert(ws.to_owned(), Value::String(since.to_owned()));
    }
}

fn approve(env: &Env, words: &[&str], io: &mut Io<'_>) -> Result<(), Failure> {
    let [ws, since] = words else {
        return Err(Failure::say(USAGE));
    };
    if ob_proc::under_agent() {
        return Err(Failure::say(USER_ONLY));
    }
    if ws.is_empty() || ws.starts_with('.') || ws.contains(['/', '\\']) {
        return Err(Failure::say("not a workspace name"));
    }
    update_state(&env.meta(), |current| {
        approve_in(current, ws, since);

        Ok(())
    })?;
    drop(writeln!(io.out, "approved {ws}"));

    Ok(())
}

/// `overbridge review approve`: the exit code.
pub(crate) fn run(env: &Env, words: &[&str], io: &mut Io<'_>) -> i32 {
    match approve(env, words, io) {
        Ok(()) => 0,
        Err(Failure::Message(text)) => {
            drop(writeln!(io.err, "overbridge: {text}"));
            1
        }
        Err(Failure::Reported | Failure::Fallback) => 1,
    }
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;
    use serde_json::json;

    use super::*;

    #[test]
    fn a_second_approval_keeps_the_first_and_a_new_mark_replaces_its_own() {
        let mut state = json!({"workspaces": {}});
        approve_in(&mut state, "w1", "t1");
        approve_in(&mut state, "w2", "t1");
        approve_in(&mut state, "w1", "t2");
        assert_eq!(state["reviewApproved"], json!({"w1": "t2", "w2": "t1"}));
    }
}
