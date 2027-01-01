//! `top refresh` against the frozen `top-refresh*.json` files in `tests/golden`, over the `top-root` fixture.

#![cfg(test)]

use ob_env::Env;
use ob_git::worktree::Cli as GitCli;
use ob_refresh::prlist_refresh::{CommandGh, Done, Gh};
use ob_refresh::refresh::Exit;
use ob_refresh::refresh::{Server, run};
use ob_refresh::shared_read::Shared;
use ob_refresh::top_port::TopProviders;
use ob_refresh::top_refresh::{Ports, read};
use ob_refresh::worklist_port::WorkListProviders;
use pretty_assertions::assert_eq;
use rstest::rstest;
use std::path::{Path, PathBuf};
use std::time::Duration;

const TOPS: TopProviders = &[
    ob_provider_github_issues_run::TOP,
    ob_provider_jira_run::TOP,
];

const WORK: WorkListProviders = &[
    ob_provider_github_issues_run::WORK,
    ob_provider_jira_run::WORK,
];

/// A `gh` that answers from the files `top-pr-gh/gh` reads.
/// The bots the binaries link.
const BOTS: ob_prlist::Bots = ob_prlist::Bots(&[
    ob_provider_copilot_run::BOT,
    ob_provider_coderabbit_run::BOT,
]);

struct FileGh {
    dir: PathBuf,
}

impl Gh for FileGh {
    /// A button's `env ... sh -c` runs for real, in the worktree; every other command is answered from files.
    fn run_in(&self, cmd: &[String], dir: &Path, limit: Duration) -> Option<Done> {
        if cmd.first().is_some_and(|program| program == "env") {
            CommandGh.run_in(cmd, dir, limit)
        } else {
            self.run(cmd, limit)
        }
    }

    fn run(&self, cmd: &[String], _limit: Duration) -> Option<Done> {
        let words: Vec<&str> = cmd.iter().map(String::as_str).collect();
        let file = match words.as_slice() {
            ["gh", "pr", "view", number, ..] => format!("view-{number}.json"),
            ["gh", "issue", "view", number, ..] => format!("title-{number}.txt"),
            ["jira", "issue", "view", key, ..] => format!("jira-{key}.json"),
            ["gh", "api", "graphql", rest @ ..] => {
                let number = rest.iter().find_map(|word| word.strip_prefix("number="))?;

                format!("threads-{number}.json")
            }
            ["gh", "api", path, ..] if path.starts_with("repos/") => {
                let last = path.rsplit('/').next()?;

                if path.contains("/issues/") {
                    format!("issue-{last}.json")
                } else {
                    format!("rest-{last}.json")
                }
            }
            _ => return None,
        };
        let found = std::fs::read_to_string(self.dir.join(file)).ok();

        Some(Done {
            ok: found.is_some(),
            code: Some(i32::from(found.is_none())),
            stdout: found.unwrap_or_default().trim().to_owned(),
            stderr: String::new(),
        })
    }

    fn var(&self, _key: &str) -> Option<String> {
        None
    }

    fn now(&self) -> i64 {
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .ok()
            .and_then(|elapsed| i64::try_from(elapsed.as_millis()).ok())
            .unwrap_or_default()
    }
}

fn golden() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/golden")
}

fn copy(from: &Path, to: &Path) {
    std::fs::create_dir_all(to).unwrap();
    for entry in std::fs::read_dir(from).unwrap() {
        let entry = entry.unwrap();
        let target = to.join(entry.file_name());

        if entry.file_type().unwrap().is_dir() {
            copy(&entry.path(), &target);
        } else {
            std::fs::copy(entry.path(), target).unwrap();
        }
    }
}

/// Masks the root and workspace names.
fn masked(text: &str, root: &str, ws: &str) -> String {
    text.lines()
        .map(|line| {
            if let Some((before, rest)) = line.split_once("\"at\": ") {
                let comma = if rest.ends_with(',') { "," } else { "" };

                format!("{before}\"at\": 0{comma}")
            } else if ws == "restopen" && line.starts_with("  \"restCheckedAt\": ") {
                let comma = if line.ends_with(',') { "," } else { "" };

                format!("  \"restCheckedAt\": 0{comma}")
            } else {
                line.replace(root, "<root>")
            }
        })
        .collect::<Vec<_>>()
        .join("\n")
        + "\n"
}

