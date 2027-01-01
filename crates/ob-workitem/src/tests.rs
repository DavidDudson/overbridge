//! `item view|from-branch|branch|assigned` against `tests/golden/item/<case>.{out,err,code}`.
//!
//! The goldens are `overbridge item ...` output in a fresh repo with the case's config, `gh` and `jira`
//! answered from `fake.json` (frozen; edit by hand). The repo's path is `<DIR>` in the files.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::process::Command;

use ob_env::Env;
use ob_gh::{GhReply, GhRequest, Need, parse_reply};
use ob_git::worktree::Cli as GitCli;
use ob_proto::state_view::StateError;
use pretty_assertions::assert_eq;
use rstest::rstest;
use serde_json::Value;

use super::Refusal;
use super::brief::{Claim, Facts};
use super::brief_run::World as RealWorld;
use super::pm::{Ran, branch_type, render, slug, template_fits, trailing_number};
use super::{Cli, FLAG_OPTIONS, Proc, Seams, VALUE_OPTIONS, parse, run};
use ob_cmd::{Exit, Io, NoServer};

const GITHUB: &str = "version: 1\nproject-management:\n  name: github\n  project: acme/app\n";
const GITHUB_OWNER: &str =
    "version: 1\nproject-management:\n  name: github\n  project: acme/app\n  pr-scope: owner\n";
const GITHUB_TYPES: &str = "version: 1\nproject-management:\n  name: github\n  project: acme/app\n  branch: '{type}/{number}-{slug}'\n  branch-types:\n    bug: fix\n    default: feat\n";
const JIRA: &str = "version: 1\nproject-management:\n  name: jira\n  project: ENG\n  url: https://x.atlassian.net/\n";
const JIRA_NO_URL: &str = "version: 1\nproject-management:\n  name: jira\n  project: ENG\n";
const NONE: &str = "version: 1\n";

/// The case, its config, the arguments after `item` and the branch the repo is on.
const CASES: &[(&str, &str, &[&str], &str)] = &[
    ("github-view", GITHUB, &["view", "12"], "feat/7-x"),
    ("github-view-hash", GITHUB, &["view", "#12"], "feat/7-x"),
    ("github-view-missing", GITHUB, &["view", "99"], "feat/7-x"),
    ("github-view-noid", GITHUB, &["view"], "feat/7-x"),
    (
        "github-from-branch",
        GITHUB,
        &["from-branch", "feat/12-fix"],
        "feat/7-x",
    ),
    (
        "github-from-branch-none",
        GITHUB,
        &["from-branch", "main"],
        "feat/7-x",
    ),
    (
        "github-from-branch-current",
        GITHUB,
        &["from-branch"],
        "feat/7-x",
    ),
    ("github-branch", GITHUB, &["branch", "12"], "feat/7-x"),
    (
        "github-branch-title",
        GITHUB,
        &["branch", "12", "--title", "Add Support!"],
        "feat/7-x",
    ),
    (
        "github-branch-missing",
        GITHUB,
        &["branch", "99"],
        "feat/7-x",
    ),
    (
        "github-branch-type",
        GITHUB_TYPES,
        &["branch", "12"],
        "feat/7-x",
    ),
    ("github-assigned", GITHUB, &["assigned"], "feat/7-x"),
    ("jira-view", JIRA, &["view", "5"], "feat/ENG-5-x"),
    (
        "jira-view-url-key",
        JIRA,
        &["view", "eng-5"],
        "feat/ENG-5-x",
    ),
    (
        "jira-view-missing",
        JIRA,
        &["view", "ENG-404"],
        "feat/ENG-5-x",
    ),
    (
        "jira-view-no-url",
        JIRA_NO_URL,
        &["view", "5"],
        "feat/ENG-5-x",
    ),
    (
        "jira-from-branch",
        JIRA,
        &["from-branch", "fix/eng-5-x"],
        "feat/ENG-5-x",
    ),
    (
        "jira-from-branch-current",
        JIRA,
        &["from-branch"],
        "feat/ENG-5-x",
    ),
    ("jira-branch", JIRA, &["branch", "5"], "feat/ENG-5-x"),
    ("jira-assigned", JIRA, &["assigned"], "feat/ENG-5-x"),
    ("no-config", NONE, &["view", "5"], "feat/7-x"),
    (
        "flag-unknown",
        GITHUB,
        &["view", "--bogus", "12"],
        "feat/7-x",
    ),
    (
        "flag-unknown-eq",
        GITHUB,
        &["view", "--bogus=1", "12"],
        "feat/7-x",
    ),
    ("flag-short", GITHUB, &["view", "-x", "12"], "feat/7-x"),
    (
        "flag-missing-value",
        GITHUB,
        &["view", "12", "--title"],
        "feat/7-x",
    ),
    (
        "flag-bool-value",
        GITHUB,
        &["view", "12", "--tech-debt=1"],
        "feat/7-x",
    ),
    (
        "flag-dash-value",
        GITHUB,
        &["branch", "12", "--title", "-x"],
        "feat/7-x",
    ),
    (
        "flag-eq-value",
        GITHUB,
        &["branch", "12", "--title=Add Support"],
        "feat/7-x",
    ),
    (
        "flag-double-dash",
        GITHUB,
        &["view", "--", "12"],
        "feat/7-x",
    ),
    (
        "flag-extra-positional",
        GITHUB,
        &["view", "12", "13"],
        "feat/7-x",
    ),
    (
        "flag-ignored-options",
        GITHUB,
        &["view", "12", "--label", "a", "--body=b", "--done"],
        "feat/7-x",
    ),
    ("flag-negative-number", GITHUB, &["view", "-5"], "feat/7-x"),
    ("brief-no-id", GITHUB, &["brief"], "feat/7-x"),
    (
        "brief-extra-positional",
        GITHUB,
        &["brief", "12", "13"],
        "feat/7-x",
    ),
    (
        "brief-unknown-flag",
        GITHUB,
        &["brief", "12", "--bogus"],
        "feat/7-x",
    ),
    (
        "brief-flag-value",
        GITHUB,
        &["brief", "12", "--fresh=1"],
        "feat/7-x",
    ),
    ("brief-no-config", NONE, &["brief", "5"], "feat/7-x"),
];

