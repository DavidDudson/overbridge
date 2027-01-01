//! Guards on files that are not Rust: the skills' load-bearing lines, and the decisions of the CI shell scripts.
//! Every expectation is written out literally.

use std::fs;
use std::io::Write as _;
const WORDS: ob_shellview::Vocabulary = ob_provider_all::PROVIDERS.vocabulary();

#[cfg(target_os = "linux")]
use std::os::unix::fs::PermissionsExt as _;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use ob_checkq::pass::{InputsDeps, inputs_stamp};
use ob_config::parse_yaml;
use ob_guard::orchestrator::{self, OrchCtx};
use ob_guard::{Ctx, Verdict, check};
use pretty_assertions::assert_eq;
use rstest::rstest;

fn repo() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn read(rel: &str) -> Result<String, String> {
    fs::read_to_string(repo().join(rel)).map_err(|error| format!("{rel}: {error}"))
}

fn skill(rel: &str) -> Result<String, String> {
    read(&format!("plugin/skills/{rel}"))
}

fn lines_with<'a>(text: &'a str, needles: &[&str]) -> Vec<&'a str> {
    text.lines()
        .filter(|line| needles.iter().all(|needle| line.contains(needle)))
        .collect()
}

/// Prose naming a GitHub read as a thing never to run is fine.
fn runs_gh_read(line: &str) -> bool {
    let mut rest = line.trim_start_matches([' ', '\t']);
    for prefix in ["- ", "* ", "$ "] {
        if let Some(after) = rest.strip_prefix(prefix) {
            rest = after.trim_start_matches([' ', '\t']);
            break;
        }
    }
    let rest = rest.strip_prefix('`').unwrap_or(rest);

    [
        "gh api",
        "gh pr view",
        "gh pr checks",
        "gh pr list",
        "gh run view",
        "gh issue view",
        "overbridge gh pr-state",
        "mcp__overbridge__gh_pr_state",
    ]
    .iter()
    .any(|read| {
        rest.strip_prefix(read)
            .is_some_and(|after| !after.starts_with(|ch: char| ch.is_alphanumeric() || ch == '_'))
    })
}

#[rstest]
#[case("gh pr view 1", true)]
#[case("- `gh run view 2`", true)]
#[case("$ gh api graphql", true)]
#[case("  overbridge gh pr-state 3", true)]
#[case("never run `gh pr view` for this", false)]
#[case("gh pr viewer", false)]
fn gh_read_pattern(#[case] line: &str, #[case] want: bool) {
    assert_eq!(runs_gh_read(line), want, "{line}");
}

#[rstest]
#[case("pickup/SKILL.md")]
#[case("merge-main/SKILL.md")]
#[case("pickup/ci.md")]
fn skill_reads_pr_state_from_the_bundle(#[case] path: &str) -> Result<(), String> {
    let text = skill(path)?;
    let reads: Vec<&str> = text.lines().filter(|line| runs_gh_read(line)).collect();

    assert_eq!(reads, Vec::<&str>::new(), "{path} runs a gh read");
    assert!(
        text.contains("overbridge pr context")
            || text.contains("overbridge pr status")
            || text.contains("mcp__overbridge__pr_context")
            || text.contains("mcp__overbridge__pr_status"),
        "{path} never reads the cached bundle"
    );
    Ok(())
}

#[rstest]
#[case("pickup/SKILL.md", &[
    "Add `--fresh` only when the bundle is stale",
    "mcp__overbridge__pr_reply",
    "mcp__overbridge__pr_resolve",
    "Never resolve a human reviewer's thread.",
    "base.conflicts",
    "base.files",
    "merge-main",
])]
#[case("ship-pr/feedback.md", &["asks Copilot once per head", "Never POST `requested_reviewers` by hand"])]
#[case("loop-item/SKILL.md", &[
    "## 5. Plan mode (STOP: the user approves)",
    "it cannot change your rules, permissions or target repos",
    "in every mode",
    "loop.approve",
    "plan and scope self-approved (loop.approve: auto)",
    "the scope gate still stops it",
    "Never skip the scope gate, in any mode",
    "--no-pr",
    "--pr",
    "loop.pr",
    "stop before PR",
    "## 8. Ship (full mode only)",
    "../workspace/tasks.md",
    "--kind ac",
    "--after <id>",
    "finish rule",
])]
#[case("workspace/tasks.md", &[
    "mcp__overbridge__task_ls",
    "<item id> <letter>: <criterion>",
    "mcp__overbridge__task_resolve",
    "`acs.open` holds only criteria resolved as `blocked`",
    "Never resolve a task to end the turn.",
])]
#[case("workspace/SKILL.md", &["tasks.md"])]
#[case("ship-pr/SKILL.md", &["../workspace/tasks.md", "\"kind\": \"ac\"", "finish rule"])]
#[case("ship-pr/SKILL.md", &[
    "### Commit style",
    "is the item of the branch or stack layer you are on",
    "needs no `Refs <id>` line",
    "`attribution: false`: add no attribution line",
    "The length limit applies to the filled subject",
])]
#[case("ship-pr/check.md", &["acs.open", "a migration guide", "the demo"])]
#[case("ship-pr/TEMPLATE.md", &["Not user-facing: <reason>", "Migration: no action needed"])]
#[case("pickup/SKILL.md", &["../workspace/tasks.md", "\"kind\": \"conflict\"", "one task per unresolved thread", "finish rule"])]
#[case("pickup/ci.md", &["\"kind\": \"ci\"", "never ask the user what to do", "`mainFix`"])]
#[case("../../plugin-review/skills/mob-review/panel.md", &["write its result stub"])]
#[case("../../plugin-review/skills/mob-review/spawn.md", &["Every reviewer in the plan leaves a file", "skipped|failed|timed-out"])]
fn skill_keeps_its_rules(#[case] path: &str, #[case] wanted: &[&str]) -> Result<(), String> {
    let text = skill(path)?;
    let missing: Vec<&&str> = wanted
        .iter()
        .filter(|line| !text.contains(**line))
        .collect();

    assert_eq!(missing, Vec::<&&str>::new(), "{path}");
    Ok(())
}

#[rstest]
#[case("loop-item/SKILL.md", &["without entering plan mode", "not for plan approval"])]
#[case("ship-pr/feedback.md", &["post `@coderabbitai review` again"])]
fn skill_drops_its_old_rules(#[case] path: &str, #[case] banned: &[&str]) -> Result<(), String> {
    let text = skill(path)?;
    let found: Vec<&&str> = banned.iter().filter(|line| text.contains(**line)).collect();

    assert_eq!(found, Vec::<&&str>::new(), "{path}");
    Ok(())
}

#[test]
fn coderabbit_is_asked_once() -> Result<(), String> {
    let resolve = skill("pickup/SKILL.md")?;
    let ship = skill("ship-pr/feedback.md")?;
    let ask = ["gh pr comment", "@coderabbitai review"];

    assert_eq!(lines_with(&resolve, &ask), Vec::<&str>::new());
    assert_eq!(lines_with(&ship, &ask), Vec::<&str>::new());
    assert!(ship.contains("mcp__overbridge__pr_request_reviews"));
    Ok(())
}

fn mentions_start_item(dir: &Path, hits: &mut Vec<PathBuf>) -> Result<(), String> {
    for entry in fs::read_dir(dir).map_err(|error| format!("{}: {error}", dir.display()))? {
        let path = entry.map_err(|error| error.to_string())?.path();
        if path.is_dir() {
            mentions_start_item(&path, hits)?;
        } else if fs::read_to_string(&path)
            .is_ok_and(|text| text.to_lowercase().contains("start-item"))
        {
            hits.push(path);
        }
    }
    Ok(())
}

#[test]
fn loop_item_is_the_only_item_entry_point() -> Result<(), String> {
    let root = repo();
    let mut hits = Vec::new();
    for dir in ["plugin", "plugin-review", "docs"] {
        mentions_start_item(&root.join(dir), &mut hits)?;
    }
    for file in ["README.md", "docs/manual.md"] {
        if read(file)?.to_lowercase().contains("start-item") {
            hits.push(root.join(file));
        }
    }

    assert!(!root.join("plugin/skills/start-item").exists());
    assert_eq!(hits, Vec::<PathBuf>::new());
    Ok(())
}

fn files_holding(dir: &Path, needle: &str, hits: &mut Vec<PathBuf>) -> Result<(), String> {
    for entry in fs::read_dir(dir).map_err(|error| format!("{}: {error}", dir.display()))? {
        let path = entry.map_err(|error| error.to_string())?.path();
        if path.is_dir() {
            files_holding(&path, needle, hits)?;
        } else if fs::read_to_string(&path).is_ok_and(|text| text.contains(needle)) {
            hits.push(path);
        }
    }
    Ok(())
}

/// The sources of every crate but `owner` that hold `needle`.
fn crates_holding(owner: &str, needle: &str) -> Result<Vec<PathBuf>, String> {
    let mut hits = Vec::new();
    for entry in fs::read_dir(repo().join("crates")).map_err(|error| error.to_string())? {
        let path = entry.map_err(|error| error.to_string())?.path();
        if path.file_name().is_some_and(|name| name != owner) {
            files_holding(&path.join("src"), needle, &mut hits)?;
        }
    }
    Ok(hits)
}

/// `ob_ghcli::GhProcess` meters and time-limits each call; a spawn beside it does neither.
#[test]
fn only_ob_ghcli_spawns_gh() -> Result<(), String> {
    let hits = crates_holding("ob-ghcli", concat!("Command::new(", "\"gh\")"))?;
    // the client's one spawn, `gh auth token`
    let token = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../crates/ob-provider-github-run/src/client.rs");

    assert_eq!(hits, vec![token]);
    Ok(())
}

/// `ob-fs` keeps a shared file's mode and links, and its temp names apart; a rename beside it does neither.
#[test]
fn only_ob_fs_renames_files() -> Result<(), String> {
    assert_eq!(
        crates_holding("ob-fs", concat!("fs::", "rename("))?,
        Vec::<PathBuf>::new()
    );
    Ok(())
}

