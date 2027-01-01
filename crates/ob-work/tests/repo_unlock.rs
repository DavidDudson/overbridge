//! `repo unlock` over a real bare repo and linked worktrees: output against `tests/golden` (ages and root
//! normalised), and the effect on the lock file and workspace history.

mod common;

use ob_provider_github_actions_run::CI;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use common::{Res, World, utf8, world};
use ob_cli::Env;
use ob_work::{Exit, Io, run};
use pretty_assertions::assert_eq;

/// The bots the binaries link.
const BOTS: ob_prlist::Bots = ob_prlist::Bots(&[
    ob_provider_copilot_run::BOT,
    ob_provider_coderabbit_run::BOT,
]);

fn lock_path(world: &World) -> PathBuf {
    world.root.join(".bare/app.git/worktrees/u1/index.lock")
}

/// A lock file last touched `seconds` ago.
fn lock_aged(world: &World, seconds: u64) -> Res<()> {
    let file = std::fs::File::create(lock_path(world))?;

    file.set_modified(
        SystemTime::now()
            .checked_sub(Duration::from_secs(seconds))
            .ok_or("a time before the epoch")?,
    )?;

    Ok(())
}

/// What `repo <args>` prints (stderr then stdout, the root and ages normalised) after its exit code, as the golden files hold it.
fn shown(world: &World, name: Option<&str>, cwd: &str, args: &[&str]) -> Res<String> {
    let env = Env {
        root: world.root.clone(),
        cwd: world.root.join(cwd),
        name: name.map(str::to_owned),
        vocabulary: ob_provider_all::PROVIDERS.vocabulary(),
    };
    let mut words = vec!["repo".to_owned()];

    words.extend(args.iter().map(|arg| (*arg).to_owned()));
    let (mut out, mut err) = (Vec::new(), Vec::new());
    let now_ms = u64::try_from(SystemTime::now().duration_since(UNIX_EPOCH)?.as_millis())?;
    let exit = run(
        (&env, BOTS),
        &words,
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
    let Exit::Code(code) = exit else {
        return Ok("fallback".to_owned());
    };
    let text = format!("{}{}", String::from_utf8(err)?, String::from_utf8(out)?);
    let text = text.replace(utf8(&world.root)?, "<ROOT>");
    Ok(format!("code: {code}\n{}\n", blur_ages(&text).trim_end()))
}

/// Every `<digits>s old` as `Ns old`: the age of a lock depends on the clock.
fn blur_ages(text: &str) -> String {
    let mut out = String::new();
    let mut digits = String::new();

    for (index, ch) in text.char_indices() {
        if ch.is_ascii_digit() {
            digits.push(ch);
            continue;
        }
        let aged = ch == 's'
            && text
                .get(index..)
                .is_some_and(|rest| rest.starts_with("s old"));

        out.push_str(if aged && !digits.is_empty() {
            "N"
        } else {
            &digits
        });
        digits.clear();
        out.push(ch);
    }
    out.push_str(&digits);
    out
}

/// (golden, bound workspace, folder under the root, arguments, lock age in seconds)
type Case<'a> = (
    &'a str,
    Option<&'a str>,
    &'a str,
    &'a [&'a str],
    Option<u64>,
);

fn want(file: &str) -> Res<String> {
    Ok(std::fs::read_to_string(
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/golden")
            .join(file),
    )?)
}

#[test]
fn refusals_and_usage_print_what_typescript_printed() -> Res<()> {
    let cases: [Case<'_>; 8] = [
        ("young", Some("u1"), "u1/app", &["unlock"], Some(5)),
        ("none", Some("u1"), "u1/app", &["unlock"], None),
        (
            "notrepo",
            Some("u1"),
            "u1/app",
            &["unlock", "nope"],
            Some(120),
        ),
        (
            "usage",
            Some("u1"),
            "u1/app",
            &["unlock", "app", "/etc/passwd"],
            None,
        ),
        ("option", Some("u1"), "u1/app", &["unlock", "--bogus"], None),
        ("bound", Some("u1"), "u2/app", &["unlock"], None),
        ("outside", None, ".", &["unlock"], None),
        ("repousage", Some("u1"), "u1/app", &[], None),
    ];

    for (golden, name, cwd, args, age) in cases {
        let world = world()?;

        if let Some(seconds) = age {
            lock_aged(&world, seconds)?;
        }

        assert_eq!(
            shown(&world, name, cwd, args)?,
            want(&format!("repo-unlock-{golden}.txt"))?,
            "{golden}"
        );
        assert_eq!(
            lock_path(&world).exists(),
            age.is_some(),
            "{golden}: a refusal leaves the lock alone"
        );
    }

    Ok(())
}

#[test]
fn an_old_lock_is_removed_and_the_run_is_audited() -> Res<()> {
    let world = world()?;

    lock_aged(&world, 120)?;
    assert_eq!(
        shown(&world, Some("u1"), "u1/app", &["unlock"])?,
        want("repo-unlock-ok.txt")?
    );
    assert!(!lock_path(&world).exists());

    let history = std::fs::read_to_string(world.root.join(".overbridge/history/u1.jsonl"))?;
    let record: serde_json::Value =
        serde_json::from_str(history.lines().last().ok_or("empty history")?)?;

    assert_eq!(
        (
            record["kind"].as_str(),
            record["action"].as_str(),
            record["target"].as_str(),
            record["ok"].as_bool()
        ),
        (
            Some("audit"),
            Some("repo-unlock"),
            Some("app/index.lock"),
            Some(true)
        )
    );

    Ok(())
}

#[test]
fn a_refused_run_is_audited_with_the_reason() -> Res<()> {
    let world = world()?;

    lock_aged(&world, 5)?;
    shown(&world, Some("u1"), "u1/app", &["unlock"])?;
    let history = std::fs::read_to_string(world.root.join(".overbridge/history/u1.jsonl"))?;
    let record: serde_json::Value =
        serde_json::from_str(history.lines().last().ok_or("empty history")?)?;

    assert_eq!(record["ok"].as_bool(), Some(false));
    assert!(
        record["detail"]
            .as_str()
            .ok_or("no detail")?
            .contains("A git may still be running")
    );

    Ok(())
}

#[test]
fn a_live_git_in_the_worktree_blocks_the_unlock() -> Res<()> {
    let world = world()?;
    let mut child = Command::new("git")
        .args(["cat-file", "--batch"])
        .current_dir(world.root.join("u1/app"))
        .env("GIT_DIR", world.root.join(".bare/app.git"))
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::null())
        .spawn()?;

    lock_aged(&world, 120)?;
    let printed = shown(&world, Some("u1"), "u1/app", &["unlock"])?;

    child.kill()?;
    child.wait()?;

    assert!(
        printed.contains("git is running in this worktree (pid "),
        "{printed}"
    );
    assert!(lock_path(&world).exists());

    Ok(())
}
