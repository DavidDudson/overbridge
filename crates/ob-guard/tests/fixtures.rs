//! Every case in `proto/fixtures/guard` gets the same verdict from the rules, Bash included.
//!
//! The verdict is the block reason or the advice text, and for a per-item `gh` read the record the call leaves in the nudge store.

use std::path::Path;

use ob_guard::config::Deny;
use ob_guard::gh_nudge::Nudge;
use ob_guard::{Ctx, GhNudge, NativeMode, Setting, Verdict, check};
use ob_proto::hook;
use ob_testkit::{fixture, read_json};
use rstest::rstest;
use serde_json::Value;

const WORDS: ob_shellview::Vocabulary = ob_provider_all::PROVIDERS.vocabulary();

fn strings(value: Option<&Value>) -> Vec<String> {
    value
        .and_then(Value::as_array)
        .map_or_else(Vec::new, |list| {
            list.iter()
                .filter_map(Value::as_str)
                .map(str::to_owned)
                .collect()
        })
}

fn ctx_of(ctx_json: &Value, store_dir: &Path) -> Ctx {
    let text = |key: &str| {
        ctx_json
            .get(key)
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_owned()
    };
    let extra = ctx_json.get("extra");
    let deny = extra
        .and_then(|err| err.get("deny"))
        .and_then(Value::as_array)
        .map_or_else(Vec::new, |list| {
            list.iter()
                .map(|dep| Deny {
                    regex: text_of(dep, "regex"),
                    flags: text_of(dep, "flags"),
                    reason: text_of(dep, "reason"),
                })
                .collect()
        });
    let native = match ctx_json
        .get("native")
        .and_then(|name| name.get("mode"))
        .and_then(Value::as_str)
    {
        Some("nudge") => NativeMode::Nudge,
        Some("ban") => NativeMode::Ban,
        _ => NativeMode::Off,
    };

    Ctx {
        next_major: ctx_json
            .get("nextMajor")
            .and_then(Value::as_bool)
            .unwrap_or(false),
        root: text("root").into(),
        ws: text("ws"),
        home: text("home").into(),
        local: ob_guard::local_dirs::LocalAccess::default(),
        read_paths: strings(extra.and_then(|err| err.get("readPaths"))),
        read_root_config: extra
            .and_then(|err| err.get("readRootConfig"))
            .and_then(Value::as_bool),
        setting: Setting::from(
            ctx_json
                .get("review")
                .and_then(Value::as_bool)
                .unwrap_or(false),
        ),
        deny,
        bot_reviewers: ob_provider_copilot::PROVIDER.facts.bot_reviewers.to_vec(),
        require_check: strings(extra.and_then(|err| err.get("requireCheck"))),
        require_check_scripts: strings(extra.and_then(|err| err.get("requireCheckScripts"))),
        check_call_ms: ctx_json.get("checkCallMs").and_then(Value::as_u64),
        check_wake: ctx_json
            .get("checkWake")
            .and_then(Value::as_bool)
            .unwrap_or(false),
        repos: ctx_json.get("repos").map(|rule| strings(Some(rule))),
        native,
        native_allow: strings(ctx_json.get("native").and_then(|name| name.get("allow"))),
        native_loaded: ctx_json
            .get("native")
            .and_then(|name| name.get("loaded"))
            .and_then(Value::as_bool)
            .unwrap_or(false),
        gh_direct: ctx_json
            .get("nextMajor")
            .and_then(Value::as_bool)
            .unwrap_or(false)
            .into(),
        gh_nudge: ctx_json.get("ghNudge").map_or(GhNudge::Off, |nudge| {
            GhNudge::Record(Nudge {
                dir: store_dir.to_path_buf(),
                window_ms: nudge
                    .get("windowMs")
                    .and_then(Value::as_u64)
                    .unwrap_or_default(),
                now_ms: nudge.get("now").and_then(Value::as_u64).unwrap_or_default(),
            })
        }),
        ship_ask: ctx_json.get("shipAsk").and_then(|ask| match ask.as_str() {
            Some("direct") => Some(ob_guard::ship_ask::SHIP_DIRECT_REASON),
            _ => ask
                .as_bool()
                .unwrap_or(false)
                .then_some(ob_guard::ship_ask::SHIP_ASK_REASON),
        }),
        browser_mcp: extra
            .and_then(|err| err.get("browserMcp"))
            .and_then(Value::as_bool)
            .unwrap_or(false)
            .into(),
    }
}

fn text_of(value: &Value, key: &str) -> String {
    value
        .get(key)
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_owned()
}

