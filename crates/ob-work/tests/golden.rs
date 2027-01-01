//! `ob-work` against `tests/golden`: what `overbridge` prints over the fixture root there (frozen; edit by
//! hand).

use ob_provider_github_actions_run::CI;
use std::error::Error;
use std::path::{Path, PathBuf};

use ob_cli::{Env, GitCli};
use ob_work::skill::{Host, begin, prereqs};
use ob_work::{Exit, Io, ROUTES, run};
use pretty_assertions::assert_eq;

const ITEMS: ob_work::ItemProviders = &[
    ob_provider_github_issues_run::ITEMS,
    ob_provider_jira_run::ITEMS,
];
/// The bots the binaries link.
const BOTS: ob_prlist::Bots = ob_prlist::Bots(&[
    ob_provider_copilot_run::BOT,
    ob_provider_coderabbit_run::BOT,
]);

const PROVIDERS: ob_provider::Registry = ob_provider::registry![
    ob_provider_typescript::PROVIDER,
    ob_provider_git_hooks::PROVIDER,
];

type Res<T> = Result<T, Box<dyn Error>>;

fn golden() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/golden")
}

fn utf8(path: &Path) -> Res<&str> {
    path.to_str()
        .ok_or_else(|| format!("{} is not utf-8", path.display()).into())
}

fn copy(from: &Path, to: &Path) -> Res<()> {
    std::fs::create_dir_all(to)?;

    for entry in std::fs::read_dir(from)? {
        let entry = entry?;
        let target = to.join(entry.file_name());

        if entry.file_type()?.is_dir() {
            copy(&entry.path(), &target)?;
        } else {
            std::fs::copy(entry.path(), &target)?;
        }
    }

    Ok(())
}

/// A copy of the fixture root (outside any git checkout) and the process context over it.
struct World {
    _dir: tempfile::TempDir,
    root: PathBuf,
    env: Env,
    host: Host,
}

fn world() -> Res<World> {
    let dir = tempfile::tempdir()?;
    let root = dir.path().canonicalize()?;

    copy(&golden().join("root"), &root)?;
    let env = Env {
        cwd: root.join("w/app"),
        root: root.clone(),
        name: Some("w".to_owned()),
        vocabulary: ob_provider_all::PROVIDERS.vocabulary(),
    };
    let host = Host {
        home: root.join("home"),
        claude_config_dir: Some(root.join("claude")),
    };

    Ok(World {
        _dir: dir,
        root,
        env,
        host,
    })
}

fn want(file: &str) -> Res<String> {
    Ok(std::fs::read_to_string(golden().join(file))?)
}

#[test]
fn diff_toggle_writes_what_typescript_writes() -> Res<()> {
    let fixture = world()?;
    let file = fixture.root.join(".overbridge/diff-view/w.json");
    let mut seen = String::new();

    for switch in ["scope", "context", "mode", "scope"] {
        assert_eq!(printed(&fixture, &["diff", "--toggle", switch])?, "");
        seen.push_str(&std::fs::read_to_string(&file)?);
        seen.push('\n');
    }

    assert_eq!(seen, want("diff-view-file.txt")?);

    Ok(())
}

/// What a command printed, with the fixture root named `<ROOT>` and the time zeroed.
fn shown(world: &World, text: &str) -> Res<String> {
    let at = regex_free_zero_at(text);

    Ok(at.replace(utf8(&world.root)?, "<ROOT>"))
}

fn regex_free_zero_at(text: &str) -> String {
    let Some(at) = text.find("\"at\":") else {
        return text.to_owned();
    };
    let (head, rest) = text.split_at(at.saturating_add(5));
    let digits = rest.bytes().take_while(u8::is_ascii_digit).count();

    format!("{head}0{}", rest.get(digits..).unwrap_or_default())
}

fn printed(world: &World, args: &[&str]) -> Res<String> {
    let args: Vec<String> = args.iter().map(|arg| (*arg).to_owned()).collect();
    let (mut out, mut err) = (Vec::new(), Vec::new());
    let exit = {
        let mut io = Io {
            now_ms: 1_797_425_304_901,
            out: &mut out,
            err: &mut err,
        };

        match args.as_slice() {
            [first] if first == "prereqs" => prereqs(&world.host, &mut io),
            [first, rest @ ..] if first == "skill" => {
                let rest: Vec<&str> = rest.iter().map(String::as_str).collect();

                begin(&world.env, &GitCli, &world.host, &rest, &mut io)
            }
            _ => run(
                (&world.env, BOTS),
                &args,
                (PROVIDERS, CI.runs, ob_provider_github_run::FORGE, ITEMS),
                &mut io,
            ),
        }
    };

    assert_eq!(exit, Exit::Code(0), "{args:?}");

    Ok(String::from_utf8(out)?)
}