fn golden() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/golden/item")
}

/// `gh` and `jira` answering from `fake.json`: each key is the program and its arguments joined by spaces.
struct Table(BTreeMap<String, Value>);

impl Cli for Table {
    fn run(&self, program: &str, args: &[&str]) -> Ran {
        let key = format!("{program} {}", args.join(" "));
        let Some(entry) = self.0.get(&key) else {
            return Ran {
                ok: false,
                stdout: String::new(),
                stderr: format!("unexpected call: {key}"),
            };
        };
        let text = |field: &str| {
            entry
                .get(field)
                .and_then(Value::as_str)
                .unwrap_or_default()
                .trim()
                .to_owned()
        };

        Ran {
            ok: entry.get("code").and_then(Value::as_i64).unwrap_or(0) == 0,
            stdout: text("stdout"),
            stderr: text("stderr"),
        }
    }
}

fn table() -> Table {
    let text = std::fs::read_to_string(golden().join("fake.json")).unwrap();

    Table(serde_json::from_str(&text).unwrap())
}

fn git(dir: &Path, args: &[&str]) {
    let done = Command::new("git")
        .arg("-C")
        .arg(dir)
        .args(args)
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .output()
        .unwrap();

    assert!(done.status.success(), "{args:?}");
}

#[test]
fn every_case_prints_what_typescript_printed() {
    let fake = table();

    for (name, config, args, branch) in CASES {
        let scratch = tempfile::tempdir().unwrap();
        let dir = scratch.path().canonicalize().unwrap();

        git(&dir, &["init", "-q", "-b", branch]);
        std::fs::write(dir.join("overbridge.yml"), config).unwrap();
        let env = Env {
            cwd: dir.clone(),
            root: dir.join("root"),
            name: None,
        };
        let (mut out, mut err) = (Vec::new(), Vec::new());
        let exit = run(
            &env,
            &GitCli,
            Seams {
                cli: Some(&fake),
                facts: None,
                read: None,
                server: &NoServer,
                on_filed: None,
            },
            args,
            &mut Io {
                now_ms: 0,
                out: &mut out,
                err: &mut err,
            },
        );
        let want =
            |ext: &str| std::fs::read_to_string(golden().join(format!("{name}.{ext}"))).unwrap();
        let dir_text = dir.to_string_lossy().into_owned();
        let said = |bytes: Vec<u8>| {
            String::from_utf8(bytes)
                .unwrap()
                .replace(&dir_text, "<DIR>")
        };

        assert_eq!(said(out), want("out"), "{name}: stdout");
        assert_eq!(said(err), want("err"), "{name}: stderr");
        assert_eq!(
            format!("{}\n", i32::from(exit != Exit::Code(0))),
            want("code"),
            "{name}: exit"
        );
    }
}

