//! The plain check flow end to end: `flow::run` against a temp root with a state file and a git worktree, running real commands.

use crate::support::{Fixture, git};
use ob_check::{Exit, Sources, run};
use ob_env::Env;
use pretty_assertions::assert_eq;
use rstest::rstest;
use serde_json::{Value, json};
use std::os::unix::fs::PermissionsExt as _;
use std::path::{Path, PathBuf};

pub(crate) struct Outcome {
    pub(crate) exit: Exit,
    pub(crate) log: Vec<String>,
}

const PROVIDERS: ob_provider::Registry = ob_provider::registry![
    ob_provider_rust::PROVIDER,
    ob_provider_nx::PROVIDER,
    ob_provider_typescript::PROVIDER,
    ob_provider_js_package_managers::PROVIDER,
];

impl Outcome {
    pub(crate) fn said(&self, text: &str) -> bool {
        self.log.iter().any(|line| line.contains(text))
    }
}

/// The flow run against a fixture, and the counters its scripts keep.
pub(crate) trait Flow: Sized {
    fn with_var(self, key: &str, value: &str) -> Self;
    fn check(&self, args: &[&str]) -> Outcome;
    /// [`Flow::check`] run from `cwd`.
    fn check_in(&self, cwd: &Path, args: &[&str]) -> Outcome;
    /// How many lines a script appended to its counter file.
    fn runs(&self, name: &str) -> usize;
}

impl Flow for Fixture {
    fn with_var(mut self, key: &str, value: &str) -> Self {
        self.vars.insert(key.to_owned(), value.to_owned());

        self
    }

    fn check(&self, args: &[&str]) -> Outcome {
        self.check_in(&self.root().join("cq").join("app"), args)
    }

    fn check_in(&self, cwd: &Path, args: &[&str]) -> Outcome {
        let vars = self.vars.clone();
        let lookup = |kind: &str| vars.get(kind).cloned();
        let env = Env::from_vars(
            lookup,
            cwd.to_path_buf(),
            ob_provider_all::PROVIDERS.vocabulary(),
        )
        .unwrap();
        let words: Vec<String> = args.iter().map(|left| (*left).to_owned()).collect();
        let mut log = Vec::new();
        let mut sink = Vec::new();
        let exit = run(
            &env,
            &words,
            Sources {
                providers: PROVIDERS,
                planners: &[ob_provider_nx_run::PLANNER, ob_provider_rust_run::PLANNER],
                vars: &lookup,
                worklist: || None,
            },
            &mut |line| log.push(line.to_owned()),
            &mut sink,
        );

        Outcome { exit, log }
    }

    fn runs(&self, name: &str) -> usize {
        std::fs::read_to_string(self.root().join("scripts").join(name))
            .map_or(0, |item| item.lines().count())
    }
}

/// The script's path relative to the worktree. The command text is classified by word, so an
/// absolute path under a `/build/` temp dir (the nix sandbox's) would turn a plain command
/// into a `build` one.
fn counted(file: &Fixture, name: &str, extra: &str) -> String {
    let counter = file.root().join("scripts").join(format!("{name}.count"));

    file.script(
        name,
        &format!("echo ran >> {}\n{extra}\n", counter.display()),
    );

    format!("../../scripts/{name}")
}

#[rstest]
#[case(0, None)]
#[case(3, Some("overbridge check failed [other]"))]
fn exit_code_passes_through_and_the_ticket_is_gone(
    #[case] code: i32,
    #[case] marker: Option<&str>,
) {
    let file = Fixture::new("");
    let script = counted(&file, "exit.sh", &format!("exit {code}"));
    let res = file.check(&["--", "sh", &script]);

    assert_eq!(res.exit, Exit::Code(code));
    assert_eq!(file.tickets(), Vec::<String>::new());
    assert_eq!(res.log.last().map(String::as_str), marker);
}