/// The commands the golden files cover, as the arguments and the file holding what they print.
const CASES: &[(&[&str], &str)] = &[
    (&["whoami"], "whoami.txt"),
    (&["ahead"], "ahead.txt"),
    (&["ahead", "--json"], "ahead-json.txt"),
    (&["prereqs"], "prereqs.txt"),
    (&["app"], "app-list.txt"),
    (&["app", "web", "status"], "app-web.txt"),
    (&["app", "db"], "app-db.txt"),
    (&["app", "web", "log"], "app-log.txt"),
    (&["decorators", "ls"], "decorators-ls.txt"),
    (&["decorators", "refresh", "lint"], "decorators-refresh.txt"),
    (&["decorators", "refresh"], "decorators-refresh-all.txt"),
    (
        &[
            "skill",
            "begin",
            "loop-item",
            "--phase",
            "plan,read-item",
            "--config",
            "commands.test,loop.pr",
        ],
        "skill-begin.txt",
    ),
];

#[test]
fn commands_print_what_typescript_prints() -> Res<()> {
    for (args, file) in CASES {
        let world = world()?;

        assert_eq!(
            shown(&world, &printed(&world, args)?)?,
            want(file)?,
            "{args:?}"
        );
    }

    Ok(())
}

#[test]
fn phase_writes_what_typescript_writes() -> Res<()> {
    let world = world()?;

    assert_eq!(
        printed(&world, &["phase", "implement", "--stack", "2/3"])?,
        ""
    );
    let file = std::fs::read_to_string(world.root.join(".overbridge/phase/w.json"))?;

    assert_eq!(shown(&world, &file)?, want("phase-implement.txt")?);

    Ok(())
}

/// A source repo with one commit on `main`, for a clone.
fn source(dir: &Path) -> Res<PathBuf> {
    let src = dir.join("src");
    let git = |args: &[&str]| -> Res<()> {
        let ok = std::process::Command::new("git")
            .args(["-c", "user.name=t", "-c", "user.email=t@t"])
            .args(args)
            .current_dir(&src)
            .status()?
            .success();

        assert!(ok, "{args:?}");

        Ok(())
    };

    std::fs::create_dir_all(&src)?;
    git(&["init", "-q", "-b", "main"])?;
    git(&["commit", "-q", "--allow-empty", "-m", "one"])?;

    Ok(src)
}

#[test]
fn init_and_repo_add_write_what_typescript_writes() -> Res<()> {
    let dir = tempfile::tempdir()?;
    let base = dir.path().canonicalize()?;
    let root = base.join("root");
    let src = source(&base)?;
    let writer = World {
        _dir: dir,
        env: Env {
            cwd: base.clone(),
            root: root.clone(),
            name: None,
            vocabulary: ob_provider_all::PROVIDERS.vocabulary(),
        },
        root,
        host: Host {
            home: base,
            claude_config_dir: None,
        },
    };
    let url = utf8(&src)?;
    let root_text = utf8(&writer.root)?;
    let words = |args: &[&str]| -> Res<(Exit, String, String)> {
        let args: Vec<String> = args.iter().map(|left| (*left).to_owned()).collect();
        let (mut out, mut err) = (Vec::new(), Vec::new());
        let exit = run(
            (&writer.env, BOTS),
            &args,
            (PROVIDERS, CI.runs, ob_provider_github_run::FORGE, ITEMS),
            &mut Io {
                now_ms: 0,
                out: &mut out,
                err: &mut err,
            },
        );
        let show = |second: Vec<u8>| -> Res<String> {
            Ok(String::from_utf8(second)?
                .replace(root_text, "<ROOT>")
                .replace(url, "<SRC>"))
        };

        Ok((exit, show(out)?, show(err)?))
    };

    assert_eq!(
        words(&["init"])?,
        (Exit::Code(0), want("init.txt")?, String::new())
    );
    assert_eq!(
        words(&["repo", "add", "alpha", url, "--branch", "main"])?,
        (Exit::Code(0), String::new(), want("repo-add-alpha.txt")?)
    );
    assert_eq!(
        words(&["repo", "add", "beta", url])?,
        (Exit::Code(0), String::new(), want("repo-add-beta.txt")?)
    );
    assert_eq!(
        shown(
            &writer,
            &std::fs::read_to_string(writer.root.join("repos.toml"))?
        )?
        .replace(url, "<SRC>"),
        want("repos-after-add.toml")?
    );
    for (args, said) in [
        (
            ["repo", "add", "beta", url].as_slice(),
            "overbridge: repo 'beta' already registered\n",
        ),
        (
            ["repo", "add", "bad name", url].as_slice(),
            "overbridge: invalid repo name 'bad name' (letters, digits, - and _)\n",
        ),
        (
            ["repo", "add", "only-name"].as_slice(),
            "overbridge: usage: overbridge repo add <name> <url> [--branch b]\n",
        ),
        (
            ["repo", "add", "x", url, "--branch"].as_slice(),
            "overbridge: Option '--branch <value>' argument missing\n",
        ),
    ] {
        assert_eq!(
            words(args)?,
            (Exit::Code(1), String::new(), said.to_owned()),
            "{args:?}"
        );
    }
    assert_eq!(
        words(&["init", "extra"])?,
        (Exit::Code(0), want("init.txt")?, String::new())
    );

    Ok(())
}

