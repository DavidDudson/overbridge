//! The plain check flow end to end: `flow::run` against a temp root with a state file and a git worktree, running real commands.

#[cfg(test)]
mod support;

use ob_check::Exit;
use pretty_assertions::assert_eq;
use rstest::rstest;
use support::Fixture;

fn counted(f: &Fixture, name: &str, extra: &str) -> String {
    let counter = f.root().join("scripts").join(format!("{name}.count"));

    f.script(
        name,
        &format!("echo ran >> {}\n{extra}\n", counter.display()),
    )
    .to_string_lossy()
    .into_owned()
}

#[rstest]
#[case(0, None)]
#[case(3, Some("overbridge check failed [other]"))]
fn exit_code_passes_through_and_the_ticket_is_gone(
    #[case] code: i32,
    #[case] marker: Option<&str>,
) {
    let f = Fixture::new("");
    let script = counted(&f, "exit.sh", &format!("exit {code}"));
    let r = f.check(&["--", "sh", &script]);

    assert_eq!(r.exit, Exit::Code(code));
    assert_eq!(f.tickets(), Vec::<String>::new());
    assert_eq!(r.log.last().map(String::as_str), marker);
}

#[test]
fn a_run_is_recorded_in_history_and_estimates() {
    let f = Fixture::new("");
    let script = counted(&f, "hist.sh", "exit 0");
    let r = f.check(&["--", "sh", &script]);
    let history = f.history();
    let last = history.last().unwrap();

    assert_eq!(r.exit, Exit::Code(0));
    assert_eq!(last["kind"], "check");
    assert_eq!(last["exit"], 0);
    assert!(f.meta().join("check-estimates.json").exists());
}

#[test]
fn a_nested_check_runs_at_once_without_a_ticket_or_history() {
    let f = Fixture::new("").with_var("OVERBRIDGE_CHECK_HELD", "1");
    let script = counted(&f, "nested.sh", "exit 0");
    let r = f.check(&["--", "sh", &script]);

    assert_eq!(r.exit, Exit::Code(0));
    assert_eq!(f.runs("nested.sh.count"), 1);
    assert_eq!(f.history().len(), 0);
    assert_eq!(f.tickets(), Vec::<String>::new());
}

#[test]
fn a_run_over_its_timeout_is_killed_with_124() {
    let f = Fixture::new("");
    let r = f.check(&["--timeout-seconds", "1", "--", "sleep", "30"]);

    assert_eq!(r.exit, Exit::Code(124));
    assert!(r.said("stopped after 1s"));
    assert!(r.said("split it into smaller ones"));
    assert_eq!(f.tickets(), Vec::<String>::new());
}

#[test]
fn a_run_that_uses_no_cpu_is_killed_with_137() {
    let f = Fixture::new("  stall-seconds: 1\n");
    let r = f.check(&["--", "sleep", "30"]);

    assert_eq!(r.exit, Exit::Code(137));
    assert!(r.said("used no CPU for 1s"));
    assert_eq!(f.history().last().unwrap()["exit"], 137);
}

#[rstest]
#[case(&["--", "sh", "-c", "true && true"], "overbridge check runs one command, but this script chains 2")]
#[case(&["--", "npx", "vitest"], "ask the user")]
#[case(&["nope", "--", "true"], "nope is not in cq")]
#[case(&["app"], "usage: overbridge check")]
#[case(&["--timeout-seconds", "x", "--", "true"], "--timeout-seconds expects a whole number")]
#[case(&["--", "nx", "run-many", "-t", "lint"], "overbridge check refused")]
#[case(&["--timeout-seconds", "999", "--", "true"], "--timeout-seconds 999 is over the 120s limit")]
fn refusals_exit_1_before_anything_runs(#[case] args: &[&str], #[case] said: &str) {
    let f = Fixture::new("");
    let r = f.check(args);

    assert_eq!(r.exit, Exit::Code(1));
    assert!(r.said(said), "{:?}", r.log);
    assert_eq!(f.history().len(), 0);
    assert_eq!(f.tickets(), Vec::<String>::new());
}

#[test]
fn a_check_that_passed_on_this_tree_is_not_run_again() {
    let f = Fixture::new("");
    let script = counted(&f, "reuse.sh", "exit 0");
    let first = f.check(&["--", "sh", &script]);
    let again = f.check(&["--", "sh", &script]);
    let forced = f.check(&["--force", "--", "sh", &script]);

    assert_eq!(first.exit, Exit::Code(0));
    assert_eq!(again.exit, Exit::Code(0));
    assert!(again.said("already passed on this exact tree, not running it again"));
    assert_eq!(forced.exit, Exit::Code(0));
    assert_eq!(f.runs("reuse.sh.count"), 2);
}

