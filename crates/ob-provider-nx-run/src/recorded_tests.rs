//! What a check records and queues for Nx commands.

use pretty_assertions::assert_eq;
use rstest::rstest;

use ob_check::is_heavy;
use ob_check::targets::{Targets, targets_of};

use super::PLANNER;

const WORDS: ob_shellview::Vocabulary = ob_provider_all::PROVIDERS.vocabulary();

#[rstest]
#[case("nx run web:test", true)]
#[case("nx graph", false)]
#[case("nx show projects", false)]
#[case("nx", true)]
fn knows_heavy_commands(#[case] command: &str, #[case] heavy: bool) {
    let words: Vec<String> = command.split_whitespace().map(str::to_owned).collect();

    assert_eq!(
        is_heavy(ob_provider_all::PROVIDERS, &[PLANNER], &words),
        heavy,
        "{command}"
    );
}

#[rstest]
#[case::nx_run("nx run web:test:ci", "nx test", &["web"])]
#[case::nx_short("pnpm nx lint web --fix", "nx lint", &["web"])]
#[case::nx_many("nx run-many -t lint -p web,api", "nx lint", &["web", "api"])]
#[case::nx_words("nx run-many -t test -p web api", "nx test", &["web", "api"])]
#[case::nx_tasks("nx affected -t lint test", "nx lint+test", &[])]
#[case::nx_configuration("nx build --configuration production web", "nx build", &["web"])]
#[case::nx_flag_value("nx test --testFile a.spec.ts", "nx test", &[])]
#[case::nx_affected("nx affected -t test --base=origin/main", "nx test", &[])]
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