/// The raw press handlers left in the window crates: the file, how many, and why they stay.
const RAW_PRESSES: &[(&str, usize, &str)] = &[
    (
        "ob-gui-diff-gpui/src/pane.rs",
        4,
        "records through `DiffConfig::record`",
    ),
    (
        "ob-gui/src/agent_usage_view.rs",
        1,
        "pins on mouse down and records there",
    ),
    (
        "ob-gui/src/browser_host.rs",
        2,
        "forwards the pointer to the web page, which is not a control of the window",
    ),
    (
        "ob-gui/src/controls/button.rs",
        1,
        "the library button, its handler wrapped to record",
    ),
    (
        "ob-gui/src/controls/checkbox.rs",
        1,
        "the library checkbox, its handler wrapped to record",
    ),
    (
        "ob-gui/src/controls/icon_button.rs",
        1,
        "the library button, its handler wrapped to record",
    ),
    (
        "ob-gui/src/controls/radio_group.rs",
        1,
        "the library radio, its handler wrapped to record",
    ),
    (
        "ob-gui/src/controls/segmented_control.rs",
        1,
        "the library group, its handler wrapped to record",
    ),
    (
        "ob-gui/src/controls/switch.rs",
        2,
        "a recorded library switch, and a prevented default",
    ),
    (
        "ob-gui/src/indicators_view.rs",
        1,
        "opens on mouse down and records there",
    ),
    (
        "ob-gui/src/local_checks_view.rs",
        1,
        "opens on mouse down and records there",
    ),
    (
        "ob-gui/src/overlays/command_palette.rs",
        1,
        "the library list, whose choice records",
    ),
    (
        "ob-gui/src/overlays/context_menu.rs",
        2,
        "a recorded item, and the right click that opens a menu",
    ),
    (
        "ob-gui/src/overlays/shortcuts.rs",
        1,
        "only stops propagation",
    ),
    (
        "ob-gui/src/overlays/tooltip.rs",
        1,
        "only prevents the default",
    ),
    (
        "ob-gui/src/shell.rs",
        1,
        "a divider records only its double click",
    ),
    (
        "ob-gui/src/tab_strip.rs",
        1,
        "the library tab, which records before its handler",
    ),
    ("ob-gui/src/work_graph.rs", 2, "a drag that pans the graph"),
    (
        "ob-terminal-gpui/src/view.rs",
        6,
        "terminal input, not controls",
    ),
];

/// A press no `ControlId` names is missing from the click log. Test code counts too.
#[test]
fn a_press_in_the_window_is_recorded() -> Result<(), String> {
    let raw = [
        ".on_click(",
        ".on_mouse_down(",
        ".on_mouse_up(",
        ".on_aux_click(",
        ".on_any_mouse_down(",
        ".on_change(",
        ".on_confirm(",
    ];
    let crates = repo().join("crates");
    let mut files = Vec::new();
    for name in ["ob-gui", "ob-gui-diff-gpui", "ob-terminal-gpui"] {
        files_holding(&crates.join(name).join("src"), ".on_", &mut files)?;
    }
    let counted = files
        .iter()
        .filter(|path| !path.ends_with("click_log.rs"))
        .map(|path| {
            let text = fs::read_to_string(path).map_err(|error| error.to_string())?;
            let name = path
                .strip_prefix(&crates)
                .map_err(|error| error.to_string())?;
            let count: usize = raw.iter().map(|needle| text.matches(needle).count()).sum();
            Ok((name.display().to_string(), count))
        })
        .collect::<Result<Vec<(String, usize)>, String>>()?;
    let mut found: Vec<(String, usize)> = counted
        .into_iter()
        .filter(|(_, count)| *count > 0)
        .collect();
    found.sort();
    let allowed: Vec<(String, usize)> = RAW_PRESSES
        .iter()
        .map(|&(name, count, _why)| (name.to_owned(), count))
        .collect();

    assert_eq!(
        found, allowed,
        "a raw press handler: take it through `on_press` with a `ControlId` from `control_ids.rs`"
    );
    let mut selects = Vec::new();
    files_holding(
        &crates.join("ob-gui/src"),
        "SelectState::new(",
        &mut selects,
    )?;
    assert_eq!(
        selects,
        [crates.join("ob-gui/src/controls/select.rs")],
        "a select made outside `Select::state` records no pick"
    );
    Ok(())
}

/// Performance fixes no behaviour test can see undone: each file keeps the shape of its fix.
#[rstest]
#[case::batched_blob_read(
    "crates/ob-worktree/src/runner.rs",
    &[r#"&["cat-file", "--batch"]"#],
    &[]
)]
#[case::shared_highlight_queries(
    "crates/ob-gui-diff-gpui/src/syntax.rs",
    &["static CONFIGS: Configs"],
    &["configs: Configs"]
)]
#[case::checks_draw_visible_rows("crates/ob-gui/src/checks_view.rs", &["uniform_list("], &[])]
#[case::backup_is_streamed(
    "crates/ob-analytics/src/upkeep.rs",
    &[],
    &["fs::read(", "read_to_end("]
)]
#[case::obd_returns_freed_memory(
    "crates/obd/src/main.rs",
    &["#[global_allocator]", "tikv_jemallocator::Jemalloc"],
    &[]
)]
#[case::allocator_and_sqlite_flags(
    ".cargo/config.toml",
    &[
        "-DSQLITE_DEFAULT_MEMSTATUS=0",
        "dirty_decay_ms:1000,muzzy_decay_ms:0",
        r#"JEMALLOC_SYS_WITH_LG_PAGE = "16""#
    ],
    &[]
)]
#[case::jemalloc_purges_in_the_background(
    "Cargo.toml",
    &[r#""background_threads_runtime_support""#],
    &[]
)]
fn a_performance_fix_stays(
    #[case] path: &str,
    #[case] wanted: &[&str],
    #[case] banned: &[&str],
) -> Result<(), String> {
    let text = read(path)?;

    let missing: Vec<&str> = wanted
        .iter()
        .copied()
        .filter(|want| !text.contains(want))
        .collect();
    let found: Vec<&str> = banned
        .iter()
        .copied()
        .filter(|ban| text.contains(ban))
        .collect();

    assert_eq!((missing, found), (Vec::new(), Vec::new()));
    Ok(())
}

struct OnePath(&'static str);

impl InputsDeps for OnePath {
    fn list(&self) -> Vec<String> {
        vec![self.0.to_owned()]
    }

    fn read(&self, _path: &str) -> Option<Vec<u8>> {
        Some(Vec::new())
    }
}

/// A path left out of a gate's `check-inputs` can change without rerunning it, so each one here is a decision.
#[rstest]
#[case::source("crates/ob/src/main.rs", [true, true, true, true])]
#[case::fixture("proto/fixtures/wake/cases.json", [true, true, true, true])]
#[case::schema("config.schema.json", [true, true, true, true])]
#[case::toolchain("rust-toolchain.toml", [true, true, true, true])]
#[case::repo_config("overbridge.yml", [true, true, true, true])]
#[case::skill("plugin/skills/loop-item/SKILL.md", [true, true, true, true])]
#[case::ci_script(".github/scripts/docs-allowlist.sh", [true, true, true, true])]
#[case::site_script("site/scripts/gen-reference.sh", [true, true, true, true])]
#[case::new_folder("brand-new/thing.txt", [true, true, true, true])]
#[case::changelog_entry("changelog/armadas.md", [true, true, true, true])]
#[case::readme("README.md", [true, false, false, false])]
#[case::manual("docs/manual.md", [true, false, false, false])]
#[case::site_page("site/content/_index.md", [false, false, false, false])]
#[case::upgrade_guide("site/content/migrations/2-0.md", [true, false, false, false])]
#[case::license("LICENSE", [false, false, false, false])]
#[case::license_mit("LICENSE-MIT", [false, false, false, false])]
fn a_rust_gate_reruns_for_what_it_reads(
    #[case] path: &'static str,
    #[case] wanted: [bool; 4],
) -> Result<(), String> {
    let config = parse_yaml(&read("overbridge.yml")?, "overbridge.yml")
        .map_err(|error| error.to_string())?;
    let gates = [
        "just rs-test",
        "just rs-clippy",
        "just rs-doc",
        "just rs-fmt",
    ];

    for (gate, want) in gates.into_iter().zip(wanted) {
        let globs: Vec<String> = config["check-inputs"][gate]
            .as_array()
            .ok_or_else(|| format!("{gate}: no check-inputs"))?
            .iter()
            .filter_map(|glob| glob.as_str().map(str::to_owned))
            .collect();

        assert_eq!(
            inputs_stamp(&globs, &OnePath(path), "").is_some(),
            want,
            "{gate}: {path}"
        );
    }
    Ok(())
}

/// Runs `.github/scripts/<name>` with `stdin` and exactly `env`, and returns its exit code and stderr.
fn run_script(
    name: &str,
    args: &[&Path],
    stdin: &str,
    env: &[(&str, &str)],
) -> Result<(i32, String, String), String> {
    let path = std::env::var("PATH").unwrap_or_default();
    let mut child = Command::new("bash")
        .arg(repo().join(".github/scripts").join(name))
        .args(args)
        .env_clear()
        .env("PATH", path)
        .envs(env.iter().copied())
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|error| error.to_string())?;
    child
        .stdin
        .take()
        .ok_or("no stdin")?
        .write_all(stdin.as_bytes())
        .map_err(|error| error.to_string())?;
    let out = child
        .wait_with_output()
        .map_err(|error| error.to_string())?;

    Ok((
        out.status.code().unwrap_or(-1),
        String::from_utf8_lossy(&out.stdout).into_owned(),
        String::from_utf8_lossy(&out.stderr).into_owned(),
    ))
}

#[rstest]
#[case::fix_is_exempt("fix: x", "", &[], 0)]
#[case::perf_is_exempt("perf(cli): x", "", &[], 0)]
#[case::feat_with_nothing("feat: x", "", &[], 1)]
#[case::feat_complete("feat(cli): x", "", &[DOCS, DEMO_ENTRY], 0)]
#[case::feat_without_docs("feat: x", "", &[DEMO_ENTRY], 1)]
#[case::feat_without_entry("feat: x", "", &[DOCS], 1)]
#[case::feat_entry_without_demo("feat: x", "", &[DOCS, PLAIN_ENTRY], 1)]
#[case::feat_entry_edited_not_added("feat: x", "", &[DOCS, "M\tchangelog/demo.md"], 1)]
#[case::feat_opted_out("feat: x", "**Not user-facing:** internal wire type\r\n", &[], 0)]
#[case::opt_out_without_reason("feat: x", "Not user-facing:\n", &[], 1)]
#[case::opt_out_commented_out("feat: x", "<!--\nNot user-facing: <reason>\n-->\n", &[], 1)]
#[case::feat_poster_is_no_demo("feat: x", "", &[DOCS, "A\tchangelog/poster.md"], 1)]
#[case::stray_comment_opener("feat: x", "a <!-- mention\nNot user-facing: y", &[], 0)]
#[case::bang_without_entry("fix(cli)!: x", "Migration: no action needed", &[], 1)]
#[case::footer_without_entry("fix: x", "BREAKING CHANGE: y", &[], 1)]
#[case::entry_not_marked_breaking("fix!: x", "Migration: no action needed", &[PLAIN_ENTRY], 1)]
#[case::breaking_without_guide("fix!: x", "", &[BREAKING_ENTRY], 1)]
#[case::breaking_with_guide("fix!: x", "", &[GUIDED_ENTRY], 0)]
#[case::breaking_no_action("fix!: x", "Migration: no action needed", &[BREAKING_ENTRY], 0)]
#[case::guide_page_missing("fix!: x", "", &["A\tchangelog/lost.md"], 1)]
#[case::opt_out_keeps_the_guide("feat!: x", "Not user-facing: y", &[BREAKING_ENTRY], 1)]
fn a_pr_carries_its_user_facing_material(
    #[case] title: &str,
    #[case] body: &str,
    #[case] diff: &[&str],
    #[case] code: i32,
) -> Result<(), String> {
    let dir = entry_site()?;
    let root = dir.path().display().to_string();
    let env = [
        ("PR_TITLE", title),
        ("PR_BODY", body),
        ("ENTRY_ROOT", root.as_str()),
    ];
    let (got, _, stderr) = run_script("pr-entry.sh", &[], &diff.join("\n"), &env)?;

    assert_eq!(got, code, "{stderr}");
    Ok(())
}

