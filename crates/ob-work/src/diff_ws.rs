//! The workspace a diff command acts on: `--ws name`, else the one the session is in, as `requireWs` of `src/commands.ts` words it.

use ob_cli::Env;
use serde_json::Value;

/// The workspace to act on, or what TypeScript says after `overbridge: `.
/// Why a diff command stopped, worded as TypeScript prints it after `overbridge: `.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Failure(pub(crate) String);

impl std::fmt::Display for Failure {
    fn fmt(&self, out: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        out.write_str(&self.0)
    }
}

impl From<String> for Failure {
    fn from(message: String) -> Self {
        Self(message)
    }
}

impl From<&str> for Failure {
    fn from(message: &str) -> Self {
        Self(message.to_owned())
    }
}

impl From<crate::node_args::ArgError> for Failure {
    fn from(error: crate::node_args::ArgError) -> Self {
        Self(error.0)
    }
}

pub(crate) fn workspace(env: &Env, flag: Option<&str>) -> Result<String, Failure> {
    let Some(ws) = flag.or(env.name.as_deref()).filter(|ws| !ws.is_empty()) else {
        return Err("not inside a workspace. Either cd into one or pass --ws <name>".into());
    };
    let known = std::fs::read_to_string(env.meta().join("state.json"))
        .ok()
        .and_then(|raw| serde_json::from_str::<Value>(&raw).ok())
        .is_some_and(|state| {
            state
                .get("workspaces")
                .and_then(|all| all.get(ws))
                .is_some()
        });

    if known && !ws.contains('/') {
        Ok(ws.to_owned())
    } else {
        Err(format!("no workspace '{ws}'").into())
    }
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;
    use rstest::rstest;

    use super::*;

    fn env(name: Option<&str>) -> (tempfile::TempDir, Env) {
        let dir = tempfile::tempdir().expect("tempdir");
        let env = Env {
            root: dir.path().to_path_buf(),
            cwd: dir.path().to_path_buf(),
            name: name.map(str::to_owned),
        };

        std::fs::create_dir_all(env.meta()).expect("meta");
        std::fs::write(
            env.meta().join("state.json"),
            r#"{"version":1,"workspaces":{"w":{"repos":{}},"x":{"repos":{}}}}"#,
        )
        .expect("state");

        (dir, env)
    }

    #[rstest]
    #[case(Some("w"), None, Ok("w"))]
    #[case(Some("w"), Some("x"), Ok("x"))]
    #[case(None, Some("x"), Ok("x"))]
    #[case(
        None,
        None,
        Err("not inside a workspace. Either cd into one or pass --ws <name>")
    )]
    #[case(Some("w"), Some("nope"), Err("no workspace 'nope'"))]
    #[case(Some("w"), Some("../w"), Err("no workspace '../w'"))]
    fn the_flag_beats_the_session_and_an_unknown_name_is_refused(
        #[case] name: Option<&str>,
        #[case] flag: Option<&str>,
        #[case] want: Result<&str, &str>,
    ) {
        let (_dir, env) = env(name);

        assert_eq!(
            workspace(&env, flag),
            want.map(str::to_owned).map_err(Failure::from)
        );
    }
}
