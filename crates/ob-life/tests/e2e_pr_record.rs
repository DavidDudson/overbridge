//! `pr [repo]` over worlds built from `golden/pr-record/*.world.json`, compared with what the removed TypeScript `recordPr` printed and left in `state.json`.
//!
//! `gh` is a script on `PATH` that answers `pr view <branch> --json number` from the world's table: the process boundary.

mod common;

use std::os::unix::fs::PermissionsExt as _;
use std::path::Path;
use std::process::Command;

use common::{Res, World, drive, golden_dir, world};
use ob_mux::exec::{Exec, Outcome};
use ob_mux::tmux::{Client, Options};
use pretty_assertions::assert_eq;
use serde_json::Value;

/// `pr` never touches tmux.
struct NoTmux;

impl Exec for NoTmux {
    fn run(&self, _cmd: &[String]) -> Outcome {
        Outcome::failure("")
    }
}

fn mux() -> Client<NoTmux> {
    Client::new(NoTmux, Options::default())
}

fn text(value: &Value) -> Res<&str> {
    value.as_str().ok_or_else(|| "a string".into())
}

fn writeln_gh(script: &mut String, branch: &str, number: &Value) {
    use std::fmt::Write as _;

    let wrote = writeln!(
        script,
        "  'pr view {branch} --json number') echo '{{\"number\":{number}}}';;"
    );
    assert!(wrote.is_ok(), "script line for {branch}");
}

/// Replace the fixture's `state.json`, the catalogs, the worktree heads and the fake `gh` with the world's.
fn build(world: &World, spec: &Value, bin: &Path) -> Res<()> {
    let root = &world.root;
    let meta = root.join(".overbridge");
    std::fs::write(
        meta.join("state.json"),
        format!("{}\n", serde_json::to_string_pretty(&spec["state"])?),
    )?;
    for entry in std::fs::read_dir(root)? {
        let path = entry?.path();
        let hidden = path
            .file_name()
            .is_some_and(|name| name.to_string_lossy().starts_with('.'));

        if path.is_dir() && !hidden && path.join("app").exists() {
            std::fs::remove_dir_all(&path)?;
        }
    }
    for (repo, catalog) in spec["catalogJson"].as_object().ok_or("catalogs")? {
        let bare = root.join(".bare").join(format!("{repo}.git"));
        std::fs::create_dir_all(&bare)?;
        std::fs::write(bare.join("gh-stack"), text(catalog)?)?;
    }
    for (key, branch) in spec["heads"].as_object().ok_or("heads")? {
        let tree = root.join(key);
        std::fs::create_dir_all(&tree)?;
        let made = Command::new("git")
            .arg("-C")
            .arg(&tree)
            .args(["init", "-q", "-b", text(branch)?])
            .output()?;
        assert!(made.status.success(), "git init {key}");
    }
    let mut script = String::from("#!/bin/sh\ncase \"$*\" in\n");
    for (branch, number) in spec["prs"].as_object().ok_or("prs")? {
        writeln_gh(&mut script, branch, number);
    }
    script.push_str("  *) echo 'no pull requests found' >&2; exit 1;;\nesac\n");
    std::fs::create_dir_all(bin)?;
    let gh = bin.join("gh");
    std::fs::write(&gh, script)?;
    std::fs::set_permissions(&gh, std::fs::Permissions::from_mode(0o755))?;

    Ok(())
}

#[test]
fn every_case_prints_and_writes_what_the_golden_says() -> Res<()> {
    let dir = golden_dir().join("pr-record");
    let mut names: Vec<String> = std::fs::read_dir(&dir)?
        .filter_map(Result::ok)
        .filter_map(|entry| {
            entry
                .file_name()
                .to_string_lossy()
                .strip_suffix(".world.json")
                .map(str::to_owned)
        })
        .collect();
    names.sort();
    assert_eq!(names.len(), 21, "the recorded cases");

    for name in &names {
        let spec: Value = serde_json::from_str(&std::fs::read_to_string(
            dir.join(format!("{name}.world.json")),
        )?)?;
        let sandbox = tempfile::tempdir()?;
        let bin = sandbox.path().join("bin");
        let world = world("")?;
        build(&world, &spec, &bin)?;
        let path = format!(
            "{}:{}",
            bin.display(),
            std::env::var("PATH").unwrap_or_default()
        );
        let mut words = vec!["pr".to_owned()];
        words.extend(
            spec["args"]
                .as_array()
                .ok_or("args")?
                .iter()
                .map(|word| text(word).map(str::to_owned))
                .collect::<Res<Vec<_>>>()?,
        );
        if !words.iter().any(|word| word == "--ws") {
            words.extend(["--ws".to_owned(), text(&spec["ws"])?.to_owned()]);
        }
        let ran = drive(&world, None, &words, &mux(), &[("PATH", path.as_str())])?;
        let after = std::fs::read_to_string(world.root.join(".overbridge/state.json"))?;
        let golden = std::fs::read_to_string(dir.join(format!("{name}.out")))?;
        let (head, state) = golden.split_once("--- state\n").ok_or("state section")?;
        let (head, _out) = head.split_once("--- out\n").ok_or("out section")?;
        let (code, err) = head.split_once("\n--- err\n").ok_or("err section")?;

        assert_eq!(
            (
                format!("exit {}", ran.code),
                ran.err.as_str(),
                after.as_str()
            ),
            (code.to_owned(), err.trim(), state),
            "{name}"
        );
        assert_eq!(ran.out, "", "{name}");
    }

    Ok(())
}

