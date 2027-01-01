//! `scratch-tree` over a real bare clone: what it makes, lists and removes, what it refuses, and what it audits.

mod common;

use ob_provider_github_actions_run::CI;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use common::{Res, World, git, utf8, world};
use ob_cli::Env;
use ob_work::{Exit, Io, run};
use pretty_assertions::assert_eq;

/// The bots the binaries link.
const BOTS: ob_prlist::Bots = ob_prlist::Bots(&[
    ob_provider_copilot_run::BOT,
    ob_provider_coderabbit_run::BOT,
]);

/// What one run printed.
struct Ran {
    code: i32,
    out: String,
    err: String,
}

/// Run `words` as the agent of workspace `name` (none: unbound) from `cwd` under the root.
fn drive(world: &World, name: Option<&str>, cwd: &Path, words: &[&str]) -> Res<Ran> {
    let env = Env {
        root: world.root.clone(),
        cwd: if cwd.is_absolute() {
            cwd.to_path_buf()
        } else {
            world.root.join(cwd)
        },
        name: name.map(str::to_owned),
        vocabulary: ob_provider_all::PROVIDERS.vocabulary(),
    };
    let args: Vec<String> = words.iter().map(|word| (*word).to_owned()).collect();
    let (mut out, mut err) = (Vec::new(), Vec::new());
    let now_ms = u64::try_from(SystemTime::now().duration_since(UNIX_EPOCH)?.as_millis())?;
    let exit = run(
        (&env, BOTS),
        &args,
        (
            ob_provider::registry![],
            CI.runs,
            ob_provider_github_run::FORGE,
            &[],
        ),
        &mut Io {
            now_ms,
            out: &mut out,
            err: &mut err,
        },
    );
    let code = match exit {
        Exit::Code(code) => code,
        Exit::Fallback => -1,
    };

    Ok(Ran {
        code,
        out: String::from_utf8(out)?.trim().to_owned(),
        err: String::from_utf8(err)?.trim().to_owned(),
    })
}

/// The audit records of `ws`, oldest first.
fn audits(world: &World, ws: &str) -> Res<Vec<serde_json::Value>> {
    let text = std::fs::read_to_string(world.root.join(format!(".overbridge/history/{ws}.jsonl")))
        .unwrap_or_default();
    let mut records = Vec::new();

    for line in text.lines() {
        let record = serde_json::from_str::<serde_json::Value>(line)?;

        if record.get("kind").is_some_and(|kind| kind == "audit") {
            records.push(record);
        }
    }

    Ok(records)
}

fn bare(world: &World) -> PathBuf {
    world.root.join(".bare/app.git")
}

fn scratch(world: &World, ws: &str) -> PathBuf {
    world.root.join(".overbridge/tmp").join(ws).join("scratch")
}

fn tree(world: &World, ws: &str) -> PathBuf {
    world.root.join(ws).join("app")
}

/// `scratch-tree <words>` as the agent of `ws`.
fn tool(world: &World, ws: &str, words: &[&str]) -> Res<Ran> {
    let mut all = vec!["scratch-tree"];

    all.extend(words);

    drive(world, Some(ws), &tree(world, ws), &all)
}

fn made(world: &World, ws: &str) -> Res<PathBuf> {
    let ran = tool(world, ws, &["app", "main"])?;

    assert_eq!(ran.code, 0, "{}", ran.err);

    Ok(PathBuf::from(ran.out))
}

#[test]
fn a_detached_worktree_lands_in_the_workspace_scratch_folder() -> Res<()> {
    let world = world()?;
    let path = made(&world, "u1")?;

    assert!(path.starts_with(scratch(&world, "u1")));
    assert_eq!(
        git(&path, &["rev-parse", "HEAD"])?,
        git(&bare(&world), &["rev-parse", "main"])?
    );
    assert_eq!(git(&path, &["branch", "--show-current"])?, "");
    assert!(git(&bare(&world), &["worktree", "list"])?.contains(utf8(&path)?));
    assert_eq!(tool(&world, "u1", &["ls"])?.out, path.display().to_string());

    let record = audits(&world, "u1")?.pop().ok_or("no audit record")?;

    assert_eq!(
        (record["action"].as_str(), record["ok"].as_bool()),
        (Some("scratch-tree"), Some(true))
    );

    Ok(())
}

