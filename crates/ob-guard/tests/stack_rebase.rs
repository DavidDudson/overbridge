//! Another workspace's stopped `gh stack rebase` is left alone, as the Bash hook sees it.

use ob_guard::local_dirs::LocalAccess;
use ob_guard::{Ctx, GhNudge, NativeMode, Setting, Verdict, check};
use ob_proto::hook;
use serde_json::json;

#[test]
fn another_workspaces_stack_rebase_cannot_be_aborted() {
    let dir = tempfile::tempdir().unwrap();
    let root = std::fs::canonicalize(dir.path()).unwrap();
    let bare = root.join(".bare/app.git");
    let admin = bare.join("worktrees/app");
    let tree = root.join("ws1/app");
    std::fs::create_dir_all(&admin).unwrap();
    std::fs::create_dir_all(&tree).unwrap();
    std::fs::create_dir_all(root.join("ws2/app")).unwrap();
    std::fs::write(admin.join("commondir"), "../..\n").unwrap();
    std::fs::write(tree.join(".git"), format!("gitdir: {}\n", admin.display())).unwrap();
    std::fs::write(
        bare.join("gh-stack-rebase-state"),
        json!({"worktrees": {"origin": {"path": root.join("ws2/app")}}}).to_string(),
    )
    .unwrap();
    let input: hook::Input = serde_json::from_value(json!({
        "hook_event_name": "PreToolUse",
        "cwd": tree,
        "tool_name": "Bash",
        "tool_input": {"command": "gh stack rebase --abort"}
    }))
    .unwrap();
    let ctx = Ctx {
        next_major: false,
        root: root.clone(),
        ws: "ws1".to_owned(),
        home: root.join("home"),
        local: LocalAccess::default(),
        read_paths: Vec::new(),
        read_root_config: None,
        setting: Setting::from(false),
        deny: Vec::new(),
        require_check: Vec::new(),
        require_check_scripts: Vec::new(),
        check_call_ms: None,
        check_wake: false,
        repos: None,
        native: NativeMode::Off,
        native_allow: Vec::new(),
        native_loaded: false,
        gh_direct: false.into(),
        gh_nudge: GhNudge::Off,
        ship_ask: None,
        browser_mcp: false.into(),
        bot_reviewers: Vec::new(),
    };

    let got = check(&input, &ctx, ob_provider_all::PROVIDERS.vocabulary());

    assert!(
        matches!(&got, Verdict::Block(why) if why.contains("ws2/app")),
        "{got:?}"
    );
}
