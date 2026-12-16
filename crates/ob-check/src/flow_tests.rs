use pretty_assertions::assert_eq;
use rstest::rstest;

use super::*;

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
fn knows_heavy_commands(#[case] command: &str, #[case] heavy: bool) {
    assert_eq!(is_heavy(&words(command)), heavy, "{command}");
}

#[rstest]
#[case(
    "npx vitest",
    Some(
        "`npx` downloads and runs unpinned code: use a tool that is already installed (a package bin by name, or the repo's dev shell). If none fits, stop and ask the user."
    )
)]
#[case(
    "pnpm dlx tsc",
    Some(
        "`pnpm dlx` downloads and runs unpinned code: use a tool that is already installed (a package bin by name, or the repo's dev shell). If none fits, stop and ask the user."
    )
)]
#[case("vitest run", None)]
fn bans_package_runners(#[case] command: &str, #[case] want: Option<&str>) {
    assert_eq!(runner_refusal(command).as_deref(), want);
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
};

#[expect(
    clippy::fn_params_excessive_bools,
    reason = "a test builder: each flag is one independent fact"
)]
fn who(heavy: bool, review: bool) -> Who<'static> {
    Who {
        ws: "w",
        repo: "app",
        review,
        heavy,
    }
}

#[test]
fn caps_every_tool_and_shares_one_nx_cache_per_repo() {
    let env = check_env(&CAPS, &who(false, false), Path::new("/m"), &vars(&[]));

    assert_eq!(
        pairs(&env),
        vec![
            ("NX_DAEMON", "false"),
            ("NX_PARALLEL", "2"),
            ("NG_BUILD_MAX_WORKERS", "2"),
            ("GOMAXPROCS", "2"),
            ("UV_THREADPOOL_SIZE", "2"),
            ("VITEST_MAX_WORKERS", "2"),
            ("NX_CACHE_DIRECTORY", "/m/nx-cache/app"),
        ]
    );
}

#[test]
fn a_review_workspace_gets_its_own_cache_and_a_heavy_run_its_own_width_and_memory() {
    let env = check_env(
        &CAPS,
        &who(true, true),
        Path::new("/m"),
        &vars(&[("NODE_OPTIONS", "--trace-warnings")]),
    );

    assert_eq!(
        pairs(&env),
        vec![
            ("NX_DAEMON", "false"),
            ("NX_PARALLEL", "1"),
            ("NG_BUILD_MAX_WORKERS", "1"),
            ("GOMAXPROCS", "1"),
            ("UV_THREADPOOL_SIZE", "1"),
            ("VITEST_MAX_WORKERS", "1"),
            ("NX_CACHE_DIRECTORY", "/m/nx-cache/app/w"),
            ("NODE_OPTIONS", "--trace-warnings --max-old-space-size=4096"),
        ]
    );
}

#[test]
fn an_exported_cache_stays_and_zero_threads_adds_only_memory() {
    let kept = check_env(
        &CAPS,
        &who(false, false),
        Path::new("/m"),
        &vars(&[("NX_CACHE_DIRECTORY", "/mine")]),
    );
    let zero = Caps {
        threads: 0,
        heavy_threads: 0,
        ..CAPS
    };
    let heavy = check_env(&zero, &who(true, false), Path::new("/m"), &vars(&[]));
    let own = check_env(
        &CAPS,
        &who(true, false),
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