#[rstest]
#[case::split("check-split: true\n", json!([["a"], ["b"]]))]
#[case::off("", json!([["a", "b"]]))]
fn check_split_runs_one_check_per_package(#[case] config: &str, #[case] expected: Value) {
    let file = Fixture::new(config);
    let app = file.root().join("cq").join("app");
    let manifest = |name: &str| {
        format!("[package]\nname = \"{name}\"\nversion = \"0.0.0\"\nedition = \"2021\"\n")
    };

    std::fs::write(
        app.join("Cargo.toml"),
        "[workspace]\nmembers = [\"a\", \"b\"]\nresolver = \"2\"\n",
    )
    .unwrap();
    for name in ["a", "b"] {
        std::fs::create_dir_all(app.join(name).join("src")).unwrap();
        std::fs::write(app.join(name).join("Cargo.toml"), manifest(name)).unwrap();
        std::fs::write(app.join(name).join("src").join("lib.rs"), "").unwrap();
    }

    let res = file.check(&["--", "cargo", "test", "--offline", "-p", "a", "-p", "b"]);
    let ran: Vec<Value> = file
        .history()
        .iter()
        .filter(|record| record["kind"] == "check")
        .map(|record| record["targets"].clone())
        .collect();

    assert_eq!(res.exit, Exit::Code(0));
    assert_eq!(Value::from(ran), expected);
}

#[test]
fn a_run_is_recorded_in_history_and_estimates() {
    let file = Fixture::new("");
    let script = counted(&file, "hist.sh", "exit 0");
    let res = file.check(&["--", "sh", &script]);
    let history = file.history();
    let last = history.last().unwrap();

    assert_eq!(res.exit, Exit::Code(0));
    assert_eq!(last["kind"], "check");
    assert_eq!(last["exit"], 0);
    assert_eq!(last.get("nx"), None);
    assert!(file.meta().join("check-estimates.json").exists());
}

#[test]
fn a_run_that_runs_nx_records_its_stats_and_drops_the_profile() {
    let file = Fixture::new("");
    let script = counted(
        &file,
        "nx.sh",
        // joined onto the cwd, as released Nx does
        r#"out="$PWD/$NX_PROFILE"
mkdir -p "${out%/*}"
printf '[{"ph":"X","ts":%s000000,"args":{"status":"success"}}]' "$(date +%s)" > "$out""#,
    );
    let res = file.check(&["--", "sh", &script]);
    let history = file.history();
    let nx = &history.last().unwrap()["nx"];

    assert_eq!(res.exit, Exit::Code(0));
    assert_eq!((&nx["miss"], &nx["daemon"]), (&1.into(), &false.into()));
    assert_eq!(
        std::fs::read_dir(file.meta().join("nx-profile"))
            .unwrap()
            .count(),
        0
    );
}

#[test]
fn a_profile_the_caller_asked_for_is_left_to_them() {
    let file = Fixture::new("").with_var("NX_PROFILE", "/theirs.json");
    let seen = file.root().join("scripts/seen");
    let script = counted(
        &file,
        "own.sh",
        &format!("echo \"${{NX_PROFILE-unset}}\" > {}", seen.display()),
    );
    file.check(&["--", "sh", &script]);

    // the child inherits this process's env, which holds a profile when the tests run under a check
    let inherited = std::env::var("NX_PROFILE").unwrap_or_else(|_| "unset".to_owned());
    assert_eq!(
        std::fs::read_to_string(seen).unwrap(),
        format!("{inherited}\n")
    );
}

#[test]
fn a_nested_check_runs_at_once_without_a_ticket_or_history() {
    let file = Fixture::new("").with_var("OVERBRIDGE_CHECK_HELD", "1");
    let script = counted(&file, "nested.sh", "exit 0");
    let res = file.check(&["--", "sh", &script]);

    assert_eq!(res.exit, Exit::Code(0));
    assert_eq!(file.runs("nested.sh.count"), 1);
    assert_eq!(file.history().len(), 0);
    assert_eq!(file.tickets(), Vec::<String>::new());
}

#[test]
fn a_run_over_its_timeout_is_killed_with_124() {
    let file = Fixture::new("");
    let res = file.check(&["--timeout-seconds", "1", "--", "sleep", "30"]);

    assert_eq!(res.exit, Exit::Code(124));
    assert!(res.said("stopped after 1s"));
    assert!(res.said("Split it ("));
    assert_eq!(file.tickets(), Vec::<String>::new());
}

