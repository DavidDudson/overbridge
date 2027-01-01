//! What a check records and queues for cargo commands.

use pretty_assertions::assert_eq;
use rstest::rstest;

use ob_check::counts::counts_of;
use ob_check::is_heavy;
use ob_check::targets::{Targets, targets_of};

use super::{PLANNER, brings_jobs, compiles_with, run_env, spec_targets};

const WORDS: ob_shellview::Vocabulary = ob_provider_all::PROVIDERS.vocabulary();

#[rstest]
#[case("cargo build --locked", true)]
#[case("cargo +nightly --color always clippy", true)]
#[case("cargo nextest run -p ob", true)]
#[case("cargo test -- --help", true)]
#[case("cargo xtask gen", true)]
#[case("cargo fmt --all --check", false)]
#[case("cargo metadata --format-version 1", false)]
#[case("cargo --version", false)]
fn knows_heavy_commands(#[case] command: &str, #[case] heavy: bool) {
    let words: Vec<String> = command.split_whitespace().map(str::to_owned).collect();

    assert_eq!(
        is_heavy(ob_provider_all::PROVIDERS, &[PLANNER], &words),
        heavy,
        "{command}"
    );
}

#[rstest]
#[case::cargo_packages("cargo test -p ob-check --package=ob-proto record", "cargo test", &["ob-check", "ob-proto"])]
#[case::cargo_toolchain("cargo +nightly --color always clippy -p a -- -D warnings", "cargo clippy", &["a"])]
#[case::cargo_nextest("cargo nextest run -p a", "cargo nextest", &["a"])]
#[case::cargo_unscoped("cargo build", "cargo build", &[])]
#[case::wrapped("env CI=1 timeout 60 cargo test -p a", "cargo test", &["a"])]
#[case::no_values("cargo test -p $SECRET", "cargo test", &[])]
fn reads_the_tool_and_its_targets(
    #[case] command: &str,
    #[case] tool: &str,
    #[case] targets: &[&str],
) {
    let want = Targets {
        tool: tool.to_owned(),
        targets: targets.iter().map(|target| (*target).to_owned()).collect(),
    };

    assert_eq!(targets_of(command, WORDS, &[PLANNER]), Some(want));
}

#[test]
fn a_command_cut_at_the_cap_names_no_target() {
    let long = format!("cargo test -p a {}", "x ".repeat(300));

    assert_eq!(
        targets_of(&long, WORDS, &[PLANNER]).map(|found| found.targets),
        Some(Vec::new())
    );
}

type Want = [Option<u64>; 6];

#[rstest]
#[case::libtest_binaries(
    "cargo test",
    "test result: ok. 3 passed; 0 failed; 1 ignored; 0 measured; 0 filtered out; finished in 0.50s\ntest result: FAILED. 2 passed; 1 failed; 0 ignored; 0 measured; 0 filtered out; finished in 1.25s",
    [Some(5), Some(1), Some(1), None, None, Some(1750)]
)]
#[case::nextest(
    "cargo nextest",
    "     Summary [   1.204s] 6 tests run: 5 passed (1 slow), 1 failed, 2 skipped",
    [Some(5), Some(1), Some(2), None, None, Some(1204)]
)]
#[case::clippy(
    "cargo clippy",
    "warning: `a` (lib) generated 3 warnings\nerror: could not compile `b` (lib) due to 2 previous errors",
    [None, None, None, Some(2), Some(3), None]
)]
#[case::clippy_duplicates(
    "cargo clippy",
    "warning: `a` (lib) generated 3 warnings\nwarning: `a` (lib test) generated 3 warnings (3 duplicates)",
    [None, None, None, None, Some(3), None]
)]
#[case::nextest_timeout(
    "cargo nextest",
    "Summary [ 60.1s] 6 tests run: 5 passed, 1 timed out, 0 skipped",
    [Some(5), Some(1), Some(0), None, None, Some(60100)]
)]
fn sums_cargo_summaries(#[case] tool: &str, #[case] output: &str, #[case] want: Want) {
    let got = counts_of(tool, output, &[PLANNER]).map(|counts| {
        [
            counts.passed,
            counts.failed,
            counts.skipped,
            counts.errors,
            counts.warnings,
            counts.tool_ms.and_then(|ms| ms.as_u64()),
        ]
    });

    assert_eq!(got, Some(want));
}

#[rstest]
#[case::no_summary("running 3 tests")]
#[case::another_tools_line("✖ 5 problems (2 errors, 3 warnings)")]
fn reads_nothing_without_its_own_summary(#[case] output: &str) {
    assert_eq!(counts_of("cargo test", output, &[PLANNER]), None);
}

#[rstest]
#[case("cargo clippy -p ob", true)]
#[case("just rs-test", true)]
#[case("nix develop -c cargo build", true)]
#[case("cargo fmt", true)]
#[case("vitest run a.ts", false)]
#[case("pnpm build", false)]
fn knows_cargo_commands(#[case] command: &str, #[case] cargo: bool) {
    let words: Vec<String> = command.split_whitespace().map(str::to_owned).collect();

    assert_eq!(compiles_with(&words, WORDS), cargo, "{command}");
}

#[rstest]
#[case::nothing_set("cargo build", &[], false)]
#[case::a_jobserver("cargo build", &[("CARGO_MAKEFLAGS", "--jobserver-auth=3,4")], true)]
#[case::a_job_count("cargo build", &[("CARGO_BUILD_JOBS", "2")], true)]
#[case::a_jobs_flag("cargo build -j2", &[], true)]
#[case::a_long_jobs_flag("cargo build --jobs=2", &[], true)]
fn sees_the_callers_jobs(#[case] command: &str, #[case] env: &[(&str, &str)], #[case] want: bool) {
    let words: Vec<String> = command.split_whitespace().map(str::to_owned).collect();
    let vars = |name: &str| {
        env.iter()
            .find(|(key, _)| *key == name)
            .map(|(_, value)| (*value).to_owned())
    };

    assert_eq!(brings_jobs(&words, &vars), want);
}

#[test]
fn caps_jobs_and_test_threads_except_exported_ones() {
    let env = run_env(Some(8), &|name| {
        (name == "CARGO_BUILD_JOBS").then(|| "3".to_owned())
    });

    assert_eq!(
        env,
        [("NEXTEST_TEST_THREADS", "8"), ("RUST_TEST_THREADS", "8")]
            .map(|(name, value)| (name.to_owned(), value.to_owned()))
    );
}

#[test]
fn reads_the_targets_of_both_test_flag_forms() {
    let words: Vec<String> = "cargo test --test a --test=b -p c"
        .split_whitespace()
        .map(str::to_owned)
        .collect();

    assert_eq!(spec_targets(&words), ["a", "b"]);
}