#[test]
fn a_found_pr_runs_the_post_pr_hooks_with_the_claim() -> Res<()> {
    let world = world("")?;
    let sandbox = tempfile::tempdir()?;
    let bin = sandbox.path().join("bin");
    let spec: Value = serde_json::from_str(
        r#"{"state":{"version":1,"workspaces":{"w1":{"repos":{"app":{"branch":"feat/x"}}}}},"catalogJson":{},"heads":{"w1/app":"feat/x"},"prs":{"feat/x":7}}"#,
    )?;
    build(&world, &spec, &bin)?;
    let hook = world.root.join("hook.out");
    std::fs::write(
        world.root.join("config.yml"),
        format!(
            "defaults:\n  hooks:\n    post-pr:\n      - 'echo \"$OVERBRIDGE_NAME $OVERBRIDGE_REPO $OVERBRIDGE_BRANCH $OVERBRIDGE_PR\" > {}'\n",
            hook.display()
        ),
    )?;
    let path = format!(
        "{}:{}",
        bin.display(),
        std::env::var("PATH").unwrap_or_default()
    );
    let words = ["pr", "app", "--ws", "w1"].map(str::to_owned);
    let ran = drive(&world, None, &words, &mux(), &[("PATH", path.as_str())])?;

    assert_eq!(ran.code, 0, "{}", ran.err);
    assert!(hook.exists(), "hook did not run: {}", ran.err);
    assert_eq!(std::fs::read_to_string(hook)?, "w1 app feat/x 7\n");

    Ok(())
}

/// Run `pr` on `state` with a `gh` whose PRs all hold the hint; what it printed and which PR bodies it wrote.
fn cleaned(state: &str, catalog: &str) -> Res<(String, String)> {
    let world = world("")?;
    let sandbox = tempfile::tempdir()?;
    let bin = sandbox.path().join("bin");
    let spec: Value = serde_json::from_str(&format!(
        r#"{{"state":{state},"catalogJson":{catalog},"heads":{{"w1/app":"feat/x"}},"prs":{{}}}}"#
    ))?;
    build(&world, &spec, &bin)?;
    let sent = sandbox.path().join("sent");
    std::fs::write(&sent, "")?;
    std::fs::write(
        bin.join("gh"),
        format!(
            "#!/bin/sh\ncase \"$*\" in\n  'pr view feat/x --json number') echo '{{\"number\":7}}';;\n  'api repos/{{owner}}/{{repo}}/pulls/'*' --jq '*) printf 'hint: if you need to wait for review\\n  - Event subscriptions are in preview and may not be enabled for your account.\\nThe body\\n';;\n  'api -X PATCH '*) echo \"$4 $6\" >> '{}';;\n  *) exit 1;;\nesac\n",
            sent.display()
        ),
    )?;
    let path = format!(
        "{}:{}",
        bin.display(),
        std::env::var("PATH").unwrap_or_default()
    );
    let words = ["pr", "--ws", "w1"].map(str::to_owned);
    let ran = drive(&world, None, &words, &mux(), &[("PATH", path.as_str())])?;

    Ok((ran.err, std::fs::read_to_string(sent)?))
}

#[test]
fn a_found_pr_has_the_gh_agent_hint_taken_out_of_its_body() -> Res<()> {
    let state = r#"{"version":1,"workspaces":{"w1":{"repos":{"app":{"branch":"feat/x"}}}}}"#;

    let (err, sent) = cleaned(state, "{}")?;

    assert_eq!(sent, "repos/{owner}/{repo}/pulls/7 body=The body\n");
    assert_eq!(
        err,
        "w1/app feat/x: PR #7\nremoved gh's agent hint from the body of PR #7"
    );

    Ok(())
}

#[test]
fn every_layer_of_a_stack_is_cleaned() -> Res<()> {
    let state = r#"{"version":1,"workspaces":{"w1":{"repos":{"app":{"branch":"feat/x"}}}}}"#;
    let catalog = r#"{"app":"{\"stacks\":[{\"trunk\":{\"branch\":\"main\"},\"branches\":[{\"branch\":\"feat/low\",\"pullRequest\":{\"number\":6}},{\"branch\":\"feat/x\",\"pullRequest\":{\"number\":7}}]}]}"}"#;

    let (_err, sent) = cleaned(state, catalog)?;

    assert_eq!(
        sent,
        "repos/{owner}/{repo}/pulls/6 body=The body\nrepos/{owner}/{repo}/pulls/7 body=The body\n"
    );

    Ok(())
}

#[test]
fn a_review_workspace_writes_no_body() -> Res<()> {
    let state = r#"{"version":1,"workspaces":{"w1":{"review":{"pr":7},"repos":{"app":{"branch":"feat/x"}}}}}"#;

    let (_err, sent) = cleaned(state, "{}")?;

    assert_eq!(sent, "");

    Ok(())
}