#[test]
fn a_run_that_uses_no_cpu_is_killed_with_137() {
    let file = Fixture::new("  stall-seconds: 1\n");
    let res = file.check(&["--", "sleep", "30"]);

    assert_eq!(res.exit, Exit::Code(137));
    assert!(res.said("used no CPU for 1s"));
    assert_eq!(file.history().last().unwrap()["exit"], 137);
}

#[rstest]
#[case(&["--", "sh", "-c", "true && true"], "overbridge check runs one command, but this script chains 2")]
#[case(&["--", "npx", "vitest"], "ask the user")]
#[case(&["nope", "--", "true"], "nope is not in cq")]
#[case(&["app"], "usage: overbridge check")]
#[case(&["--timeout-seconds", "x", "--", "true"], "--timeout-seconds expects a whole number")]
#[case(&["--", "nx", "run-many", "-t", "lint"], "overbridge check refused")]
#[case(&["--", "cargo", "test", "--workspace"], "cargo test --workspace runs every package")]
#[case(&["--timeout-seconds", "999", "--", "true"], "--timeout-seconds 999 is over the 120s limit")]
fn refusals_exit_1_before_anything_runs(#[case] args: &[&str], #[case] said: &str) {
    let file = Fixture::new("");
    let res = file.check(args);

    assert_eq!(res.exit, Exit::Code(1));
    assert!(res.said(said), "{:?}", res.log);
    assert_eq!(file.history().len(), 0);
    assert_eq!(file.tickets(), Vec::<String>::new());
}

#[test]
fn a_command_refused_as_too_broad_is_recorded_with_its_command() {
    let file = Fixture::new("");

    file.check(&["--", "nx", "run-many", "-t", "lint"]);

    let text = std::fs::read_to_string(file.meta().join("progress/cq.json")).unwrap();
    let facts: Value = serde_json::from_str(&text).unwrap();
    let refused: Vec<_> = facts["refused"].as_object().unwrap().keys().collect();

    assert_eq!(refused, ["app\tnx run-many -t lint"]);
}

#[test]
fn a_run_and_a_reused_pass_are_counted_in_the_outcome_record() {
    let file = Fixture::new("");
    let script = counted(&file, "outcome.sh", "exit 0");

    file.check(&["--", "sh", &script]);
    file.check(&["--", "sh", &script]);

    let text = std::fs::read_to_string(file.meta().join("outcomes/cq.json")).unwrap();
    let record: Value = serde_json::from_str(&text).unwrap();
    let check = &record["layers"]["app@main"]["checks"][0];

    assert_eq!(
        (&check["runs"], &check["reused"], &check["last"]),
        (&1.into(), &1.into(), &"passed".into())
    );
}

/// The kind of each history record, with the outcome of a reuse.
fn recorded(file: &Fixture) -> Vec<String> {
    file.history()
        .iter()
        .map(|record| {
            let kind = record["kind"].as_str().unwrap_or_default();
            let outcome = record["outcome"].as_str().unwrap_or_default();

            format!("{kind} {outcome}").trim_end().to_owned()
        })
        .collect()
}

#[test]
fn a_check_that_passed_on_this_tree_is_not_run_again() {
    let file = Fixture::new("");
    let script = counted(&file, "reuse.sh", "exit 0");
    let first = file.check(&["--", "sh", &script]);
    let again = file.check(&["--", "sh", &script]);
    let forced = file.check(&["--force", "--", "sh", &script]);

    assert_eq!(first.exit, Exit::Code(0));
    assert_eq!(again.exit, Exit::Code(0));
    assert!(again.said("already passed on this exact tree, not running it again"));
    assert_eq!(forced.exit, Exit::Code(0));
    assert_eq!(file.runs("reuse.sh.count"), 2);
    assert_eq!(recorded(&file), ["check", "check-reuse reused", "check"]);
}

/// A second workspace `cq2` whose `app` holds the same files as `cq`'s.
fn twin_workspace(file: &Fixture) -> PathBuf {
    let app = file.root().join("cq2").join("app");
    let source = file.root().join("cq").join("app");
    std::fs::create_dir_all(&app).unwrap();
    std::fs::write(
        file.meta().join("state.json"),
        r#"{"version":1,"workspaces":{"cq":{"repos":{"app":{"branch":"main"}}},"cq2":{"repos":{"app":{"branch":"main"}}}}}"#,
    )
    .unwrap();
    std::fs::copy(source.join("overbridge.yml"), app.join("overbridge.yml")).unwrap();
    git(&app, &["init", "-q"]);
    git(&app, &["add", "-A"]);
    git(&app, &["commit", "-q", "-m", "init"]);

    app
}