/// Every `"at": <ms>` of a store as `0`.
fn mask_clock(text: &str) -> String {
    if text.is_empty() {
        return String::new();
    }
    text.lines()
        .map(|line| match line.split_once("\"at\": ") {
            Some((before, _)) => format!("{before}\"at\": 0"),
            None => line.to_owned(),
        })
        .collect::<Vec<_>>()
        .join("\n")
        + "\n"
}

fn previous(env: &Env, ws: &str) -> Option<serde_json::Value> {
    let cache = std::fs::read_to_string(env.meta().join(format!("top/{ws}.json"))).ok()?;

    serde_json::from_str(&cache).ok()
}

fn held(env: &Env) -> Option<serde_json::Value> {
    let cache = std::fs::read_to_string(env.meta().join("worklist.json")).ok()?;

    serde_json::from_str(&cache).ok()
}

#[rstest]
#[case("single")]
#[case("failing")]
#[case("stack")]
#[case("merged")]
#[case("two")]
#[case("restmerged")]
#[case("restopen")]
#[case("restrecent")]
#[case("nourl")]
#[case("ghitem")]
#[case("ghnolineage")]
#[case("jiraitem")]
#[case("noid")]
#[case("ghpr")]
#[case("cached")]
fn claimed_prs_write_what_typescript_writes(#[case] ws: &str) {
    check("top-pr-root", "top-refresh-prs", ws);
}

#[rstest]
#[case("rbranch")]
#[case("ritem")]
#[case("rtype")]
#[case("rlabel")]
#[case("rnone")]
fn priority_rules_write_what_typescript_writes(#[case] ws: &str) {
    check("top-rule-root", "top-refresh-rules", ws);
}

#[rstest]
#[case("bpr")]
#[case("bnopr")]
#[case("breuse")]
#[case("bstale")]
fn buttons_write_what_typescript_writes(#[case] ws: &str) {
    check("top-btn-root", "top-refresh-buttons", ws);
}

/// `top refresh --ws <ws>` over a copy of the `fixture` root, against the goldens in `out`.
fn check(fixture: &str, out: &str, ws: &str) {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap().join("root");
    copy(&golden().join(fixture), &root);
    let env = Env {
        cwd: root.clone(),
        root: root.clone(),
        name: None,
        vocabulary: ob_provider_all::PROVIDERS.vocabulary(),
    };
    let gh = FileGh {
        dir: golden().join("top-pr-gh"),
    };

    let worklist = || held(&env);
    let kept = |name: &str| previous(&env, name);
    let ports = Ports {
        bots: BOTS,
        gh: &gh,
        worklist: &worklist,
        held: &kept,
        shared: Shared::NONE,
        trackers: TOPS,
    };

    let found = read(&env, &["--ws", ws], &ports).unwrap().unwrap();
    let (written, cache) = (found.text, found.cache);
    let message: Vec<String> = cache
        .get("message")
        .and_then(serde_json::Value::as_str)
        .map(str::to_owned)
        .into_iter()
        .collect();

    let stores = ["titles.json", "lineage.json"]
        .map(|name| {
            mask_clock(
                &std::fs::read_to_string(root.join(".overbridge").join(name)).unwrap_or_default(),
            )
        })
        .join("---\n");
    let golden_file =
        |name: String| std::fs::read_to_string(golden().join(out).join(name)).unwrap();

    assert_eq!(
        (
            found.messages,
            masked(&written, root.to_str().unwrap(), ws),
            stores
        ),
        (
            message,
            golden_file(format!("{ws}.json")),
            golden_file(format!("{ws}.stores.json"))
        )
    );
}