#[test]
fn decorators_refresh_writes_what_typescript_writes() -> Res<()> {
    let fixture = world()?;

    printed(&fixture, &["decorators", "refresh", "lint"])?;
    let file = std::fs::read_to_string(
        fixture
            .root
            .join(".overbridge/decorators/lint.refresh.json"),
    )?;

    assert_eq!(
        shown(&fixture, &file)?,
        want("decorators-refresh-file.txt")?
    );

    Ok(())
}

#[test]
fn diff_focus_writes_what_typescript_writes() -> Res<()> {
    let fixture = world()?;

    for path in ["/a/one.rs", "/a/two.rs", "/a/one.rs"] {
        assert_eq!(printed(&fixture, &["diff", "focus", path])?, "");
    }
    let file = std::fs::read_to_string(fixture.root.join(".overbridge/diff-focus/w.json"))?;

    assert_eq!(file, want("diff-focus-file.txt")?);

    Ok(())
}

/// What the server answers a `gh` read: the reply file both sides replay.
struct Replay(String);

impl ob_work::Server for Replay {
    fn post(&self, _path: &str, _body: &str) -> Option<(u16, String)> {
        Some((200, self.0.clone()))
    }
}

#[test]
fn gh_prints_what_typescript_prints() -> Res<()> {
    let reply = want("gh-reply.json")?;

    for (args, file) in [
        (
            ["issues", "12", "13", "--repo", "acme/app"].as_slice(),
            "gh-issues.txt",
        ),
        (
            ["issues", "12", "13", "--repo", "acme/app", "--json"].as_slice(),
            "gh-issues-json.txt",
        ),
    ] {
        let ws = world()?;
        let words: Vec<String> = std::iter::once("gh")
            .chain(args.iter().copied())
            .map(str::to_owned)
            .collect();
        let (mut out, mut err) = (Vec::new(), Vec::new());
        let exit = ob_work::run_with(
            (&ws.env, BOTS),
            &words,
            &Replay(reply.clone()),
            (PROVIDERS, CI.runs, ob_provider_github_run::FORGE, ITEMS),
            &mut Io {
                now_ms: 0,
                out: &mut out,
                err: &mut err,
            },
        );

        assert_eq!(exit, Exit::Code(0), "{args:?}");
        assert_eq!(String::from_utf8(out)?, want(file)?, "{args:?}");
        assert!(err.is_empty(), "{args:?}");
    }

    Ok(())
}

fn git_in(dir: &Path, args: &[&str]) -> Res<()> {
    let out = std::process::Command::new("git")
        .arg("-C")
        .arg(dir)
        .args(args)
        .env("GIT_AUTHOR_NAME", "t")
        .env("GIT_AUTHOR_EMAIL", "t@x")
        .env("GIT_COMMITTER_NAME", "t")
        .env("GIT_COMMITTER_EMAIL", "t@x")
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_SYSTEM", "/dev/null")
        .output()?;

    assert!(
        out.status.success(),
        "{args:?}: {}",
        String::from_utf8_lossy(&out.stderr)
    );

    Ok(())
}

fn commit_file(dir: &Path, file: &str) -> Res<()> {
    std::fs::write(dir.join(file), file)?;
    git_in(dir, &["add", "-A"])?;
    git_in(dir, &["commit", "-q", "-m", file])?;

    Ok(())
}

/// The stack `l1 <- l2 <- top` in `w/app`: `l1` equals origin, origin's `l2` is one ahead, `top` (checked
/// out) is unpushed.
fn stack_world() -> Res<World> {
    let ws_w = world()?;
    let (origin, work, other) = (
        ws_w.root.join("origin.git"),
        ws_w.root.join("w/app"),
        ws_w.root.join("other"),
    );
    let state = |pred: &Path| utf8(pred).map(str::to_owned);

    git_in(
        &ws_w.root,
        &["init", "-q", "--bare", "-b", "main", &state(&origin)?],
    )?;
    git_in(
        &ws_w.root,
        &["clone", "-q", &state(&origin)?, &state(&other)?],
    )?;
    git_in(&other, &["checkout", "-q", "-b", "main"])?;
    commit_file(&other, "a.txt")?;
    git_in(&other, &["push", "-q", "origin", "main"])?;
    git_in(
        &ws_w.root,
        &[
            "clone",
            "-q",
            &state(&origin)?,
            &state(&ws_w.root.join("w/app.new"))?,
        ],
    )?;
    std::fs::remove_dir_all(&work)?;
    std::fs::rename(ws_w.root.join("w/app.new"), &work)?;
    for (branch, file) in [("l1", "l1.txt"), ("l2", "l2.txt")] {
        git_in(&work, &["checkout", "-q", "-b", branch])?;
        commit_file(&work, file)?;
        git_in(&work, &["push", "-q", "origin", branch])?;
    }
    git_in(&other, &["fetch", "-q"])?;
    git_in(&other, &["checkout", "-q", "-b", "l2", "origin/l2"])?;
    commit_file(&other, "x.txt")?;
    git_in(&other, &["push", "-q", "origin", "l2"])?;
    git_in(&work, &["checkout", "-q", "-b", "top"])?;
    commit_file(&work, "top.txt")?;
    std::fs::create_dir_all(ws_w.root.join(".bare/app.git"))?;
    std::fs::write(
        ws_w.root.join(".bare/app.git/gh-stack"),
        r#"{"stacks":[{"number":1,"trunk":{"branch":"main"},"branches":[{"branch":"l1"},{"branch":"l2"},{"branch":"top"}]}]}"#,
    )?;

    Ok(ws_w)
}