fn expected_verdict(case: &Value, name: &str) -> Result<Verdict, String> {
    let expect = case.get("expect");
    let text = |key: &str| {
        expect
            .and_then(|found| found.get(key))
            .and_then(Value::as_str)
            .map(str::to_owned)
            .ok_or_else(|| format!("{name}: expect.{key} is not a string"))
    };

    match expect
        .and_then(|found| found.get("verdict"))
        .and_then(Value::as_str)
    {
        Some("allow") => Ok(Verdict::Allow),
        Some("nudge") => text("context").map(Verdict::Advice),
        Some("block") => text("reason").map(Verdict::Block),
        other => Err(format!("{name}: unexpected verdict {other:?}")),
    }
}

/// `seeded` is what the record held before the call.
fn store_mismatch(case: &Value, file: &Path, seeded: Option<&str>, name: &str) -> Option<String> {
    let after = std::fs::read_to_string(file).ok();
    let have: Option<Value> = after
        .as_deref()
        .map(|tail| serde_json::from_str(tail).unwrap_or(Value::Null));
    let want_store = match case.get("store") {
        None | Some(Value::Null) => {
            seeded.map(|tail| serde_json::from_str(tail).unwrap_or(Value::Null))
        }
        Some(value) => Some(value.clone()),
    };

    (have != want_store).then(|| format!("{name}: store want {want_store:?}, got {have:?}"))
}

#[test]
fn replays_the_typescript_verdicts() {
    let mut judged = 0;
    let mut stored = 0;
    let mut wrong = Vec::new();

    for entry in std::fs::read_dir(fixture("guard")).unwrap() {
        let case = read_json(&entry.unwrap().path()).unwrap();
        let name = case["name"].as_str().unwrap_or_default().to_owned();
        let input: hook::Input = serde_json::from_value(case["input"].clone()).unwrap();
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("ws1.json");
        let seeded = case["ctx"]["ghNudge"].get("store").map(Value::to_string);

        if let Some(text) = &seeded {
            std::fs::write(&file, text).unwrap();
        }

        let got = check(&input, &ctx_of(&case["ctx"], dir.path()), WORDS);
        let want = expected_verdict(&case, &name);

        judged += 1;

        match want {
            Ok(want) if got == want => {}
            Ok(want) => wrong.push(format!("{name}: want {want:?}, got {got:?}")),
            Err(problem) => wrong.push(problem),
        }

        if case.get("store").is_some() {
            stored += 1;
            wrong.extend(store_mismatch(&case, &file, seeded.as_deref(), &name));
        }
    }

    assert!(judged >= 100, "judged {judged} cases");
    assert!(stored >= 10, "only {stored} cases check the gh-read record");
    assert!(
        wrong.is_empty(),
        "{} of {judged} differ:\n{}",
        wrong.len(),
        wrong.join("\n")
    );
}

fn refused(command: &str) -> Result<bool, Box<dyn std::error::Error>> {
    let input: hook::Input = serde_json::from_value(serde_json::json!({
        "hook_event_name": "PreToolUse",
        "cwd": "/w/ws1/app",
        "tool_name": "Bash",
        "tool_input": { "command": command }
    }))?;
    let ctx = serde_json::json!({ "root": "/w", "ws": "ws1", "home": "/home/u" });
    let dir = tempfile::tempdir()?;

    Ok(matches!(
        check(&input, &ctx_of(&ctx, dir.path()), WORDS),
        Verdict::Block(_)
    ))
}

#[rstest]
#[case::off("none", true)]
#[case::drafted("proposal", true)]
#[case::on("all", false)]
fn comments_mode_decides_a_comment(#[case] mode: &str, #[case] block: bool) {
    let root = tempfile::tempdir().unwrap();
    let path = root.path().to_str().unwrap();
    std::fs::write(
        root.path().join("config.yml"),
        format!("version: 1\ndefaults:\n  comments: {{ mode: {mode} }}\n"),
    )
    .unwrap();
    let input: hook::Input = serde_json::from_value(serde_json::json!({
        "hook_event_name": "PreToolUse",
        "cwd": format!("{path}/ws1/app"),
        "tool_name": "Bash",
        "tool_input": { "command": "gh pr comment 5 -b hi" }
    }))
    .unwrap();
    let ctx = serde_json::json!({ "root": path, "ws": "ws1", "home": "/home/u" });

    let verdict = check(&input, &ctx_of(&ctx, root.path()), WORDS);

    assert_eq!(matches!(verdict, Verdict::Block(_)), block);
}

