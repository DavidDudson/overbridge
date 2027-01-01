//! `overbridge override`: one workspace's agent-risk settings. Anyone may list them; only a person sets or resets
//! one, and every attempt is written to the workspace's history.

use ob_cli::Env;
use ob_config::{Overrides, RISK_SETTINGS, RiskSetting, inherited, risk_setting, risk_word};
use ob_work::Audit;
use serde_json::{Map, Value};

use crate::Io;
use crate::failure::Failure;
use crate::state::{record_in, record_mut, update_state};

const USAGE: &str = "usage: overbridge override ls <workspace> | set <workspace> <key> <value> | reset <workspace> <key>|--all";
const USER_ONLY: &str =
    "overriding a workspace's settings is the user's: run this from a terminal outside Claude";

/// The clock and streams a change is reported with.
struct Said<'io> {
    now_ms: u64,
    out: &'io mut dyn std::io::Write,
    err: &'io mut dyn std::io::Write,
}

/// What `set` or `reset` changes.
enum Change<'words> {
    Set(&'static RiskSetting, Value),
    Reset(&'words str),
    ResetAll,
}

impl<'words> Change<'words> {
    fn parse(words: &[&'words str]) -> Result<(&'words str, Self), Failure> {
        match words {
            ["set", ws, key, word] => {
                let setting = known(key)?;
                let value = setting.parse(word).ok_or_else(|| {
                    Failure::say(format!("{key} takes {}", setting.values.join(", ")))
                })?;

                Ok((ws, Self::Set(setting, value)))
            }
            ["reset", ws, "--all"] => Ok((ws, Self::ResetAll)),
            ["reset", ws, key] => Ok((ws, Self::Reset(known(key)?.key))),
            _ => Err(Failure::say(USAGE)),
        }
    }

    const fn action(&self) -> &'static str {
        match self {
            Self::Set(..) => "override-set",
            Self::Reset(_) | Self::ResetAll => "override-reset",
        }
    }

    const fn target(&self) -> &str {
        match self {
            Self::Set(setting, _) => setting.key,
            Self::Reset(key) => key,
            Self::ResetAll => "--all",
        }
    }

    /// The overrides after this change.
    fn applied(&self, held: &Map<String, Value>) -> Map<String, Value> {
        let mut next = held.clone();

        match self {
            Self::Set(setting, value) => {
                next.insert(setting.key.to_owned(), value.clone());
            }
            Self::Reset(key) => {
                next.shift_remove(*key);
            }
            Self::ResetAll => next.clear(),
        }

        next
    }
}

fn known(key: &str) -> Result<&'static RiskSetting, Failure> {
    risk_setting(key).ok_or_else(|| {
        let keys: Vec<&str> = RISK_SETTINGS.iter().map(|setting| setting.key).collect();

        Failure::say(format!(
            "no such setting '{key}': one of {}",
            keys.join(", ")
        ))
    })
}

/// Apply `change` to `ws` in `state`: the words the audit records, old to new.
fn change_in(state: &mut Value, ws: &str, change: &Change<'_>) -> Result<String, Failure> {
    let record =
        record_mut(state, ws).ok_or_else(|| Failure::say(format!("no workspace '{ws}'")))?;
    let held = record
        .get("overrides")
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default();
    let next = change.applied(&held);
    let said = |map: &Map<String, Value>| match change {
        Change::ResetAll => Value::Object(map.clone()).to_string(),
        Change::Set(..) | Change::Reset(_) => map
            .get(change.target())
            .map_or_else(|| "inherited".to_owned(), risk_word),
    };
    let detail = format!("{} -> {}", said(&held), said(&next));

    if next.is_empty() {
        record.shift_remove("overrides");
    } else {
        record.insert("overrides".to_owned(), Value::Object(next));
    }

    Ok(detail)
}

fn write(env: &Env, words: &[&str], agent: bool, out: &mut Said<'_>) -> Result<(), Failure> {
    let (ws, change) = Change::parse(words)?;

    if ws.is_empty() || ws.starts_with('.') || ws.contains(['/', '\\']) {
        return Err(Failure::say("not a workspace name"));
    }
    let audit = Audit {
        history: env.meta().join("history"),
        ws,
        now_ms: out.now_ms,
        action: change.action(),
    };

    if agent {
        audit.record(
            change.target(),
            false,
            Some("refused: an agent asked"),
            out.err,
        );

        return Err(Failure::say(USER_ONLY));
    }
    let detail = update_state(&env.meta(), |state| change_in(state, ws, &change)).inspect_err(
        |failure| {
            let why = match failure {
                Failure::Message(text) => Some(text.as_str()),
                Failure::Reported | Failure::Fallback => None,
            };

            audit.record(change.target(), false, why, out.err);
        },
    )?;

    audit.record(change.target(), true, Some(&detail), out.err);
    drop(writeln!(out.out, "{ws}: {} {detail}", change.target()));

    Ok(())
}

