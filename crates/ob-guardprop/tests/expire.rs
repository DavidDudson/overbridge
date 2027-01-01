//! Proposals that cannot apply are refused up front, or rejected once they stop applying.

use std::error::Error;
use std::fs;
use std::os::unix::fs::PermissionsExt as _;
use std::path::Path;

use ob_guardprop::{Env, Expired, PatchCache, expire, run};
use pretty_assertions::assert_eq;

type Res<Item> = Result<Item, Box<dyn Error>>;

const ID: &str = "aaabbbbbbbbbbbbbbbbbbbbbbbbbbbbb";
const BEFORE: &str = "guard:\n  read-paths:\n    - /srv/docs\n";
const PATCH: &str = "--- a/config.yml\n+++ b/config.yml\n@@ -1,3 +1,4 @@\n guard:\n   read-paths:\n     - /srv/docs\n+    - /srv/more\n";
const MOVED: &str = "guard:\n  read-paths:\n    - /srv/other\n";

const fn never(_question: &str) -> bool {
    false
}

fn fixed_id() -> String {
    ID.to_owned()
}

fn propose(dir: &Path) -> Res<(i32, String)> {
    let (meta, config) = (dir.join("meta"), dir.join("config.yml"));
    let env = Env {
        vocabulary: ob_provider_all::PROVIDERS.vocabulary(),
        meta: &meta,
        config_file: &config,
        now_ms: 1_800_000_000_000,
        ws: Some("beta"),
        admin: false,
        under_agent: true,
        interactive: false,
        confirm: never,
        new_id: fixed_id,
    };
    let argv: Vec<String> = ["propose", "--why", "allow more", "--diff", PATCH]
        .iter()
        .map(|word| (*word).to_owned())
        .collect();
    let reply = run(&argv, &env).ok_or("a served word replies")?;

    Ok((reply.code, format!("{}{}", reply.stdout, reply.stderr)))
}

fn pass(dir: &Path) -> Vec<Expired> {
    expire(
        &dir.join("meta"),
        &dir.join("config.yml"),
        &PatchCache::default(),
        ob_provider_all::PROVIDERS.vocabulary(),
        1_800_000_000_000,
    )
}

fn stored(dir: &Path) -> Res<String> {
    Ok(fs::read_to_string(
        dir.join("meta/proposals").join(format!("{ID}.json")),
    )?)
}

#[rstest::rstest]
#[case::still_applies(BEFORE, false)]
#[case::moved_on(MOVED, true)]
#[case::config_itself_invalid("guard: [", false)]
fn an_open_proposal_is_rejected_only_once_it_cannot_apply(
    #[case] config: &str,
    #[case] rejected: bool,
) -> Res<()> {
    let dir = tempfile::tempdir()?;
    fs::write(dir.path().join("config.yml"), BEFORE)?;
    assert_eq!(propose(dir.path())?.0, 0);
    fs::write(dir.path().join("config.yml"), config)?;

    let expired = pass(dir.path());

    let want = rejected.then(|| Expired {
        id: ID.to_owned(),
        ws: "beta".to_owned(),
        read_only: false,
    });
    assert_eq!(expired, Vec::from_iter(want));
    assert_eq!(
        stored(dir.path())?.contains(r#""reason": "no longer applicable""#),
        rejected
    );
    assert_eq!(pass(dir.path()), Vec::new());

    Ok(())
}

#[test]
fn a_diff_that_does_not_apply_saves_nothing() -> Res<()> {
    let dir = tempfile::tempdir()?;
    fs::write(dir.path().join("config.yml"), MOVED)?;

    let (code, text) = propose(dir.path())?;

    assert_eq!(code, 1);
    assert!(text.contains("nothing was saved"), "{text}");
    assert!(!dir.path().join("meta/proposals").exists());

    Ok(())
}

#[test]
fn a_read_only_config_takes_no_proposal_and_closes_the_open_ones() -> Res<()> {
    let dir = tempfile::tempdir()?;
    let config = dir.path().join("config.yml");
    fs::write(&config, BEFORE)?;
    assert_eq!(propose(dir.path())?.0, 0);
    fs::set_permissions(&config, fs::Permissions::from_mode(0o400))?;
    // root ignores the mode, so there is nothing to see
    if !ob_fs::is_read_only(&config) {
        return Ok(());
    }

    let closed = pass(dir.path());
    let (code, text) = propose(dir.path())?;

    assert_eq!(
        closed
            .iter()
            .map(|found| found.read_only)
            .collect::<Vec<_>>(),
        [true]
    );
    assert_eq!(code, 1);
    assert!(text.contains("read-only, so nothing was saved"), "{text}");
    assert_eq!(
        fs::read_dir(dir.path().join("meta/proposals"))?
            .filter_map(Result::ok)
            .filter(|entry| entry.path().extension().is_some_and(|ext| ext == "json"))
            .count(),
        1
    );

    Ok(())
}