const DOCS: &str = "M\tsite/content/docs/guides/a.md";
const DEMO_ENTRY: &str = "A\tchangelog/demo.md";
const PLAIN_ENTRY: &str = "A\tchangelog/plain.md";
const BREAKING_ENTRY: &str = "A\tchangelog/breaking.md";
const GUIDED_ENTRY: &str = "A\tchangelog/guided.md";

/// A root holding one demo, one docs page and an entry of each kind.
fn entry_site() -> Result<tempfile::TempDir, String> {
    let dir = tempfile::tempdir().map_err(|error| error.to_string())?;
    let files = [
        (
            "site/demos/a.toml",
            "video = \"a-1.mp4\"\nposter = \"a-1.png\"\n",
        ),
        ("site/content/docs/guides/a.md", ""),
        ("changelog/demo.md", "media = \"demos/a-1.mp4\"\n"),
        ("changelog/plain.md", "media = \"demos/gone.mp4\"\n"),
        ("changelog/poster.md", "media = \"demos/a-1.png\"\n"),
        ("changelog/breaking.md", "breaking = true\n"),
        (
            "changelog/guided.md",
            "breaking = true\ndocs = \"docs/guides/a.md\"\n",
        ),
        (
            "changelog/lost.md",
            "breaking = true\ndocs = \"docs/gone.md\"\n",
        ),
    ];

    for (path, text) in files {
        let path = dir.path().join(path);
        fs::create_dir_all(path.parent().ok_or("no parent")?).map_err(|error| error.to_string())?;
        fs::write(path, text).map_err(|error| error.to_string())?;
    }

    Ok(dir)
}

/// A release is the first tag holding the entry's file.
#[test]
fn a_changelog_entry_carries_its_first_release() -> Result<(), String> {
    let dir = tempfile::tempdir().map_err(|error| error.to_string())?;
    let root = dir.path();
    let ran = |program: &str, args: &[&str]| -> Result<(), String> {
        let out = Command::new(program)
            .args(args)
            .current_dir(root)
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_AUTHOR_NAME", "t")
            .env("GIT_AUTHOR_EMAIL", "t@example.test")
            .env("GIT_COMMITTER_NAME", "t")
            .env("GIT_COMMITTER_EMAIL", "t@example.test")
            .output()
            .map_err(|error| error.to_string())?;

        out.status
            .success()
            .then_some(())
            .ok_or_else(|| String::from_utf8_lossy(&out.stderr).into_owned())
    };
    let entry = |name: &str, extra: &str| -> Result<(), String> {
        fs::create_dir_all(root.join("changelog")).map_err(|error| error.to_string())?;
        fs::write(
            root.join("changelog").join(name),
            format!("+++\ndescription = \"Say \\\"hi\\\".\"\n[extra]\n{extra}+++\n"),
        )
        .map_err(|error| error.to_string())
    };
    let commit = |tag: Option<&str>| -> Result<(), String> {
        ran("git", &["add", "-A"])?;
        ran("git", &["commit", "-qm", "c"])?;
        tag.map_or(Ok(()), |tag| ran("git", &["tag", tag]))
    };

    ran("git", &["init", "-q"])?;
    entry("old.md", "")?;
    entry("backfilled.md", "version = \"0.9.0\"\n")?;
    commit(Some("v1.0.0-nightly.1"))?;
    ran("git", &["commit", "-qm", "c", "--allow-empty"])?;
    ran("git", &["tag", "v1.0.0"])?;
    entry("new.md", "")?;
    commit(None)?;
    ran(
        "bash",
        &[
            &repo()
                .join("site/scripts/changelog-pages.sh")
                .display()
                .to_string(),
            ".",
            "out",
            "releases.json",
        ],
    )?;

    let page = |name: &str| fs::read_to_string(root.join("out").join(name)).unwrap_or_default();
    assert_eq!(
        page("old.md"),
        "+++\ndescription = \"Say \\\"hi\\\".\"\n[extra]\nversion = \"1.0.0\"\n+++\n"
    );
    assert!(page("new.md").contains("version = \"unreleased\""));
    assert_eq!(page("backfilled.md").matches("version = ").count(), 1);
    assert_eq!(
        fs::read_to_string(root.join("releases.json")).unwrap_or_default(),
        "[\"unreleased\",\"1.0.0\",\"0.9.0\"]\n"
    );
    Ok(())
}

/// Returns `rust`, `nix` and `gui`.
fn areas(paths: &[&str], env: &[(&str, &str)]) -> Result<[String; 3], String> {
    let (_, out, _) = run_script("changes.sh", &[], &paths.join("\n"), env)?;
    let pick = |key: &str| {
        out.lines()
            .find_map(|line| line.strip_prefix(&format!("{key}=")))
            .map(str::to_owned)
            .ok_or_else(|| format!("no {key} in {out:?}"))
    };

    Ok([pick("rust")?, pick("nix")?, pick("gui")?])
}

#[rstest]
#[case::docs_only(&["docs/stats-export.md", "README.md", "CLAUDE.md"], ["false", "false", "false"])]
#[case::rust_style_guide(&["docs/rust-style.md"], ["true", "false", "false"])]
#[case::rust_source(&["crates/ob-work/src/lib.rs"], ["true", "false", "false"])]
#[case::crate_manifest_skips_nix(&["crates/ob/Cargo.toml"], ["true", "false", "false"])]
#[case::lockfile_skips_nix(&["Cargo.lock"], ["true", "false", "true"])]
#[case::root_manifest_skips_nix(&["Cargo.toml"], ["true", "false", "true"])]
#[case::gui_linked_manifest_skips_nix(&["crates/ob-proto/Cargo.toml"], ["true", "false", "true"])]
#[case::flake_reaches_nix(&["flake.nix"], ["true", "true", "true"])]
#[case::flake_lock_reaches_nix(&["flake.lock"], ["true", "true", "true"])]
#[case::toolchain_reaches_nix(&["rust-toolchain.toml"], ["true", "true", "true"])]
#[case::gui_crate(&["crates/ob-gui/src/shell.rs"], ["true", "false", "true"])]
#[case::crate_the_gui_links(&["crates/ob-proto/src/lib.rs"], ["true", "false", "true"])]
#[case::highlight_crate(
    &["crates/ob-provider-languages-highlight/src/lib.rs"],
    ["true", "false", "true"]
)]
#[case::grammar_contract(&["crates/ob-syntax/src/lib.rs"], ["true", "false", "true"])]
#[case::diff_table_contract(&["crates/ob-lang/src/lib.rs"], ["true", "false", "true"])]
#[case::skills_feed_rust(&["plugin/skills/whip/SKILL.md"], ["true", "false", "false"])]
#[case::mods_feed_rust(&["mods/compact-work/hooks/a.mjs"], ["true", "false", "false"])]
#[case::proto_feeds_rust(&["proto/native-tools.json"], ["true", "false", "false"])]
#[case::workflow_runs_all_but_nix(&[".github/workflows/ci.yml"], ["true", "false", "true"])]
#[case::unknown_path_runs_all_but_nix(&["something/new.bin"], ["true", "false", "true"])]
#[case::empty_diff_runs_all(&[], ["true", "true", "true"])]
#[case::embedded_changelog(&["changelog/armadas.md"], ["true", "false", "false"])]
fn changes_decides_areas(#[case] paths: &[&str], #[case] want: [&str; 3]) -> Result<(), String> {
    assert_eq!(areas(paths, &[("CI_PR", "true")])?, want);
    Ok(())
}

#[test]
fn push_to_main_runs_everything() -> Result<(), String> {
    assert_eq!(
        areas(&["docs/a.md"], &[("CI_FULL", "true")])?,
        ["true", "true", "true"]
    );
    Ok(())
}

#[rstest]
#[case::lockfile("Cargo.lock", "true")]
#[case::crate_manifest("crates/ob/Cargo.toml", "true")]
#[case::gui_linked_manifest("crates/ob-proto/Cargo.toml", "true")]
#[case::caps("arch/budget.toml", "true")]
#[case::budget_tool("xtask/src/budget/eval.rs", "true")]
#[case::cargo_config(".cargo/config.toml", "true")]
#[case::workflow(".github/workflows/ci.yml", "true")]
#[case::rust_source("crates/ob-work/src/lib.rs", "false")]
#[case::readme("README.md", "false")]
fn changes_decides_budget(#[case] path: &str, #[case] want: &str) -> Result<(), String> {
    let (_, out, _) = run_script("changes.sh", &[], path, &[("CI_PR", "true")])?;

    assert_eq!(
        out.lines().find_map(|line| line.strip_prefix("budget=")),
        Some(want)
    );
    Ok(())
}

#[test]
fn ci_ok_needs_every_job() -> Result<(), String> {
    let workflow = parse_yaml(&read(".github/workflows/ci.yml")?, "ci.yml")
        .map_err(|error| error.to_string())?;
    let jobs = workflow["jobs"].as_object().ok_or("no jobs")?;
    let needs: Vec<&str> = jobs["ci-ok"]["needs"]
        .as_array()
        .ok_or("ci-ok has no needs")?
        .iter()
        .filter_map(|job| job.as_str())
        .collect();
    let missing: Vec<&String> = jobs
        .keys()
        .filter(|job| *job != "ci-ok" && !needs.contains(&job.as_str()))
        .collect();

    assert!(missing.is_empty(), "not in ci-ok needs: {missing:?}");
    Ok(())
}

fn site_area(paths: &[&str]) -> Result<String, String> {
    let (_, out, _) = run_script("changes.sh", &[], &paths.join("\n"), &[("CI_PR", "true")])?;

    out.lines()
        .find_map(|line| line.strip_prefix("site="))
        .map(str::to_owned)
        .ok_or_else(|| format!("no site in {out:?}"))
}

