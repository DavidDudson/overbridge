use pretty_assertions::assert_eq;
use rstest::rstest;

use super::*;

struct Fake {
    branch: &'static str,
    head: &'static str,
    ancestor: bool,
    dirty: &'static str,
}

impl Repos for Fake {
    fn git(&self, _dir: &Path, args: &[&str]) -> Option<String> {
        match args {
            ["rev-parse", "--abbrev-ref", _] => Some(self.branch.to_owned()),
            ["rev-parse", ..] => Some(self.head.to_owned()),
            ["merge-base", ..] => self.ancestor.then(String::new),
            ["diff", ..] => Some(self.dirty.to_owned()),
            _ => Some(String::new()),
        }
    }
}

const SAME: Fake = Fake {
    branch: "feat/x",
    head: "abc1234",
    ancestor: false,
    dirty: "",
};

const BODY: &str = "# Handoff: x\n\nNext: ship-pr\n\n## State\n\n| Repo | Branch | HEAD | Uncommitted |\n| --- | --- | --- | --- |\n| app | feat/x | abc1234 | none |\n\n## In progress\n\n- half of src/a.rs\n";

fn workspace(claims: &str) -> Result<(tempfile::TempDir, Env), String> {
    let root = tempfile::tempdir().map_err(|fault| fault.to_string())?;
    let state = format!(r#"{{"workspaces":{{"w1":{{"repos":{claims}}}}}}}"#);

    fs::create_dir_all(root.path().join(".overbridge")).map_err(|fault| fault.to_string())?;
    fs::write(root.path().join(".overbridge/state.json"), state)
        .map_err(|fault| fault.to_string())?;
    let env = Env {
        root: root.path().to_path_buf(),
        cwd: root.path().to_path_buf(),
        name: Some("w1".to_owned()),
        vocabulary: ob_provider_all::PROVIDERS.vocabulary(),
    };

    Ok((root, env))
}

fn context<'a>(env: &'a Env, repos: &'a dyn Repos) -> Context<'a> {
    Context {
        env,
        repos,
        ws: "w1",
        now_ms: 0,
    }
}

const CLAIMED: &str = r#"{"app":{"branch":"feat/x"}}"#;

#[rstest]
#[case::same(SAME, CLAIMED, Verdict::Match)]
#[case::noted_change(Fake { dirty: "src/a.rs", ..SAME }, CLAIMED, Verdict::Match)]
#[case::forward(Fake { head: "def5678", ancestor: true, ..SAME }, CLAIMED, Verdict::MovedForward)]
#[case::rewritten(Fake { head: "def5678", ..SAME }, CLAIMED, Verdict::Drift)]
#[case::branch(Fake { branch: "main", ..SAME }, CLAIMED, Verdict::Drift)]
#[case::unlisted(Fake { dirty: "src/b.rs", ..SAME }, CLAIMED, Verdict::Drift)]
#[case::lost_claim(SAME, "{}", Verdict::Drift)]
#[case::part_of_a_noted_path(Fake { dirty: "a.rs", ..SAME }, CLAIMED, Verdict::Drift)]
fn the_newest_handoff_is_judged_against_the_checkout(
    #[case] repos: Fake,
    #[case] claims: &str,
    #[case] wanted: Verdict,
) -> Result<(), String> {
    let (_root, env) = workspace(claims)?;
    let context = context(&env, &repos);
    fs::create_dir_all(context.dir()).map_err(|fault| fault.to_string())?;
    fs::write(context.dir().join("a.md"), BODY).map_err(|fault| fault.to_string())?;

    let got = latest(&context)?;

    assert_eq!(got.verdict, Some(wanted));
    assert_eq!(
        got.handoff.map(|found| found.next),
        Some("ship-pr".to_owned())
    );
    Ok(())
}

#[test]
fn a_new_handoff_is_listed_until_picked_up() -> Result<(), String> {
    let (_root, env) = workspace(CLAIMED)?;
    let context = context(&env, &SAME);
    let written = create(&context, "manual", "0123456789")?;
    let body = fs::read_to_string(&written.path).map_err(|fault| fault.to_string())?;

    assert_eq!(
        written.path.file_name().and_then(|name| name.to_str()),
        Some("19700101-0000-01234567.md")
    );
    assert_eq!(
        body.lines().last(),
        Some("| app | feat/x | abc1234 | none |")
    );
    assert_eq!(
        listing(&context)
            .handoffs
            .first()
            .map(|found| found.picked_up),
        Some(false)
    );

    picked_up(&context, None)?;

    assert_eq!(
        listing(&context)
            .handoffs
            .first()
            .map(|found| found.picked_up),
        Some(true)
    );
    Ok(())
}

#[test]
fn a_damaged_claim_writes_no_skeleton() -> Result<(), String> {
    let (_root, env) = workspace("[]")?;

    assert_eq!(
        skeleton(&context(&env, &SAME), "icebox"),
        Err("state.json: workspaces.w1.repos is an array, not a mapping".to_owned())
    );

    Ok(())
}