#[test]
fn stack_verify_prints_what_typescript_prints() -> Res<()> {
    let ws_w = stack_world()?;

    for (args, code, file) in [
        (["stack", "verify"].as_slice(), 1, "stack-verify-dry.txt"),
        (
            ["stack", "verify", "--fix"].as_slice(),
            0,
            "stack-verify-fix.txt",
        ),
    ] {
        let words: Vec<String> = args.iter().map(|arg_a| (*arg_a).to_owned()).collect();
        let (mut out, mut err) = (Vec::new(), Vec::new());
        let exit = run(
            (&ws_w.env, BOTS),
            &words,
            (PROVIDERS, CI.runs, ob_provider_github_run::FORGE, ITEMS),
            &mut Io {
                now_ms: 0,
                out: &mut out,
                err: &mut err,
            },
        );

        assert_eq!(exit, Exit::Code(code), "{args:?}");
        assert_eq!(String::from_utf8(out)?, want(file)?, "{args:?}");
        assert!(err.is_empty(), "{args:?}");
    }

    Ok(())
}

#[test]
fn stack_verify_stops_a_stack_past_max_depth() -> Res<()> {
    let ws_w = stack_world()?;
    let words: Vec<String> = ["stack", "verify", "--fix"].map(str::to_owned).to_vec();
    let (mut out, mut err) = (Vec::new(), Vec::new());

    std::fs::write(
        ws_w.root.join("w/app/overbridge.yml"),
        "stack:\n  max-depth: 2\n",
    )?;

    let exit = run(
        (&ws_w.env, BOTS),
        &words,
        (PROVIDERS, CI.runs, ob_provider_github_run::FORGE, ITEMS),
        &mut Io {
            now_ms: 0,
            out: &mut out,
            err: &mut err,
        },
    );

    assert_eq!(exit, Exit::Code(1));
    assert_eq!(
        String::from_utf8(out)?,
        concat!(
            r#"{"ok":false,"layers":[{"branch":"l1","action":"keep","applied":false,"drops":0},"#,
            r#"{"branch":"l2","action":"fast-forward","applied":true,"drops":0}],"#,
            r#""depth":"the stack has 3 layers and max-depth is 2. Before you push, squash the top 2 layers into layer 2 (stack.on-depth is squash)"}"#,
            "\n"
        )
    );
    assert_eq!(err, Vec::<u8>::new());

    Ok(())
}

#[test]
fn skills_lint_prints_what_typescript_printed() -> Res<()> {
    let cwd = golden().join("skills");
    let (mut out, mut err) = (Vec::new(), Vec::new());
    let code = ob_work::skills_lint(&cwd, &["lint", "plugin"], &mut out, &mut err);

    assert_eq!(code, 1);
    assert_eq!(String::from_utf8(out)?, want("skills-lint.txt")?);
    assert_eq!(err, Vec::<u8>::new());

    Ok(())
}

/// One refused or failing command: its words, whether the skill folders are empty, the workspace name, the golden file and the exit.
struct Refusal {
    args: &'static [&'static str],
    without_skill: bool,
    name: &'static str,
    file: &'static str,
    code: Exit,
}