fn list(env: &Env, ws: &str, io: &mut Io<'_>) -> Result<(), Failure> {
    let state = ob_launch::read_state_value(env)?;
    let record = state
        .as_ref()
        .and_then(|state| record_in(state, ws))
        .ok_or_else(|| Failure::say(format!("no workspace '{ws}'")))?;
    let repos: Vec<String> = record
        .get("repos")
        .and_then(Value::as_object)
        .into_iter()
        .flat_map(|repos| repos.keys().cloned())
        .collect();
    let overrides = record
        .get("overrides")
        .and_then(Value::as_object)
        .map_or_else(Overrides::default, Overrides::new);

    for setting in RISK_SETTINGS {
        let (word, source) = overrides.get(setting.key).map_or_else(
            || {
                let word = inherited(&env.root, ws, &repos, setting, env.vocabulary);

                (word.unwrap_or_else(|| "unknown".to_owned()), "inherited")
            },
            |value| (risk_word(value), "override"),
        );

        drop(writeln!(io.out, "{}\t{word}\t{source}", setting.key));
    }

    Ok(())
}

/// `overbridge override`: the exit code.
pub(crate) fn run(env: &Env, words: &[&str], io: &mut Io<'_>) -> i32 {
    let done = if let ["ls", ws] = words {
        list(env, ws, io)
    } else {
        let mut said = Said {
            now_ms: io.now_ms,
            out: &mut *io.out,
            err: &mut *io.err,
        };

        write(env, words, ob_proc::under_agent(), &mut said)
    };

    match done {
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

    use ob_cli::Env;

    use super::{Change, Failure, Said, change_in, write};

    #[test]
    fn an_agent_is_refused_and_the_attempt_is_audited() {
        let root = tempfile::tempdir().expect("a temporary folder");
        let env = Env {
            root: root.path().to_path_buf(),
            cwd: root.path().to_path_buf(),
            name: None,
            vocabulary: ob_provider_all::PROVIDERS.vocabulary(),
        };
        let (mut out, mut err) = (Vec::new(), Vec::new());
        let mut said = Said {
            now_ms: 7,
            out: &mut out,
            err: &mut err,
        };
        let words = ["set", "w1", "loop.approve", "auto"];

        let refused = write(&env, &words, true, &mut said);

        assert!(matches!(refused, Err(Failure::Message(_))));
        let audit = std::fs::read_to_string(env.meta().join("history/w1.jsonl")).expect("audit");
        assert!(
            audit.contains(r#""action":"override-set","target":"loop.approve","ok":false"#),
            "{audit}"
        );
        assert!(!env.meta().join("state.json").exists());
    }

    #[test]
    fn a_change_that_cannot_be_written_is_audited() {
        let root = tempfile::tempdir().expect("a temporary folder");
        let env = Env {
            root: root.path().to_path_buf(),
            cwd: root.path().to_path_buf(),
            name: None,
            vocabulary: ob_provider_all::PROVIDERS.vocabulary(),
        };
        std::fs::create_dir_all(env.meta()).expect("meta");
        let state = r#"{"version":1,"workspaces":{}}"#;
        std::fs::write(env.meta().join("state.json"), state).expect("state");
        let (mut out, mut err) = (Vec::new(), Vec::new());
        let mut said = Said {
            now_ms: 7,
            out: &mut out,
            err: &mut err,
        };

        let failed = write(&env, &["reset", "w9", "--all"], false, &mut said);

        assert!(matches!(failed, Err(Failure::Message(_))));
        let audit = std::fs::read_to_string(env.meta().join("history/w9.jsonl")).expect("audit");
        assert!(
            audit.contains(r#""action":"override-reset","target":"--all","ok":false"#),
            "{audit}"
        );
    }

    #[test]
    fn a_set_and_a_reset_say_what_changed_and_drop_an_empty_map() {
        let mut state = json!({"workspaces": {"w1": {"repos": {}}}});
        let (_, set) = Change::parse(&["set", "w1", "agent.pr-open", "ready"]).expect("set");
        let (_, reset) = Change::parse(&["reset", "w1", "agent.pr-open"]).expect("reset");

        assert_eq!(
            change_in(&mut state, "w1", &set).expect("set"),
            "inherited -> ready"
        );
        assert_eq!(
            state["workspaces"]["w1"]["overrides"],
            json!({"agent.pr-open": "ready"})
        );
        assert_eq!(
            change_in(&mut state, "w1", &reset).expect("reset"),
            "ready -> inherited"
        );
        assert_eq!(state["workspaces"]["w1"], json!({"repos": {}}));
    }

    #[test]
    fn an_unknown_key_or_value_or_workspace_changes_nothing() {
        let refused = |words: &[&str]| Change::parse(words).map(|(ws, _)| ws.to_owned());

        for words in [
            ["set", "w1", "guard.deny", "true"],
            ["set", "w1", "loop.approve", "never"],
        ] {
            assert!(
                matches!(refused(&words), Err(Failure::Message(_))),
                "{words:?}"
            );
        }

        let (_, set) = Change::parse(&["set", "w2", "loop.approve", "auto"]).expect("set");
        let mut state = json!({"workspaces": {}});

        let changed = change_in(&mut state, "w2", &set);

        assert!(matches!(changed, Err(Failure::Message(_))));
        assert_eq!(state, json!({"workspaces": {}}));
    }
}