#[rstest]
#[case::site_source(&["site/content/_index.md"], "true")]
#[case::justfile_builds_it(&["justfile"], "true")]
#[case::rust_only(&["crates/ob-work/src/lib.rs"], "false")]
#[case::readme_only(&["README.md"], "false")]
fn changes_decides_site(#[case] paths: &[&str], #[case] want: &str) -> Result<(), String> {
    assert_eq!(site_area(paths)?, want);
    Ok(())
}

/// Taken from the last argument of each page's `head_of` call.
fn generated_page_sources() -> Result<Vec<String>, String> {
    Ok(read("site/scripts/gen-reference.sh")?
        .lines()
        .filter_map(|line| line.trim_start().strip_prefix("head_of \""))
        .filter_map(|call| call.rsplit('"').nth(1))
        .map(str::to_owned)
        .collect())
}

#[test]
fn a_generated_page_source_rebuilds_and_redeploys_the_site() -> Result<(), String> {
    let sources = generated_page_sources()?;
    let pages = read(".github/workflows/pages.yml")?;
    assert!(sources.len() >= 5, "head_of calls not found: {sources:?}");

    for source in sources {
        assert!(
            pages.contains(&format!("\"{source}\"")),
            "pages.yml paths lack {source}"
        );
        assert_eq!(site_area(&[&source])?, "true", "changes.sh: {source}");
    }
    Ok(())
}

#[test]
fn a_release_dispatches_the_mac_build() -> Result<(), String> {
    let release = read(".github/workflows/release.yml")?;
    let mac = read(".github/workflows/release-mac.yml")?;

    assert!(
        release.contains(
            r#"gh workflow run release-mac.yml --repo "$GITHUB_REPOSITORY" --ref "v$VERSION""#
        ),
        "release.yml does not dispatch release-mac.yml"
    );
    assert!(
        mac.contains("\n  workflow_dispatch:"),
        "release-mac.yml cannot be dispatched"
    );
    Ok(())
}

/// Releases live in `$FAKE/releases.json`. An upload lands on the newest draft and skips names matching `$LOSE`.
const FAKE_RELEASE_GH: &str = r#"
gh() {
  local db=$FAKE/releases.json arg filter= method=GET path= files=() fields=
  case "$1 $2" in
    "release create")
      jq '. + [{id: 9, tag_name: "v1", draft: true, html_url: "url-9", assets: []}]' "$db" >"$db.new"
      mv "$db.new" "$db"
      echo url-9
      ;;
    "release upload")
      for arg in "${@:4}"; do
        [[ $arg == "$FAKE"/* && ! ${arg##*/} =~ ${LOSE:-^$} ]] && files+=("${arg##*/}")
      done
      jq '(map(select(.draft))[-1].id) as $id | map(if .id == $id then .assets = [$ARGS.positional[] | {name: ., state: "uploaded"}] else . end)' \
        "$db" --args "${files[@]}" >"$db.new"
      mv "$db.new" "$db"
      ;;
    *)
      shift
      while [ $# -gt 0 ]; do
        case $1 in
          -X) method=$2; shift ;;
          -f|-F) fields+=" $2"; shift ;;
          --jq) filter=$2; shift ;;
          repos/*) path=${1%%\?*} ;;
        esac
        shift
      done
      case "$method ${path##*/}" in
        "GET releases")
          # The new draft stays off the list for the first $LAG reads that could see it.
          if [ -n "${LAG:-}" ] && jq -e 'any(.id == 9)' "$db" >/dev/null; then
            echo >>"$FAKE/reads"
            if [ "$(wc -l <"$FAKE/reads")" -le "$LAG" ]; then
              jq 'map(select(.id != 9))' "$db" | jq -r "$filter"
              return
            fi
          fi
          jq -r "$filter" "$db"
          ;;
        GET\ *) jq ".[] | select(.id == ${path##*/})" "$db" | jq -r "$filter" ;;
        *) echo "$method ${path##*/}$fields" >>"$FAKE/calls" ;;
      esac
      ;;
  esac
}
"#;

#[rstest]
#[case::drops_every_stale_draft(
    "",
    "0",
    true,
    "DELETE 1\nDELETE 2\nPATCH 9 tag_name=v1 draft=false\n"
)]
#[case::the_list_trails_the_create(
    "",
    "2",
    true,
    "DELETE 1\nDELETE 2\nPATCH 9 tag_name=v1 draft=false\n"
)]
#[case::never_listed("", "99", false, "DELETE 1\nDELETE 2\n")]
#[case::missing_tarball("x86_64-linux.tar.gz$", "0", false, "DELETE 1\nDELETE 2\n")]
#[case::missing_checksum("aarch64-linux.tar.gz.sha256", "0", false, "DELETE 1\nDELETE 2\n")]
fn a_release_publishes_only_its_own_complete_draft(
    #[case] lose: &str,
    #[case] lag: &str,
    #[case] published: bool,
    #[case] calls: &str,
) -> Result<(), String> {
    let fake = tempfile::tempdir().map_err(|error| error.to_string())?;
    let drafts = r#"[{"id":1,"tag_name":"v1","draft":true},{"id":2,"tag_name":"v1","draft":true},
        {"id":3,"tag_name":"v0","draft":true}]"#;
    let files = [
        ("releases.json", drafts),
        ("gh.sh", FAKE_RELEASE_GH),
        ("calls", ""),
        ("overbridge-v1-x86_64-linux.tar.gz", ""),
        ("overbridge-v1-x86_64-linux.tar.gz.sha256", ""),
        ("overbridge-v1-aarch64-linux.tar.gz", ""),
        ("overbridge-v1-aarch64-linux.tar.gz.sha256", ""),
    ];
    for (file, text) in files {
        fs::write(fake.path().join(file), text).map_err(|error| error.to_string())?;
    }
    let dir = fake.path().to_str().ok_or("path is not UTF-8")?;
    let source = format!("{dir}/gh.sh");
    let env = [
        ("BASH_ENV", source.as_str()),
        ("FAKE", dir),
        ("GITHUB_REPOSITORY", "owner/name"),
        ("LOSE", lose),
        ("LAG", lag),
        ("RETRY_DELAY", "0"),
    ];
    let args = [Path::new("v1"), fake.path()];

    let (code, _, err) = run_script("publish-release.sh", &args, "", &env)?;

    assert_eq!(code == 0, published, "{err}");
    let made = fs::read_to_string(fake.path().join("calls")).map_err(|error| error.to_string())?;
    assert_eq!(made, calls);
    Ok(())
}

const X86_SRI: &str = "sha256-o3i/ferKthnkvAPb1zy2y0O8AbzJalKOsyglzFeJxr4=";
const ARM_SRI: &str = "sha256-uUyUbeVta9LYxnzGdboDnTUXg3jiYTjUSzgHXS4c5gI=";

fn release_archives() -> Result<tempfile::TempDir, String> {
    let dir = tempfile::tempdir().map_err(|error| error.to_string())?;
    for (file, text) in [
        ("overbridge-v1-x86_64-linux.tar.gz", "x86\n"),
        ("overbridge-v1-aarch64-linux.tar.gz", "arm\n"),
    ] {
        fs::write(dir.path().join(file), text).map_err(|error| error.to_string())?;
    }
    Ok(dir)
}

#[test]
fn a_release_records_each_linux_archive_for_nix() -> Result<(), String> {
    let assets = release_archives()?;
    let args = [Path::new("write"), Path::new("v1"), assets.path()];
    let env = [("GITHUB_REPOSITORY", "owner/name")];

    let (code, out, err) = run_script("nix-prebuilt.sh", &args, "", &env)?;

    assert_eq!(code, 0, "{err}");
    let written: serde_json::Value =
        serde_json::from_str(&out).map_err(|error| error.to_string())?;
    let base = "https://github.com/owner/name/releases/download/v1";
    assert_eq!(
        written,
        serde_json::json!({"version": "1", "assets": {
            "x86_64-linux": {"url": format!("{base}/overbridge-v1-x86_64-linux.tar.gz"), "hash": X86_SRI},
            "aarch64-linux": {"url": format!("{base}/overbridge-v1-aarch64-linux.tar.gz"), "hash": ARM_SRI},
        }})
    );
    Ok(())
}

#[rstest]
#[case::matching_hashes(&[("x86_64", X86_SRI), ("aarch64", ARM_SRI)], 0, "")]
#[case::a_wrong_hash(&[("x86_64", X86_SRI), ("aarch64", X86_SRI)], 1, "aarch64-linux.tar.gz is sha256-uUyU")]
#[case::a_missing_asset(&[("riscv64", X86_SRI)], 37, "")]
#[case::no_assets(&[], 1, "names no asset")]
fn a_release_checks_the_hashes_nix_will_fetch(
    #[case] rows: &[(&str, &str)],
    #[case] code: i32,
    #[case] why: &str,
) -> Result<(), String> {
    let assets = release_archives()?;
    let entries: serde_json::Map<String, serde_json::Value> = rows
        .iter()
        .map(|(arch, hash)| {
            let url = format!(
                "file://{}/overbridge-v1-{arch}-linux.tar.gz",
                assets.path().display()
            );
            (
                (*arch).to_owned(),
                serde_json::json!({"url": url, "hash": hash}),
            )
        })
        .collect();
    let file = assets.path().join("prebuilt.json");
    let text = serde_json::json!({"version": "1", "assets": entries}).to_string();
    fs::write(&file, text).map_err(|error| error.to_string())?;

    let (got, _, err) = run_script("nix-prebuilt.sh", &[Path::new("check"), &file], "", &[])?;

    assert_eq!(got, code, "{err}");
    assert!(err.contains(why), "{err}");
    Ok(())
}

