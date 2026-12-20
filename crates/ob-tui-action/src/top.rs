//! The top pane's verbs: `app.start`, `app.stop`, `button.press` and `watch.toggle`.

use crate::verb::{ArgError, Args, Plan, Verb};

fn app(word: &str, args: Args<'_>) -> Result<Plan, ArgError> {
    let mut command: Vec<String> = ["app", args.name("id")?, word, "--ws", args.name("ws")?]
        .map(str::to_owned)
        .to_vec();

    if let Some(repo) = args.maybe_text("repo")? {
        if repo.is_empty() || repo.starts_with('-') {
            return Err(ArgError::NotName("repo"));
        }
        command.extend(["--repo".to_owned(), repo.to_owned()]);
    }

    Ok(Plan {
        argv: command,
        env: vec![],
    })
}

fn start(args: Args<'_>) -> Result<Plan, ArgError> {
    app("start", args)
}

fn stop(args: Args<'_>) -> Result<Plan, ArgError> {
    app("stop", args)
}

fn press(args: Args<'_>) -> Result<Plan, ArgError> {
    let key = args.name("key")?;

    if key.chars().count() != 1 {
        return Err(ArgError::NotName("key"));
    }

    Ok(Plan {
        argv: ["top", "press", key, "--ws", args.name("ws")?]
            .map(str::to_owned)
            .to_vec(),
        env: vec![],
    })
}

/// One owner or repository name of a reference: letters, digits, `.`, `_` and `-`, and never a flag.
fn slug_part(part: &str) -> bool {
    !part.is_empty()
        && !part.starts_with('-')
        && part
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'_' | b'-'))
}

/// `owner/repo#number`: the reference `watch toggle` and `prs act` take.
fn watch_ref(text: &str) -> bool {
    text.split_once('#').is_some_and(|(repo, number)| {
        !number.is_empty()
            && number.bytes().all(|byte| byte.is_ascii_digit())
            && repo
                .split_once('/')
                .is_some_and(|(owner, name)| slug_part(owner) && slug_part(name))
    })
}

fn toggle(args: Args<'_>) -> Result<Plan, ArgError> {
    let reference = args.text("ref")?;

    if !watch_ref(reference) {
        return Err(ArgError::NotName("ref"));
    }

    Ok(Plan {
        argv: ["watch", "toggle", reference].map(str::to_owned).to_vec(),
        env: vec![],
    })
}

fn pr_act(word: &str, args: Args<'_>) -> Result<Plan, ArgError> {
    let reference = args.text("ref")?;

    if !watch_ref(reference) {
        return Err(ArgError::NotName("ref"));
    }
    let mut command: Vec<String> = ["prs", "act", word, reference].map(str::to_owned).to_vec();

    if let Some(head) = args.maybe_text("head")? {
        if head.is_empty() || !head.bytes().all(|byte| byte.is_ascii_hexdigit()) {
            return Err(ArgError::NotName("head"));
        }
        command.extend(["--head".to_owned(), head.to_owned()]);
    }

    Ok(Plan {
        argv: command,
        env: vec![],
    })
}

fn ready(args: Args<'_>) -> Result<Plan, ArgError> {
    pr_act("ready", args)
}

fn merge(args: Args<'_>) -> Result<Plan, ArgError> {
    pr_act("merge", args)
}

/// Turn a draft pull request ready for review: `{ref, head?}`.
pub(crate) const PR_READY: Verb = Verb {
    name: "pr.ready",
    plan: ready,
};

/// Merge a pull request at the head commit the pane shows: `{ref, head}`.
pub(crate) const PR_MERGE: Verb = Verb {
    name: "pr.merge",
    plan: merge,
};

/// Start an app of a workspace's repo: `{ws, id, repo?}`.
pub(crate) const APP_START: Verb = Verb {
    name: "app.start",
    plan: start,
};

/// Stop it: `{ws, id, repo?}`.
pub(crate) const APP_STOP: Verb = Verb {
    name: "app.stop",
    plan: stop,
};

/// Press one of the top pane's buttons by its key: `{ws, key}`.
pub(crate) const BUTTON_PRESS: Verb = Verb {
    name: "button.press",
    plan: press,
};

/// Pause or resume the watch of a pull request: `{ref}`.
pub(crate) const WATCH_TOGGLE: Verb = Verb {
    name: "watch.toggle",
    plan: toggle,
};

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;
    use rstest::rstest;
    use serde_json::{Map, Value, json};

    use super::*;

    fn argv(verb: Verb, args: &Value) -> Result<Vec<String>, ArgError> {
        let map: Map<String, Value> = args.as_object().cloned().unwrap_or_default();

        (verb.plan)(Args::new(&map)).map(|found| found.argv)
    }

    fn words(list: &[&str]) -> Vec<String> {
        list.iter().map(|word| (*word).to_owned()).collect()
    }

    #[test]
    fn each_verb_becomes_its_cli_command() {
        assert_eq!(
            [
                argv(APP_START, &json!({"ws": "w1", "id": "web", "repo": "app"})),
                argv(APP_STOP, &json!({"ws": "w1", "id": "web"})),
                argv(BUTTON_PRESS, &json!({"ws": "w1", "key": "r"})),
                argv(WATCH_TOGGLE, &json!({"ref": "me/repo#12"})),
                argv(PR_READY, &json!({"ref": "me/repo#12"})),
                argv(PR_MERGE, &json!({"ref": "me/repo#12", "head": "abc123"})),
            ],
            [
                Ok(words(&[
                    "app", "web", "start", "--ws", "w1", "--repo", "app"
                ])),
                Ok(words(&["app", "web", "stop", "--ws", "w1"])),
                Ok(words(&["top", "press", "r", "--ws", "w1"])),
                Ok(words(&["watch", "toggle", "me/repo#12"])),
                Ok(words(&["prs", "act", "ready", "me/repo#12"])),
                Ok(words(&[
                    "prs",
                    "act",
                    "merge",
                    "me/repo#12",
                    "--head",
                    "abc123"
                ])),
            ]
        );
    }

    #[rstest]
    #[case::flag_like_app(json!({"ws": "w1", "id": "--x"}))]
    #[case::flag_like_repo(json!({"ws": "w1", "id": "web", "repo": "--x"}))]
    fn a_name_that_could_read_as_a_flag_is_refused(#[case] args: Value) {
        assert_eq!(argv(APP_START, &args).is_err(), true);
    }

    #[rstest]
    #[case("me/repo#12", true)]
    #[case("me/repo", false)]
    #[case("me/repo#x", false)]
    #[case("--all#1", false)]
    #[case("a b/c#1", false)]
    fn a_watch_reference_is_owner_repo_and_number(#[case] text: &str, #[case] ok: bool) {
        assert_eq!(watch_ref(text), ok);
    }

    #[test]
    fn a_button_key_is_one_character() {
        assert_eq!(
            [
                argv(BUTTON_PRESS, &json!({"ws": "w1", "key": "ab"})),
                argv(BUTTON_PRESS, &json!({"ws": "w1"})),
            ],
            [Err(ArgError::NotName("key")), Err(ArgError::Missing("key"))]
        );
    }
}
