//! The generated briefs against the text the TypeScript wrote.

use std::path::Path;

use ob_ws::{
    Brief, GhRepo, Ide, ORCHESTRATOR_LAUNCH_PROMPT, dev_shell_section, file_link_section,
    orchestrator_prompt, parse_gh_repos, render_brief, repo_table, wording_from_root,
    zero_comments_section,
};
use pretty_assertions::assert_eq;

const WORKSPACE_BRIEF: &str = include_str!("golden/brief-workspace.md");

#[test]
fn a_workspace_brief_is_what_the_typescript_wrote() {
    let zed = Ide::named("zed").unwrap();
    let links = file_link_section(Some(&zed));
    let sections = format!(
        "{}{links}{}",
        dev_shell_section(1, &[]),
        zero_comments_section(false)
    );
    let got = render_brief(&Brief {
        workspace: "stack-lifecycle-4",
        dir: Path::new("/home/ddudson/workspaces/stack-lifecycle-4"),
        agent_dir: Path::new("/home/ddudson/workspaces/stack-lifecycle-4/overbridge"),
        local_review: true,
        check_wake: true,
        sections: &sections,
        repos_cache: Path::new("/home/ddudson/.cache/overbridge/github-repos.json"),
        repos: None,
    });

    assert_eq!(got, WORKSPACE_BRIEF);
}

#[test]
fn the_wording_follows_the_root_config() {
    let root =
        serde_json::json!({ "watch": { "localReview": false }, "checkWake": { "enabled": false } });

    assert_eq!(wording_from_root(Some(&root)), (false, false));
    assert_eq!(wording_from_root(None), (true, true));
}

#[test]
fn the_ask_only_brief_and_the_queue_line_change_with_the_config() {
    let brief = |local_review, check_wake| {
        render_brief(&Brief {
            workspace: "w",
            dir: Path::new("/r/w"),
            agent_dir: Path::new("/r/w/a"),
            local_review,
            check_wake,
            sections: "",
            repos_cache: Path::new("/c/x.json"),
            repos: None,
        })
    };
    let plain = brief(false, false);

    assert!(plain.contains("- When you need the user, such as for a choice, a plan to approve, whether a PR can ship, or how to continue, ask\n  with the "));
    assert!(!plain.contains("exits 75 and delivers"));
    assert!(plain.contains("If it cannot start in time, it gives up with exit 75.\n"));
    assert!(!plain.contains('«'));
}

#[test]
fn the_dev_shell_section_needs_several_repos_and_a_shell() {
    assert_eq!(dev_shell_section(1, &["a"]), "");
    assert_eq!(dev_shell_section(2, &[]), "");
    assert_eq!(
        dev_shell_section(2, &["web", "api"]),
        "\n## Dev shells\n\nThis workspace holds several repos, so you run in none of their dev shells. Run a repo's own tools through\n`overbridge shell <repo> -- <cmd>`, such as `overbridge shell web -- <cmd>`. Run its lint, typecheck, test\nand build commands (`overbridge config get commands.test <repo-dir>`) through `overbridge check <repo> -- <cmd>`,\nwhich uses the same shell. Repos with a dev shell: web, api.\nA repo without one runs the command as it is, so both are always safe to use.\n"
    );
}

#[test]
fn the_repo_table_sorts_without_case_and_marks_forks() {
    let repos = parse_gh_repos(
        r#"[{"name":"b-two","url":"u2","isFork":true,"isArchived":true},{"name":"A-one","url":"u1"},{"name":"a_x","url":"u3","isArchived":true}]"#,
    )
    .unwrap();

    assert_eq!(
        repo_table(Some(&repos)),
        "\n| name | url | |\n| --- | --- | --- |\n| a_x | u3 | archived |\n| A-one | u1 |  |\n| b-two | u2 | fork, archived |\n"
    );
    assert_eq!(
        repo_table(None),
        "\nNo cache yet; run the refresh command above.\n"
    );
    assert_eq!(parse_gh_repos("{"), None::<Vec<GhRepo>>);
}

#[test]
fn the_orchestrator_prompt_names_the_root_and_ends_with_the_file_links() {
    let got = orchestrator_prompt(Path::new("/r"), "LINKS\n");

    assert!(got.starts_with(
        "You are the overbridge orchestrator, running in the overbridge root (/r).\n"
    ));
    assert!(got.ends_with("no parsing); the guard checks each call the script makes, and `$` is for what has no tool.\nLINKS\n"));
    assert!(!got.contains('«'));
    assert!(got.contains("ends with none open"));
    assert!(
        ORCHESTRATOR_LAUNCH_PROMPT
            .starts_with("Run `overbridge prs triage` and show me its table.")
    );
}

#[test]
fn file_links_follow_the_ide() {
    let zed = Ide::named("zed").unwrap();
    let none = Ide::named("none").unwrap();
    let no_github =
        Ide::from_config(&serde_json::json!({ "name": "none", "github": false })).unwrap();

    assert_eq!(file_link_section(None), "");
    assert_eq!(file_link_section(Some(&no_github)), "");
    assert_eq!(Ide::named("emacs"), None);
    assert_eq!(Ide::from_env(Some(" zed ")), Some(zed));
    assert_eq!(
        file_link_section(Some(&none)),
        "\n## File references\n\nWrite every file reference in your replies, plans and summaries as a markdown link the user can click, never as\nbare text. Give a line whenever the point is a spot in the file: label it `<file>:<line>`, or `<file>:<start>-<end>`\nfor a range. A bare `<file>` label is only for the file as a whole (its links then use line 1). In a link target,\nwrite a space as `%20` and parentheses as `%28` and `%29`, so the link does not break. Like this:\n\n[AGENTS.md:268](https://github.com/<owner>/<repo>/blob/<sha>/AGENTS.md#L268)\n\n- Link: `https://github.com/{owner}/{repo}/blob/{sha}/{relpath}#L{line}`.\n- `{path}` is the absolute path, never a relative one; `{relpath}` is the path from the repo root; `{line}` is the line number.\n  For a range, `{line}` is its first line, and the GitHub link ends `#L<start>-L<end>`.\n- `{owner}` and `{repo}` come from `git remote get-url origin`; `{sha}` is `git rev-parse HEAD` in that repo, so the link\n  stays on the commit you read. It resolves on GitHub only once that commit is pushed. For a file outside a\n  GitHub repo, use its absolute path as the label and leave the GitHub link out.\n"
    );
}
