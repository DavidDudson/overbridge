//! `overbridge pr status [<repo>] [--pr n] [--ws name] [--fresh]`: one compact JSON line from the `pr
//! context` bundle. Always exits 0: a failure is data, as in `skill begin`.

use ob_forge::{CiRuns, Forge};
use ob_prlist::Bots;
use std::collections::BTreeMap;
use std::path::Path;

use ob_cli::{Env, Git};
use ob_forge::status_of;
use ob_forge::{PrStatus, StatusFacts, WatchState};
use regress::Regex;
use serde::Serialize;
use serde_json::Value;

use crate::pr_context::{Answer, answer_for};
use crate::pr_target::{Refusal, Target, parse_flags, resolve};
use crate::{Exit, Io, Server};

/// Why a local fact could not be read, as the note of the status words it.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct ReadError(String);

impl std::fmt::Display for ReadError {
    fn fmt(&self, out: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        out.write_str(&self.0)
    }
}

impl ReadError {
    fn of(error: impl std::fmt::Display) -> Self {
        Self(error.to_string())
    }
}

/// A status that was read: `ok` first, then the fields of the status.
#[derive(Serialize)]
struct Reported<'a> {
    ok: bool,
    #[serde(flatten)]
    status: &'a PrStatus,
    /// The workspace the watch routed to fix checks red on the default branch.
    #[serde(rename = "mainFix", skip_serializing_if = "Option::is_none")]
    main_fix: Option<&'a str>,
}

/// A status that could not be read, with the one command to try next.
#[derive(Serialize)]
struct Failure<'a> {
    ok: bool,
    step: &'a str,
    error: &'a str,
    done: &'a [String],
    next: &'a str,
}

/// The facts of this machine that the status needs besides the bundle.
#[derive(Debug)]
pub(crate) struct Local {
    pub(crate) bots: Bots,
    pub(crate) gates: Option<Regex>,
    /// Reruns spent, by `<slug>#<pr>@<head>|<check>`.
    pub(crate) reruns: BTreeMap<String, u32>,
    pub(crate) watch: WatchState,
    pub(crate) main_fix: Option<String>,
    /// What could not be read: the status is still given.
    pub(crate) notes: Vec<String>,
}

/// The gate matcher of `patterns`: one case-insensitive alternation, none for no patterns.
pub(crate) fn gates_regex(patterns: &[String]) -> Result<Option<Regex>, ReadError> {
    if patterns.is_empty() {
        return Ok(None);
    }
    let joined = patterns
        .iter()
        .map(|pattern| format!("(?:{pattern})"))
        .collect::<Vec<_>>()
        .join("|");

    Regex::with_flags(&joined, ob_config::gate_flags(&joined))
        .map(Some)
        .map_err(ReadError::of)
}

/// `ci.gates` of the repo's config: its own file under the root layers.
fn gates_of(env: &Env, target: &Target) -> Result<Option<Regex>, ReadError> {
    let layers = ob_config::load_root_layers(&env.root.join("config.yml"), env.vocabulary)
        .map_err(ReadError::of)?;
    let repo = ob_cli::env::repo_of(&env.root, &target.dir);
    let owner = target.slug.split('/').next();
    let config = ob_config::load_config_file(
        &target.dir.join("overbridge.yml"),
        repo.as_deref(),
        &layers,
        owner,
    )
    .map_err(ReadError::of)?;
    let patterns: Vec<String> = config
        .pointer("/ci/gates")
        .and_then(Value::as_array)
        .map_or_else(Vec::new, |list| {
            list.iter()
                .filter_map(|pattern| pattern.as_str().map(str::to_owned))
                .collect()
        });

    gates_regex(&patterns)
}