/// What a refused or failing `prereqs` and `skill begin` print (stdout and stderr together), over the fixture root.
#[test]
fn skill_failures_print_what_typescript_prints() -> Res<()> {
    let bare = |world: &World| Host {
        home: world.root.join("none"),
        claude_config_dir: Some(world.root.join("none")),
    };
    let cases = [
        Refusal {
            args: &["prereqs"],
            without_skill: true,
            name: "w",
            file: "prereqs-missing.txt",
            code: Exit::Code(1),
        },
        Refusal {
            args: &["skill", "begin", "x"],
            without_skill: true,
            name: "w",
            file: "skill-begin-missing.txt",
            code: Exit::Code(0),
        },
        Refusal {
            args: &["skill", "begin"],
            without_skill: false,
            name: "w",
            file: "skill-begin-usage.txt",
            code: Exit::Code(1),
        },
        Refusal {
            args: &["skill", "begin", "x", "--phase", "Bad Phase"],
            without_skill: false,
            name: "w",
            file: "skill-begin-bad-phase.txt",
            code: Exit::Code(0),
        },
        Refusal {
            args: &["skill", "begin", "Bad", "--phase", "plan"],
            without_skill: false,
            name: "w",
            file: "skill-begin-bad-skill.txt",
            code: Exit::Code(0),
        },
        Refusal {
            args: &["skill", "begin", "x"],
            without_skill: false,
            name: "zzz",
            file: "skill-begin-no-workspace.txt",
            code: Exit::Code(0),
        },
        Refusal {
            args: &["skill", "begin", "x", "--wat"],
            without_skill: false,
            name: "w",
            file: "skill-begin-unknown-option.txt",
            code: Exit::Code(1),
        },
        Refusal {
            args: &["skill", "begin", "x", "--phase"],
            without_skill: false,
            name: "w",
            file: "skill-begin-no-value.txt",
            code: Exit::Code(1),
        },
    ];

    for Refusal {
        args,
        without_skill,
        name,
        file,
        code,
    } in cases
    {
        let mut world = world()?;
        let host = if without_skill {
            bare(&world)
        } else {
            world.host.clone()
        };
        let (mut out, mut err) = (Vec::new(), Vec::new());

        world.env.name = Some(name.to_owned());
        let exit = {
            let mut io = Io {
                now_ms: 0,
                out: &mut out,
                err: &mut err,
            };

            match args {
                ["prereqs"] => prereqs(&host, &mut io),
                [_, rest @ ..] => begin(&world.env, &GitCli, &host, rest, &mut io),
                [] => Exit::Fallback,
            }
        };
        let text = format!("{}{}", String::from_utf8(out)?, String::from_utf8(err)?);

        assert_eq!(exit, code, "{args:?}");
        assert_eq!(shown(&world, &text)?, want(file)?, "{args:?}");
    }

    Ok(())
}

/// A route added without a golden case would go unchecked.
#[test]
fn every_route_has_a_golden_case() {
    let cased: Vec<&str> = CASES
        .iter()
        .filter_map(|(args, _)| args.first().copied())
        .chain([
            "phase",
            // `task` is pinned by the unit tests in src/task/tests.rs
            "task",
            // `inbox` is replayed from tests/golden/inbox.json by tests/inbox.rs
            "inbox",
            "gh",
            "stack",
            "verify",
            // `stack policy` tests are in src/stack_policy.rs and the depth stop of `stack verify` below
            "policy",
            // `shot` is pinned by the unit tests in src/shot/tests.rs
            "shot",
            "silence",
            "init",
            "repo",
            "add",
            "diff",
            "focus",
            // `diff open`'s links are literals in src/diff_open.rs (it opens a desktop link); `diff panel`
            // replays tests/golden/diff-panel-file.txt in the unit test in src/diff_panel.rs
            "open",
            "panel",
            "--toggle",
            // `local-review clear` is pinned by `local_review_clear_drops_only_the_mark_that_was_shown` below
            "local-review",
            "clear",
            "scratch-tree",
            // `render` and `frames` are pinned by the unit tests in src/media/tests.rs
            "render",
            "frames",
            "pr",
            "checks",
            // `prs act` is replayed from tests/prs-act/cases.json by the unit test in src/pr_act.rs
            "prs",
            "act",
            "context",
            "status",
            // `sync-main` runs over real git clones in the unit tests of src/sync_main.rs
            "sync-main",
            // `explore sync` runs over a real bare clone in tests/explore_sync.rs
            "explore",
            "sync",
            // `view` fixtures are replayed by crates/ob-view/tests, the route by the unit test in src/view.rs
            "view",
            // `pr reply|resolve` are replayed from tests/golden/pr-thread by the unit test in src/pr_thread/tests.rs
            "reply",
            "resolve",
            // `pr receipts` is pinned by the unit tests in src/pr_receipts/tests.rs
            "receipts",
            "body",
            "request-reviews",
            "handoff",
            "page",
            // `item view|from-branch|branch|assigned|brief` replay ob-workitem's tests/golden/item in its src/tests.rs;
            // `item create|edit|close|comment|reopen` are pinned command by command in ob-workitem's src/write_tests.rs
            "item",
            "comment",
            "reopen",
            "close",
            "view",
            "from-branch",
            "branch",
            "assigned",
            "brief",
            "create",
            "edit",
            // `ship prepare` is replayed from tests/golden/ship by the unit test in src/ship/tests.rs
            "ship",
            "prepare",
            // `review status|show|toggle|hold|post|approve` are replayed from ob-review/tests/golden/review*.json by the unit tests in ob-review
            "review",
            "show",
            "toggle",
            "hold",
            "mark",
            "post",
            "approve",
            // `review ask|answer` are pinned by the unit tests in ob-review/src/ask.rs
            "ask",
            "answer",
            // `review draft|summary` are pinned by the unit tests in ob-review/src/draft.rs
            "draft",
            "summary",
            // `review coderabbit` is replayed from ob-provider-coderabbit-run/tests/golden/review-coderabbit.json by the unit tests in ob-provider-coderabbit-run/src/tests.rs
            "coderabbit",
            // `prs triage` is replayed from tests/golden/prs-triage by tests/prs_triage.rs
            "triage",
            // `lsp` queries are pinned by the unit tests in src/lsp.rs
            "lsp",
            "diagnostics",
            // `whip plan` verdicts are pinned by the unit tests in src/whip_plan.rs
            "whip",
            "plan",
            // `review stats|outcome|aggregate` are replayed from ob-review/tests/golden/review-*.json by the unit tests in ob-review
            "stats",
            "outcome",
            "aggregate",
            // `browser` command-line and record behaviour are pinned in src/browser/tests.rs
            "browser",
            // `artifacts` is replayed from tests/golden/artifacts by the unit test in src/artifacts/tests.rs
            "artifacts",
            // `ci rerun|logs` are replayed from tests/golden/ci by the unit test in src/ci/tests.rs
            "ci",
            // `artifacts` is replayed from tests/golden/artifacts by the unit tests in src/artifacts
            "artifacts",
        ])
        .collect();
    let missing: Vec<&&[&str]> = ROUTES
        .iter()
        .filter(|words| !words.iter().all(|world| cased.contains(world)))
        .collect();

    assert_eq!(missing, Vec::<&&[&str]>::new());
}