/// A refresh of `ws` whose server answers `get` and `post` and whose `gh` answers nothing, with the
/// paths it asked for.
fn served(
    ws: &str,
    args: &[&str],
    get: (u16, &str),
    post: &str,
) -> (serde_json::Value, String, Vec<String>, String) {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap().join("root");
    copy(&golden().join("top-pr-root"), &root);
    std::fs::write(
        root.join("repos.toml"),
        "[repos.app]\nurl = \"git@github.com:o/app.git\"\ndefault_branch = \"main\"\n",
    )
    .unwrap();
    let env = Env {
        cwd: root.clone(),
        root: root.clone(),
        name: None,
        vocabulary: ob_provider_all::PROVIDERS.vocabulary(),
    };
    let gh = FileGh {
        dir: root.join("no-gh"),
    };
    let asked = std::cell::RefCell::new(Vec::new());
    let answer_get = |path: &str| {
        asked.borrow_mut().push(path.to_owned());
        Some((get.0, get.1.to_owned()))
    };
    let answer_post = |path: &str, _: &str| {
        asked.borrow_mut().push(path.to_owned());
        Some((200, post.to_owned()))
    };
    let kept = |name: &str| previous(&env, name);
    let ports = Ports {
        bots: BOTS,
        gh: &gh,
        worklist: &|| held(&env),
        held: &kept,
        shared: Shared {
            get: &answer_get,
            post: &answer_post,
        },
        trackers: TOPS,
    };
    let mut args = args.to_vec();
    args.extend(["--ws", ws]);
    let found = read(&env, &args, &ports).unwrap().unwrap();
    let text = masked(&found.text, root.to_str().unwrap(), ws);
    let lineage = std::fs::read_to_string(env.meta().join("lineage.json")).unwrap_or_default();

    (found.cache, text, asked.into_inner(), lineage)
}

#[test]
fn a_served_pr_view_writes_what_gh_would_and_asks_once() {
    let view = std::fs::read_to_string(golden().join("top-pr-gh/view-7.json")).unwrap();
    let mut view: serde_json::Value = serde_json::from_str(&view).unwrap();
    view["unresolved"] = serde_json::json!({ "Copilot": 1 });
    view["humanUnresolved"] = serde_json::json!(1);
    let body = serde_json::json!({ "prs": { "7": { "view": view } } }).to_string();

    let (_, text, asked, _) = served("single", &[], (200, &body), "");

    assert_eq!(
        text,
        std::fs::read_to_string(golden().join("top-refresh-prs/single.json")).unwrap()
    );
    assert_eq!(asked, ["/pr-checks?repo=o%2Fapp&prs=7"]);
}

