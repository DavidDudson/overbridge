//! The fixture root of the goldens (built by `golden/world.sh`, the script the goldens were recorded over) and a driver.

use std::error::Error;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{SystemTime, UNIX_EPOCH};

use ob_cli::Env;
use ob_life::Io;

/// The bots the binaries link.
pub(crate) const BOTS: ob_prlist::Bots = ob_prlist::Bots(&[
    ob_provider_copilot_run::BOT,
    ob_provider_coderabbit_run::BOT,
]);

pub(crate) type Res<Out> = Result<Out, Box<dyn Error>>;

/// A world on disk: its folder is removed when this drops.
pub(crate) struct World {
    _dir: tempfile::TempDir,
    pub(crate) root: PathBuf,
}

/// What one run printed.
pub(crate) struct Ran {
    pub(crate) code: i32,
    pub(crate) out: String,
    pub(crate) err: String,
}

pub(crate) fn golden_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/golden")
}

/// The fixture root; `variant` names the extra workspaces `world.sh` adds (empty: none).
pub(crate) fn world(variant: &str) -> Res<World> {
    let dir = tempfile::tempdir()?;
    let root = dir.path().canonicalize()?.join("root");
    let made = Command::new("bash")
        .arg(golden_dir().join("world.sh"))
        .arg(&root)
        .arg(variant)
        .output()?;

    if !made.status.success() {
        return Err(String::from_utf8_lossy(&made.stderr).into_owned().into());
    }

    Ok(World { _dir: dir, root })
}

/// Run `words` as workspace `bound` (none: unbound) from the root; `extra` env vars override.
pub(crate) fn drive(
    world: &World,
    bound: Option<&str>,
    words: &[String],
    extra: &[(&str, &str)],
) -> Res<Ran> {
    drive_with(
        world,
        bound,
        words,
        Opts {
            extra,
            ..Opts::default()
        },
    )
}

/// What `drive_with` adds to a command: environment variables set over the fixed ones, what it reads on stdin, and the `obd` answering the session calls.
#[derive(Clone, Copy, Default)]
pub(crate) struct Opts<'a> {
    pub(crate) extra: &'a [(&'a str, &'a str)],
    pub(crate) stdin: &'a str,
    pub(crate) obd: Option<&'a ob_life::SocketApi>,
    pub(crate) before_window: Option<&'a dyn Fn()>,
}

/// `drive` with the options of `opts`.
pub(crate) fn drive_with(
    world: &World,
    bound: Option<&str>,
    words: &[String],
    opts: Opts<'_>,
) -> Res<Ran> {
    let Opts {
        extra,
        stdin,
        obd,
        before_window,
    } = opts;

    let env = Env {
        root: world.root.clone(),
        cwd: world.root.clone(),
        name: bound.map(str::to_owned),
        vocabulary: ob_provider_all::PROVIDERS.vocabulary(),
    };
    let mut vars = std::collections::HashMap::from([
        ("OVERBRIDGE_SELF".to_owned(), "ob".to_owned()),
        (
            "CLAUDE_CONFIG_DIR".to_owned(),
            world
                .root
                .join("claude-config")
                .to_string_lossy()
                .into_owned(),
        ),
    ]);
    vars.extend(
        extra
            .iter()
            .map(|(key, value)| ((*key).to_owned(), (*value).to_owned())),
    );
    let (mut out, mut err) = (Vec::new(), Vec::new());
    let now_ms = u64::try_from(SystemTime::now().duration_since(UNIX_EPOCH)?.as_millis())?;
    let code = ob_life::run(
        &env,
        words,
        &mut Io {
            bots: BOTS,
            forge: ob_provider_github_run::FORGE,
            now_ms,
            out: &mut out,
            err: &mut err,
            var: &|key| vars.get(key).cloned(),
            obd,
            stdin: &|| stdin.to_owned(),
            trackers: &[
                ob_provider_github_issues_run::STATUS,
                ob_provider_jira_run::STATUS,
            ],
            providers: ob_provider::registry![],
            items: &[
                ob_provider_github_issues_run::ITEMS,
                ob_provider_jira_run::ITEMS,
            ],
            tops: &[
                ob_provider_github_issues_run::TOP,
                ob_provider_jira_run::TOP,
            ],
            before_window: &|| {
                if let Some(hook) = before_window {
                    hook();
                }

                Ok(())
            },
        },
    )
    .unwrap_or(-1);

    Ok(Ran {
        code,
        out: String::from_utf8(out)?.trim().to_owned(),
        err: String::from_utf8(err)?.trim().to_owned(),
    })
}
