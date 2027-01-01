//! `worklist show` over the fixture roots in `tests/golden` (frozen; edit them by hand).

use std::path::{Path, PathBuf};

use ob_env::Env;
use ob_git::worktree::Cli;
use pretty_assertions::assert_eq;
use rstest::rstest;

fn golden() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/golden")
}

fn shown(root: &str) -> Result<String, Box<dyn std::error::Error>> {
    let env = Env {
        cwd: golden(),
        root: golden().join(root).canonicalize()?,
        name: None,
        vocabulary: ob_provider_all::PROVIDERS.vocabulary(),
    };
    let cache = std::fs::read_to_string(env.root.join(".overbridge/worklist.json"))?;

    Ok(ob_refresh::worklist::show(
        &env,
        &Cli,
        &serde_json::from_str(&cache)?,
    ))
}

/// The golden cases over the `worklist-root` and wide fixtures. The wide one has float priorities,
/// keys that sort differently by UTF-16 than by byte, a non-ASCII remote under a root `owners`
/// layer, and flags after `show`, which are ignored.
#[rstest]
#[case::plain("worklist-root", "worklist-show.txt")]
#[case::wide("worklist-wide-root", "worklist-show-wide.txt")]
fn worklist_show_prints_what_typescript_prints(#[case] root: &str, #[case] file: &str) {
    assert_eq!(
        shown(root).unwrap(),
        std::fs::read_to_string(golden().join(file)).unwrap()
    );
}