#[rstest]
#[case::a_stack_is_one_call("stack", &[], "/pr-checks?repo=o%2Fapp&prs=11,12,13")]
#[case::forced("single", &["--force"], "/pr-checks?repo=o%2Fapp&prs=7&force=1")]
fn a_refresh_asks_for_every_pr_of_a_repo_at_once(
    #[case] ws: &str,
    #[case] args: &[&str],
    #[case] path: &str,
) {
    let (cache, _, asked, _) = served(ws, args, (502, r#"{"error":"paused"}"#), "");

    // a failed server read is not retried through `gh`, so no row is built
    assert_eq!(
        (asked, &cache["prsOpen"]),
        (vec![path.to_owned()], &false.into())
    );
}

#[test]
fn a_served_item_names_the_work_item_without_gh() {
    let post = serde_json::json!({ "items": { "12": { "item": {
        "number": 12, "kind": "issue", "repo": "o/app", "title": "Fix the thing",
        "state": "OPEN", "url": "https://github.com/o/app/issues/12", "labels": [],
    }, "ageMs": 0, "source": "live" } } })
    .to_string();

    let (_, text, asked, _) = served("ghitem", &[], (404, ""), &post);

    assert_eq!(
        text,
        std::fs::read_to_string(golden().join("top-refresh-prs/ghitem.json")).unwrap()
    );
    assert!(asked.iter().all(|path| path == "/gh/read"), "{asked:?}");
}

#[test]
fn a_github_items_parents_are_stored_but_not_drawn_and_a_loop_stops_them() {
    let issue = |number: u64, title: &str, parent: u64| {
        serde_json::json!({ "item": {
            "number": number, "kind": "issue", "repo": "o/app", "title": title, "state": "OPEN",
            "url": format!("https://github.com/o/app/issues/{number}"), "labels": [],
            "parent": { "repo": "o/app", "number": parent, "state": "OPEN", "title": "" },
        }, "ageMs": 0, "source": "live" })
    };
    let post = serde_json::json!({ "items": {
        "12": issue(12, "Fix the thing", 3),
        "3": issue(3, "The epic", 12),
    } })
    .to_string();

    let (cache, _, _, lineage) = served("ghitem", &[], (404, ""), &post);
    let lineage: serde_json::Value = serde_json::from_str(&lineage).unwrap();
    let stored: Vec<&str> = lineage
        .as_object()
        .unwrap()
        .values()
        .filter_map(|entry| entry["nodes"].as_array())
        .filter(|nodes| nodes.last().is_some_and(|leaf| leaf["id"] == "12"))
        .flatten()
        .filter_map(|node| node["id"].as_str())
        .collect();
    let drawn: Vec<&str> = cache["links"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|link| link["item"]["id"].as_str())
        .collect();

    assert_eq!((drawn, stored), (vec!["12"], vec!["3", "12"]));
}

#[rstest]
#[case(&["top", "refresh", "--ws", "ws"], "ws", "top-refresh.json")]
#[case(&["top", "refresh", "--force", "--ws", "ws"], "ws", "top-refresh.json")]
#[case(&["top", "refresh", "--ws", "bare"], "bare", "top-refresh-bare.json")]
fn the_no_pr_refresh_writes_what_typescript_writes(
    #[case] args: &[&str],
    #[case] ws: &str,
    #[case] file: &str,
) {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap().join("root");
    copy(&golden().join("top-root"), &root);
    let env = Env {
        cwd: root.clone(),
        root: root.clone(),
        name: None,
        vocabulary: ob_provider_all::PROVIDERS.vocabulary(),
    };
    let args: Vec<String> = args.iter().map(|arg| (*arg).to_owned()).collect();
    let mut logged = Vec::new();

    let handed = std::cell::RefCell::new(String::new());
    let server = Server {
        bots: BOTS,
        fetch: &|| held(&env),
        ready: &|| Ok(()),
        hand: &|_| Ok(0),
        list: &|_| Ok(None),
        hand_list: &|_, _| Ok(0),
        top: &|name| Ok(previous(&env, name)),
        hand_top: &|_, cache| {
            *handed.borrow_mut() = serde_json::to_string_pretty(cache).unwrap() + "\n";
            Ok(())
        },
        shared: Shared::NONE,
        top_providers: TOPS,
        work_providers: WORK,
    };
    let file_on_disk =
        || std::fs::read_to_string(root.join(format!(".overbridge/top/{ws}.json"))).ok();
    let before = file_on_disk();
    let exit = run(&env, &GitCli, &args, &server, &mut |line| {
        logged.push(line.to_owned());
    });
    let written = handed.borrow().clone();
    assert_eq!(file_on_disk(), before);
    let masked: Vec<&str> = written
        .lines()
        .map(|line| {
            if line.starts_with("  \"at\": ") {
                "  \"at\": 0,"
            } else {
                line
            }
        })
        .collect();

    assert_eq!(
        (exit, logged.is_empty(), masked.join("\n") + "\n"),
        (
            Exit::Code(0),
            true,
            std::fs::read_to_string(golden().join(file)).unwrap()
        )
    );
}

#[test]
fn a_refresh_records_each_claimed_pr_in_the_outcome_record() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap().join("root");
    copy(&golden().join("top-pr-root"), &root);
    let env = Env {
        cwd: root.clone(),
        root,
        name: None,
        vocabulary: ob_provider_all::PROVIDERS.vocabulary(),
    };
    let gh = FileGh {
        dir: golden().join("top-pr-gh"),
    };
    let ports = Ports {
        bots: BOTS,
        gh: &gh,
        worklist: &|| None,
        held: &|_| None,
        shared: Shared::NONE,
        trackers: TOPS,
    };

    let cache = read(&env, &["--ws", "merged"], &ports)
        .unwrap()
        .unwrap()
        .cache;
    let outcome = ob_fs::outcome::read(&env.meta(), "merged")
        .unwrap()
        .unwrap();
    let states: Vec<_> = outcome
        .layers
        .values()
        .filter_map(|layer| layer.pr.as_ref()?.state.as_deref())
        .collect();

    assert!(cache.get("merged").is_some());
    assert_eq!(states, ["merged"]);
}

#[test]
fn a_rule_needing_the_work_list_keeps_the_last_class_while_it_is_unknown() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    let meta = root.join(".overbridge");
    std::fs::create_dir_all(meta.join("top")).unwrap();
    std::fs::create_dir_all(root.join("ws/app")).unwrap();
    std::fs::write(
        meta.join("state.json"),
        r#"{"version":1,"workspaces":{"ws":{"repos":{"app":{"branch":"feat/ENG-1-x"}}}}}"#,
    )
    .unwrap();
    std::fs::write(
        meta.join("top/ws.json"),
        r#"{"links":[],"at":5,"priority":"urgent","priorityIcon":"!"}"#,
    )
    .unwrap();
    std::fs::write(
        root.join("ws/app/overbridge.yml"),
        "version: 1\nproject-management:\n  name: jira\n  project: ENG\n  url: https://j.example.com/\ncheck-queue:\n  priority-rules:\n    - priority: low\n      label: ^slow$\n",
    )
    .unwrap();
    std::fs::write(
        root.join("repos.toml"),
        "[repos.app]\nurl = \"git@github.com:o/app.git\"\ndefault_branch = \"main\"\n",
    )
    .unwrap();
    let env = Env {
        cwd: root.clone(),
        root,
        name: None,
        vocabulary: ob_provider_all::PROVIDERS.vocabulary(),
    };
    let gh = FileGh {
        dir: golden().join("top-pr-gh"),
    };

    let kept = |name: &str| previous(&env, name);
    let ports = Ports {
        bots: BOTS,
        gh: &gh,
        worklist: &|| None,
        held: &kept,
        shared: Shared::NONE,
        trackers: TOPS,
    };
    let cache = read(&env, &["--ws", "ws"], &ports).unwrap().unwrap().cache;

    assert_eq!(
        (&cache["priority"], &cache["priorityIcon"]),
        (&serde_json::json!("urgent"), &serde_json::json!("!"))
    );
}