#[rstest]
#[case::verify_only("check-verify-only: [sh ../../scripts/gate.sh]\n", 1)]
#[case::unmarked("", 2)]
fn an_inputs_pass_crosses_worktrees_only_when_verify_only(
    #[case] marked: &str,
    #[case] runs: usize,
) {
    let file = Fixture::new(&format!(
        "check-inputs:\n  sh ../../scripts/gate.sh: [overbridge.yml]\n{marked}"
    ));
    let script = counted(&file, "gate.sh", "exit 0");
    let twin = twin_workspace(&file);

    file.check(&["--", "sh", &script]);
    let file = file.with_var("OVERBRIDGE_NAME", "cq2");
    let res = file.check_in(&twin, &["--", "sh", &script]);

    assert_eq!(res.exit, Exit::Code(0));
    assert_eq!(file.runs("gate.sh.count"), runs);
}

#[test]
fn a_reused_pass_is_recorded_on_the_progress_bar() {
    let file = Fixture::new("");
    let script = counted(&file, "bar.sh", "exit 0");
    let facts = file.meta().join("progress").join("cq.json");

    file.check(&["--", "sh", &script]);
    std::fs::remove_file(&facts).unwrap();
    file.check(&["--", "sh", &script]);

    let recorded: Value = serde_json::from_str(&std::fs::read_to_string(&facts).unwrap()).unwrap();
    let checks: Vec<_> = recorded["checks"].as_object().unwrap().values().collect();

    assert_eq!(file.runs("bar.sh.count"), 1);
    assert_eq!(checks.len(), 1);
    assert!(checks[0]["okAt"].is_u64());
}

#[test]
fn a_changed_tree_runs_the_check_again() {
    let file = Fixture::new("");
    let script = counted(&file, "changed.sh", "exit 0");

    file.check(&["--", "sh", &script]);
    std::fs::write(file.root().join("cq").join("app").join("new.txt"), "x").unwrap();
    file.check(&["--", "sh", &script]);

    assert_eq!(file.runs("changed.sh.count"), 2);
}

#[test]
fn an_unchanged_failure_is_replayed_unless_fresh() {
    let file = Fixture::new("");
    let script = counted(&file, "fail.sh", "echo boom\nexit 1");
    let first = file.check(&["--", "sh", &script]);
    let replayed = file.check(&["--", "sh", &script]);
    let fresh = file.check(&["--fresh", "--", "sh", &script]);

    assert_eq!(first.exit, Exit::Code(1));
    assert_eq!(replayed.exit, Exit::Code(1));
    assert!(replayed.said("REPLAY of a failure, not a new run"));
    assert!(replayed.said("--- last output of that run ---\nboom\n---"));
    assert_eq!(
        replayed.log.last().map(String::as_str),
        Some("overbridge check failed [other unchanged]")
    );
    assert_eq!(recorded(&file), ["check", "check-reuse replayed", "check"]);
    assert_eq!(fresh.exit, Exit::Code(1));
    assert_eq!(file.runs("fail.sh.count"), 2);
}

#[test]
fn quiet_prints_nothing_of_a_pass_but_its_summary() {
    let file = Fixture::new("");
    let script = counted(&file, "quiet.sh", "echo loud line\nexit 0");
    let res = file.check(&["--quiet", "--", "sh", &script]);

    assert_eq!(res.exit, Exit::Code(0));
    assert_eq!(res.log.len(), 1);
    assert!(
        res.log[0].starts_with("overbridge check passed in "),
        "{:?}",
        res.log
    );
}

#[test]
fn tail_and_grep_shape_a_failures_output() {
    let file = Fixture::new("");
    let script = counted(
        &file,
        "loud.sh",
        "i=1; while [ $i -le 60 ]; do echo \"line $i\"; i=$((i+1)); done\necho 'error: boom'\nexit 2",
    );
    let res = file.check(&[
        "--grep",
        "error|line 60",
        "--tail",
        "1",
        "--",
        "sh",
        &script,
    ]);

    assert_eq!(res.exit, Exit::Code(2));
    assert_eq!(
        res.log.first().map(String::as_str),
        Some("... 1 earlier lines not shown (--tail 1)\nerror: boom")
    );
}

