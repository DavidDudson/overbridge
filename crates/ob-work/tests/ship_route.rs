use ob_cli::Env;
use ob_provider_github_actions_run::CI;
use ob_work::{Exit, Io, run};
use pretty_assertions::assert_eq;

/// The bots the binaries link.
const BOTS: ob_prlist::Bots = ob_prlist::Bots(&[
    ob_provider_copilot_run::BOT,
    ob_provider_coderabbit_run::BOT,
]);

#[test]
fn ship_prepare_gets_past_its_usage_check() -> Result<(), Box<dyn std::error::Error>> {
    let dir = tempfile::tempdir()?;
    let env = Env {
        root: dir.path().to_path_buf(),
        cwd: dir.path().to_path_buf(),
        name: None,
        vocabulary: ob_provider_all::PROVIDERS.vocabulary(),
    };
    let (mut out, mut err) = (Vec::new(), Vec::new());
    let exit = run(
        (&env, BOTS),
        &["ship".to_owned(), "prepare".to_owned()],
        (
            ob_provider::registry![],
            CI.runs,
            ob_provider_github_run::FORGE,
            &[],
        ),
        &mut Io {
            now_ms: 0,
            out: &mut out,
            err: &mut err,
        },
    );

    assert_eq!(
        (exit, String::from_utf8(err)?),
        (
            Exit::Code(1),
            "overbridge: run this from inside a repo worktree\n".to_owned()
        )
    );

    Ok(())
}