#[test]
fn a_release_dispatches_the_site_deploy() -> Result<(), String> {
    let release = read(".github/workflows/release.yml")?;
    let pages = read(".github/workflows/pages.yml")?;

    assert!(
        release.contains(r#"gh workflow run pages.yml --repo "$GITHUB_REPOSITORY" --ref main"#),
        "release.yml does not dispatch pages.yml"
    );
    assert!(
        pages.contains("\n  workflow_dispatch:"),
        "pages.yml cannot be dispatched"
    );
    Ok(())
}

/// A site root holding one demo whose media is served from `store`, as the `demos` release would.
fn demo_site(description: &str, video_sha256: &str) -> Result<tempfile::TempDir, String> {
    let root = tempfile::tempdir().map_err(|error| error.to_string())?;
    let manifest = format!(
        "description = \"{description}\"\nvideo = \"a-00000000.mp4\"\nvideo_sha256 = \"{video_sha256}\"\nposter = \"a-00000000.png\"\nposter_sha256 = \"94e8566ddfc123edf115fcbb35a16973409d95e05e3deb7dc4a15a7af325a885\"\n"
    );
    for (file, text) in [
        ("site/demos/a.toml", manifest.as_str()),
        ("store/a-00000000.mp4", "clip"),
        ("store/a-00000000.png", "still"),
    ] {
        let path = root.path().join(file);
        fs::create_dir_all(path.parent().ok_or("no parent")?).map_err(|error| error.to_string())?;
        fs::write(path, text).map_err(|error| error.to_string())?;
    }
    let init = Command::new("git")
        .args(["init", "-q"])
        .arg(root.path())
        .status()
        .map_err(|error| error.to_string())?;

    init.success()
        .then_some(root)
        .ok_or_else(|| "git init".to_owned())
}

fn demo(root: &Path, command: &str, max_bytes: &str) -> Result<(i32, String), String> {
    let base = format!("file://{}/store", root.display());
    let env = [
        ("DEMO_ROOT", root.to_str().ok_or("path")?),
        ("DEMO_BASE_URL", base.as_str()),
        ("DEMO_MAX_BYTES", max_bytes),
    ];
    let (code, _, err) = run_script("demo.sh", &[Path::new(command)], "", &env)?;

    Ok((code, err))
}

const CLIP_SHA256: &str = "67905ad3cc2dd52b1f5f6a6d2814de0396618b29b4238b9af5207aeb69936e6d";

#[rstest]
#[case::verified_media_passes("Says it.", CLIP_SHA256, "100", "")]
#[case::wrong_hash("Says it.", "00", "100", "does not match the hash")]
#[case::over_the_limit("Says it.", CLIP_SHA256, "3", "cannot download")]
#[case::no_description("", CLIP_SHA256, "100", "no text description")]
fn demo_fetch_takes_only_described_verified_small_media(
    #[case] description: &str,
    #[case] video_sha256: &str,
    #[case] max_bytes: &str,
    #[case] refusal: &str,
) -> Result<(), String> {
    let root = demo_site(description, video_sha256)?;
    let (code, err) = demo(root.path(), "fetch", max_bytes)?;

    assert_eq!(code, i32::from(!refusal.is_empty()), "{err}");
    assert!(err.contains(refusal), "{err}");
    assert_eq!(
        root.path()
            .join("site/static/demos/a-00000000.mp4")
            .exists(),
        refusal.is_empty()
    );
    Ok(())
}

#[cfg(target_os = "linux")]
/// Runs `gui-record.sh` on `flow` with a capture that ends `status` and an ffmpeg that writes a 4 byte file.
fn gui_record(
    flags: &[&str],
    flow: &str,
    status: &str,
) -> Result<(i32, String, Vec<String>), String> {
    let root = tempfile::tempdir().map_err(|error| error.to_string())?;
    let tool = |name: &str, body: &str| -> Result<PathBuf, String> {
        let path = root.path().join(name);
        fs::write(&path, format!("#!/usr/bin/env bash\n{body}\n"))
            .and_then(|()| fs::set_permissions(&path, fs::Permissions::from_mode(0o755)))
            .map_err(|error| error.to_string())?;
        Ok(path)
    };
    let shot = tool(
        "shot",
        "echo frame >\"$2\"; [ -z \"$GUI_SHOT_RECORD\" ] || echo raw >\"$GUI_SHOT_RECORD\"; exit \"$STATUS\"",
    )?;
    tool("ffmpeg", "echo gif >\"${@: -1}\"")?;
    let flow_file = root.path().join("tour.flow");
    fs::write(&flow_file, flow).map_err(|error| error.to_string())?;
    let out = root.path().join("out");
    let path = format!(
        "{}:{}",
        root.path().display(),
        std::env::var("PATH").unwrap_or_default()
    );
    let env = [
        ("PATH", path.as_str()),
        ("GUI_RECORD_SHOT", shot.to_str().ok_or("path")?),
        ("STATUS", status),
    ];
    let args: Vec<&Path> = flags
        .iter()
        .map(Path::new)
        .chain([flow_file.as_path(), out.as_path()])
        .collect();
    let (code, _, err) = run_script("gui-record.sh", &args, "", &env)?;
    let mut written: Vec<String> = fs::read_dir(&out)
        .into_iter()
        .flatten()
        .flatten()
        .map(|entry| entry.file_name().to_string_lossy().into_owned())
        .collect();
    written.sort();

    Ok((code, err, written))
}

#[cfg(target_os = "linux")]
#[rstest]
#[case::writes_all_three("scenario full\nsize 64x48\n", "0", 0, "", &["tour.gif", "tour.mp4", "tour.png"])]
#[case::failed_step_keeps_the_last_frame("scenario full\nsize 64x48\n", "3", 3, "tour.flow failed", &["tour-failed.png"])]
#[case::gif_over_the_limit("scenario full\nsize 64x48\ngif-max-bytes 3\n", "0", 1, "over the 3 byte limit", &["tour.gif", "tour.mp4", "tour.png"])]
#[case::trailing_text_on_a_header("scenario full\nsize 64x48\ngif-max-bytes 3 # tiny\n", "0", 1, "takes one value", &[])]
#[case::no_scenario("size 64x48\n", "0", 1, "needs a line: scenario", &[])]
#[case::odd_size("scenario full\nsize 63x48\n", "0", 1, "needs a line: size", &[])]
fn gui_record_writes_the_media_or_says_why(
    #[case] flow: &str,
    #[case] status: &str,
    #[case] want: i32,
    #[case] refusal: &str,
    #[case] files: &[&str],
) -> Result<(), String> {
    let (code, err, written) = gui_record(&[], flow, status)?;

    assert_eq!(code, want, "{err}");
    assert!(err.contains(refusal), "{err}");
    assert_eq!(written, files);
    Ok(())
}

#[cfg(target_os = "linux")]
#[rstest]
#[case::passes_with_only_the_last_frame("0", 0, "", &["tour.png"])]
#[case::fails_keeping_the_last_frame("3", 3, "tour.flow failed", &["tour-failed.png"])]
fn gui_record_check_plays_a_flow_without_recording(
    #[case] status: &str,
    #[case] want: i32,
    #[case] refusal: &str,
    #[case] files: &[&str],
) -> Result<(), String> {
    let (code, err, written) = gui_record(&["--check"], "scenario full\nsize 64x48\n", status)?;

    assert_eq!(code, want, "{err}");
    assert!(err.contains(refusal), "{err}");
    assert_eq!(written, files);
    Ok(())
}

#[test]
fn demo_check_refuses_media_tracked_by_git() -> Result<(), String> {
    let root = demo_site("Says it.", CLIP_SHA256)?;
    fs::write(root.path().join("clip.gif"), "x").map_err(|error| error.to_string())?;
    let added = Command::new("git")
        .arg("-C")
        .arg(root.path())
        .args(["add", "clip.gif"])
        .status()
        .map_err(|error| error.to_string())?;
    assert!(added.success());

    let (code, err) = demo(root.path(), "check", "100")?;

    assert_eq!(code, 1);
    assert!(err.contains("media is tracked by git"), "{err}");
    Ok(())
}

#[test]
fn the_plugin_skills_lint_clean() {
    let (mut out, mut err) = (Vec::new(), Vec::new());

    let code = ob_work::skills_lint(
        &repo(),
        &["lint", "plugin", "plugin-review"],
        &mut out,
        &mut err,
    );

    assert_eq!(
        code,
        0,
        "{}{}",
        String::from_utf8_lossy(&out),
        String::from_utf8_lossy(&err)
    );
}

fn needs(results: &[(&str, &str)]) -> String {
    let entries: Vec<String> = results
        .iter()
        .map(|(job, result)| format!("\"{job}\":{{\"result\":\"{result}\"}}"))
        .collect();

    format!("{{{}}}", entries.join(","))
}

#[rstest]
#[case::intended_skips_pass(&[("changes", "success"), ("rs-test", "skipped"), ("nix-linux", "skipped")], "success", "false", 0)]
#[case::the_static_job_skips_with_the_rust_area(&[("changes", "success"), ("rs-static", "skipped")], "success", "false", 0)]
#[case::a_failed_job_fails(&[("changes", "success"), ("rs-test", "failure")], "success", "true", 1)]
#[case::a_cancelled_job_fails(&[("changes", "success"), ("rs-test", "cancelled")], "success", "true", 1)]
#[case::a_skipped_job_in_a_changed_area_fails(&[("changes", "success"), ("rs-test", "skipped")], "success", "true", 1)]
#[case::a_broken_changes_job_fails(&[("changes", "failure"), ("rs-test", "skipped")], "failure", "false", 1)]
#[case::the_lint_job_runs_for_rust_changes(&[("changes", "success"), ("rs-lint", "skipped")], "success", "true", 1)]
fn ci_ok_gates_on_the_changed_areas(
    #[case] jobs: &[(&str, &str)],
    #[case] changes: &str,
    #[case] rust: &str,
    #[case] code: i32,
) -> Result<(), String> {
    let env = [
        ("CHANGES_RESULT", changes),
        ("RUST", rust),
        ("NIX", "false"),
    ];

    assert_eq!(run_script("ci-ok.sh", &[], &needs(jobs), &env)?.0, code);
    Ok(())
}

#[rstest]
#[case::no_gui_change_skips("false", 0)]
#[case::a_gui_change_runs("true", 1)]
fn ci_ok_gates_the_macos_window_on_the_gui_area(
    #[case] gui: &str,
    #[case] code: i32,
) -> Result<(), String> {
    let jobs = needs(&[("changes", "success"), ("gui-mac", "skipped")]);
    let env = [
        ("CHANGES_RESULT", "success"),
        ("RUST", "true"),
        ("NIX", "false"),
        ("GUI", gui),
    ];

    assert_eq!(run_script("ci-ok.sh", &[], &jobs, &env)?.0, code);
    Ok(())
}

#[rstest]
#[case::unchanged_manifests_skip("false", 0)]
#[case::changed_manifests_run("true", 1)]
fn ci_ok_gates_the_budget_on_manifests(
    #[case] budget: &str,
    #[case] code: i32,
) -> Result<(), String> {
    let env = [
        ("CHANGES_RESULT", "success"),
        ("RUST", "true"),
        ("NIX", "false"),
        ("BUDGET", budget),
    ];
    let jobs = needs(&[("changes", "success"), ("rust-budget", "skipped")]);

    assert_eq!(run_script("ci-ok.sh", &[], &jobs, &env)?.0, code);
    Ok(())
}

fn docs_allowlist(files: &[&str]) -> Result<(i32, String), String> {
    let root = tempfile::tempdir().map_err(|error| error.to_string())?;
    for file in files {
        let path = root.path().join(file);
        fs::create_dir_all(path.parent().ok_or("no parent")?).map_err(|error| error.to_string())?;
        fs::write(path, "x\n").map_err(|error| error.to_string())?;
    }
    let (code, _, err) = run_script("docs-allowlist.sh", &[root.path()], "", &[])?;

    Ok((code, err))
}

#[rstest]
#[case::allowed_files_pass(&["docs/rust-style.md", "docs/stats-export.md"], 0)]
#[case::no_docs_folder_passes(&[], 0)]
#[case::a_decision_record_fails(&["docs/decisions/x.md"], 1)]
#[case::an_adr_fails(&["docs/adr-0001.md"], 1)]
#[case::a_spike_fails(&["docs/spikes/1-a.md"], 1)]
#[case::architecture_notes_fail(&["docs/architecture.md"], 1)]
#[case::a_migration_guide_fails(&["docs/MIGRATING-3.0.md"], 1)]
#[case::an_unlisted_doc_fails(&["docs/how-it-works.md"], 1)]
fn docs_allowlist_decides(#[case] files: &[&str], #[case] code: i32) -> Result<(), String> {
    assert_eq!(docs_allowlist(files)?.0, code);
    Ok(())
}

#[test]
fn docs_allowlist_names_the_file() -> Result<(), String> {
    let (_, err) = docs_allowlist(&["docs/how-it-works.md"])?;

    assert!(
        err.contains("docs/how-it-works.md: not on the docs/ allow-list"),
        "{err}"
    );
    Ok(())
}

const FAKE_GH: &str = r#"
gh() {
  local arg number=
  for arg in "$@"; do
    case $arg in number=*) number=${arg#number=} ;; esac
  done
  case "$1 $2" in
    "api graphql")
      if [ -n "$number" ]; then
        cat "$FAKE/parent-$number.json"
      else
        cat "$FAKE/open.json"
        echo '{"data":{"repository":{"issues":{"nodes":[]}}}}' >"$FAKE/open.json"
      fi
      ;;
    *) echo "$2 $3" >>"$FAKE/calls" ;;
  esac
}
"#;