#[rstest]
#[case::quick_history(true, Exit::Code(0))]
#[case::no_history(false, Exit::Code(75))]
fn a_heavy_check_skips_a_full_heavy_slot_only_with_quick_history(
    #[case] seeded: bool,
    #[case] exit: Exit,
) {
    let file = Fixture::new("");
    std::fs::write(
        file.root().join("cq").join("app").join("overbridge.yml"),
        "check-queue:\n  wait-seconds: 1\n  skip-queue-seconds: 10\n",
    )
    .unwrap();
    let queue = file.meta().join("check-queue");
    std::fs::create_dir_all(&queue).unwrap();
    let pid = std::process::id();
    let holder = format!(
        r#"{{"pid":{pid},"ws":"other","repo":"app","command":"busy","queuedAtMs":1,"runPid":{pid},"runningSinceMs":1,"heavy":true}}"#
    );
    std::fs::write(queue.join(format!("{:015}-{pid}.json", 1)), holder).unwrap();
    // a test runner's name, so the check is classed heavy
    let script = counted(&file, "jest", "");
    let runner = file.root().join("scripts").join("jest");
    let body = std::fs::read_to_string(&runner).unwrap();
    std::fs::write(&runner, format!("#!/bin/sh\n{body}")).unwrap();
    std::fs::set_permissions(&runner, std::fs::Permissions::from_mode(0o755)).unwrap();
    if seeded {
        std::fs::write(
            file.meta().join("check-estimates.json"),
            format!(r#"{{"cmd app {script} a.spec.js":[800,900,700]}}"#),
        )
        .unwrap();
    }

    assert_eq!(file.check(&["--", &script, "a.spec.js"]).exit, exit);
}

#[cfg(target_os = "linux")]
#[test]
fn a_cargo_check_runs_under_the_shared_jobserver() {
    let file = Fixture::new("");
    let seen = file.root().join("scripts").join("makeflags");
    let script = counted(
        &file,
        "cargo",
        &format!("printf %s \"$CARGO_MAKEFLAGS\" > {}", seen.display()),
    );
    let runner = file.root().join("scripts").join("cargo");
    let body = std::fs::read_to_string(&runner).unwrap();
    std::fs::write(&runner, format!("#!/bin/sh\n{body}")).unwrap();
    std::fs::set_permissions(&runner, std::fs::Permissions::from_mode(0o755)).unwrap();

    assert_eq!(file.check(&["--", &script, "build"]).exit, Exit::Code(0));

    let flags = std::fs::read_to_string(&seen).unwrap();
    let fifos = format!(
        "--jobserver-auth=fifo:{}/",
        file.meta().join("jobserver").display()
    );
    assert!(flags.starts_with(&fifos), "{flags}");
}

#[cfg(target_os = "linux")]
#[rstest]
#[case::on(true)]
#[case::off(false)]
fn a_cargo_check_uses_sccache_only_when_the_root_turns_it_on(#[case] on: bool) {
    let path = std::env::var("PATH").unwrap();
    let server = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = server.local_addr().unwrap().port().to_string();
    let tools = tempfile::tempdir().unwrap();
    let file = Fixture::new(&format!(
        "shell:\n  enter: env\n  env: printf 'PATH={}:{path}\\0'\n",
        tools.path().display()
    ))
    .with_var("SCCACHE_SERVER_PORT", &port);
    let sccache = tools.path().join("sccache");
    std::fs::write(&sccache, "#!/bin/sh\n").unwrap();
    std::fs::set_permissions(&sccache, std::fs::Permissions::from_mode(0o755)).unwrap();
    std::fs::write(
        file.root().join("config.yml"),
        format!("defaults:\n  check-queue:\n    sccache: {on}\n"),
    )
    .unwrap();
    let seen = file.root().join("scripts").join("wrapper");
    let script = counted(
        &file,
        "cargo",
        &format!("printf %s \"$RUSTC_WRAPPER\" > {}", seen.display()),
    );
    let runner = file.root().join("scripts").join("cargo");
    let body = std::fs::read_to_string(&runner).unwrap();
    std::fs::write(&runner, format!("#!/bin/sh\n{body}")).unwrap();
    std::fs::set_permissions(&runner, std::fs::Permissions::from_mode(0o755)).unwrap();

    let res = file.check(&["--", &script, "build"]);

    assert_eq!(res.exit, Exit::Code(0), "{:?}", res.log);
    let expected = if on {
        sccache.to_string_lossy().into_owned()
    } else {
        std::env::var("RUSTC_WRAPPER").unwrap_or_default()
    };
    assert_eq!(std::fs::read_to_string(&seen).unwrap(), expected);
}

#[test]
fn a_waiter_gives_up_with_75_after_wait_seconds() {
    let file = Fixture::new("  wait-seconds: 1\n  max-parallel: 1\n");
    let queue = file.meta().join("check-queue");
    std::fs::create_dir_all(&queue).unwrap();
    let pid = std::process::id();
    let holder = format!(
        r#"{{"pid":{pid},"ws":"other","repo":"app","command":"busy","queuedAtMs":1,"runPid":{pid},"runningSinceMs":1}}"#
    );
    std::fs::write(queue.join(format!("{:015}-{pid}.json", 1)), holder).unwrap();
    let res = file.check(&["--", "true"]);

    assert_eq!(res.exit, Exit::Code(75));
    assert!(res.said("still busy after 1s"));
    assert_eq!(
        res.log.last().map(String::as_str),
        Some("overbridge check failed [queue]")
    );
    assert_eq!(file.history().last().unwrap()["exit"], 75);
}

#[test]
fn graph_build_runs_each_project_once_dependencies_first() {
    use std::os::unix::fs::PermissionsExt as _;

    let file = Fixture::new("");
    let bin = file.root().join("cq/app/node_modules/.bin");
    let runs = file.root().join("scripts/nx-runs");
    let graph = r#"{"graph":{"nodes":{"app":{"data":{"targets":{"build":{}}}},"lib":{"data":{"targets":{"build":{}}}}},"dependencies":{"app":[{"target":"lib"}],"lib":[]}}}"#;

    std::fs::create_dir_all(&bin).unwrap();
    std::fs::create_dir_all(runs.parent().unwrap()).unwrap();
    let nx = bin.join("nx");
    std::fs::write(
        &nx,
        format!(
            "#!/bin/sh\ncase \"$1\" in\ngraph) printf '%s' '{graph}' > \"${{2#--file=}}\";;\nrun) echo \"$2\" >> {};;\nesac\n",
            runs.display()
        ),
    )
    .unwrap();
    std::fs::set_permissions(&nx, std::fs::Permissions::from_mode(0o755)).unwrap();
    let res = file.check(&["--graph-build", "build"]);

    assert_eq!(res.exit, Exit::Code(0));
    assert_eq!(
        std::fs::read_to_string(&runs).unwrap(),
        "lib:build\napp:build\n"
    );
    assert!(res.said("2 build runs, one at a time, dependencies first: lib -> app"));
}

#[test]
fn changed_runs_each_command_and_prints_one_summary() {
    let file = Fixture::new("commands:\n  lint: \"true\"\n  test: \"false\"\n");
    let res = file.check(&[
        "--changed",
        "--base",
        "origin/main",
        "--targets",
        "lint,test",
    ]);

    assert_eq!(res.exit, Exit::Code(1));
    assert!(res.said("app:test  fail"), "{:?}", res.log);
    assert!(res.said("app:lint  pass"), "{:?}", res.log);
    assert!(res.said("1/2 passed"), "{:?}", res.log);
    assert!(res.said("  overbridge check app -- false"), "{:?}", res.log);
}

#[test]
fn changed_runs_every_package_when_the_change_reaches_them_all() {
    // an empty workspace with no base to diff against, so the run covers everything
    let file = Fixture::new("check-changed:\n  cargo:\n    test: cargo test {packages}\n");
    std::fs::write(file.root().join("cq/app/Cargo.toml"), "[workspace]\n").unwrap();
    let res = file.check(&["--changed", "--base", "origin/main", "--targets", "test"]);

    assert!(!res.said("runs every package"), "{:?}", res.log);
    assert!(
        res.said("  overbridge check app --changed --base origin/main --targets test"),
        "{:?}",
        res.log
    );
}

/// A change outside every package plus one in the leaf crate `lone`, with `rs-test` listed as a full suite.
#[rstest]
#[case::enforced("enforce", "echo -p lone")]
#[case::warn_only("warn", "just rs-test")]
fn changed_keeps_off_a_full_suite_recipe(#[case] mode: &str, #[case] expected: &str) {
    let file = Fixture::new(
        "commands:\n  test: just rs-test\ncheck-changed:\n  cargo:\n    test: echo {packages}\n",
    );
    let app = file.root().join("cq/app");
    let write = |path: &str, text: &str| {
        std::fs::create_dir_all(app.join(path).parent().unwrap()).unwrap();
        std::fs::write(app.join(path), text).unwrap();
    };
    std::fs::write(
        file.root().join("config.yml"),
        format!(
            "version: 1\ndefaults:\n  check-scope:\n    mode: {mode}\n    full-suite-recipes: [rs-test]\n"
        ),
    )
    .unwrap();
    write(
        "Cargo.toml",
        "[workspace]\nmembers = [\"lone\", \"other\"]\n",
    );
    for name in ["lone", "other"] {
        write(
            &format!("{name}/Cargo.toml"),
            &format!("[package]\nname = \"{name}\"\nversion = \"0.0.0\"\nedition = \"2021\"\n"),
        );
        write(&format!("{name}/src/lib.rs"), "");
    }
    write("justfile", "rs-test:\n    true\n");
    git(&app, &["add", "-A"]);
    git(&app, &["commit", "-q", "-m", "crates"]);
    write("justfile", "rs-test:\n    true\n\n");
    write("lone/src/lib.rs", "// changed\n");
    let res = file.check(&["--changed", "--base", "HEAD", "--targets", "test"]);

    assert_eq!(res.exit, Exit::Code(0), "{:?}", res.log);
    assert_eq!(
        file.history().last().unwrap()["full"],
        expected,
        "{:?}",
        res.log
    );
}

#[test]
fn changed_runs_a_configured_workspace_command() {
    let file = Fixture::new("commands:\n  test: cargo test --workspace\n");
    let res = file.check(&["--changed", "--base", "origin/main", "--targets", "test"]);

    assert!(!res.said("runs every package"), "{:?}", res.log);
}

#[test]
fn a_scoped_check_records_its_peak_memory_and_cpu_time() {
    let file = Fixture::new("");
    let report = file.root().join("probe");
    if ob_checkq::cgroup::scoped(&["true".to_owned()], &report).is_none() {
        return;
    }
    let script = counted(
        &file,
        "peak.sh",
        "head -c 50000000 /dev/zero | tail | wc -c",
    );
    file.check(&["--", "sh", &script]);
    let history = file.history();
    let record = history.last().unwrap();

    assert!(
        record["peakBytes"].as_u64().unwrap() >= 40_000_000,
        "{record}"
    );
    assert!(record["cpuMs"].is_u64(), "{record}");
}

#[test]
fn a_ticket_carries_the_kind_the_repo_names() {
    let file = Fixture::new("check-kinds:\n  find: visual\n");
    let queue = file.meta().join("check-queue");
    let seen = file.root().join("seen.json");

    let res = file.check(&[
        "--",
        "find",
        &queue.to_string_lossy(),
        "-name",
        "*.json",
        "-exec",
        "cp",
        "{}",
        &seen.to_string_lossy(),
        ";",
    ]);

    let ticket: Value = serde_json::from_str(&std::fs::read_to_string(&seen).unwrap()).unwrap();
    assert_eq!(res.exit, Exit::Code(0));
    assert_eq!(ticket["kind"], "visual");
}

#[test]
fn a_wrong_shaped_claim_base_stops_the_check() {
    let file = Fixture::new("commands:\n  test: \"true\"\n");
    std::fs::write(
        file.meta().join("state.json"),
        r#"{"version":1,"workspaces":{"cq":{"repos":{"app":{"branch":"main","base":5}}}}}"#,
    )
    .unwrap();
    let res = file.check(&["--changed", "--targets", "test"]);

    assert_ne!(res.exit, Exit::Code(0), "{:?}", res.log);
    assert!(res.said("state.json"), "{:?}", res.log);
}
