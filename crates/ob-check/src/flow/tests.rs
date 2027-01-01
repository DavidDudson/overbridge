use pretty_assertions::assert_eq;
use rstest::rstest;

use super::*;
use crate::flow_heavy::uses_cargo;

const WORDS: Vocabulary = ob_provider_all::PROVIDERS.vocabulary();

const PROVIDERS: Registry = ob_provider::registry![
    ob_provider_rust::PROVIDER,
    ob_provider_nx::PROVIDER,
    ob_provider_typescript::PROVIDER,
    ob_provider_js_package_managers::PROVIDER,
];

fn words(text: &str) -> Vec<String> {
    text.split_whitespace().map(str::to_owned).collect()
}

#[rstest]
#[case("nx run web:test", true)]
#[case("nx graph", false)]
#[case("nx show projects", false)]
#[case("nx", true)]
#[case("tsc --noEmit", true)]
#[case("tsc --version", false)]
#[case("vitest run a.ts", true)]
#[case("bun test", true)]
#[case("pnpm test", true)]
#[case("pnpm test:unit", true)]
#[case("pnpm dev", false)]
#[case("echo hi", false)]
#[case("sh -c vitest", true)]
#[case("cargo build --locked", true)]
#[case("cargo +nightly --color always clippy", true)]
#[case("cargo nextest run -p ob", true)]
#[case("cargo test -- --help", true)]
#[case("cargo xtask gen", true)]
#[case("cargo fmt --all --check", false)]
#[case("cargo metadata --format-version 1", false)]
#[case("cargo --version", false)]
#[case("just rs-test", true)]
#[case("just", true)]
#[case("just -f other.just build", true)]
#[case("just rs-fmt test", true)]
#[case("just rs-fmt", false)]
#[case("just fmt-check", false)]
#[case("just --color always rs-fmt", false)]
#[case("just --set profile ci fmt", false)]
#[case("just test -h", true)]
#[case("just run --version", true)]
#[case("just test-format", true)]
#[case("just build-formatter", true)]
#[case("just fmt-and-test", true)]
#[case("just --list", false)]
#[case("nix develop -c just check", true)]
fn knows_heavy_commands(#[case] command: &str, #[case] heavy: bool) {
    assert_eq!(is_heavy(PROVIDERS, &words(command)), heavy, "{command}");
}

#[rstest]
#[case("cargo clippy -p ob", true)]
#[case("just rs-test", true)]
#[case("nix develop -c cargo build", true)]
#[case("cargo fmt", true)]
#[case("vitest run a.ts", false)]
#[case("pnpm build", false)]
fn knows_cargo_commands(#[case] command: &str, #[case] cargo: bool) {
    assert_eq!(uses_cargo(&words(command), WORDS), cargo, "{command}");
}

#[rstest]
#[case::a_cargo_run_shares(28, true, "cargo build", &[], Some(28))]
#[case::another_tool_does_not(28, false, "nx build", &[], None)]
#[case::zero_turns_it_off(0, true, "cargo build", &[], None)]
#[case::a_callers_jobserver_stays(28, true, "cargo build", &[("MAKEFLAGS", "-j --jobserver-auth=3,4")], None)]
#[case::plain_make_flags_do_not_count(28, true, "cargo build", &[("MAKEFLAGS", "-s")], Some(28))]
#[case::a_callers_job_count_stays(28, true, "cargo build", &[("CARGO_BUILD_JOBS", "2")], None)]
#[case::a_jobs_flag_stays(28, true, "cargo build -j2", &[], None)]
#[case::a_long_jobs_flag_stays(28, true, "cargo build --jobs=2", &[], None)]
fn shares_jobs_with_cargo_runs(
    #[case] budget: u64,
    #[case] cargo: bool,
    #[case] command: &str,
    #[case] env: &[(&str, &str)],
    #[case] want: Option<usize>,
) {
    let jobs = shared_jobs(budget, cargo, &words(command), Path::new("/m"), &vars(env));

    assert_eq!(jobs.map(|jobs| jobs.budget), want);
}

#[rstest]
#[case(
    "npx vitest",
    Some(
        "`npx` downloads and runs unpinned code. Use an installed tool (a package bin by name, or the repo's dev shell). If none fits, stop and ask the user."
    )
)]
#[case(
    "pnpm dlx tsc",
    Some(
        "`pnpm dlx` downloads and runs unpinned code. Use an installed tool (a package bin by name, or the repo's dev shell). If none fits, stop and ask the user."
    )
)]
#[case("vitest run", None)]
fn bans_package_runners(#[case] command: &str, #[case] want: Option<&str>) {
    assert_eq!(runner_refusal(command, WORDS).as_deref(), want);
}

fn vars(pairs: &[(&str, &str)]) -> impl Fn(&str) -> Option<String> {
    let map: HashMap<String, String> = pairs
        .iter()
        .map(|(kind, val)| ((*kind).to_owned(), (*val).to_owned()))
        .collect();

    move |kind| map.get(kind).cloned()
}

fn pairs(env: &[(String, String)]) -> Vec<(&str, &str)> {
    env.iter()
        .map(|(kind, val)| (kind.as_str(), val.as_str()))
        .collect()
}