/// A copy of the silence fixture root and the context over it.
fn silence_world() -> Res<(tempfile::TempDir, Env)> {
    let dir = tempfile::tempdir()?;
    let root = dir.path().canonicalize()?;

    copy(&golden().join("silence-root"), &root)?;
    let env = Env {
        cwd: root.clone(),
        root,
        name: None,
        vocabulary: ob_provider_all::PROVIDERS.vocabulary(),
    };

    Ok((dir, env))
}

struct Holding<'a>(&'a dyn ob_work::Server, PathBuf);

impl ob_work::Server for Holding<'_> {
    fn post(&self, path: &str, body: &str) -> Option<(u16, String)> {
        self.0.post(path, body)
    }

    fn get(&self, path: &str) -> Option<(u16, String)> {
        let file = match path {
            "/view/worklist/rows" => "worklist.json",
            "/view/prlist/prs" => "prlist-prs.json",
            "/view/prlist/reviews" => "prlist-reviews.json",
            _ => return None,
        };

        std::fs::read_to_string(self.1.join(file))
            .ok()
            .map(|text| (200, text))
    }
}

/// Run `silence <args>` at a fixed clock: the exit, stdout and stderr.
fn silence(env: &Env, server: &dyn ob_work::Server, args: &[&str]) -> Res<(Exit, String, String)> {
    let words: Vec<String> = std::iter::once("silence")
        .chain(args.iter().copied())
        .map(str::to_owned)
        .collect();
    let (mut out, mut err) = (Vec::new(), Vec::new());
    let server = Holding(server, env.meta());
    let exit = ob_work::run_with(
        (env, BOTS),
        &words,
        &server,
        (PROVIDERS, CI.runs, ob_provider_github_run::FORGE, ITEMS),
        &mut Io {
            now_ms: 1_797_425_304_901,
            out: &mut out,
            err: &mut err,
        },
    );

    Ok((exit, String::from_utf8(out)?, String::from_utf8(err)?))
}

#[test]
fn local_review_clear_drops_only_the_mark_that_was_shown() -> Res<()> {
    let (_dir, env) = silence_world()?;
    let state = env.meta().join("state.json");
    std::fs::create_dir_all(env.meta())?;
    std::fs::write(
        &state,
        r#"{"version":1,"workspaces":{"w":{"localReview":{"summary":"done","at":"t2"}}}}"#,
    )?;
    let clear = |since: &str| -> Res<(Exit, String)> {
        let words = ["local-review", "clear", "--ws", "w", "--since", since].map(str::to_owned);
        let (mut out, mut err) = (Vec::new(), Vec::new());
        let exit = ob_work::run_with(
            (&env, BOTS),
            &words,
            &ob_work::NoServer,
            (PROVIDERS, CI.runs, ob_provider_github_run::FORGE, ITEMS),
            &mut Io {
                now_ms: 1_797_425_304_901,
                out: &mut out,
                err: &mut err,
            },
        );

        Ok((exit, String::from_utf8(err)?))
    };

    assert_eq!(
        clear("t1")?,
        (
            Exit::Code(1),
            "overbridge: w has a newer mark: read the list again\n".to_owned()
        )
    );
    assert!(std::fs::read_to_string(&state)?.contains("localReview"));
    assert_eq!(
        clear("t2")?,
        (
            Exit::Code(0),
            "w is no longer awaiting local review\n".to_owned()
        )
    );
    assert!(!std::fs::read_to_string(&state)?.contains("localReview"));

    Ok(())
}

#[test]
fn silence_prints_what_typescript_prints() -> Res<()> {
    let (_dir, env) = silence_world()?;

    assert_eq!(
        silence(&env, &ob_work::NoServer, &["ls"])?,
        (Exit::Code(0), want("silence-ls.txt")?, String::new())
    );
    assert_eq!(
        silence(&env, &ob_work::NoServer, &["bogus"])?,
        (Exit::Code(1), String::new(), want("silence-usage.txt")?)
    );

    Ok(())
}

