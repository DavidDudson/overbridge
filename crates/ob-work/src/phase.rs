//! `overbridge phase <plan|implement|mob-review> [--stack n/m] | --clear`: the phase this workspace's agent is in before its PR exists.
//!
//! `plan` also forgets the last item's local progress facts.

use std::path::Path;

use ob_cli::Env;
use serde_json::{Map, Value, json};

use crate::review::facts;
use crate::skill::{refuse, unknown_option};
use crate::{Exit, Io};

const PHASES: [&str; 3] = ["plan", "implement", "mob-review"];

/// A stack layer `n` of `of`, 1-based.
fn parse_layer(text: &str) -> Option<(u64, u64)> {
    let (layer, of) = text.split_once('/')?;
    let digits = |text: &str| !text.is_empty() && text.bytes().all(|byte| byte.is_ascii_digit());

    if !digits(layer) || !digits(of) {
        return None;
    }
    let (layer, of) = (layer.parse::<u64>().ok()?, of.parse::<u64>().ok()?);

    (layer >= 1 && layer <= of).then_some((layer, of))
}

/// What the arguments ask for, or the refusal to word.
enum Ask {
    Clear,
    Set {
        phase: &'static str,
        layer: Option<(u64, u64)>,
    },
}

const USAGE: &str = "usage: overbridge phase <plan|implement|mob-review> [--stack n/m] | --clear";

fn parse(args: &[&str]) -> Result<Ask, String> {
    let mut stack: Option<&str> = None;
    let mut clear = false;
    let mut positionals: Vec<&str> = Vec::new();
    let mut it = args.iter().copied();

    while let Some(arg) = it.next() {
        match arg {
            "--clear" => clear = true,
            "--stack" => {
                stack = Some(
                    it.next()
                        .ok_or_else(|| "Option '--stack <value>' argument missing".to_owned())?,
                );
            }
            flag if flag.starts_with('-') => return Err(unknown_option(flag)),
            word => positionals.push(word),
        }
    }

    if clear {
        return Ok(Ask::Clear);
    }
    let phase = match positionals.as_slice() {
        [name] => PHASES.iter().copied().find(|known| known == name),
        _ => None,
    }
    .ok_or_else(|| USAGE.to_owned())?;
    let layer = match stack {
        None => None,
        Some(text) => Some(
            parse_layer(text)
                .ok_or_else(|| "--stack takes the layer and the stack size, like 2/3".to_owned())?,
        ),
    };

    if layer.is_some() && phase != "implement" {
        return Err("--stack only applies to the implement phase".to_owned());
    }

    Ok(Ask::Set { phase, layer })
}

/// Whether `ws` is a workspace in the state file.
pub(crate) fn in_state(env: &Env, ws: &str) -> bool {
    std::fs::read_to_string(env.meta().join("state.json"))
        .ok()
        .and_then(|text| serde_json::from_str::<Value>(&text).ok())
        .and_then(|text| text.get("workspaces")?.get(ws).map(|_| ()))
        .is_some()
}

/// The record TypeScript writes: key order `phase`, `layer`, `at`, then a newline.
pub(crate) fn record(phase: &str, layer: Option<(u64, u64)>, at: u64) -> String {
    let mut fields = Map::new();
    fields.insert("phase".to_owned(), json!(phase));

    if let Some((layer, of)) = layer {
        fields.insert("layer".to_owned(), json!({ "n": layer, "of": of }));
    }
    fields.insert("at".to_owned(), json!(at));

    format!("{}\n", Value::Object(fields))
}

fn write(path: &Path, text: &str) -> std::io::Result<()> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    ob_fs::write_atomic(path, text.as_bytes()).map_err(Into::into)
}

