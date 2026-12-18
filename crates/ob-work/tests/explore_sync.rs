//! `explore sync` over real git repositories on the local disk (a remote, its bare clone and the @explore checkout), as the
//! TypeScript end-to-end test of `explore sync` drove it: the messages are the ones TypeScript printed.

use std::error::Error;
use std::path::{Path, PathBuf};
use std::process::Command;

use ob_cli::Env;
use ob_work::{Exit, Io, run};
use pretty_assertions::assert_eq;

type Res<T> = Result<T, Box<dyn Error>>;

/// A remote, a working copy that pushes to it, and a workspaces root that registers the remote as `app`.
struct World {
    _dir: tempfile::TempDir,
    root: PathBuf,
    remote: PathBuf,
    source: PathBuf,
}

/// `git -C <dir> <args>` with a fixed identity and no signing: its trimmed stdout.
fn git(dir: &Path, args: &[&str]) -> Res<String> {
    let done = Command::new("git")
        .arg("-C")
        .arg(dir)
        .args([
            "-c",
            "commit.gpgsign=false",
            "-c",
            "user.name=t",
            "-c",
            "user.email=t@example.com",
        ])
        .args(args)
        .output()?;

    if !done.status.success() {
        return Err(format!("git {args:?}: {}", String::from_utf8_lossy(&done.stderr)).into());
    }

    Ok(String::from_utf8_lossy(&done.stdout).trim().to_owned())
}

impl World {
    fn new() -> Res<Self> {
        let dir = tempfile::tempdir()?;
        let base = dir.path().canonicalize()?;
        let (root, remote, source) = (base.join("root"), base.join("remote.git"), base.join("src"));

        std::fs::create_dir_all(&root)?;
        std::fs::create_dir_all(&source)?;
        git(&base, &["init", "-q", "--bare", "-b", "main", "remote.git"])?;
        git(&base, &["init", "-q", "-b", "main", "src"])?;
        std::fs::write(source.join("README"), "hello\n")?;
        git(&source, &["add", "README"])?;
        git(&source, &["commit", "-q", "-m", "first"])?;
        git(
            &source,
            &["push", "-q", &remote.display().to_string(), "main"],
        )?;
        std::fs::write(
            root.join("repos.toml"),
            format!(
                "[repos.app]\nurl = \"{}\"\ndefault_branch = \"main\"\n",
                remote.display()
            ),
        )?;

        Ok(Self {
            _dir: dir,
            root,
            remote,
            source,
        })
    }

    fn checkout(&self) -> PathBuf {
        self.root.join("@explore").join("app")
    }

    fn head(&self) -> Res<String> {
        git(&self.checkout(), &["rev-parse", "HEAD"])
    }

    fn tip(&self) -> Res<String> {
        git(&self.remote, &["rev-parse", "main"])
    }

    /// Commit `file` with `text` in the source and push it.
    fn publish(&self, file: &str, text: &str, force: bool) -> Res<()> {
        std::fs::write(self.source.join(file), text)?;
        git(
            &self.source,
            &["add", if force { "-f" } else { "--" }, file],
        )?;
        git(&self.source, &["commit", "-q", "-m", file])?;
        git(
            &self.source,
            &["push", "-q", &self.remote.display().to_string(), "main"],
        )?;

        Ok(())
    }

    /// `explore sync <args>`: the exit code and stderr.
    fn sync(&self, args: &[&str]) -> Res<(i32, String)> {
        let env = Env {
            cwd: self.root.clone(),
            root: self.root.clone(),
            name: None,
        };
        let words: Vec<String> = ["explore", "sync"]
            .iter()
            .chain(args)
            .map(|word| (*word).to_owned())
            .collect();
        let (mut out, mut err) = (Vec::new(), Vec::new());
        let Exit::Code(code) = run(
            &env,
            &words,
            &mut Io {
                now_ms: 0,
                out: &mut out,
                err: &mut err,
            },
        ) else {
            return Err("fell back to TypeScript".into());
        };
        let text = String::from_utf8_lossy(&err).into_owned();

        // the first run clones the bare repo, which says so on stderr
        Ok((
            code,
            text.lines()
                .filter(|line| !line.starts_with("cloning "))
                .collect::<Vec<_>>()
                .join("\n"),
        ))
    }
}

