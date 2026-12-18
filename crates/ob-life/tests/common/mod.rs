//! The fixture root of the goldens (built by `golden/world.sh`, the script the goldens were recorded over) and a driver.

use std::error::Error;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{SystemTime, UNIX_EPOCH};

use ob_cli::Env;

pub(crate) type Res<Out> = Result<Out, Box<dyn Error>>;

/// A world on disk: its folder is removed when this drops.
pub(crate) struct World {
    _dir: tempfile::TempDir,
    pub(crate) root: PathBuf,
}

/// What one run printed.
pub(crate) struct Ran {
    pub(crate) code: i32,
    pub(crate) err: String,
}

pub(crate) fn golden_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/golden")
}

pub(crate) fn world() -> Res<World> {
    let dir = tempfile::tempdir()?;
    let root = dir.path().canonicalize()?.join("root");
    let made = Command::new("bash")
        .arg(golden_dir().join("world.sh"))
        .arg(&root)
        .output()?;

    if !made.status.success() {
        return Err(String::from_utf8_lossy(&made.stderr).into_owned().into());
    }

    Ok(World { _dir: dir, root })
}

/// Run `words` as workspace `bound` (none: unbound) from the root.
pub(crate) fn drive(world: &World, bound: Option<&str>, words: &[String]) -> Res<Ran> {
    let env = Env {
        root: world.root.clone(),
        cwd: world.root.clone(),
        name: bound.map(str::to_owned),
    };
    let mut err = Vec::new();
    let now_ms = u64::try_from(SystemTime::now().duration_since(UNIX_EPOCH)?.as_millis())?;
    let code = ob_life::run(&env, now_ms, words, &mut err).unwrap_or(-1);

    Ok(Ran {
        code,
        err: String::from_utf8(err)?.trim().to_owned(),
    })
}
