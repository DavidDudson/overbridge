//! `pr [repo]` over `golden/pr-record/*.world.json` worlds, compared with each world's recorded output and `state.json`.
//!
//! The process boundary is a `gh` script on `PATH` answering `pr view <branch> --json number` from the world's table.

mod common;
mod exe;

use std::path::Path;
use std::process::Command;

use common::{Res, World, drive, golden_dir, world};
use pretty_assertions::assert_eq;
use serde_json::Value;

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
    exe::write(&gh, script)?;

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
        let ran = drive(&world, None, &words, &[("PATH", path.as_str())])?;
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
    let ran = drive(&world, None, &words, &[("PATH", path.as_str())])?;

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
    let ran = drive(&world, None, &words, &[("PATH", path.as_str())])?;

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

/// Run `pr` twice on a stack with layers for issues 5 (`docs`), 7 (`bug`) and none, with `author`'s open PRs.
/// The stdout of the first run, and the writes of both.
fn labelled(author: &str) -> Res<(String, String)> {
    let world = world("start")?;
    let sandbox = tempfile::tempdir()?;
    let bin = sandbox.path().join("bin");
    let catalog = serde_json::json!({"stacks": [{"trunk": {"branch": "main"}, "branches": [
        {"branch": "5-docs", "pullRequest": {"number": 5}},
        {"branch": "chore/none", "pullRequest": {"number": 9}},
        {"branch": "7-bug", "pullRequest": {"number": 7}},
        {"branch": "8-unread", "pullRequest": {"number": 8}},
    ]}]});
    let spec = serde_json::json!({
        "state": {"version": 1, "workspaces": {"w1": {"repos": {"app": {"branch": "7-bug"}}}}},
        "catalogJson": {"app": catalog.to_string()},
        "heads": {"w1/app": "7-bug"},
        "prs": {},
    });
    build(&world, &spec, &bin)?;
    std::fs::write(
        world.root.join("config.yml"),
        "pr-label-rules:\n  - { labels: [Bug], add: [triage, Keep] }\n  - { labels: [docs], add: [writing] }\n  - { fields: { Team: [payments] }, add: [pay] }\n",
    )?;
    let sent = sandbox.path().join("sent");
    std::fs::write(&sent, "")?;
    let issue = |label: &str| {
        format!(r#"echo '{{"labels":[{{"name":"{label}"}}],"issue_field_values":[{{}}]}}'"#)
    };
    exe::write(
        &bin.join("gh"),
        format!(
            "#!/bin/sh\ncase \"$*\" in\n  'pr view 7-bug --json number') echo '{{\"number\":7}}';;\n  'api repos/o/r/issues/5') {};;\n  'api repos/o/r/issues/5/issue-field-values') echo '[{{\"issue_field_name\":\"Team\",\"single_select_option\":{{\"name\":\"Payments\"}}}}]';;\n  'api repos/o/r/issues/7') {};;\n  'api repos/o/r/issues/7/issue-field-values') echo '[]';;\n  'api repos/o/r/issues/8') {};;\n  'api user --jq .login') echo me;;\n  'api repos/{{owner}}/{{repo}}/pulls/'*' --jq {{author'*) echo '{{\"author\":\"{author}\",\"state\":\"open\",\"labels\":[\"keep\"]}}';;\n  'api -X POST '*) shift 3; echo \"$*\" >> '{}';;\n  *) exit 1;;\nesac\n",
            issue("docs"),
            issue("bug"),
            issue("bug"),
            sent.display()
        ),
    )?;
    let path = format!(
        "{}:{}",
        bin.display(),
        std::env::var("PATH").unwrap_or_default()
    );
    let words = ["pr", "--ws", "w1"].map(str::to_owned);
    let ran = drive(&world, None, &words, &[("PATH", path.as_str())])?;
    drive(&world, None, &words, &[("PATH", path.as_str())])?;

    Ok((ran.out, std::fs::read_to_string(sent)?))
}

#[test]
fn each_layer_gets_the_labels_its_own_item_earns_once() -> Res<()> {
    let (out, sent) = labelled("me")?;

    assert_eq!(
        sent,
        "repos/{owner}/{repo}/issues/5/labels -f labels[]=writing -f labels[]=pay\nrepos/{owner}/{repo}/issues/7/labels -f labels[]=triage\n"
    );
    assert_eq!(
        out,
        "PR #5: pr-label-rules added writing, pay\nPR #7: pr-label-rules added triage\noverbridge: PR #8 not labelled: cannot read 8 from github. Run `overbridge pr app`"
    );

    Ok(())
}

#[test]
fn another_users_pr_is_not_labelled() -> Res<()> {
    let (_out, sent) = labelled("someone")?;

    assert_eq!(sent, "");

    Ok(())
}

const NO_PR: &str = "echo 'no pull requests found for branch \"feat/x\"' >&2; exit 1";
const LIMITED: &str = "echo 'GraphQL: API rate limit already exceeded' >&2; exit 1";

fn looked_up(recorded: Option<u64>, view: &str, rest: &str) -> Res<(i32, String, Option<Value>)> {
    let world = world("")?;
    let sandbox = tempfile::tempdir()?;
    let bin = sandbox.path().join("bin");
    let mut state: Value = serde_json::from_str(
        r#"{"version":1,"workspaces":{"w1":{"repos":{"app":{"branch":"feat/x"}}}}}"#,
    )?;
    if let Some(number) = recorded {
        state
            .pointer_mut("/workspaces/w1/repos/app")
            .and_then(Value::as_object_mut)
            .ok_or("the claim")?
            .insert("pr".to_owned(), Value::from(number));
    }
    let spec = serde_json::json!({"state": state, "catalogJson": {}, "heads": {"w1/app": "feat/x"}, "prs": {}});
    build(&world, &spec, &bin)?;
    std::fs::write(
        bin.join("gh"),
        format!(
            "#!/bin/sh\ncase \"$*\" in\n  'pr view feat/x --json number') {view};;\n  'api -X GET repos/{{owner}}/{{repo}}/pulls -F head={{owner}}:feat/x '*) {rest};;\n  *) exit 1;;\nesac\n"
        ),
    )?;
    let path = format!(
        "{}:{}",
        bin.display(),
        std::env::var("PATH").unwrap_or_default()
    );
    let words = ["pr", "--ws", "w1"].map(str::to_owned);
    let ran = drive(&world, None, &words, &[("PATH", path.as_str())])?;
    let after: Value = serde_json::from_str(&std::fs::read_to_string(
        world.root.join(".overbridge/state.json"),
    )?)?;

    Ok((
        ran.code,
        ran.err,
        after.pointer("/workspaces/w1/repos/app/pr").cloned(),
    ))
}

#[test]
fn a_lookup_records_clears_or_keeps_the_pr() -> Res<()> {
    let kept = "overbridge: could not look up the PR of app feat/x, so its record is unchanged: GraphQL: API rate limit already exceeded";
    let cases = [
        (Some(7), NO_PR, "exit 1", 0, "w1/app feat/x: no PR", None),
        (None, LIMITED, "echo 9", 0, "w1/app feat/x: PR #9", Some(9)),
        (
            Some(7),
            LIMITED,
            "echo 9",
            0,
            "w1/app feat/x: PR #9",
            Some(9),
        ),
        (None, LIMITED, "true", 0, "w1/app feat/x: no PR", None),
        (Some(7), LIMITED, "true", 1, kept, Some(7)),
        (Some(7), LIMITED, "exit 1", 1, kept, Some(7)),
        (None, LIMITED, "exit 1", 1, kept, None),
    ];

    for (recorded, view, rest, code, err, pr) in cases {
        let (ran, said, left) = looked_up(recorded, view, rest)?;

        assert_eq!(
            (ran, said.as_str(), left.and_then(|number| number.as_u64())),
            (code, err, pr),
            "{recorded:?} {view} / {rest}"
        );
    }

    Ok(())
}

#[test]
fn a_failed_lookup_keeps_its_claim_and_records_the_others() -> Res<()> {
    let world = world("")?;
    let sandbox = tempfile::tempdir()?;
    let bin = sandbox.path().join("bin");
    let spec: Value = serde_json::from_str(
        r#"{"state":{"version":1,"workspaces":{"w1":{"repos":{"app":{"branch":"feat/x","pr":7},"lib":{"branch":"feat/y"}}}}},"catalogJson":{},"heads":{"w1/app":"feat/x","w1/lib":"feat/y"},"prs":{}}"#,
    )?;
    build(&world, &spec, &bin)?;
    std::fs::write(
        bin.join("gh"),
        format!(
            "#!/bin/sh\ncase \"$*\" in\n  'pr view feat/x --json number') {LIMITED};;\n  'pr view feat/y --json number') echo '{{\"number\":9}}';;\n  *) exit 1;;\nesac\n"
        ),
    )?;
    let path = format!(
        "{}:{}",
        bin.display(),
        std::env::var("PATH").unwrap_or_default()
    );
    let words = ["pr", "--ws", "w1"].map(str::to_owned);
    let ran = drive(&world, None, &words, &[("PATH", path.as_str())])?;
    let after: Value = serde_json::from_str(&std::fs::read_to_string(
        world.root.join(".overbridge/state.json"),
    )?)?;

    assert_eq!(
        (
            ran.code,
            after.pointer("/workspaces/w1/repos/app/pr").cloned(),
            after.pointer("/workspaces/w1/repos/lib/pr").cloned(),
        ),
        (1, Some(Value::from(7)), Some(Value::from(9))),
        "{}",
        ran.err
    );

    Ok(())
}

#[test]
fn a_pr_created_through_overbridge_is_recorded() -> Res<()> {
    let world = world("")?;
    let sandbox = tempfile::tempdir()?;
    let bin = sandbox.path().join("bin");
    let spec: Value = serde_json::from_str(
        r#"{"state":{"version":1,"workspaces":{"w1":{"repos":{"app":{"branch":"feat/x"}}}}},"catalogJson":{},"heads":{"w1/app":"feat/x"},"prs":{}}"#,
    )?;
    build(&world, &spec, &bin)?;
    exe::write(
        &bin.join("gh"),
        "#!/bin/sh\ncase \"$*\" in\n  'pr create --fill') echo https://github.com/o/r/pull/7;;\n  'pr view feat/x --json number') echo '{\"number\":7}';;\n  *) exit 1;;\nesac\n",
    )?;
    let path = format!(
        "{}:{}",
        bin.display(),
        std::env::var("PATH").unwrap_or_default()
    );
    let words = ["gh", "pr", "create", "--in", "app", "--fill"].map(str::to_owned);
    let ran = drive(&world, Some("w1"), &words, &[("PATH", path.as_str())])?;
    let state: Value = serde_json::from_str(&std::fs::read_to_string(
        world.root.join(".overbridge/state.json"),
    )?)?;

    assert_eq!(
        (ran.code, ran.out.as_str()),
        (0, "https://github.com/o/r/pull/7"),
        "{}",
        ran.err
    );
    assert_eq!(state["workspaces"]["w1"]["repos"]["app"]["pr"], 7);

    Ok(())
}

#[test]
fn what_shipped_is_kept_on_the_claimed_layer() -> Res<()> {
    let world = world("")?;
    let sandbox = tempfile::tempdir()?;
    let bin = sandbox.path().join("bin");
    let spec: Value = serde_json::from_str(
        r#"{"state":{"version":1,"workspaces":{"w1":{"repos":{"app":{"branch":"feat/x"},"lib":{"branch":"feat/y"}}}}},"catalogJson":{},"heads":{"w1/app":"feat/x","w1/lib":"feat/y"},"prs":{}}"#,
    )?;
    build(&world, &spec, &bin)?;
    exe::write(&bin.join("gh"), "#!/bin/sh\necho '{\"number\":7}'\n")?;
    let path = format!(
        "{}:{}",
        bin.display(),
        std::env::var("PATH").unwrap_or_default()
    );
    let run = |words: &[&str]| {
        let words: Vec<String> = words.iter().map(|word| (*word).to_owned()).collect();

        drive(&world, None, &words, &[("PATH", path.as_str())])
    };

    let unnamed = run(&["pr", "--ws", "w1", "--shipped", "The list is cached."])?;
    let named = run(&[
        "pr",
        "app",
        "--ws",
        "w1",
        "--shipped",
        "The list is cached.",
    ])?;
    let record: Value = serde_json::from_str(&std::fs::read_to_string(
        world.root.join(".overbridge/outcomes/w1.json"),
    )?)?;

    assert_eq!(
        (unnamed.code, unnamed.err.as_str(), named.code),
        (1, "overbridge: --shipped needs a repo: name one", 0),
        "{}",
        named.err
    );
    assert_eq!(
        record["layers"]["app@feat/x"]["shipped"],
        "The list is cached."
    );
    assert_eq!(record["layers"]["lib@feat/y"], Value::Null);

    Ok(())
}