#[rstest]
#[case::merge("gh pr merge 5 --squash", "pending", true)]
#[case::disarm("gh pr merge 5 --disable-auto", "pending", false)]
#[case::decided("gh pr merge 5 --squash", "approved", false)]
fn a_waiting_draft_holds_a_merge(#[case] command: &str, #[case] status: &str, #[case] block: bool) {
    let root = tempfile::tempdir().unwrap();
    let path = root.path().to_str().unwrap();
    std::fs::create_dir_all(root.path().join(".overbridge/propose")).unwrap();
    std::fs::write(
        root.path().join(".overbridge/propose/ws1.json"),
        serde_json::json!({"proposals": [{"status": status, "file": "o/r#5", "reply": {"holds":true}}]})
            .to_string(),
    )
    .unwrap();
    let input: hook::Input = serde_json::from_value(serde_json::json!({
        "hook_event_name": "PreToolUse",
        "cwd": format!("{path}/ws1/app"),
        "tool_name": "Bash",
        "tool_input": { "command": command }
    }))
    .unwrap();
    let ctx = serde_json::json!({ "root": path, "ws": "ws1", "home": "/home/u" });

    let verdict = check(&input, &ctx_of(&ctx, root.path()), WORDS);

    assert_eq!(
        matches!(&verdict, Verdict::Block(why) if why == ob_fs::DRAFT_HOLD),
        block,
        "{verdict:?}"
    );
}

#[rstest]
#[case::named_repo("Bash", serde_json::json!({ "command": "gh pr comment 5 -R o/quiet -b hi" }), true)]
#[case::other_repo("Bash", serde_json::json!({ "command": "gh pr comment 5 -R o/loud -b hi" }), false)]
#[case::env_repo("Bash", serde_json::json!({ "command": "GH_REPO=o/quiet gh pr comment 5 -b hi" }), true)]
#[case::host_repo("Bash", serde_json::json!({ "command": "gh pr comment 5 -R github.com/o/quiet -b hi" }), true)]
#[case::mcp_resolve("mcp__github__resolve_review_thread", serde_json::json!({ "owner": "o", "repo": "quiet" }), false)]
#[case::mcp_comment("mcp__github__add_issue_comment", serde_json::json!({ "owner": "o", "repo": "quiet" }), true)]
#[case::mcp_read("mcp__github__get_issue_comments", serde_json::json!({ "owner": "o", "repo": "quiet" }), false)]
fn a_repo_set_to_none_takes_no_comment(
    #[case] tool: &str,
    #[case] tool_input: Value,
    #[case] block: bool,
) {
    let root = tempfile::tempdir().unwrap();
    let path = root.path().to_str().unwrap();
    std::fs::write(
        root.path().join("config.yml"),
        "version: 1\nrepos:\n  quiet:\n    comments: { mode: none }\n",
    )
    .unwrap();
    std::fs::write(
        root.path().join("repos.toml"),
        "[repos.quiet]\nurl = 'git@github.com:o/quiet.git'\n",
    )
    .unwrap();
    let input: hook::Input = serde_json::from_value(serde_json::json!({
        "hook_event_name": "PreToolUse",
        "cwd": format!("{path}/ws1/app"),
        "tool_name": tool,
        "tool_input": tool_input
    }))
    .unwrap();
    let ctx = serde_json::json!({ "root": path, "ws": "ws1", "home": "/home/u" });

    let verdict = check(&input, &ctx_of(&ctx, root.path()), WORDS);

    assert_eq!(matches!(verdict, Verdict::Block(_)), block, "{verdict:?}");
}