#[test]
fn a_changed_tree_runs_the_check_again() {
    let f = Fixture::new("");
    let script = counted(&f, "changed.sh", "exit 0");

    f.check(&["--", "sh", &script]);
    std::fs::write(f.root().join("cq").join("app").join("new.txt"), "x").unwrap();
    f.check(&["--", "sh", &script]);

    assert_eq!(f.runs("changed.sh.count"), 2);
}

#[test]
fn an_unchanged_failure_is_replayed_unless_fresh() {
    let f = Fixture::new("");
    let script = counted(&f, "fail.sh", "echo boom\nexit 1");
    let first = f.check(&["--", "sh", &script]);
    let replayed = f.check(&["--", "sh", &script]);
    let fresh = f.check(&["--fresh", "--", "sh", &script]);

    assert_eq!(first.exit, Exit::Code(1));
    assert_eq!(replayed.exit, Exit::Code(1));
    assert!(replayed.said("REPLAY of a failure, not a new run"));
    assert!(replayed.said("--- last output of that run ---\nboom\n---"));
    assert_eq!(
        replayed.log.last().map(String::as_str),
        Some("overbridge check failed [other unchanged]")
    );
    assert_eq!(fresh.exit, Exit::Code(1));
    assert_eq!(f.runs("fail.sh.count"), 2);
}

#[test]
fn quiet_prints_nothing_of_a_pass_but_its_summary() {
    let f = Fixture::new("");
    let script = counted(&f, "quiet.sh", "echo loud line\nexit 0");
    let r = f.check(&["--quiet", "--", "sh", &script]);

    assert_eq!(r.exit, Exit::Code(0));
    assert_eq!(r.log.len(), 1);
    assert!(
        r.log[0].starts_with("overbridge check passed in "),
        "{:?}",
        r.log
    );
}

#[test]
fn tail_and_grep_shape_a_failures_output() {
    let f = Fixture::new("");
    let script = counted(
        &f,
        "loud.sh",
        "exec 2>&1\ni=1; while [ $i -le 60 ]; do echo \"line $i\"; i=$((i+1)); done\necho 'error: boom' >&2\nexit 2",
    );
    let r = f.check(&[
        "--grep",
        "error|line 60",
        "--tail",
        "1",
        "--",
        "sh",
        &script,
    ]);

    assert_eq!(r.exit, Exit::Code(2));
    assert_eq!(
        r.log.first().map(String::as_str),
        Some("... 1 earlier lines not shown (--tail 1)\nerror: boom")
    );
}

#[test]
fn a_failures_stderr_is_in_its_output() {
    let f = Fixture::new("");
    let script = counted(&f, "err.sh", "echo 'error: boom' >&2\nexit 2");
    let r = f.check(&["--tail", "5", "--", "sh", &script]);

    assert_eq!(r.exit, Exit::Code(2));
    assert_eq!(r.log.first().map(String::as_str), Some("error: boom"));
}

#[test]
fn a_waiter_gives_up_with_75_after_wait_seconds() {
    let f = Fixture::new("  wait-seconds: 1\n  max-parallel: 1\n");
    let queue = f.meta().join("check-queue");
    std::fs::create_dir_all(&queue).unwrap();
    let pid = std::process::id();
    let holder = format!(
        r#"{{"pid":{pid},"ws":"other","repo":"app","command":"busy","queuedAtMs":1,"runPid":{pid},"runningSinceMs":1}}"#
    );
    std::fs::write(queue.join(format!("{:015}-{pid}.json", 1)), holder).unwrap();
    let r = f.check(&["--", "true"]);

    assert_eq!(r.exit, Exit::Code(75));
    assert!(r.said("still busy after 1s"));
    assert_eq!(
        r.log.last().map(String::as_str),
        Some("overbridge check failed [queue]")
    );
    assert_eq!(f.history().last().unwrap()["exit"], 75);
}

#[rstest]
#[case("CLAUDECODE")]
#[case("OVERBRIDGE_CHECK_HOLD")]
fn the_agent_wake_logic_is_left_to_typescript(#[case] var: &str) {
    let f = Fixture::new("").with_var(var, "1");
    let r = f.check(&["--", "true"]);

    assert_eq!(r.exit, Exit::Fallback);
    assert_eq!(r.log.len(), 0);
}

#[rstest]
#[case(&["--changed"])]
#[case(&["--graph-build", "build"])]
fn flags_native_code_does_not_own_fall_back(#[case] args: &[&str]) {
    let f = Fixture::new("");

    assert_eq!(f.check(args).exit, Exit::Fallback);
}