/// The reruns spent, from `<meta>/ci-reruns.json`; none when the file is missing or not a mapping.
fn reruns_of(meta: &Path) -> BTreeMap<String, u32> {
    let parsed = std::fs::read_to_string(meta.join("ci-reruns.json"))
        .ok()
        .and_then(|text| serde_json::from_str::<Value>(&text).ok());

    parsed
        .as_ref()
        .and_then(Value::as_object)
        .map_or_else(BTreeMap::new, |counts| {
            counts
                .iter()
                .filter_map(|(key, count)| {
                    Some((key.clone(), u32::try_from(count.as_u64()?).ok()?))
                })
                .collect()
        })
}

/// `<meta>/state.json`, null when there is none.
fn state_of(meta: &Path) -> Result<Value, ReadError> {
    match std::fs::read_to_string(meta.join("state.json")) {
        Ok(text) => serde_json::from_str(&text).map_err(ReadError::of),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(Value::Null),
        Err(error) => Err(ReadError::of(error)),
    }
}

/// The workspace `mainFix` names for the PR's repo.
fn main_fix_of(state: &Value, slug: &str) -> Option<String> {
    state
        .get("mainFix")?
        .as_object()?
        .iter()
        .find(|(repo, _)| repo.eq_ignore_ascii_case(slug))
        .and_then(|(_, ws)| ws.as_str())
        .map(str::to_owned)
}

/// Whether a watch holds the PR.
fn watch_of(state: &Value, target: &Target) -> WatchState {
    let Some(watching) = state.get("watching").and_then(Value::as_object) else {
        return WatchState::None;
    };
    let Some(key) = ob_watch::match_watch_key(watching.keys(), &target.slug, target.pr) else {
        return WatchState::None;
    };
    let paused = watching
        .get(key)
        .and_then(Value::as_object)
        .is_some_and(|entry| entry.contains_key("paused"));

    if paused {
        WatchState::Paused
    } else {
        WatchState::Watching
    }
}

impl Local {
    /// Read the gates, the rerun counts, the watch and its main fixer. A gate or watch file that cannot be read is noted, never fatal.
    pub(crate) fn read(env: &Env, bots: Bots, target: &Target) -> Self {
        let mut notes = Vec::new();
        let gates = gates_of(env, target).unwrap_or_else(|why| {
            notes.push(format!("ci.gates not read: {why}"));
            None
        });
        let state = state_of(&env.meta()).unwrap_or_else(|why| {
            notes.push(format!("watch state not read: {why}"));
            Value::Null
        });

        Self {
            bots,
            gates,
            reruns: reruns_of(&env.meta()),
            watch: watch_of(&state, target),
            main_fix: main_fix_of(&state, &target.slug),
            notes,
        }
    }
}

/// The key `ci rerun` counts a check under: the local head, empty off the PR's branch.
fn rerun_key(target: &Target, name: &str) -> String {
    format!(
        "{}#{}@{}|{name}",
        target.slug,
        target.pr,
        target.head.as_deref().unwrap_or_default()
    )
}

/// The repo name `overbridge` commands take: the folder of the worktree.
fn repo_name(target: &Target) -> String {
    target
        .dir
        .file_name()
        .map_or_else(String::new, |name| name.to_string_lossy().into_owned())
}

fn failure(step: &str, error: &str, next: &str) -> String {
    serde_json::to_string(&Failure {
        ok: false,
        step,
        error,
        done: &[],
        next,
    })
    .unwrap_or_default()
}