#[test]
fn a_missing_checkout_is_added_and_follows_the_default_branch() -> Res<()> {
    let world = World::new()?;

    assert_eq!(world.sync(&["app"])?, (0, String::new()));
    assert_eq!(world.head()?, world.tip()?);
    world.publish("a.txt", "one\n", false)?;
    assert_eq!(world.sync(&["app"])?, (0, String::new()));
    assert_eq!(world.head()?, world.tip()?);

    Ok(())
}

#[test]
fn untracked_strays_do_not_block_a_move_but_edits_and_colliding_files_do() -> Res<()> {
    let world = World::new()?;

    world.sync(&["app"])?;
    std::fs::write(world.checkout().join("stray.log"), "untracked\n")?;
    world.publish("a.txt", "two\n", false)?;
    assert_eq!(world.sync(&["app"])?, (0, String::new()));
    assert_eq!(world.head()?, world.tip()?);

    std::fs::write(world.checkout().join("a.txt"), "edited\n")?;
    assert_eq!(
        world.sync(&["app"])?,
        (0, "app has local changes; left where it is".to_owned())
    );
    git(&world.checkout(), &["checkout", "--", "a.txt"])?;

    std::fs::write(world.checkout().join("b.txt"), "mine\n")?;
    let before = world.head()?;
    world.publish("b.txt", "theirs\n", false)?;
    let (code, said) = world.sync(&["app"])?;

    assert_eq!(code, 0);
    assert!(
        said.starts_with("app: could not move to origin/main: "),
        "{said}"
    );
    assert_eq!(world.head()?, before);
    assert_eq!(
        std::fs::read_to_string(world.checkout().join("b.txt"))?,
        "mine\n"
    );
    std::fs::remove_file(world.checkout().join("b.txt"))?;
    assert_eq!(world.sync(&["app"])?, (0, String::new()));
    assert_eq!(world.head()?, world.tip()?);

    Ok(())
}

#[test]
fn ignored_local_files_and_local_commits_are_kept() -> Res<()> {
    let world = World::new()?;

    world.sync(&["app"])?;
    world.publish(".gitignore", "*.local\n", false)?;
    assert_eq!(world.sync(&["app"])?, (0, String::new()));
    std::fs::write(world.checkout().join("c.local"), "mine\n")?;
    let before = world.head()?;
    world.publish("c.local", "theirs\n", true)?;
    let (_, said) = world.sync(&["app"])?;

    assert!(
        said.starts_with("app: could not move to origin/main: "),
        "{said}"
    );
    assert_eq!(world.head()?, before);
    assert_eq!(
        std::fs::read_to_string(world.checkout().join("c.local"))?,
        "mine\n"
    );
    std::fs::remove_file(world.checkout().join("c.local"))?;
    assert_eq!(world.sync(&["app"])?, (0, String::new()));
    assert_eq!(world.head()?, world.tip()?);

    git(
        &world.checkout(),
        &["commit", "-q", "--allow-empty", "-m", "local"],
    )?;
    let local = world.head()?;

    assert_eq!(
        world.sync(&["app"])?,
        (
            0,
            "app has commits not on origin/main; left where it is".to_owned()
        )
    );
    assert_eq!(world.head()?, local);

    Ok(())
}

#[test]
fn a_bad_call_or_an_unregistered_repo_exits_1_with_its_line() -> Res<()> {
    let world = World::new()?;
    let usage = "overbridge: usage: overbridge explore [sync <repo>|panel <repo>|shell <repo>]";

    assert_eq!(world.sync(&[])?, (1, usage.to_owned()));
    assert_eq!(world.sync(&["app", "extra"])?, (1, usage.to_owned()));
    assert_eq!(
        world.sync(&["ghost"])?,
        (
            1,
            "overbridge: unknown repo 'ghost'; register it with `overbridge repo add ghost <url>`"
                .to_owned()
        )
    );

    Ok(())
}