#[rstest]
#[case("Fix the thing", "fix-the-thing")]
#[case("  --Add Support!!  ", "add-support")]
#[case("Café menu", "caf-menu")]
#[case(
    "a-very-long-title-that-keeps-on-going-and-going-forever",
    "a-very-long-title-that-keeps-on-going-an"
)]
#[case(
    "ends here-and the cut lands on a hyphen xxxxx",
    "ends-here-and-the-cut-lands-on-a-hyphen"
)]
#[case("!!!", "")]
fn slugs_are_lowercase_hyphenated_and_cut_at_forty(#[case] title: &str, #[case] want: &str) {
    assert_eq!(slug(title, 40), want);
}

#[rstest]
#[case("ENG-123", "123")]
#[case("123  ", "123")]
#[case("abc", "abc")]
#[case("", "")]
fn the_number_is_the_trailing_digits(#[case] id: &str, #[case] want: &str) {
    assert_eq!(trailing_number(id), want);
}

#[rstest]
#[case("{type}/{number}-{slug}", "fix/12-x")]
#[case("{id}-{missing}-{", "12-{missing}-{")]
#[case("{Id}{}", "{Id}{}")]
fn templates_fill_known_names_and_keep_the_rest(#[case] template: &str, #[case] want: &str) {
    let vars = [
        ("id", "12"),
        ("number", "12"),
        ("slug", "x"),
        ("type", "fix"),
    ];

    assert_eq!(render(template, &vars), want);
}

#[rstest]
#[case(&["Bug"], "fix")]
#[case(&["Story", "bug"], "fix")]
#[case(&["Story"], "feat")]
#[case(&[], "feat")]
fn the_branch_type_is_the_first_mapped_item_type(#[case] types: &[&str], #[case] want: &str) {
    let types: Vec<String> = types.iter().map(|text| (*text).to_owned()).collect();
    let map = [
        ("Bug".to_owned(), "fix".to_owned()),
        ("default".to_owned(), "feat".to_owned()),
    ];

    assert_eq!(branch_type(&types, &map), want);
}

#[test]
fn flags_that_other_actions_take_are_accepted() {
    let parsed = parse(
        &["12", "--label", "a", "--tech-debt", "--title=T", "--", "-9"],
        VALUE_OPTIONS,
        FLAG_OPTIONS,
    )
    .unwrap();

    assert_eq!(parsed.title.as_deref(), Some("T"));
    assert_eq!(parsed.positionals, ["12", "-9"]);
}