/// The line to print for the PR, given what was read.
pub(crate) fn status_line(target: &Target, fresh: bool, answer: &Answer, local: &Local) -> String {
    let repo = repo_name(target);
    let text = match answer {
        Answer::Missing { reason } => failure(
            "context",
            &format!("no context for {}#{}: {reason}", target.slug, target.pr),
            &format!("overbridge pr status {repo} --pr {} --fresh", target.pr),
        ),
        Answer::Bundle {
            bundle,
            age_ms,
            stale,
            note,
        } => {
            let mut notes: Vec<String> = note
                .iter()
                .map(|text| {
                    if *stale == Some(true) {
                        format!("stale: {text}")
                    } else {
                        text.clone()
                    }
                })
                .collect();

            notes.extend(local.notes.iter().cloned());
            let joined = notes.join("; ");
            let spent = |name: &str| {
                local
                    .reruns
                    .get(&rerun_key(target, name))
                    .copied()
                    .unwrap_or_default()
            };
            let facts = StatusFacts {
                repo: &repo,
                gates: local.gates.as_ref(),
                reruns_spent: &spent,
                watch: local.watch,
                local_head: target.head.as_deref(),
                fresh,
                age_ms: *age_ms,
                note: (!joined.is_empty()).then_some(joined.as_str()),
                bots: local.bots,
            };

            serde_json::to_string(&Reported {
                ok: true,
                status: &status_of(bundle, &facts),
                main_fix: local.main_fix.as_deref(),
            })
            .unwrap_or_default()
        }
    };

    format!("{text}\n")
}