#[test]
fn silence_toggle_writes_what_typescript_writes() -> Res<()> {
    let (_dir, env) = silence_world()?;
    let url = |num: u32| format!("https://github.com/acme/app/pull/{num}");

    // the second toggle is an item already in the file: it keeps its place, as a JavaScript Map does
    assert_eq!(
        silence(&env, &ob_work::NoServer, &["toggle", &url(3)])?,
        (Exit::Code(0), String::new(), want("silence-toggle.txt")?)
    );
    assert_eq!(
        silence(&env, &ob_work::NoServer, &["toggle", &url(1)])?.2,
        format!("unsilenced {}\n", url(1))
    );
    // `--on` never flips back
    for _ in 0..2 {
        assert_eq!(
            silence(&env, &ob_work::NoServer, &["toggle", &url(1), "--on"])?.2,
            format!("silenced {}\n", url(1))
        );
    }
    silence(&env, &ob_work::NoServer, &["toggle", &url(1)])?;
    let saved = std::fs::read_to_string(env.root.join(".overbridge/silenced.json"))?;
    // the golden has two different times; the fixed clock gives both the same
    let want_saved = want("silence-store.json")?
        .replace("@AT1@", "2026-12-16T12:48:24.901Z")
        .replace("@AT2@", "2026-12-16T12:48:24.901Z");

    assert_eq!(saved, want_saved);

    Ok(())
}

#[test]
fn silence_toggle_refuses_an_unlisted_url_while_the_work_list_is_unknown() -> Res<()> {
    let dir = tempfile::tempdir()?;
    let env = Env {
        cwd: dir.path().to_path_buf(),
        root: dir.path().to_path_buf(),
        name: None,
        vocabulary: ob_provider_all::PROVIDERS.vocabulary(),
    };
    let url = "https://github.com/acme/app/issues/9";
    let (mut out, mut err) = (Vec::new(), Vec::new());
    let exit = ob_work::run_with(
        (&env, BOTS),
        &["silence".to_owned(), "toggle".to_owned(), url.to_owned()],
        &ob_work::NoServer,
        (PROVIDERS, CI.runs, ob_provider_github_run::FORGE, ITEMS),
        &mut Io {
            now_ms: 1_797_425_304_901,
            out: &mut out,
            err: &mut err,
        },
    );

    assert_eq!(
        (
            exit,
            String::from_utf8(err)?,
            env.meta().join("silenced.json").exists()
        ),
        (
            Exit::Code(1),
            format!(
                "overbridge: could not save the silence for {url}: the work list is unavailable\n"
            ),
            false
        )
    );

    Ok(())
}

fn silenced_world(list: Option<&str>) -> Res<(tempfile::TempDir, Env)> {
    let (dir, env) = silence_world()?;

    std::fs::write(
        env.meta().join("silenced.json"),
        r#"{"items":{"https://github.com/acme/app/issues/99":{"state":"silenced","at":"2026-12-01T00:00:00.000Z"}}}"#,
    )?;
    match list {
        Some(body) => std::fs::write(env.meta().join("worklist.json"), body)?,
        None => std::fs::remove_file(env.meta().join("worklist.json"))?,
    }

    Ok((dir, env))
}

