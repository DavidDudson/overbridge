//! `overbridge phase <plan|implement|mob-review> [--stack n/m] | --clear`: the phase this workspace's agent is in before its PR exists.
//!
//! `plan` also forgets the last item's local facts, which this port does not read yet, so it stays with TypeScript.

use std::path::Path;

use ob_cli::Env;
use serde_json::{Map, Value, json};

use crate::{Exit, Io};

const PHASES: [&str; 3] = ["plan", "implement", "mob-review"];

/// A stack layer `n` of `of`, 1-based.
fn parse_layer(text: &str) -> Option<(u64, u64)> {
    let (n, of) = text.split_once('/')?;
    let digits = |s: &str| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit());

    if !digits(n) || !digits(of) {
        return None;
    }
    let (n, of) = (n.parse::<u64>().ok()?, of.parse::<u64>().ok()?);

    (n >= 1 && n <= of).then_some((n, of))
}

/// What the arguments ask for, or None when TypeScript words the error.
enum Ask {
    Clear,
    Set {
        phase: &'static str,
        layer: Option<(u64, u64)>,
    },
}

fn parse(args: &[&str]) -> Option<Ask> {
    let mut stack: Option<&str> = None;
    let mut clear = false;
    let mut positionals: Vec<&str> = Vec::new();
    let mut it = args.iter().copied();

    while let Some(a) = it.next() {
        match a {
            "--clear" => clear = true,
            "--stack" => stack = Some(it.next()?),
            a if a.starts_with('-') => return None,
            a => positionals.push(a),
        }
    }

    if clear {
        return Some(Ask::Clear);
    }
    let [name] = positionals.as_slice() else {
        return None;
    };
    let phase = PHASES.iter().copied().find(|p| p == name)?;
    let layer = match stack {
        None => None,
        Some(text) => Some(parse_layer(text)?),
    };

    if layer.is_some() && phase != "implement" {
        return None;
    }

    Some(Ask::Set { phase, layer })
}

/// Whether `ws` is a workspace in the state file (TypeScript fails for one that is not).
fn in_state(env: &Env, ws: &str) -> bool {
    std::fs::read_to_string(env.meta().join("state.json"))
        .ok()
        .and_then(|t| serde_json::from_str::<Value>(&t).ok())
        .and_then(|s| s.get("workspaces")?.get(ws).map(|_| ()))
        .is_some()
}

/// The record TypeScript writes: key order `phase`, `layer`, `at`, then a newline.
pub fn record(phase: &str, layer: Option<(u64, u64)>, at: u64) -> String {
    let mut m = Map::new();
    m.insert("phase".to_owned(), json!(phase));

    if let Some((n, of)) = layer {
        m.insert("layer".to_owned(), json!({ "n": n, "of": of }));
    }
    m.insert("at".to_owned(), json!(at));

    format!("{}\n", Value::Object(m))
}

fn write(path: &Path, text: &str) -> std::io::Result<()> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let tmp = path.with_extension(format!("json.{}.tmp", std::process::id()));

    std::fs::write(&tmp, text)?;
    std::fs::rename(&tmp, path)
}

/// Record or clear this workspace's phase.
pub fn run(env: &Env, args: &[&str], io: &mut Io<'_>) -> Exit {
    let Some(ws) = env.name.as_deref().filter(|ws| in_state(env, ws)) else {
        return Exit::Fallback;
    };
    let Some(ask) = parse(args) else {
        return Exit::Fallback;
    };
    let path = env.meta().join("phase").join(format!("{ws}.json"));

    let done = match ask {
        Ask::Clear => match std::fs::remove_file(&path) {
            Ok(()) => Ok(()),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(e) => Err(e),
        },
        Ask::Set { phase: "plan", .. } => return Exit::Fallback,
        Ask::Set { phase, layer } => write(&path, &record(phase, layer, io.now_ms)),
    };

    match done {
        Ok(()) => Exit::Code(0),
        Err(e) => {
            match writeln!(io.err, "error: {e}") {
                Ok(()) | Err(_) => {}
            }

            Exit::Code(1)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use pretty_assertions::assert_eq;
    use rstest::rstest;

    fn root_with(ws: &str) -> (tempfile::TempDir, Env) {
        let dir = tempfile::tempdir().expect("tempdir");
        let meta = dir.path().join(".overbridge");
        std::fs::create_dir_all(&meta).expect("meta");
        std::fs::write(
            meta.join("state.json"),
            format!(r#"{{"version":1,"workspaces":{{"{ws}":{{"repos":{{}}}}}}}}"#),
        )
        .expect("state");
        let env = Env {
            root: dir.path().to_path_buf(),
            cwd: dir.path().to_path_buf(),
            name: Some(ws.to_owned()),
        };

        (dir, env)
    }

    fn go(env: &Env, args: &[&str], now: u64) -> Exit {
        let (mut out, mut err) = (Vec::new(), Vec::new());

        run(
            env,
            args,
            &mut Io {
                now_ms: now,
                out: &mut out,
                err: &mut err,
            },
        )
    }

    #[rstest]
    #[case::plain(&["implement"], "{\"phase\":\"implement\",\"at\":42}\n")]
    #[case::layer(&["implement", "--stack", "2/3"], "{\"phase\":\"implement\",\"layer\":{\"n\":2,\"of\":3},\"at\":42}\n")]
    #[case::review(&["mob-review"], "{\"phase\":\"mob-review\",\"at\":42}\n")]
    fn a_phase_is_written_in_the_typescript_shape(#[case] args: &[&str], #[case] file: &str) {
        let (dir, env) = root_with("w");

        assert_eq!(go(&env, args, 42), Exit::Code(0));
        assert_eq!(
            std::fs::read_to_string(dir.path().join(".overbridge/phase/w.json")).expect("phase"),
            file
        );
    }

    #[rstest]
    #[case::unknown(&["nope"])]
    #[case::none(&[])]
    #[case::two(&["implement", "x"])]
    #[case::stack_on_review(&["mob-review", "--stack", "1/2"])]
    #[case::layer_past_size(&["implement", "--stack", "3/2"])]
    #[case::layer_zero(&["implement", "--stack", "0/2"])]
    #[case::bad_layer(&["implement", "--stack", "x"])]
    #[case::unknown_flag(&["implement", "--wat"])]
    #[case::plan_clears_facts_in_typescript(&["plan"])]
    fn what_typescript_rejects_or_owns_falls_back_and_writes_nothing(#[case] args: &[&str]) {
        let (dir, env) = root_with("w");

        assert_eq!(go(&env, args, 1), Exit::Fallback);
        assert!(!dir.path().join(".overbridge/phase/w.json").exists());
    }

    #[test]
    fn clear_removes_the_file_and_a_missing_one_is_fine() {
        let (dir, env) = root_with("w");

        assert_eq!(go(&env, &["implement"], 1), Exit::Code(0));
        assert_eq!(go(&env, &["--clear"], 2), Exit::Code(0));
        assert!(!dir.path().join(".overbridge/phase/w.json").exists());
        assert_eq!(go(&env, &["--clear"], 3), Exit::Code(0));
    }

    #[test]
    fn a_workspace_missing_from_the_state_falls_back() {
        let (_dir, mut env) = root_with("w");
        env.name = Some("other".to_owned());

        assert_eq!(go(&env, &["implement"], 1), Exit::Fallback);
    }
}