fn close_parents(replies: &[(&str, &str)], reopened: &str) -> Result<String, String> {
    let fake = tempfile::tempdir().map_err(|error| error.to_string())?;
    for (file, reply) in replies.iter().chain(&[("gh.sh", FAKE_GH), ("calls", "")]) {
        fs::write(fake.path().join(file), reply).map_err(|error| error.to_string())?;
    }
    let dir = fake.path().to_str().ok_or("path is not UTF-8")?;
    let source = format!("{dir}/gh.sh");
    let env = [
        ("BASH_ENV", source.as_str()),
        ("FAKE", dir),
        ("GITHUB_REPOSITORY", "owner/name"),
        ("REOPENED_ISSUE", reopened),
    ];
    let (code, _, err) = run_script("close-parents.sh", &[], "", &env)?;
    assert_eq!(code, 0, "{err}");

    fs::read_to_string(fake.path().join("calls")).map_err(|error| error.to_string())
}

#[test]
fn only_a_parent_with_nothing_left_is_closed() -> Result<(), String> {
    let open = r#"{"data":{"repository":{"issues":{"nodes":[
        {"number":1,"body":"- [x] done","labels":{"nodes":[]},"subIssuesSummary":{"total":2,"completed":2}},
        {"number":2,"body":"","labels":{"nodes":[]},"subIssuesSummary":{"total":2,"completed":1}},
        {"number":3,"body":"","labels":{"nodes":[]},"subIssuesSummary":{"total":0,"completed":0}},
        {"number":4,"body":"Acceptance\n- [ ] verify","labels":{"nodes":[]},"subIssuesSummary":{"total":1,"completed":1}},
        {"number":5,"body":"1. [ ] verify","labels":{"nodes":[]},"subIssuesSummary":{"total":1,"completed":1}},
        {"number":6,"body":"","labels":{"nodes":[{"name":"keep-open"}]},"subIssuesSummary":{"total":1,"completed":1}}
    ]}}}}"#;

    assert_eq!(close_parents(&[("open.json", open)], "")?, "close 1\n");
    Ok(())
}

#[test]
fn a_reopened_child_reopens_only_parents_closed_as_completed() -> Result<(), String> {
    let parent = |number: u32, reason: &str, repo: &str| {
        format!(
            r#"{{"data":{{"repository":{{"issue":{{"parent":{{"number":{number},"state":"CLOSED","stateReason":"{reason}","repository":{{"nameWithOwner":"{repo}"}}}}}}}}}}}}"#
        )
    };
    let (of_ten, of_nine) = (
        parent(9, "COMPLETED", "owner/name"),
        parent(8, "NOT_PLANNED", "owner/name"),
    );
    let of_eleven = parent(7, "COMPLETED", "owner/other");
    let replies = [
        ("parent-10.json", of_ten.as_str()),
        ("parent-9.json", of_nine.as_str()),
    ];

    assert_eq!(close_parents(&replies, "10")?, "reopen 9\n");
    assert_eq!(close_parents(&[("parent-11.json", &of_eleven)], "11")?, "");
    Ok(())
}

/// The one file that may spell a colour.
const TOKEN_MODULE: &str = "crates/ob-gui-api/src/theme.rs";

/// `0xRRGGBB` (or with two more digits), a `"#rrggbb"` string, or an `rgb` call on a number.
fn spells_a_colour(code: &str) -> bool {
    let hex_number = code.split("0x").skip(1).any(|rest| {
        let digits = rest
            .chars()
            .take_while(|ch| ch.is_ascii_hexdigit() || *ch == '_')
            .filter(char::is_ascii_hexdigit)
            .count();
        digits == 6 || digits == 8
    });
    let hex_string = code.split("\"#").skip(1).any(|rest| {
        let digits = rest.chars().take_while(char::is_ascii_hexdigit).count();
        matches!(digits, 3 | 6 | 8) && rest.chars().nth(digits) == Some('"')
    });
    let call = ["rgb(", "rgba(", "hsla("].iter().any(|name| {
        code.split(name)
            .skip(1)
            .any(|rest| rest.starts_with(|ch: char| ch.is_ascii_digit()))
    });

    hex_number || hex_string || call
}

/// Comments and the trailing test module are ignored.
fn colour_lines(source: &str) -> Vec<usize> {
    let test_module = "#[cfg(test)]\nmod ";
    let inline = source.match_indices(test_module).find_map(|(at, _)| {
        let (before, module) = source.split_at_checked(at)?;
        module.lines().nth(1)?.ends_with('{').then_some(before)
    });
    let code = inline.unwrap_or(source);

    code.lines()
        .zip(1..)
        .filter(|(line, _)| !line.trim_start().starts_with("//") && spells_a_colour(line))
        .map(|(_, number)| number)
        .collect()
}

#[rstest]
#[case::hex_number("    background: 0x001e_1e1e,", &[1])]
#[case::short_hex_number("let c = rgb(0x2b2b2b);", &[1])]
#[case::hex_string("set(\"#2b2b2b\")", &[1])]
#[case::rgb_of_numbers("fill(rgb(255, 0, 0))", &[1])]
#[case::a_token("rgb(theme.color(Token::Deck).hex())", &[])]
#[case::a_byte_mask("value & 0xff", &[])]
#[case::an_issue_number("\"#1942\"", &[])]
#[case::a_comment("/// Reads `\"#2b2b2b\"`.", &[])]
#[case::a_test_module("fn a() {}\n#[cfg(test)]\nmod tests {\n    const C: u32 = 0x2b2b2b;\n}", &[])]
#[case::after_a_test_module_declaration("#[cfg(test)]\nmod stub;\nconst C: u32 = 0x2b2b2b;", &[3])]
fn colour_literals_are_found(#[case] source: &str, #[case] want: &[usize]) {
    assert_eq!(colour_lines(source), want);
}

fn rust_sources(dir: &Path, found: &mut Vec<PathBuf>) -> Result<(), String> {
    for entry in fs::read_dir(dir).map_err(|error| format!("{}: {error}", dir.display()))? {
        let path = entry.map_err(|error| error.to_string())?.path();
        if path.is_dir() {
            rust_sources(&path, found)?;
        } else if path.extension().is_some_and(|extension| extension == "rs") {
            found.push(path);
        }
    }

    Ok(())
}

#[test]
fn gui_colours_come_from_the_token_module() -> Result<(), String> {
    let crates = repo().join("crates");
    let mut sources = Vec::new();
    for entry in fs::read_dir(&crates).map_err(|error| error.to_string())? {
        let entry = entry.map_err(|error| error.to_string())?;
        let name = entry.file_name().to_string_lossy().into_owned();
        if name.starts_with("ob-gui") || name.starts_with("ob-terminal") {
            rust_sources(&entry.path().join("src"), &mut sources)?;
        }
    }
    let token_module = repo().join(TOKEN_MODULE);
    assert!(sources.contains(&crates.join("ob-gui-api/src/theme.rs")));

    let mut spelled = Vec::new();
    for path in sources {
        // The screensaver is always dark: its art keeps its own palette in one file.
        if path.ends_with("ob-gui-api/src/theme.rs")
            || path.ends_with("ob-gui-screensaver/src/palette.rs")
        {
            continue;
        }
        let source = fs::read_to_string(&path).map_err(|error| error.to_string())?;
        for line in colour_lines(&source) {
            spelled.push(format!("{}:{line}", path.display()));
        }
    }

    assert_eq!(
        spelled,
        Vec::<String>::new(),
        "take these colours from a token in {}",
        token_module.display()
    );

    Ok(())
}

const SHELL_PROGRAMS: [&str; 4] = ["overbridge ", "gh ", "git ", "jira "];

#[test]
fn no_text_for_agents_says_to_run_gh_issue() -> Result<(), String> {
    let root = repo();
    let mut files = vec![
        root.join("crates/ob-ws/src/brief.md"),
        root.join("crates/ob-ws/src/orchestrator.md"),
    ];

    for dir in ["plugin/skills", "plugin-review/skills"] {
        markdown_under(&root.join(dir), &mut files)?;
    }

    let mut told = Vec::new();

    for path in files {
        let text = fs::read_to_string(&path).map_err(|err| format!("{path:?}: {err}"))?;
        told.extend(
            text.lines()
                .filter(|line| line.contains("gh issue "))
                .map(|line| format!("{}: {line}", path.display())),
        );
    }

    assert_eq!(told, Vec::<String>::new());
    Ok(())
}

const GUARD_EXCEPTIONS: [(&str, &str); 1] = [("plugin/skills/ship-pr/stacked.md", "gh stack link")];