#[rstest]
#[case::file("ln -s ../../docs/x config/links/x", false)]
#[case::file_climbs_out("ln -s ../../../../ws2/x config/links/x", true)]
#[case::from_the_link_not_the_cwd("ln -s ../../ws2/x y", true)]
#[case::into_a_folder("ln -sf ../../docs/x config/links", false)]
#[case::into_a_folder_climbs_out("ln -s ../../../../ws2/x config/links/", true)]
#[case::target_directory("ln -s -t config/links ../../docs/x", false)]
#[case::no_target_directory("ln -sT ../../../docs config/links", true)]
#[case::through_a_folder_link("ln -s ../ws2/x up/x", true)]
#[case::link_outside("ln -s x ../../ws2/x", true)]
#[case::absolute_target("ln -s ROOT/ws2/x config/links/x", true)]
#[case::hard_link("ln ../../docs/x config/links/x", true)]
#[case::relative_flag("ln -sr ../../docs/x config/links/x", true)]
#[case::after_cd("cd config && ln -s ../../docs/x links/x", false)]
#[case::after_mkdir("mkdir -p new/links && ln -s ../../docs/x new/links/x", false)]
#[case::after_another_command("ln -s .. new && ln -s ../../docs/x new/links/x", true)]
#[case::after_a_piped_command("mkdir a | ln -s .. new && ln -s ../../docs/x new/links/x", true)]
#[case::abbreviated_flag("ln -s --rel ../../ws2/x config/links/x", true)]
#[case::wrapper_in_shell("overbridge shell app -- env -C .. ln -s ../../ws2/x config/y", true)]
#[case::shell_dir_attached(
    "overbridge shell app --dir=config/links -- ln -s ../../docs/x x",
    false
)]
#[case::shell_dir_attached_climbs_out(
    "overbridge shell app --dir=.. -- ln -s ../../ws2/x app/y",
    true
)]
#[case::request_cwd_attached(
    "overbridge request --why new --cwd=config/links -- ln -s ../../docs/x x",
    false
)]
#[case::replaces_a_home_link("ln -sfn ../../ws2 ~/ws1/app/up", true)]
#[case::abbreviated_symbolic("ln --symb ../../../ws2/x config/y", true)]
#[case::attached_suffix("ln -s --suffix=.bak ../../../ws2/x config/y", true)]
#[case::ln_by_path("/bin/ln -s ../../../ws2/x config/y", true)]
#[case::quoted_ln_in_shell("overbridge shell app -- 'ln' -s ../../../ws2/x config/y", true)]
#[case::quoted_dir_value("overbridge shell app --dir='..' -- ln -s ../../ws2/x app/y", true)]
#[case::shell_dir(
    "overbridge shell app --dir config/links -- ln -s ../../docs/x x",
    false
)]
#[case::shell_dir_climbs_out("overbridge shell app --dir config -- ln -s ../../../ws2/x x", true)]
#[case::request(
    "overbridge request --why new -- ln -s ../../docs/x config/links/x",
    false
)]
#[case::request_cwd(
    "overbridge request --why new --cwd config/links -- ln -s ../../docs/x x",
    false
)]
#[case::request_climbs_out(
    "overbridge request --why new -- ln -s ../../../../ws2/x config/links/x",
    true
)]
fn a_link_target_is_read_from_the_links_folder(#[case] command: &str, #[case] block: bool) {
    let root = tempfile::tempdir().unwrap();
    let path = root.path().to_str().unwrap();
    let app = root.path().join("ws1/app");
    std::fs::create_dir_all(app.join("config/links")).unwrap();
    std::os::unix::fs::symlink("..", app.join("up")).unwrap();
    let input: hook::Input = serde_json::from_value(serde_json::json!({
        "hook_event_name": "PreToolUse",
        "cwd": app,
        "tool_name": "Bash",
        "tool_input": { "command": command.replace("ROOT", path) }
    }))
    .unwrap();
    let ctx = serde_json::json!({ "root": path, "ws": "ws1", "home": path });

    let verdict = check(&input, &ctx_of(&ctx, root.path()), WORDS);

    assert_eq!(matches!(verdict, Verdict::Block(_)), block, "{verdict:?}");
}

#[rstest]
#[case::comment_quote("ls # it's\ncat /w/ws2/x\n# '", true)]
#[case::quoted_redirect("ls > \"sub dir/../../../ws2/x\"", true)]
#[case::quoted_redirect_inside("ls > \"sub dir/x\"", false)]
#[case::pushd("pushd .. && cat ../x", true)]
#[case::redirected_cd("cd .. >/dev/null 2>&1 && cat ../x", true)]
#[case::subshell_cd("(cd .. && cat ../x)", true)]
#[case::subshell_cd_restores("(cd /tmp) && cat ../x", false)]
#[case::attached_value("grep -f../../ws2/list x", true)]
#[case::attached_root("grep -f/w/ws2/list x", true)]
#[case::attached_delimiter("cut -d/ -f1 x", false)]
#[case::attached_climbing("grep -fapp/../../../ws2/list x", true)]
#[case::continued_comment("ls \\\n# it's\ncat /w/ws2/x\n# '", true)]
#[case::parameter_hash("true ${x:- #\"\\\n\"}; cat /w/ws2/x #\"", true)]
#[case::cd_substitution("cd $(pwd)/../.. && cat ws2/x", true)]
#[case::quoted_git_dir("git -C \"a b\" switch main", true)]
#[case::gh_repo_flag("gh -R o/r pr checkout 5", true)]
#[case::gh_repo_after_group("gh pr -R o/r checkout 5", true)]
#[case::env_wrapper("env overbridge rm ws2", true)]
#[case::many_assignments(
    "env A=1 B=1 C=1 D=1 E=1 F=1 G=1 H=1 I=1 J=1 K=1 L=1 M=1 N=1 O=1 P=1 Q=1 R=1 S=1 T=1 U=1 V=1 W=1 X=1 Y=1 Z=1 true",
    false
)]
#[case::env_assignment("env X=1 nohup overbridge rm ws2", true)]
#[case::comment_is_no_command("ls # see git log", false)]
fn audit_gaps(#[case] command: &str, #[case] block: bool) {
    assert_eq!(refused(command).unwrap(), block, "{command}");
}