#[rstest]
#[case(
    "github",
    "acme",
    "project-management.project 'acme': for github expected 'owner/repo' or a project number"
)]
#[case(
    "github",
    "acme/app\n  branch: 'x-{number}'",
    "project-management.branch 'x-{number}': for github, {number} must start the name or follow '/' or '#', and be followed by '-' or the end"
)]
#[case(
    "jira",
    "e-n-g",
    "project-management.project 'e-n-g': for jira expected a project key like ENG"
)]
fn an_unusable_project_is_refused_before_any_call(
    #[case] name: &str,
    #[case] project: &str,
    #[case] want: &str,
) {
    let scratch = tempfile::tempdir().unwrap();
    let dir = scratch.path().canonicalize().unwrap();
    let env = Env {
        cwd: dir.clone(),
        root: dir.join("root"),
        name: None,
    };
    let (mut out, mut err) = (Vec::new(), Vec::new());

    git(&dir, &["init", "-q"]);
    std::fs::write(
        dir.join("overbridge.yml"),
        format!("version: 1\nproject-management:\n  name: {name}\n  project: {project}\n"),
    )
    .unwrap();
    let exit = run(
        &env,
        &GitCli,
        Seams {
            cli: Some(&Table(BTreeMap::new())),
            facts: None,
            read: None,
            server: &NoServer,
            on_filed: None,
        },
        &["view", "1"],
        &mut Io {
            now_ms: 0,
            out: &mut out,
            err: &mut err,
        },
    );

    assert_eq!(exit, Exit::Code(1));
    assert_eq!(
        String::from_utf8(err).unwrap(),
        format!("overbridge: {want}\n")
    );
    assert_eq!(out, Vec::<u8>::new());
}

#[rstest]
#[case("{number}", true)]
#[case("{id}-{slug}", true)]
#[case("feat/{number}-{slug}", true)]
#[case("fix#{id}", true)]
#[case("x-{number}", false)]
#[case("{number}x", false)]
#[case("feat/{slug}", false)]
#[case("", false)]
fn a_github_template_must_put_the_number_where_a_branch_can_be_read_back(
    #[case] template: &str,
    #[case] want: bool,
) {
    assert_eq!(template_fits(template), want);
}

#[test]
fn a_real_program_gives_trimmed_streams_and_its_exit() {
    let here = std::env::current_dir().unwrap();
    let ran = Proc(&here).run("sh", &["-c", "printf ' out\\n'; printf 'err ' >&2; exit 3"]);
    let missing = Proc(&here).run("overbridge-no-such-program", &[]);

    assert_eq!(
        ran,
        Ran {
            ok: false,
            stdout: "out".to_owned(),
            stderr: "err".to_owned()
        }
    );
    assert!(!missing.ok);
    assert_eq!(missing.stdout, "");
    assert_ne!(missing.stderr, "");
}

/// A brief's world as its golden records it: the replies GitHub gives, the branches, claims and commits ahead.
struct World(Value);

impl World {
    fn text(&self, key: &str) -> Vec<String> {
        self.0[key]
            .as_array()
            .unwrap()
            .iter()
            .map(|entry| entry.as_str().unwrap().to_owned())
            .collect()
    }
}

impl Facts for World {
    fn ask(&self, request: &GhRequest) -> Result<GhReply, Refusal> {
        let key = match request {
            GhRequest::Items {
                need: Need::Meta, ..
            } => "items-meta",
            GhRequest::Items { .. } => "items-state",
            GhRequest::Heads { .. } => "heads",
            GhRequest::Light { .. } => "light",
            GhRequest::Search { query, .. } if query.contains(" user:") => {
                return parse_reply(&self.0["ownerReplies"][query].to_string())
                    .map_err(|why| Refusal(why.to_string()));
            }
            GhRequest::Search { .. } => "search",
            GhRequest::Api { .. } => "api",
        };

        parse_reply(&self.0["replies"][key].to_string()).map_err(|why| Refusal(why.to_string()))
    }

    fn branches(&self) -> Vec<String> {
        self.text("branches")
    }

    fn claims(&self) -> Result<Vec<Claim>, StateError> {
        Ok(self.0["claims"]
            .as_array()
            .unwrap()
            .iter()
            .map(|claim| Claim {
                ws: claim["ws"].as_str().unwrap().to_owned(),
                repo: claim["repo"].as_str().unwrap().to_owned(),
                branch: claim["branch"].as_str().unwrap().to_owned(),
            })
            .collect())
    }
}