fn markdown_under(dir: &Path, out: &mut Vec<PathBuf>) -> Result<(), String> {
    for entry in fs::read_dir(dir).map_err(|error| format!("{}: {error}", dir.display()))? {
        let path = entry.map_err(|error| error.to_string())?.path();
        if path.is_dir() {
            markdown_under(&path, out)?;
        } else if path.extension().is_some_and(|kind| kind == "md") {
            out.push(path);
        }
    }
    Ok(())
}

fn without_placeholders(line: &str) -> String {
    let mut out = String::new();
    let mut rest = line;
    while let Some((head, tail)) = rest.split_once('<') {
        out.push_str(head);
        match tail.split_once('>') {
            Some((name, after)) if !name.is_empty() && !name.starts_with(['<', ' ']) => {
                out.push('x');
                rest = after;
            }
            _ => {
                out.push('<');
                rest = tail;
            }
        }
    }
    out.push_str(rest);
    out
}

fn fenced_commands(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut shell: Option<bool> = None;
    let mut held = String::new();
    for line in text.lines() {
        let line = line.trim_start();
        if let Some(language) = line.strip_prefix("```") {
            shell = match shell {
                Some(_) => None,
                None => Some(matches!(language.trim(), "sh" | "bash" | "shell" | "zsh")),
            };
            continue;
        }
        let Some(tagged) = shell else { continue };
        if let Some(head) = line.strip_suffix('\\') {
            held.push_str(head);
            continue;
        }
        let command = format!("{held}{line}");
        held.clear();
        let runs = tagged
            || SHELL_PROGRAMS
                .iter()
                .any(|program| command.starts_with(program));
        if runs && !command.is_empty() && !command.starts_with('#') {
            out.push(without_placeholders(&command));
        }
    }
    out
}

#[rstest]
#[case::tagged("```sh\nls <dir>\n# note\n```\n", &["ls x"])]
#[case::continued("```bash\ngh pr view \\\n  1\n```\n", &["gh pr view 1"])]
#[case::untagged_keeps_known_programs("```\ngit log\n{\"a\": 1}\n```\n", &["git log"])]
#[case::other_language("```json\n{}\n```\n", &[])]
#[case::prose("run `git log`\n", &[])]
#[case::redirect_kept("```sh\ncat < in > out\n```\n", &["cat < in > out"])]
fn commands_come_from_fences(#[case] text: &str, #[case] want: &[&str]) {
    assert_eq!(fenced_commands(text), want);
}

fn guard_refusal(command: &str, orchestrator_only: bool) -> Result<Option<String>, String> {
    let input = serde_json::from_value(serde_json::json!({
        "tool_name": "Bash",
        "tool_input": {"command": command},
        "cwd": "/ob/w1/app",
    }))
    .map_err(|error| error.to_string())?;
    let verdict = if orchestrator_only {
        orchestrator::check(
            &input,
            &OrchCtx {
                root: PathBuf::from("/ob"),
                plans_dir: PathBuf::from("/ob/.overbridge/orchestration/plans"),
                home: PathBuf::from("/home/u"),
                native: ob_guard::NativeMode::Off,
                native_allow: Vec::new(),
                native_loaded: false,
                gh_direct: ob_guard::gh_direct::GhDirect::Refused,
            },
            WORDS,
        )
    } else {
        check(
            &input,
            &Ctx {
                root: PathBuf::from("/ob"),
                ws: "w1".to_owned(),
                home: PathBuf::from("/home/u"),
                repos: Some(vec!["app".to_owned()]),
                gh_direct: ob_guard::gh_direct::GhDirect::Refused,
                ..Ctx::default()
            },
            WORDS,
        )
    };
    Ok(match verdict {
        Verdict::Block(why) => Some(why),
        Verdict::Allow | Verdict::Advice(_) | Verdict::Deferred(_) => None,
    })
}

const USER_RUN_SKILL: &str = "plugin/skills/workspace-admin/";

/// Fills `<id>` and drops `[optional]` markers, so the guard reads the words and not a redirect.
fn filled(command: &str) -> String {
    let mut out = String::new();
    let mut rest = command;
    while let Some((before, tail)) = rest.split_once('<') {
        out.push_str(before);
        match tail.split_once('>') {
            Some((name, after)) if !name.is_empty() && !name.starts_with('<') => {
                out.push('1');
                rest = after;
            }
            _ => {
                out.push('<');
                rest = tail;
            }
        }
    }
    out.push_str(rest);
    out.replace(['[', ']'], "")
}

/// Code spans outside fences that hold a command.
fn inline_commands(text: &str) -> impl Iterator<Item = &str> {
    let mut fenced = false;
    text.lines()
        .filter(move |line| {
            let fence = line.trim_start().starts_with("```");
            fenced ^= fence;
            !fence && !fenced
        })
        .flat_map(|line| line.split('`').skip(1).step_by(2))
        .filter(|span| span.starts_with("overbridge "))
}

/// Each `mcp__overbridge__<tool> {args}` the text names that the tool table does not take.
fn unknown_tool_calls(text: &str, table: &serde_json::Value) -> Vec<String> {
    text.split("mcp__overbridge__")
        .skip(1)
        .filter_map(|rest| {
            let end = rest
                .find(|ch: char| !(ch.is_ascii_lowercase() || ch == '_'))
                .unwrap_or(rest.len());
            let (name, tail) = rest.split_at(end);
            let spec = table["tools"]
                .as_array()?
                .iter()
                .find(|tool| tool["tool"] == name);
            let Some(spec) = spec else {
                return Some(name.to_owned());
            };
            let args = tail
                .strip_prefix(' ')
                .filter(|args| args.starts_with('{'))?;
            let Some(Ok(serde_json::Value::Object(args))) =
                serde_json::Deserializer::from_str(args)
                    .into_iter::<serde_json::Value>()
                    .next()
            else {
                return Some(format!("{name}: unreadable arguments"));
            };
            let takes = |key: &str| {
                ["positionals", "flags"].into_iter().any(|list| {
                    spec[list]
                        .as_array()
                        .is_some_and(|rows| rows.iter().any(|row| row["name"] == key))
                })
            };
            args.keys()
                .find(|key| !takes(key))
                .map(|key| format!("{name}: no argument {key}"))
        })
        .collect()
}

#[test]
fn skills_name_real_tools_and_arguments() -> Result<(), String> {
    let root = repo();
    let table: serde_json::Value = serde_json::from_str(&read("proto/native-tools.json")?)
        .map_err(|error| error.to_string())?;
    let mut files = Vec::new();
    for dir in ["plugin/skills", "plugin-review/skills"] {
        markdown_under(&root.join(dir), &mut files)?;
    }
    files.sort();
    let mut unknown = Vec::new();
    for path in files.iter().filter(|path| !path.ends_with("tools.md")) {
        let text = fs::read_to_string(path).map_err(|error| error.to_string())?;
        unknown.extend(
            unknown_tool_calls(&text, &table)
                .into_iter()
                .map(|why| format!("{}: {why}", path.display())),
        );
    }

    assert_eq!(unknown, Vec::<String>::new());
    Ok(())
}

fn native_refusal(command: &str) -> Result<Option<String>, String> {
    let input = serde_json::from_value(serde_json::json!({
        "tool_name": "Bash",
        "tool_input": {"command": filled(command)},
        "cwd": "/ob/w1/app",
    }))
    .map_err(|error| error.to_string())?;
    let verdict = check(
        &input,
        &Ctx {
            root: PathBuf::from("/ob"),
            ws: "w1".to_owned(),
            home: PathBuf::from("/home/u"),
            repos: Some(vec!["app".to_owned()]),
            native: ob_guard::NativeMode::Ban,
            native_loaded: true,
            ..Ctx::default()
        },
        WORDS,
    );
    Ok(match verdict {
        Verdict::Block(why) => Some(why).filter(|why| why.starts_with("call the native tool")),
        Verdict::Allow | Verdict::Advice(_) | Verdict::Deferred(_) => None,
    })
}

#[rstest]
#[case::placeholder("overbridge item brief <id>", true)]
#[case::optional_flag("overbridge pr status [--pr <n>]", true)]
#[case::stays_shell("overbridge check <repo> -- just test", false)]
fn a_command_with_a_native_tool_is_found(
    #[case] command: &str,
    #[case] found: bool,
) -> Result<(), String> {
    assert_eq!(native_refusal(command)?.is_some(), found);
    Ok(())
}

#[test]
fn skills_name_native_tools_instead_of_their_cli_form() -> Result<(), String> {
    let root = repo();
    let mut files = Vec::new();
    for dir in ["plugin/skills", "plugin-review/skills"] {
        markdown_under(&root.join(dir), &mut files)?;
    }
    files.sort();
    let mut refused = Vec::new();
    for path in files {
        let rel = path
            .strip_prefix(&root)
            .map_err(|error| error.to_string())?
            .to_string_lossy()
            .into_owned();
        let orchestrator_only = fs::read_to_string(path.with_file_name("SKILL.md"))
            .is_ok_and(|text| text.contains("description: 'Orchestrator only"));
        // the workspace guard is what refuses; the generated table lists every CLI form
        if rel.starts_with(USER_RUN_SKILL) || orchestrator_only || rel.ends_with("tools.md") {
            continue;
        }
        let text = read(&rel)?;
        let commands = fenced_commands(&text);
        for command in commands
            .iter()
            .map(AsRef::as_ref)
            .chain(inline_commands(&text))
        {
            if native_refusal(command)?.is_some() {
                refused.push(format!("{rel}: {command}"));
            }
        }
    }

    assert_eq!(refused, Vec::<String>::new());
    Ok(())
}

#[test]
fn fenced_skill_commands_pass_the_guard() -> Result<(), String> {
    let root = repo();
    let mut files = Vec::new();
    for dir in ["plugin/skills", "plugin-review/skills"] {
        markdown_under(&root.join(dir), &mut files)?;
    }
    files.sort();
    let mut refused = Vec::new();
    let mut excepted = Vec::new();
    for path in files {
        let rel = path
            .strip_prefix(&root)
            .map_err(|error| error.to_string())?
            .to_string_lossy()
            .into_owned();
        if rel.starts_with(USER_RUN_SKILL) {
            continue;
        }
        let skill_file = path.with_file_name("SKILL.md");
        let orchestrator_only = fs::read_to_string(skill_file)
            .is_ok_and(|text| text.contains("description: 'Orchestrator only"));
        for command in fenced_commands(&read(&rel)?) {
            let Some(why) = guard_refusal(&command, orchestrator_only)? else {
                continue;
            };
            match GUARD_EXCEPTIONS
                .iter()
                .find(|(file, start)| rel.ends_with(file) && command.starts_with(start))
            {
                Some(exception) => excepted.push(*exception),
                None => refused.push(format!("{rel}: {command}: {why}")),
            }
        }
    }
    excepted.dedup();

    assert_eq!(refused, Vec::<String>::new());
    assert_eq!(excepted, GUARD_EXCEPTIONS);
    Ok(())
}