/// Record or clear this workspace's phase. `plan` starts new work, so it also forgets the last item's checks and reviews.
pub(crate) fn run(env: &Env, args: &[&str], io: &mut Io<'_>) -> Exit {
    let ask = match parse(args) {
        Ok(ask) => ask,
        Err(why) => return refuse(io, &why),
    };
    let Some(ws) = env.name.as_deref() else {
        return refuse(
            io,
            "not inside a workspace. Either cd into one or pass --ws <name>",
        );
    };

    if !in_state(env, ws) {
        return refuse(io, &format!("no workspace '{ws}'"));
    }
    let path = env.meta().join("phase").join(format!("{ws}.json"));

    let done = match ask {
        Ask::Clear => match std::fs::remove_file(&path) {
            Ok(()) => Ok(()),
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(err) => Err(err),
        },
        Ask::Set { phase, layer } => {
            if phase == "plan" {
                facts::clear(&env.meta(), ws);
            }
            write(&path, &record(phase, layer, io.now_ms))
        }
    };

    match done {
        Ok(()) => Exit::Code(0),
        Err(err) => refuse(io, &format!("could not write the phase: {err}")),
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

    fn go(env: &Env, args: &[&str], now: u64) -> (Exit, String) {
        let (mut out, mut err) = (Vec::new(), Vec::new());

        let exit = run(
            env,
            args,
            &mut Io {
                now_ms: now,
                out: &mut out,
                err: &mut err,
            },
        );

        (exit, String::from_utf8(err).expect("utf8"))
    }

    #[rstest]
    #[case::plain(&["implement"], "{\"phase\":\"implement\",\"at\":42}\n")]
    #[case::layer(&["implement", "--stack", "2/3"], "{\"phase\":\"implement\",\"layer\":{\"n\":2,\"of\":3},\"at\":42}\n")]
    #[case::review(&["mob-review"], "{\"phase\":\"mob-review\",\"at\":42}\n")]
    fn a_phase_is_written_in_the_typescript_shape(#[case] args: &[&str], #[case] file: &str) {
        let (dir, env) = root_with("w");

        assert_eq!(go(&env, args, 42), (Exit::Code(0), String::new()));
        assert_eq!(
            std::fs::read_to_string(dir.path().join(".overbridge/phase/w.json")).expect("phase"),
            file
        );
    }

    const USAGE_LINE: &str =
        "overbridge: usage: overbridge phase <plan|implement|mob-review> [--stack n/m] | --clear\n";

    // the wording is the TypeScript CLI's, recorded from `phase` runs
    #[rstest]
    #[case::unknown(&["nope"], USAGE_LINE)]
    #[case::none(&[], USAGE_LINE)]
    #[case::two(&["implement", "x"], USAGE_LINE)]
    #[case::stack_on_review(&["mob-review", "--stack", "1/2"], "overbridge: --stack only applies to the implement phase\n")]
    #[case::layer_past_size(&["implement", "--stack", "3/2"], "overbridge: --stack takes the layer and the stack size, like 2/3\n")]
    #[case::layer_zero(&["implement", "--stack", "0/2"], "overbridge: --stack takes the layer and the stack size, like 2/3\n")]
    #[case::bad_layer(&["implement", "--stack", "x"], "overbridge: --stack takes the layer and the stack size, like 2/3\n")]
    #[case::stack_without_value(&["implement", "--stack"], "overbridge: Option '--stack <value>' argument missing\n")]
    #[case::unknown_flag(&["--wat"], "overbridge: Unknown option '--wat'. To specify a positional argument starting with a '-', place it at the end of the command after '--', as in '-- \"--wat\"\n")]
    fn what_the_command_rejects_is_worded_and_writes_nothing(
        #[case] args: &[&str],
        #[case] said: &str,
    ) {
        let (dir, env) = root_with("w");

        assert_eq!(go(&env, args, 1), (Exit::Code(1), said.to_owned()));
        assert!(!dir.path().join(".overbridge/phase/w.json").exists());
    }

    #[test]
    fn clear_removes_the_file_and_a_missing_one_is_fine() {
        let (dir, env) = root_with("w");

        assert_eq!(go(&env, &["implement"], 1).0, Exit::Code(0));
        assert_eq!(go(&env, &["--clear"], 2).0, Exit::Code(0));
        assert!(!dir.path().join(".overbridge/phase/w.json").exists());
        assert_eq!(go(&env, &["--clear"], 3).0, Exit::Code(0));
    }

    #[test]
    fn plan_forgets_the_last_items_progress_facts() {
        let (dir, env) = root_with("w");
        let facts = dir.path().join(".overbridge/progress/w.json");
        std::fs::create_dir_all(facts.parent().expect("dir")).expect("dir");
        std::fs::write(&facts, "{\"markedAt\":5,\"v\":2}\n").expect("facts");

        assert_eq!(go(&env, &["plan"], 9), (Exit::Code(0), String::new()));
        assert_eq!(
            std::fs::read_to_string(&facts).expect("facts"),
            "{\"v\":2}\n"
        );
        assert_eq!(
            std::fs::read_to_string(dir.path().join(".overbridge/phase/w.json")).expect("phase"),
            "{\"phase\":\"plan\",\"at\":9}\n"
        );
    }

    #[test]
    fn a_workspace_missing_from_the_state_is_refused() {
        let (_dir, mut env) = root_with("w");
        env.name = Some("other".to_owned());

        assert_eq!(
            go(&env, &["implement"], 1),
            (
                Exit::Code(1),
                "overbridge: no workspace 'other'\n".to_owned()
            )
        );
        env.name = None;
        assert_eq!(
            go(&env, &["implement"], 1),
            (
                Exit::Code(1),
                "overbridge: not inside a workspace. Either cd into one or pass --ws <name>\n"
                    .to_owned()
            )
        );
    }
}