const CAPS: Caps = Caps {
    threads: 2,
    heavy_threads: 1,
    heavy_memory_mb: 4096,
    cargo_jobs: Some(8),
    job_budget: 28,
};

const WHO: Who<'static> = Who {
    ws: "w",
    repo: "app",
    review: false,
    heavy: false,
};

#[test]
fn caps_every_tool_and_shares_one_nx_cache_per_repo() {
    let env = check_env(PROVIDERS, &CAPS, &WHO, Path::new("/m"), &vars(&[]));

    assert_eq!(
        pairs(&env),
        vec![
            ("CARGO_BUILD_JOBS", "8"),
            ("NEXTEST_TEST_THREADS", "8"),
            ("RUST_TEST_THREADS", "8"),
            ("NX_DAEMON", "false"),
            ("NX_PARALLEL", "2"),
            ("NG_BUILD_MAX_WORKERS", "2"),
            ("VITEST_MAX_WORKERS", "2"),
            ("GOMAXPROCS", "2"),
            ("UV_THREADPOOL_SIZE", "2"),
            ("NX_CACHE_DIRECTORY", "/m/nx-cache/app"),
        ]
    );
}

#[test]
fn a_review_workspace_gets_its_own_cache_and_a_heavy_run_its_own_width_and_memory() {
    let env = check_env(
        PROVIDERS,
        &CAPS,
        &Who {
            heavy: true,
            review: true,
            ..WHO
        },
        Path::new("/m"),
        &vars(&[("NODE_OPTIONS", "--trace-warnings")]),
    );

    assert_eq!(
        pairs(&env),
        vec![
            ("CARGO_BUILD_JOBS", "8"),
            ("NEXTEST_TEST_THREADS", "8"),
            ("RUST_TEST_THREADS", "8"),
            ("NX_DAEMON", "false"),
            ("NX_PARALLEL", "1"),
            ("NG_BUILD_MAX_WORKERS", "1"),
            ("VITEST_MAX_WORKERS", "1"),
            ("GOMAXPROCS", "1"),
            ("UV_THREADPOOL_SIZE", "1"),
            ("NX_CACHE_DIRECTORY", "/m/nx-cache/app/w"),
            ("NODE_OPTIONS", "--trace-warnings --max-old-space-size=4096"),
        ]
    );
}

#[test]
fn an_exported_cache_stays_and_zero_threads_adds_only_memory() {
    let kept = check_env(
        PROVIDERS,
        &CAPS,
        &WHO,
        Path::new("/m"),
        &vars(&[("NX_CACHE_DIRECTORY", "/mine")]),
    );
    let zero = Caps {
        threads: 0,
        heavy_threads: 0,
        ..CAPS
    };
    let heavy = check_env(
        PROVIDERS,
        &zero,
        &Who { heavy: true, ..WHO },
        Path::new("/m"),
        &vars(&[]),
    );
    let own = check_env(
        PROVIDERS,
        &CAPS,
        &Who { heavy: true, ..WHO },
        Path::new("/m"),
        &vars(&[("NODE_OPTIONS", "--max-old-space-size=100")]),
    );

    assert!(
        !pairs(&kept)
            .iter()
            .any(|(kind, _)| *kind == "NX_CACHE_DIRECTORY")
    );
    assert_eq!(
        pairs(&heavy),
        vec![("NODE_OPTIONS", "--max-old-space-size=4096")]
    );
    assert!(!pairs(&own).iter().any(|(kind, _)| *kind == "NODE_OPTIONS"));
}

#[test]
fn an_exported_cargo_variable_stays() {
    let env = check_env(
        PROVIDERS,
        &CAPS,
        &WHO,
        Path::new("/m"),
        &vars(&[("CARGO_BUILD_JOBS", "3")]),
    );
    let names: Vec<&str> = pairs(&env).iter().map(|(name, _)| *name).collect();

    assert!(!names.contains(&"CARGO_BUILD_JOBS"));
    assert!(names.contains(&"RUST_TEST_THREADS"));
}

#[rstest]
#[case::one_heavy_slot_sets_nothing(28, 1, None)]
#[case::two_slots_split_them(28, 2, Some(14))]
#[case::no_cap(28, 0, None)]
#[case::more_slots_than_cores(2, 8, Some(1))]
#[case::one_core(1, 2, None)]
fn cargo_jobs_is_the_share_of_one_heavy_slot(
    #[case] cores: u64,
    #[case] slots: u64,
    #[case] want: Option<u64>,
) {
    assert_eq!(cargo_jobs(cores, slots), want);
}

#[test]
fn waits_convert_to_the_records_unsigned_form() {
    let waits = queue::WaitsMs::from([
        (queue::WaitCause::Parallel, 1_500),
        (queue::WaitCause::Queue, 20),
        (queue::WaitCause::Cpu, 0),
        (queue::WaitCause::Load, -5),
    ]);
    let want = record::WaitsMs::from([
        (record::WaitCause::Queue, 20),
        (record::WaitCause::Parallel, 1_500),
    ]);

    assert_eq!(record_waits(&waits), want);
}