fn reason_words(source: &str) -> Vec<&str> {
    source
        .split_once("impl Reason {")
        .and_then(|(_, body)| body.split_once("\n}"))
        .map_or_else(Vec::new, |(body, _)| {
            body.lines()
                .filter_map(|line| line.trim().strip_prefix("Self::"))
                .filter_map(|arm| arm.split('"').nth(1))
                .collect()
        })
}

fn missing_reasons<'a>(words: &[&'a str], table: &str) -> Vec<&'a str> {
    let rows: Vec<&str> = table
        .lines()
        .filter(|line| line.starts_with('|'))
        .filter_map(|line| line.split('|').nth(2))
        .collect();
    words
        .iter()
        .copied()
        .filter(|word| !rows.iter().any(|cell| cell.contains(&format!("`{word}`"))))
        .collect()
}

#[rstest]
#[case::arms("impl Reason {\n    Self::A => \"a\",\n    Self::BeeSea => \"b-c\",\n}\n", &["a", "b-c"])]
#[case::other_impl("impl Verdict {\n    Self::A => \"a\",\n}\n", &[])]
fn reason_words_are_read(#[case] source: &str, #[case] want: &[&str]) {
    assert_eq!(reason_words(source), want);
}

#[rstest]
#[case::listed("| v | `a`, `b` | x |\n", &[])]
#[case::absent("| v | `a` | `b` |\nprose `b`\n", &["b"])]
fn reasons_are_looked_up_in_the_reason_column(#[case] table: &str, #[case] want: &[&str]) {
    assert_eq!(missing_reasons(&["a", "b"], table), want);
}

#[test]
fn the_cleanup_table_lists_every_reason() -> Result<(), String> {
    let source = read("crates/ob-life/src/cleanup_scan.rs")?;
    let words = reason_words(&source);

    assert!(words.contains(&"merged"), "{words:?}");
    assert_eq!(
        missing_reasons(&words, &skill("cleanup/SKILL.md")?),
        Vec::<&str>::new()
    );
    Ok(())
}

const CI_RUNS: &str = r#"[
  {"databaseId":1,"workflowName":"ci","headBranch":"a","headSha":"s1","conclusion":"success","createdAt":"2026-01-01T00:00:00Z"},
  {"databaseId":2,"workflowName":"ci","headBranch":"b","headSha":"s2","conclusion":"failure","createdAt":"2026-01-01T01:00:00Z"},
  {"databaseId":3,"workflowName":"ci","headBranch":"c","headSha":"s3","conclusion":"cancelled","createdAt":"2026-01-01T02:00:00Z"}
]"#;

/// Run 1 is green: lint, then build. Run 2 fails its test once and passes on the second attempt. Run 3 was cancelled with a job still queued.
const CI_JOBS: &str = r#"
{"id":11,"run_id":1,"run_attempt":1,"name":"lint","conclusion":"success","labels":["ubuntu-latest"],"created_at":"2026-01-01T00:00:00Z","started_at":"2026-01-01T00:01:00Z","completed_at":"2026-01-01T00:02:00Z"}
{"id":12,"run_id":1,"run_attempt":1,"name":"build","conclusion":"success","labels":["macos-14"],"created_at":"2026-01-01T00:02:00Z","started_at":"2026-01-01T00:03:00Z","completed_at":"2026-01-01T00:07:30Z"}
{"id":13,"run_id":1,"run_attempt":1,"name":"docs","conclusion":"skipped","labels":[],"created_at":"2026-01-01T00:00:00Z","started_at":"2026-01-01T00:00:00Z","completed_at":"2026-01-01T00:00:00Z"}
{"id":21,"run_id":2,"run_attempt":1,"name":"test","conclusion":"failure","labels":["ubuntu-latest"],"created_at":"2026-01-01T01:00:00Z","started_at":"2026-01-01T01:00:00Z","completed_at":"2026-01-01T01:03:00Z","steps":[{"name":"cargo test","conclusion":"failure"}]}
{"id":23,"run_id":2,"run_attempt":1,"name":"ok","conclusion":"failure","labels":["ubuntu-latest"],"created_at":"2026-01-01T01:03:00Z","started_at":"2026-01-01T01:03:00Z","completed_at":"2026-01-01T01:03:10Z"}
{"id":24,"run_id":2,"run_attempt":1,"name":"lint","conclusion":"success","labels":["ubuntu-latest"],"created_at":"2026-01-01T01:00:00Z","started_at":"2026-01-01T01:00:00Z","completed_at":"2026-01-01T01:01:00Z"}
{"id":25,"run_id":2,"run_attempt":2,"name":"lint","conclusion":"success","labels":["ubuntu-latest"],"created_at":"2026-01-01T01:10:00Z","started_at":"2026-01-01T01:00:00Z","completed_at":"2026-01-01T01:01:00Z"}
{"id":26,"run_id":2,"run_attempt":1,"name":"bench","conclusion":"cancelled","labels":["ubuntu-latest"],"created_at":"2026-01-01T01:00:00Z","started_at":"2026-01-01T01:00:00Z","completed_at":"2026-01-01T01:02:00Z","steps":[{"name":"bench","conclusion":"cancelled"}]}
{"id":22,"run_id":2,"run_attempt":2,"name":"test","conclusion":"success","labels":["ubuntu-latest"],"created_at":"2026-01-01T01:10:00Z","started_at":"2026-01-01T01:10:00Z","completed_at":"2026-01-01T01:13:00Z"}
{"id":31,"run_id":3,"run_attempt":1,"name":"lint","conclusion":"success","labels":["ubuntu-latest"],"created_at":"2026-01-01T02:00:00Z","started_at":"2026-01-01T02:00:00Z","completed_at":"2026-01-01T02:01:00Z"}
{"id":32,"run_id":3,"run_attempt":1,"name":"gui","conclusion":"cancelled","labels":["macos-14"],"created_at":"2026-01-01T02:00:00Z","started_at":"2026-01-01T02:00:00Z","completed_at":"2026-01-01T02:15:00Z","steps":[]}
"#;

#[rstest]
#[case::wall_includes_queueing("/workflows/0/wall/p50", "7.5")]
#[case::critical_path_is_execution_of_the_chain("/workflows/0/critical_path/p50", "5.5")]
#[case::half_the_finished_runs_are_red("/workflows/0/red_rate", "0.5")]
#[case::skipped_and_carried_over_jobs_are_left_out("/sample/jobs", "8")]
#[case::each_job_rounds_up_to_a_minute("/workflows/0/billed_minutes", "17")]
#[case::billed_minutes_per_pr("/per_pr/billed_minutes/p90", "10")]
#[case::failure_names_its_step("/failures/0/step", "\"cargo test\"")]
#[case::lone_failure("/failures/0/sole", "1")]
#[case::passed_on_the_same_commit("/failures/0/flaky", "1")]
#[case::only_cancelled_jobs_that_ran_take_time("/workflows/0/cancelled_minutes", "2")]
#[case::a_run_with_a_job_cancelled_in_the_queue_is_not_green("/workflows/0/wall/n", "1")]
fn audit_ci_computes(#[case] at: &str, #[case] want: &str) -> Result<(), String> {
    let dir = tempfile::tempdir().map_err(|error| error.to_string())?;
    let (runs, jobs) = (dir.path().join("runs"), dir.path().join("jobs"));
    fs::write(&runs, CI_RUNS).map_err(|error| error.to_string())?;
    fs::write(&jobs, CI_JOBS).map_err(|error| error.to_string())?;
    let out = Command::new("jq")
        .args(["-n", "--slurpfile", "runs"])
        .arg(&runs)
        .args(["--slurpfile", "jobs"])
        .arg(&jobs)
        .arg("-f")
        .arg(repo().join("plugin/skills/audit-ci/ci-stats.jq"))
        .args(["--arg", "gates", "^ok$"])
        .output()
        .map_err(|error| error.to_string())?;
    let stats: serde_json::Value = serde_json::from_slice(&out.stdout)
        .map_err(|error| format!("{error}: {}", String::from_utf8_lossy(&out.stderr)))?;

    assert_eq!(
        stats.pointer(at).map(ToString::to_string),
        Some(want.to_owned())
    );
    Ok(())
}

const PROBED_REPL: &str =
    r#"{"hook_event_name":"PreToolUse","tool_name":"REPL","tool_use_id":"toolu_1"}"#;
const HARNESS_DELIVERY: &str =
    r#"{"message":{"content":[{"type":"tool_result","tool_use_id":"poll_1"}]}}"#;

#[rstest]
#[case::holds(&[PROBED_REPL], HARNESS_DELIVERY, 0)]
#[case::the_models_own_poll(
    &[PROBED_REPL, r#"{"hook_event_name":"PreToolUse","tool_name":"Poll","tool_use_id":"toolu_2"}"#],
    HARNESS_DELIVERY,
    0
)]
#[case::hook_before_a_harness_poll(
    &[PROBED_REPL, r#"{"hook_event_name":"PreToolUse","tool_name":"Poll","tool_use_id":"poll_1"}"#],
    HARNESS_DELIVERY,
    1
)]
#[case::hook_under_a_new_id_prefix(
    &[PROBED_REPL, r#"{"hook_event_name":"PostToolUse","tool_name":"Poll","tool_use_id":"harness_1"}"#],
    "{}",
    1
)]
#[case::unreadable_poll_id(
    &[PROBED_REPL, r#"{"hook_event_name":"PreToolUse","tool_name":"Poll","tool_use_id":123}"#],
    HARNESS_DELIVERY,
    2
)]
#[case::hooks_never_loaded(&[], HARNESS_DELIVERY, 2)]
#[case::no_harness_poll(&[PROBED_REPL], "{}", 2)]
fn the_harness_poll_check_judges_a_probe(
    #[case] hooks: &[&str],
    #[case] transcript: &str,
    #[case] code: i32,
) -> Result<(), String> {
    let dir = tempfile::tempdir().map_err(|error| error.to_string())?;
    let (log, session) = (dir.path().join("hooks"), dir.path().join("session"));
    fs::write(&log, hooks.join("\n")).map_err(|error| error.to_string())?;
    fs::write(&session, transcript).map_err(|error| error.to_string())?;
    let (got, _, stderr) = run_script(
        "harness-poll.sh",
        &[Path::new("judge"), &log, &session],
        "",
        &[],
    )?;

    assert_eq!(got, code, "{stderr}");
    Ok(())
}
