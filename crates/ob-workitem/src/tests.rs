use ob_env::Env;
use pretty_assertions::assert_eq;
use rstest::rstest;

use super::brief::{Claim, Facts as _};
use super::brief_run::World as RealWorld;
use super::pm::{Ran, branch_type};
use ob_tickets::slug;

use super::{Cli as _, FLAG_OPTIONS, Proc, VALUE_OPTIONS, parse};
use ob_cmd::NoServer;

#[rstest]
#[case("Fix the thing", "fix-the-thing")]
#[case("  --Add Support!!  ", "add-support")]
#[case("Café menu", "caf-menu")]
#[case(
    "a-very-long-title-that-keeps-on-going-and-going-forever",
    "a-very-long-title-that-keeps-on-going-an"
)]
#[case(
    "ends here-and the cut lands on a hyphen xxxxx",
    "ends-here-and-the-cut-lands-on-a-hyphen"
)]
#[case("!!!", "")]
fn slugs_are_lowercase_hyphenated_and_cut_at_forty(#[case] title: &str, #[case] want: &str) {
    assert_eq!(slug(title, 40), want);
}

#[rstest]
#[case(&["Bug"], "fix")]
#[case(&["Story", "bug"], "fix")]
#[case(&["Story"], "feat")]
#[case(&[], "feat")]
fn the_branch_type_is_the_first_mapped_item_type(#[case] types: &[&str], #[case] want: &str) {
    let types: Vec<String> = types.iter().map(|text| (*text).to_owned()).collect();
    let map = [
        ("Bug".to_owned(), "fix".to_owned()),
        ("default".to_owned(), "feat".to_owned()),
    ];

    assert_eq!(branch_type(&types, &map), want);
}

#[test]
fn flags_that_other_actions_take_are_accepted() {
    let parsed = parse(
        &["12", "--label", "a", "--tech-debt", "--title=T", "--", "-9"],
        VALUE_OPTIONS,
        FLAG_OPTIONS,
    )
    .unwrap();

    assert_eq!(parsed.title.as_deref(), Some("T"));
    assert_eq!(parsed.positionals, ["12", "-9"]);
}

#[test]
fn a_real_program_gives_trimmed_streams_and_its_exit() {
    let here = std::env::current_dir().unwrap();
    let ran = Proc(&here).run("sh", &["-c", "printf ' out\\n'; printf 'err ' >&2; exit 3"]);
    let missing = Proc(&here).run("overbridge-no-such-program", &[]);

    assert_eq!(
        ran,
        Ran {
            ok: false,
            stdout: "out".to_owned(),
            stderr: "err".to_owned()
        }
    );
    assert!(!missing.ok);
    assert_eq!(missing.stdout, "");
    assert_ne!(missing.stderr, "");
}

#[test]
fn claims_are_read_from_the_state_of_every_workspace() {
    let scratch = tempfile::tempdir().unwrap();
    let env = Env {
        cwd: scratch.path().to_path_buf(),
        root: scratch.path().join("root"),
        name: None,
        vocabulary: ob_provider_all::PROVIDERS.vocabulary(),
    };

    std::fs::create_dir_all(env.meta()).unwrap();
    std::fs::write(
        env.meta().join("state.json"),
        r#"{"workspaces":{"ws-a":{"repos":{"app":{"branch":"feat/1-x"},"lib":{"branch":""},"doc":{}}},"ws-b":{"repos":{}}}}"#,
    )
    .unwrap();
    let real = RealWorld {
        dir: scratch.path(),
        env: &env,
        server: &NoServer,
        forge: ob_provider_github_run::FORGE,
    };

    assert_eq!(
        real.claims().unwrap(),
        [Claim {
            ws: "ws-a".to_owned(),
            repo: "app".to_owned(),
            branch: "feat/1-x".to_owned(),
        }]
    );

    std::fs::write(
        env.meta().join("state.json"),
        r#"{"workspaces":{"ws-a":{"repos":{"app":null}}}}"#,
    )
    .unwrap();

    assert_eq!(
        real.claims().map_err(|fault| fault.to_string()),
        Err("state.json: workspaces.ws-a.repos.app is null, not a mapping".to_owned())
    );
}

#[rstest::rstest]
#[case::another_repo_tracks(Some("acme/tracker"), "acme/tracker")]
#[case::project_number(Some("12"), "acme/code")]
#[case::unset(None, "acme/code")]
fn items_are_read_from_the_tracker_repo(#[case] project: Option<&str>, #[case] repo: &str) {
    let found = super::tracker_repo(project, || Some("acme/code".to_owned()));

    assert_eq!(found.as_deref(), Some(repo));
}