/// `pr status` with its arguments after the two command words.
pub(crate) fn run(
    (env, bots): (&Env, Bots),
    git: &dyn Git,
    (server, runs, forge): (&dyn Server, CiRuns, Forge),
    args: &[&str],
    io: &mut Io<'_>,
) -> Exit {
    let flags = match parse_flags(args, &["--fresh"]) {
        Ok(found) => found,
        Err(Refusal(message)) => {
            return Exit::Code(if writeln!(io.err, "overbridge: {message}").is_ok() {
                1
            } else {
                2
            });
        }
    };
    let fresh = flags.has("--fresh");
    let line = match resolve(env, git, &flags) {
        Err(Refusal(message)) => {
            failure(
                "target",
                &message,
                &format!(
                    "overbridge pr status {} --pr <number>",
                    flags.repo.as_deref().unwrap_or("<repo>")
                ),
            ) + "\n"
        }
        Ok(target) => {
            let answer = answer_for(
                (env, bots),
                (server, runs, forge),
                &target.slug,
                target.pr,
                fresh,
            );

            status_line(&target, fresh, &answer, &Local::read(env, bots, &target))
        }
    };

    Exit::Code(i32::from(io.out.write_all(line.as_bytes()).is_err()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pr_context::parse_answer;
    use ob_provider_github_actions_run::CI;
    use pretty_assertions::assert_eq;
    use rstest::rstest;

    fn golden(file: &str) -> String {
        std::fs::read_to_string(
            Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("tests/golden")
                .join(file),
        )
        .unwrap_or_default()
    }

    fn watch_named(name: &str) -> WatchState {
        match name {
            "watching" => WatchState::Watching,
            "paused" => WatchState::Paused,
            _ => WatchState::None,
        }
    }

    #[rstest]
    #[case("rich-plain")]
    #[case("rich-gates-watch")]
    #[case("plain-unpushed")]
    #[case("plain-stale")]
    #[case("plain-stale-fresh")]
    #[case("unmeasured")]
    #[case("context-failure")]
    fn a_status_renders_to_its_golden_line(#[case] name: &str) {
        let input: Value = serde_json::from_str(&golden(&format!("pr-status-{name}.input.json")))
            .unwrap_or_default();
        let field = |key: &str| input.get(key).cloned().unwrap_or_default();
        let target = field("target");
        let target = Target {
            slug: target["slug"].as_str().unwrap_or_default().to_owned(),
            pr: target["pr"].as_u64().unwrap_or_default(),
            dir: target["dir"].as_str().unwrap_or_default().into(),
            head: target["head"].as_str().map(str::to_owned),
        };
        let patterns: Vec<String> = field("gates").as_array().map_or_else(Vec::new, |list| {
            list.iter()
                .filter_map(|item| item.as_str().map(str::to_owned))
                .collect()
        });
        let local = Local {
            bots: crate::testkit_bots::BOTS,
            gates: gates_regex(&patterns).unwrap_or_default(),
            reruns: field("reruns")
                .as_object()
                .map_or_else(BTreeMap::new, |map| {
                    map.iter()
                        .filter_map(|(key, count)| {
                            Some((key.clone(), u32::try_from(count.as_u64()?).ok()?))
                        })
                        .collect()
                }),
            watch: watch_named(field("watch").as_str().unwrap_or_default()),
            main_fix: main_fix_of(&field("state"), &target.slug),
            notes: Vec::new(),
        };
        let answer = parse_answer(&field("reply").to_string());

        assert_eq!(
            answer.map(|found| status_line(
                &target,
                field("fresh").as_bool().unwrap_or_default(),
                &found,
                &local
            )),
            Some(golden(&format!("pr-status-{name}.txt"))),
            "{name}"
        );
    }

    fn target() -> Target {
        Target {
            slug: "O/R".to_owned(),
            pr: 7,
            dir: "/ws/app".into(),
            head: None,
        }
    }

    #[rstest]
    #[case(None, WatchState::None)]
    #[case(Some(r#"{"watching":{"o/r#7":{}}}"#), WatchState::Watching)]
    #[case(
        Some(r#"{"watching":{"o/r#7":{"paused":"2026-01-01"}}}"#),
        WatchState::Paused
    )]
    #[case(Some(r#"{"watching":{"o/r#8":{}}}"#), WatchState::None)]
    #[case(Some(r#"{"version":1}"#), WatchState::None)]
    fn the_watch_is_found_by_slug_without_case(
        #[case] state: Option<&str>,
        #[case] want: WatchState,
    ) {
        let dir = tempfile::tempdir().unwrap_or_else(|error| panic!("{error}"));
        if let Some(text) = state {
            std::fs::write(dir.path().join("state.json"), text).unwrap_or_default();
        }

        let found = state_of(dir.path()).map(|state| watch_of(&state, &target()));

        assert_eq!(found, Ok(want));
    }

    #[rstest]
    #[case(r#"{"mainFix":{"o/r":"ws-9"}}"#, Some("ws-9"))]
    #[case(r#"{"mainFix":{"o/other":"ws-9"}}"#, None)]
    #[case(r#"{"version":1}"#, None)]
    fn the_main_fixer_is_found_by_slug_without_case(
        #[case] state: &str,
        #[case] want: Option<&str>,
    ) {
        let state: Value = serde_json::from_str(state).unwrap_or_default();

        assert_eq!(main_fix_of(&state, "O/R").as_deref(), want);
    }

    #[test]
    fn a_garbled_state_is_noted_not_fatal() {
        let dir = tempfile::tempdir().unwrap_or_else(|error| panic!("{error}"));
        std::fs::write(dir.path().join("state.json"), "{").unwrap_or_default();
        let env = Env {
            root: dir.path().to_path_buf(),
            cwd: dir.path().to_path_buf(),
            name: None,
            vocabulary: ob_provider_all::PROVIDERS.vocabulary(),
        };
        std::fs::create_dir_all(env.meta()).unwrap_or_default();
        std::fs::write(env.meta().join("state.json"), "{").unwrap_or_default();
        let local = Local::read(&env, crate::testkit_bots::BOTS, &target());

        assert_eq!(local.watch, WatchState::None);
        assert!(
            local
                .notes
                .iter()
                .any(|note| note.starts_with("watch state not read: ")),
            "{:?}",
            local.notes
        );
    }

    #[test]
    fn reruns_keep_only_whole_counts() {
        let dir = tempfile::tempdir().unwrap_or_else(|error| panic!("{error}"));
        std::fs::write(
            dir.path().join("ci-reruns.json"),
            r#"{"a":2,"b":"x","c":-1}"#,
        )
        .unwrap_or_default();

        assert_eq!(reruns_of(dir.path()), BTreeMap::from([("a".to_owned(), 2)]));
        assert_eq!(reruns_of(&dir.path().join("none")), BTreeMap::new());
    }

    #[test]
    fn gates_join_as_one_case_insensitive_alternation() {
        let found = gates_regex(&["^lint$".to_owned(), "test".to_owned()]).unwrap_or_default();

        assert!(matches!(gates_regex(&[]), Ok(None)));
        assert_eq!(
            found.map(|regex| (
                regex.find("LINT").is_some(),
                regex.find("unit test").is_some(),
                regex.find("build").is_some()
            )),
            Some((true, true, false))
        );
    }

    #[test]
    fn a_unicode_property_gate_matches_letters() {
        let found = gates_regex(&["^\\p{Lu}+ lint$".to_owned()]).unwrap_or_default();

        assert_eq!(
            found.map(|regex| regex.find("CI lint").is_some()),
            Some(true)
        );
    }

    #[rstest]
    #[case("['^lint$']", Some(true))]
    #[case("['(']", None)]
    fn gates_come_from_the_root_config(#[case] gates: &str, #[case] matched: Option<bool>) {
        let dir = tempfile::tempdir().unwrap_or_else(|error| panic!("{error}"));
        std::fs::write(
            dir.path().join("config.yml"),
            format!("defaults:\n  ci:\n    gates: {gates}\n"),
        )
        .unwrap_or_default();
        let env = Env {
            root: dir.path().to_path_buf(),
            cwd: dir.path().to_path_buf(),
            name: None,
            vocabulary: ob_provider_all::PROVIDERS.vocabulary(),
        };
        let target = Target {
            slug: "o/app".to_owned(),
            pr: 1,
            dir: dir.path().to_path_buf(),
            head: None,
        };

        let found = gates_of(&env, &target).ok().flatten();

        assert_eq!(found.map(|regex| regex.find("LINT").is_some()), matched);
    }

    #[rstest]
    #[case(&["pr-status-no-workspace.txt"][..], &["app"][..])]
    #[case(&["pr-status-no-workspace-norepo.txt"][..], &[][..])]
    fn an_unresolved_target_is_data_and_exits_zero(#[case] file: &[&str], #[case] args: &[&str]) {
        let dir = tempfile::tempdir().unwrap_or_else(|error| panic!("{error}"));
        let env = Env {
            root: dir.path().to_path_buf(),
            cwd: dir.path().to_path_buf(),
            name: None,
            vocabulary: ob_provider_all::PROVIDERS.vocabulary(),
        };
        let (mut out, mut err) = (Vec::new(), Vec::new());
        let mut io = Io {
            now_ms: 0,
            out: &mut out,
            err: &mut err,
        };
        let code = run(
            (&env, crate::testkit_bots::BOTS),
            &ob_cli::GitCli,
            (&crate::NoServer, CI.runs, ob_provider_github_run::FORGE),
            args,
            &mut io,
        );

        assert_eq!(code, Exit::Code(0));
        assert_eq!(String::from_utf8_lossy(&out), golden(file[0]));
    }

    #[test]
    fn an_unknown_flag_is_refused_on_stderr_with_exit_one() {
        let dir = tempfile::tempdir().unwrap_or_else(|error| panic!("{error}"));
        let env = Env {
            root: dir.path().to_path_buf(),
            cwd: dir.path().to_path_buf(),
            name: None,
            vocabulary: ob_provider_all::PROVIDERS.vocabulary(),
        };
        let (mut out, mut err) = (Vec::new(), Vec::new());
        let mut io = Io {
            now_ms: 0,
            out: &mut out,
            err: &mut err,
        };

        assert_eq!(
            run(
                (&env, crate::testkit_bots::BOTS),
                &ob_cli::GitCli,
                (&crate::NoServer, CI.runs, ob_provider_github_run::FORGE),
                &["--bogus"],
                &mut io
            ),
            Exit::Code(1)
        );
        assert_eq!(out, Vec::<u8>::new());
        assert!(String::from_utf8_lossy(&err).starts_with("overbridge: "));
    }
}