#[test]
fn a_list_refresh_saves_nothing_when_the_held_list_cannot_be_read() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().to_path_buf();
    let env = Env {
        cwd: root.clone(),
        root,
        name: None,
        vocabulary: ob_provider_all::PROVIDERS.vocabulary(),
    };
    let args = ["prs".to_owned(), "refresh".to_owned()];
    let mut logged = Vec::new();

    let server = Server {
        bots: BOTS,
        fetch: &|| None,
        ready: &|| Ok(()),
        hand: &|_| Ok(0),
        list: &|_| Err("no server".to_owned()),
        hand_list: &|_, _| Ok(0),
        top: &|_| Ok(None),
        hand_top: &|_, _| Ok(()),
        // obd refreshes no list here, so this process reads it
        shared: Shared {
            post: &|_, _| Some((404, String::new())),
            ..Shared::NONE
        },
        top_providers: TOPS,
        work_providers: WORK,
    };

    assert_eq!(
        (
            run(&env, &GitCli, &args, &server, &mut |line| logged
                .push(line.to_owned())),
            logged
        ),
        (Exit::Code(1), vec!["prs: not saved: no server".to_owned()])
    );
}

#[test]
fn a_command_it_does_not_serve_is_left_to_typescript() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap().join("root");
    copy(&golden().join("top-root"), &root);
    let env = Env {
        cwd: root.clone(),
        root,
        name: None,
        vocabulary: ob_provider_all::PROVIDERS.vocabulary(),
    };
    let args = ["top".to_owned(), "refresh".to_owned()];

    let server = Server {
        bots: BOTS,
        fetch: &|| None,
        ready: &|| Ok(()),
        hand: &|_| Ok(0),
        list: &|_| Ok(None),
        hand_list: &|_, _| Ok(0),
        top: &|_| Ok(None),
        hand_top: &|_, _| Ok(()),
        shared: Shared::NONE,
        top_providers: TOPS,
        work_providers: WORK,
    };

    assert_eq!(
        run(&env, &GitCli, &args, &server, &mut |_| {}),
        Exit::Fallback
    );
}

#[test]
fn a_top_refresh_saves_nothing_when_the_held_data_cannot_be_read() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().to_path_buf();
    let env = Env {
        cwd: root.clone(),
        root,
        name: Some("alpha".to_owned()),
        vocabulary: ob_provider_all::PROVIDERS.vocabulary(),
    };
    let args = ["top".to_owned(), "refresh".to_owned()];
    let mut logged = Vec::new();

    let server = Server {
        bots: BOTS,
        fetch: &|| None,
        ready: &|| Ok(()),
        hand: &|_| Ok(0),
        list: &|_| Ok(None),
        hand_list: &|_, _| Ok(0),
        top: &|_| Err("the server answered HTTP 500".to_owned()),
        hand_top: &|_, _| panic!("handed over an unread cache"),
        shared: Shared::NONE,
        top_providers: TOPS,
        work_providers: WORK,
    };

    assert_eq!(
        (
            run(&env, &GitCli, &args, &server, &mut |line| logged
                .push(line.to_owned())),
            logged
        ),
        (
            Exit::Code(1),
            vec!["top: not saved: the server answered HTTP 500".to_owned()]
        )
    );
}
