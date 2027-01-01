//! `overbridge phase <plan|implement|mob-review> [--stack n/m] | --clear`: this workspace's agent phase
//! before its PR exists. `plan` also forgets the last item's local progress facts. A change of phase with the context
//! window fuller than `work.handoff.context-pct` prints the instruction to write a handoff.

use std::path::Path;

use ob_cli::Env;
use ob_section::Section as _;
use ob_state::gauge_of;
use serde_json::{Map, Value, json};

use crate::config::WorkSection;
use crate::skill::{refuse, unknown_option};
use crate::{Exit, Io};
use ob_review::facts;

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

/// The phase record: key order `phase`, `layer`, `at`, then a newline.
pub(crate) fn record(phase: &str, layer: Option<(u64, u64)>, at: u64) -> String {
    let mut fields = Map::new();
    fields.insert("phase".to_owned(), json!(phase));

    if let Some((layer, of)) = layer {
        fields.insert("layer".to_owned(), json!({ "n": layer, "of": of }));
    }
    fields.insert("at".to_owned(), json!(at));

    format!("{}\n", Value::Object(fields))
}

/// Whether the record at `path` already holds this phase and layer.
fn is_current(path: &Path, phase: &str, layer: Option<(u64, u64)>) -> bool {
    std::fs::read_to_string(path).is_ok_and(|held| {
        serde_json::from_str::<Value>(&held)
            .ok()
            .and_then(|fields| fields.get("at")?.as_u64())
            .is_some_and(|at| record(phase, layer, at) == held)
    })
}

/// The handoff instruction, when a threshold is set and a fresh context reading is above it.
fn handoff_due(env: &Env, ws: &str, now_ms: u64) -> Option<String> {
    let config = ob_config::read_root_text(&env.root.join("config.yml")).ok()?;
    let config = ob_config::parse_yaml(&config, "config.yml").ok()?;
    let limit = WorkSection::load(&config).ok()?.handoff.context_pct?;
    let path = env.meta().join("context").join(format!("{ws}.json"));
    let context = serde_json::from_str(&std::fs::read_to_string(path).ok()?).ok()?;
    let used = gauge_of(&context, None, Value::from(now_ms).as_f64()?)?.pct;

    (used > u64::from(limit)).then(|| {
        format!(
            "Context is {used}% used (handoff threshold {limit}%). Write a handoff now, then carry on: call \
             handoff_new with reason \"context\" and fill in the file as the read-handoff skill's \
             HANDOFF-FORMAT.md says."
        )
    })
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

    let done = match &ask {
        Ask::Clear => match std::fs::remove_file(&path) {
            Ok(()) => Ok(()),
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(err) => Err(err),
        },
        &Ask::Set { phase, layer } => {
            if phase == "plan" {
                facts::clear(&env.meta(), ws);
            }
            let changed = !is_current(&path, phase, layer);
            let written = write(&path, &record(phase, layer, io.now_ms));

            if changed
                && written.is_ok()
                && let Some(due) = handoff_due(env, ws, io.now_ms)
            {
                // The phase is recorded whether or not the caller still reads.
                drop(writeln!(io.out, "{due}"));
            }
            written
        }
    };

    // any phase but `plan` ends the planning run, so a later restart does not repeat its effort
    let done = done.inspect(|()| match ask {
        Ask::Set { phase: "plan", .. } => {}
        // best effort: the phase is written, and a failed record only repeats the planning effort
        Ask::Clear | Ask::Set { .. } => drop(ob_fs::planning::end(&env.meta(), ws)),
    });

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
            vocabulary: ob_provider_all::PROVIDERS.vocabulary(),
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

    /// Stdout of a successful run at 700 s, after writing the files given.
    fn said(env: &Env, config: Option<&str>, context: Option<&str>, args: &[&str]) -> String {
        if let Some(config) = config {
            std::fs::write(env.root.join("config.yml"), config).expect("config");
        }
        if let Some(context) = context {
            std::fs::create_dir_all(env.meta().join("context")).expect("dir");
            std::fs::write(env.meta().join("context/w.json"), context).expect("context");
        }
        let (mut out, mut err) = (Vec::new(), Vec::new());
        let exit = run(
            env,
            args,
            &mut Io {
                now_ms: 700_000,
                out: &mut out,
                err: &mut err,
            },
        );

        assert_eq!(exit, Exit::Code(0));
        String::from_utf8(out).expect("utf8")
    }

    const AT_SEVENTY: &str = "work:\n  handoff:\n    context-pct: 70\n";
    const DUE: &str = "Context is 71% used (handoff threshold 70%). Write a handoff now, then carry on: call handoff_new with reason \"context\" and fill in the file as the read-handoff skill's HANDOFF-FORMAT.md says.\n";

    #[rstest]
    #[case::above(Some(AT_SEVENTY), Some(r#"{"at":700000,"pct":71}"#), DUE)]
    #[case::at_the_threshold(Some(AT_SEVENTY), Some(r#"{"at":700000,"pct":70}"#), "")]
    #[case::unset(Some("version: 1\n"), Some(r#"{"at":700000,"pct":99}"#), "")]
    #[case::no_config(None, Some(r#"{"at":700000,"pct":99}"#), "")]
    #[case::no_reading(Some(AT_SEVENTY), None, "")]
    #[case::stale_reading(Some(AT_SEVENTY), Some(r#"{"at":1,"pct":99}"#), "")]
    fn a_phase_change_asks_for_a_handoff_only_above_the_threshold(
        #[case] config: Option<&str>,
        #[case] context: Option<&str>,
        #[case] printed: &str,
    ) {
        let (_dir, env) = root_with("w");

        assert_eq!(said(&env, config, context, &["implement"]), printed);
    }

    #[test]
    fn the_same_phase_again_asks_nothing_and_the_next_layer_asks() {
        let (_dir, env) = root_with("w");
        let context = Some(r#"{"at":700000,"pct":71}"#);
        let first = ["implement", "--stack", "1/2"];

        assert_eq!(said(&env, Some(AT_SEVENTY), context, &first), DUE);
        assert_eq!(said(&env, None, None, &first), "");
        assert_eq!(
            said(&env, None, None, &["implement", "--stack", "2/2"]),
            DUE
        );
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