#[test]
fn every_brief_prints_what_typescript_printed() {
    let fake = table();
    let mut names: Vec<String> = std::fs::read_dir(golden())
        .unwrap()
        .filter_map(|entry| {
            let file = entry.unwrap().file_name().into_string().unwrap();

            file.strip_suffix(".world.json").map(str::to_owned)
        })
        .collect();

    names.sort();
    assert_ne!(names.len(), 0);

    for name in names {
        let world = World(
            serde_json::from_str(
                &std::fs::read_to_string(golden().join(format!("{name}.world.json"))).unwrap(),
            )
            .unwrap(),
        );
        let config = match world.0["cfg"].as_str().unwrap() {
            "jira" => JIRA,
            "github-owner" => GITHUB_OWNER,
            _ => GITHUB,
        };
        let unique = world.0["unique"].as_str().unwrap();
        let scratch = tempfile::tempdir().unwrap();
        let dir = scratch.path().canonicalize().unwrap();

        git(&dir, &["init", "-q", "-b", "main"]);

        if world.0["noSlug"] != true {
            git(
                &dir,
                &["remote", "add", "origin", "https://github.com/acme/app.git"],
            );
        }
        std::fs::write(
            dir.join("overbridge.yml"),
            format!("{config}branch:\n  unique: {unique}\n"),
        )
        .unwrap();
        let env = Env {
            cwd: dir.clone(),
            root: dir.join("root"),
            name: world.0["own"].as_str().map(str::to_owned),
        };
        let id = world.0["id"].as_str().unwrap();
        let args: Vec<&str> = if world.0["fresh"] == true {
            vec!["brief", id, "--fresh"]
        } else {
            vec!["brief", id]
        };
        let (mut out, mut err) = (Vec::new(), Vec::new());
        let exit = run(
            &env,
            &GitCli,
            Seams {
                cli: Some(&fake),
                facts: Some(&world),
                read: None,
                server: &NoServer,
                on_filed: None,
            },
            &args,
            &mut Io {
                now_ms: world.0["now"].as_u64().unwrap(),
                out: &mut out,
                err: &mut err,
            },
        );
        let want =
            |ext: &str| std::fs::read_to_string(golden().join(format!("{name}.{ext}"))).unwrap();
        let dir_text = dir.to_string_lossy().into_owned();

        assert_eq!(
            String::from_utf8(out).unwrap().replace(&dir_text, "<DIR>"),
            want("out"),
            "{name}: stdout"
        );
        assert_eq!(String::from_utf8(err).unwrap(), "", "{name}: stderr");
        assert_eq!(
            format!("{}\n", i32::from(exit != Exit::Code(0))),
            want("code"),
            "{name}: exit"
        );
    }
}

#[test]
fn claims_are_read_from_the_state_of_every_workspace() {
    let scratch = tempfile::tempdir().unwrap();
    let env = Env {
        cwd: scratch.path().to_path_buf(),
        root: scratch.path().join("root"),
        name: None,
    };

    std::fs::create_dir_all(env.meta()).unwrap();
    std::fs::write(
        env.meta().join("state.json"),
        r#"{"workspaces":{"ws-a":{"repos":{"app":{"branch":"feat/1-x"},"lib":{"branch":""},"doc":{}}},"ws-b":{"repos":{}}}}"#,
    )
    .unwrap();
    let real = RealWorld {
        dir: scratch.path(),
        env: &env,
        server: &NoServer,
    };

    assert_eq!(
        real.claims().unwrap(),
        [Claim {
            ws: "ws-a".to_owned(),
            repo: "app".to_owned(),
            branch: "feat/1-x".to_owned(),
        }]
    );

    std::fs::write(
        env.meta().join("state.json"),
        r#"{"workspaces":{"ws-a":{"repos":{"app":null}}}}"#,
    )
    .unwrap();

    assert_eq!(
        real.claims().map_err(|fault| fault.to_string()),
        Err("state.json: workspaces.ws-a.repos.app is null, not a mapping".to_owned())
    );
}

#[rstest::rstest]
#[case::another_repo_tracks(Some("acme/tracker"), "acme/tracker")]
#[case::project_number(Some("12"), "acme/code")]
#[case::unset(None, "acme/code")]
fn items_are_read_from_the_tracker_repo(#[case] project: Option<&str>, #[case] repo: &str) {
    let found = super::tracker_repo(project, || Some("acme/code".to_owned()));

    assert_eq!(found.as_deref(), Some(repo));
}
