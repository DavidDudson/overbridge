//! `overbridge hook` and `overbridge guard` (no subcommand) for a workspace launched by a build whose settings still call them.
//!
//! The hooks run in Rust (`ob-hook`), so these only say how to get them. The guard blocks (it never fails open); the
//! recorder says the same and lets the call through.
//! Nothing here reads the config or the environment, so the kill switch cannot reach it.

const GONE: &str = "the TypeScript hooks were removed; relaunch this workspace so its settings call ob-hook (ob-hook is missing or rust.hook is off: there are no hooks)";

/// The words after `guard` that are the TypeScript proposal commands, not the hook.
pub const GUARD_SUBCOMMANDS: &[&str] = &["propose", "draft", "ls", "show", "apply", "reject"];

/// What a legacy hook prints and how it exits.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Notice {
    pub stdout: String,
    pub stderr: String,
    pub code: i32,
}

/// The notice for `args` (the words after the program name), or None when the words are not a legacy hook.
///
/// `hook` takes any flags; `guard` is a legacy call unless its first word is one of `GUARD_SUBCOMMANDS`, so `guard propose` is not.
pub fn notice(args: &[String]) -> Option<Notice> {
    let (which, rest) = args.split_first()?;
    let guard = match which.as_str() {
        "hook" => false,
        "guard"
            if rest
                .first()
                .is_none_or(|arg| !GUARD_SUBCOMMANDS.contains(&arg.as_str())) =>
        {
            true
        }
        _ => return None,
    };
    let agy = if guard {
        rest.iter().any(|arg| arg == "--agy")
    } else {
        rest.first().is_some_and(|arg| arg == "--agy")
    };
    let name = if guard { "guard" } else { "hook" };
    let message = format!("overbridge {name}: {GONE}");

    Some(match (agy, guard) {
        (true, true) => Notice {
            stdout: format!(
                "{{\"decision\":\"deny\",\"reason\":\"{message}; blocking to be safe\"}}\n"
            ),
            stderr: String::new(),
            code: 0,
        },
        (true, false) => Notice {
            stdout: "{}\n".to_owned(),
            stderr: String::new(),
            code: 0,
        },
        (false, true) => Notice {
            stdout: String::new(),
            stderr: format!("{message}; blocking to be safe\n"),
            code: 2,
        },
        (false, false) => Notice {
            stdout: String::new(),
            stderr: format!("{message}\n"),
            code: 0,
        },
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use pretty_assertions::assert_eq;

    fn words(args: &[serde_json::Value]) -> Vec<String> {
        args.iter()
            .map(|item| item.as_str().unwrap().to_owned())
            .collect()
    }

    #[test]
    fn replays_what_the_typescript_hooks_printed() {
        let cases: Vec<serde_json::Value> = serde_json::from_str(include_str!(
            "../../../proto/fixtures/legacy-hook/cases.json"
        ))
        .unwrap();

        assert_eq!(cases.len(), 8);
        for case in cases {
            let args = words(case["args"].as_array().unwrap());
            let got = notice(&args).unwrap_or_else(|| panic!("{args:?} is a legacy hook"));

            assert_eq!(got.stdout, case["stdout"].as_str().unwrap(), "{args:?}");
            assert_eq!(got.stderr, case["stderr"].as_str().unwrap(), "{args:?}");
            assert_eq!(
                i64::from(got.code),
                case["exit"].as_i64().unwrap(),
                "{args:?}"
            );
        }
    }

    #[test]
    fn other_commands_are_not_legacy_hooks() {
        for args in [
            &["guard", "propose"][..],
            &["guard", "draft"],
            &["guard", "ls"],
            &["guard", "show"],
            &["guard", "apply"],
            &["guard", "reject"],
            &["status"],
            &["hooks"],
            &[],
        ] {
            let args: Vec<String> = args.iter().map(|arg| (*arg).to_owned()).collect();
            assert_eq!(notice(&args), None, "{args:?}");
        }
    }
}