#[test]
fn a_bad_rev_or_repo_is_refused_and_audited() -> Res<()> {
    let world = world()?;

    for rev in ["--help", "main..HEAD", "nope-not-a-rev", "-x"] {
        assert_eq!(tool(&world, "u1", &["app", rev])?.code, 1, "{rev}");
    }
    let other = tool(&world, "u1", &["other", "main"])?;

    assert_eq!(other.err, "overbridge: other is not a repo of u1");
    assert_eq!(
        audits(&world, "u1")?.pop().ok_or("no audit record")?["detail"].as_str(),
        Some("other is not a repo of u1")
    );
    assert!(!scratch(&world, "u1").exists());

    Ok(())
}

#[test]
fn rm_takes_only_a_tree_directly_under_this_workspace_scratch_folder() -> Res<()> {
    let world = world()?;
    let path = made(&world, "u1")?;
    let (home, parent) = (tree(&world, "u1"), path.join(".."));

    for given in [utf8(&home)?, utf8(&parent)?] {
        let ran = tool(&world, "u1", &["rm", given])?;

        assert_eq!(ran.code, 1, "{given}");
        assert!(
            ran.err
                .contains("not one of this workspace's scratch trees"),
            "{}",
            ran.err
        );
    }
    assert_eq!(tool(&world, "u2", &["rm", utf8(&path)?])?.code, 1);
    assert!(path.exists());

    let removed = tool(&world, "u1", &["rm", utf8(&path)?])?;

    assert_eq!(
        (removed.code, removed.out),
        (0, format!("removed {}", path.display()))
    );
    assert!(!path.exists());
    assert!(!git(&bare(&world), &["worktree", "list"])?.contains(utf8(&path)?));

    Ok(())
}

#[test]
fn a_workspace_holds_five_trees_at_most() -> Res<()> {
    let world = world()?;
    let paths: std::collections::BTreeSet<PathBuf> =
        (0..5).map(|_| made(&world, "u2")).collect::<Res<_>>()?;
    let over = tool(&world, "u2", &["app", "main"])?;

    assert_eq!(paths.len(), 5);
    assert_eq!(over.code, 1);
    assert!(over.err.contains("scratch trees exist"), "{}", over.err);

    Ok(())
}

#[test]
fn a_symlink_cannot_point_rm_elsewhere() -> Res<()> {
    let world = world()?;
    let real = made(&world, "u1")?;
    let link = scratch(&world, "u1").join("link");

    std::os::unix::fs::symlink(tree(&world, "u2"), &link)?;

    assert_eq!(tool(&world, "u1", &["rm", utf8(&link)?])?.code, 1);
    assert!(tree(&world, "u2").exists());
    std::fs::remove_file(&link)?;
    assert_eq!(tool(&world, "u1", &["rm", utf8(&real)?])?.code, 0);

    Ok(())
}

#[test]
fn a_symlinked_scratch_folder_is_never_trusted() -> Res<()> {
    let world = world()?;
    let victim = made(&world, "u1")?;
    let folder = scratch(&world, "u1");
    let moved = world.root.with_file_name("moved-scratch");

    std::fs::rename(&folder, &moved)?;
    std::os::unix::fs::symlink(world.root.join("u1"), &folder)?;

    assert!(
        tool(&world, "u1", &["app", "main"])?
            .err
            .contains("not a plain folder")
    );
    assert_eq!(tool(&world, "u1", &["ls"])?.out, "");
    assert_eq!(
        tool(&world, "u1", &["rm", utf8(&tree(&world, "u1"))?])?.code,
        1
    );
    assert!(tree(&world, "u1").exists());

    std::fs::remove_file(&folder)?;
    std::fs::rename(&moved, &folder)?;
    assert_eq!(tool(&world, "u1", &["rm", utf8(&victim)?])?.code, 0);

    Ok(())
}

#[test]
fn usage_and_unbound_runs_are_worded_here() -> Res<()> {
    let world = world()?;
    let table: [(&[&str], &str); 3] = [
        (
            &[],
            "overbridge: usage: overbridge scratch-tree <repo> <rev> | ls | rm <path>",
        ),
        (
            &["a", "b", "c"],
            "overbridge: usage: overbridge scratch-tree <repo> <rev> | ls | rm <path>",
        ),
        (
            &["rm"],
            "overbridge: usage: overbridge scratch-tree <repo> <rev> | ls | rm <path>",
        ),
    ];

    for (words, wanted) in table {
        assert_eq!(tool(&world, "u1", words)?.err, wanted, "{words:?}");
    }
    let unbound = drive(&world, None, Path::new("."), &["scratch-tree", "ls"])?;

    assert_eq!(
        (unbound.code, unbound.err.as_str()),
        (
            1,
            "overbridge: not inside a workspace. Either cd into one or pass --ws <name>"
        )
    );

    Ok(())
}