#[test]
fn silence_toggle_prunes_nothing_from_a_partial_work_list() -> Res<()> {
    let (_dir, env) = silenced_world(Some(r#"{"at":5,"rows":[],"notes":[],"partial":true}"#))?;

    silence(
        &env,
        &ob_work::NoServer,
        &["toggle", "https://github.com/acme/app/pull/3"],
    )?;

    assert!(std::fs::read_to_string(env.meta().join("silenced.json"))?.contains("issues/99"));

    Ok(())
}

#[test]
fn silence_toggle_prunes_nothing_while_a_pr_list_is_unknown() -> Res<()> {
    let (_dir, env) = silenced_world(Some(r#"{"at":5,"rows":[],"notes":[]}"#))?;
    std::fs::remove_file(env.meta().join("prlist-reviews.json"))?;

    silence(
        &env,
        &ob_work::NoServer,
        &["toggle", "https://github.com/acme/app/pull/3"],
    )?;

    assert!(std::fs::read_to_string(env.meta().join("silenced.json"))?.contains("issues/99"));

    Ok(())
}

#[test]
fn silence_ls_lists_the_stored_items_while_the_work_list_is_unknown() -> Res<()> {
    let (_dir, env) = silenced_world(None)?;
    let (_, out, _) = silence(&env, &ob_work::NoServer, &["ls"])?;

    assert!(
        out.contains("https://github.com/acme/app/issues/99\t2026-12-01T00:00:00.000Z"),
        "{out}"
    );

    Ok(())
}

#[test]
fn silence_refresh_does_not_rescan_work_items_while_the_work_list_is_unknown() -> Res<()> {
    let (_dir, env) = silenced_world(None)?;
    std::fs::write(
        env.meta().join("prlist-reviews.json"),
        r#"{"at":1000,"rows":[]}"#,
    )?;
    let server = Scan(std::sync::Mutex::new(Vec::new()));

    silence(&env, &server, &["refresh"])?;
    silence(&env, &server, &["refresh"])?;

    assert_eq!(
        server
            .0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .len(),
        1
    );

    Ok(())
}

#[test]
fn silence_toggle_never_replaces_a_store_it_cannot_read() -> Res<()> {
    for body in ["{ half", "[]", "{\"item\":{}}"] {
        let (_dir, env) = silence_world()?;
        let path = env.root.join(".overbridge/silenced.json");

        std::fs::write(&path, body)?;
        let (exit, _, err) = silence(
            &env,
            &ob_work::NoServer,
            &["toggle", "https://github.com/acme/app/pull/3"],
        )?;

        assert_eq!(exit, Exit::Code(1), "{body}");
        assert!(
            err.contains("could not save the silence for"),
            "{body}: {err}"
        );
        assert_eq!(std::fs::read_to_string(&path)?, body);
    }

    Ok(())
}

/// A server whose scan answers with the mentions it was given, and records what it was asked.
struct Scan(std::sync::Mutex<Vec<String>>);

impl ob_work::Server for Scan {
    fn post(&self, path: &str, body: &str) -> Option<(u16, String)> {
        assert_eq!(path, "/refresh/silence", "the scan route");
        self.0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .push(body.to_owned());

        Some((
            200,
            r#"{"mentions":{"https://github.com/acme/app/pull/1":"2026-12-07T00:00:00.000Z"}}"#
                .to_owned(),
        ))
    }
}

#[test]
fn silence_refresh_scans_the_watched_urls_and_keeps_the_newest_mention() -> Res<()> {
    let (_dir, env) = silence_world()?;
    let server = Scan(std::sync::Mutex::new(Vec::new()));

    assert_eq!(
        silence(&env, &server, &["refresh"])?,
        (
            Exit::Code(0),
            String::new(),
            "silence: 2 mentioned item(s)\n".to_owned()
        )
    );
    // the silenced and team items on GitHub, sorted: pull/4 was unsilenced by the user, and pull/gone is no issue or PR page
    assert_eq!(
        server
            .0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .as_slice(),
        [
            r#"{"urls":["https://github.com/acme/app/issues/7","https://github.com/acme/app/pull/1","https://github.com/acme/app/pull/3"],"force":false}"#
        ]
    );
    let saved = std::fs::read_to_string(env.root.join(".overbridge/mentions.json"))?;
    let signature = "https://github.com/acme/app/issues/7 2026-12-03T00:00:00.000Z\\nhttps://github.com/acme/app/pull/1 2026-12-01T00:00:00.000Z\\nhttps://github.com/acme/app/pull/3 2026-12-02T00:00:00.000Z";

    assert_eq!(
        saved,
        format!(
            "{{\n  \"at\": 1797425304901,\n  \"mentions\": {{\n    \"https://github.com/acme/app/issues/7\": \"2026-12-06T00:00:00.000Z\",\n    \"https://github.com/acme/app/pull/1\": \"2026-12-07T00:00:00.000Z\"\n  }},\n  \"signature\": \"{signature}\"\n}}\n"
        )
    );

    Ok(())
}

/// A server that fails every scan the way the route does, and counts them.
struct Failing(std::sync::atomic::AtomicUsize);

impl ob_work::Server for Failing {
    fn post(&self, _path: &str, _body: &str) -> Option<(u16, String)> {
        self.0.fetch_add(1, std::sync::atomic::Ordering::SeqCst);

        Some((
            502,
            r#"{"error":"GitHub rate limit","scanned":false}"#.to_owned(),
        ))
    }
}

#[test]
fn silence_refresh_keeps_the_last_mentions_when_a_scan_fails_and_skips_a_young_one() -> Res<()> {
    let (_dir, env) = silence_world()?;
    let failing = Failing(std::sync::atomic::AtomicUsize::new(0));
    let mentions = env.root.join(".overbridge/mentions.json");

    assert_eq!(
        silence(&env, &failing, &["refresh"])?,
        (
            Exit::Code(0),
            String::new(),
            "silence: 1 mentioned item(s); GitHub rate limit\n".to_owned()
        )
    );
    // the old mention stays, and the failure is recorded with no signature, so the next refresh scans again
    assert_eq!(
        std::fs::read_to_string(&mentions)?,
        "{\n  \"at\": 1797425304901,\n  \"mentions\": {\n    \"https://github.com/acme/app/issues/7\": \"2026-12-06T00:00:00.000Z\"\n  },\n  \"error\": \"GitHub rate limit\"\n}\n"
    );
    silence(&env, &failing, &["refresh"])?;
    assert_eq!(failing.0.load(std::sync::atomic::Ordering::SeqCst), 2);

    // a good scan of the same set is skipped while it is young: the server is not asked again
    let good = Scan(std::sync::Mutex::new(Vec::new()));

    silence(&env, &good, &["refresh"])?;
    silence(&env, &good, &["refresh"])?;
    assert_eq!(
        good.0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .len(),
        1
    );

    Ok(())
}
