//! The brief an agent starts from: the workspace's `CLAUDE.md` and the orchestrator's system prompt (`src/scaffold.ts`). The text is
//! in `brief.md` and `orchestrator.md`, where `«name»` marks what is filled in.

use std::path::Path;

use ob_config::Approvals;
use serde_json::Value as Json;

const BRIEF: &str = include_str!("brief.md");
const ORCHESTRATOR: &str = include_str!("orchestrator.md");

/// The finish-a-turn rules when the user reviews finished work from the sidebar.
const FINISH_LOCAL_REVIEW: &str = "- When the work is done, committed and not yet shipped, mark it with the `local_review_ready` tool and a one-line\n  summary, mark its riskiest chunks with `local_review_risk`, then end the turn. The user reviews it from the sidebar.\n  Do not ask whether to ship it.\n- When you need the user for anything else, such as a choice, a plan to approve, or how to continue, ask";

/// The same rules when it does not.
const FINISH_ASK_ONLY: &str = "- When you need the user, such as for a choice, a plan to approve, a decision to ship a PR, or how to continue, ask";

const CHECK_WAKE_ON: &str = "If it cannot start within a short wait, it keeps its place in the queue, exits 75 and delivers its result to this session when it ends.\n  End your turn then. Never sleep, poll, rerun it or read its output while it waits, and never give it `run_in_background` (the guard refuses both).";

const CHECK_WAKE_OFF: &str = "If it cannot start in time, it gives up with exit 75.";

/// The first message of an orchestrator's agent when its tab opens.
pub const ORCHESTRATOR_LAUNCH_PROMPT: &str = "Run `overbridge prs triage` and show me its table. If it has `pickup` rows, ask me with AskUserQuestion (multiSelect) which to pick up, then start a workspace for each one I choose, as your brief says for a PR. Silenced, claimed, watched and waiting rows need nothing. An `unregistered` row names a repo to register first. Then stop.";

/// One repo of the `gh repo list` cache.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GhRepo {
    name: String,
    url: String,
    fork: bool,
    archived: bool,
}

/// The repos in the cache file's text; none when it is not a JSON array.
#[must_use]
pub fn parse_gh_repos(text: &str) -> Option<Vec<GhRepo>> {
    let parsed: Json = serde_json::from_str(text).ok()?;

    Some(
        parsed
            .as_array()?
            .iter()
            .filter_map(|repo| {
                Some(GhRepo {
                    name: repo.get("name")?.as_str()?.to_owned(),
                    url: repo
                        .get("url")
                        .and_then(Json::as_str)
                        .unwrap_or("undefined")
                        .to_owned(),
                    fork: repo.get("isFork").and_then(Json::as_bool).unwrap_or(false),
                    archived: repo
                        .get("isArchived")
                        .and_then(Json::as_bool)
                        .unwrap_or(false),
                })
            })
            .collect(),
    )
}

/// Names compare as `localeCompare` with base sensitivity does for repo names: case apart, `_` before everything else.
fn collation_key(name: &str) -> String {
    name.chars()
        .flat_map(char::to_lowercase)
        .map(|ch| if ch == '_' { '\u{1}' } else { ch })
        .collect()
}

/// The markdown table of the repos, or a hint when there is no cache yet.
#[must_use]
pub fn repo_table(repos: Option<&[GhRepo]>) -> String {
    let Some(repos) = repos else {
        return "\nNo cache yet; run the refresh command above.\n".to_owned();
    };
    let mut sorted: Vec<&GhRepo> = repos.iter().collect();
    sorted.sort_by_cached_key(|repo| collation_key(&repo.name));
    let mut lines = vec![
        String::new(),
        "| name | url | |".to_owned(),
        "| --- | --- | --- |".to_owned(),
    ];

    for repo in sorted {
        let marks: Vec<&str> = [(repo.fork, "fork"), (repo.archived, "archived")]
            .iter()
            .filter_map(|(on, mark)| on.then_some(*mark))
            .collect();
        lines.push(format!(
            "| {} | {} | {} |",
            repo.name,
            repo.url,
            marks.join(", ")
        ));
    }
    lines.push(String::new());

    lines.join("\n")
}

/// `template` with each `«name»` replaced by its value, in one pass, so a value is never read as a mark.
fn fill(template: &str, values: &[(&str, &str)]) -> String {
    let mut out = String::with_capacity(template.len());
    let mut rest = template;

    while let Some((before, after)) = rest.split_once('«') {
        out.push_str(before);

        let Some((name, tail)) = after.split_once('»') else {
            out.push('«');
            rest = after;
            continue;
        };

        if let Some((_, value)) = values.iter().find(|(key, _)| *key == name) {
            out.push_str(value);
        } else {
            out.push('«');
            out.push_str(name);
            out.push('»');
        }
        rest = tail;
    }
    out.push_str(rest);

    out
}

/// The brief's section on `agent.approvals`: what to propose, and what to just edit.
#[must_use]
pub fn approvals_section(set: Approvals) -> String {
    const KINDS: [(&str, &str, &str); 4] = [
        (
            "agent-files",
            "agent files",
            "Agent files (`CLAUDE.md`, `AGENTS.md`, skills, `.claude/`): propose each change with `propose_add`. Never apply it yourself.",
        ),
        (
            "readmes",
            "READMEs and changelogs",
            "READMEs and changelogs: propose each change with `propose_add`. Never apply it yourself.",
        ),
        (
            "docs",
            "docs",
            "Docs (`docs/`, doc-site pages, other markdown): propose each change with `propose_add`. Never apply it yourself.",
        ),
        (
            "comments",
            "code comments",
            "Code comments: add none while you work (no `//`, `#`, block, `<!-- -->` or doc comments, no commented-out code), and leave existing ones unless the code they describe is deleted. Generated files and licence headers are exempt. Do not add one to satisfy a reviewer. The few worth keeping are proposed before shipping (`propose-changes`, comments mode).",
        ),
    ];
    let mut out =
        "\n## Approvals\n\n`overbridge ship prepare` prints these as `\"approvals\"`.\n".to_owned();

    if !set.kinds().is_empty() {
        out.push_str("The user approves these changes before they land:\n\n");

        for (_name, _label, rule) in KINDS.iter().filter(|(name, ..)| set.needs(name)) {
            out.push_str("- ");
            out.push_str(rule);
            out.push('\n');
        }
    }

    let free: Vec<&str> = KINDS
        .iter()
        .filter(|(name, ..)| !set.needs(name))
        .map(|(_name, label, _rule)| *label)
        .collect();

    if !free.is_empty() {
        out.push_str("\nEdit these directly, with no proposal: ");
        out.push_str(&free.join(", "));
        out.push_str(".\n");
    }

    out
}

/// The dev-shell section: only when the workspace holds several repos and some declare a dev shell.
#[must_use]
pub fn dev_shell_section(repo_count: usize, with_shell: &[&str]) -> String {
    let Some(first) = with_shell.first().filter(|_| repo_count >= 2) else {
        return String::new();
    };
    let names = with_shell.join(", ");

    format!(
        "\n## Dev shells\n\nThis workspace holds several repos, so you run in none of their dev shells. Run a repo's own tools through\n`overbridge shell <repo> -- <cmd>`, such as `overbridge shell {first} -- <cmd>`. Run its lint, typecheck, test\nand build commands (`overbridge config get commands.test <repo-dir>`) through `overbridge check <repo> -- <cmd>`,\nwhich uses the same shell. Repos with a dev shell: {names}.\nA repo without one runs the command as it is, so both are always safe to use.\n"
    )
}

/// What a workspace's `CLAUDE.md` is built from.
#[derive(Clone, Copy, Debug)]
pub struct Brief<'brief> {
    pub workspace: &'brief str,
    /// The workspace folder.
    pub dir: &'brief Path,
    /// The folder the agent starts in.
    pub agent_dir: &'brief Path,
    /// The root config's `watch.local-review`; a root config that does not load counts as on.
    pub local_review: bool,
    /// The root config's `check-wake.enabled`.
    pub check_wake: bool,
    /// `dev_shell_section`, `file_link_section` and `approvals_section`, joined.
    pub sections: &'brief str,
    /// The `gh repo list` cache file.
    pub repos_cache: &'brief Path,
    pub repos: Option<&'brief [GhRepo]>,
}

/// The workspace's `CLAUDE.md`.
#[must_use]
pub fn render_brief(brief: &Brief<'_>) -> String {
    let dir = brief.dir.display().to_string();
    let agent_dir = brief.agent_dir.display().to_string();
    let cache = brief.repos_cache.display().to_string();
    let cache_dir = brief
        .repos_cache
        .parent()
        .map_or_else(String::new, |parent| parent.display().to_string());
    let table = repo_table(brief.repos);

    fill(
        BRIEF,
        &[
            ("ws", brief.workspace),
            ("dir", &dir),
            ("agent_dir", &agent_dir),
            (
                "queued_check_line",
                if brief.check_wake {
                    CHECK_WAKE_ON
                } else {
                    CHECK_WAKE_OFF
                },
            ),
            (
                "finish_ask",
                if brief.local_review {
                    FINISH_LOCAL_REVIEW
                } else {
                    FINISH_ASK_ONLY
                },
            ),
            ("dev_shells", brief.sections),
            ("gh_repos_cache", &cache),
            ("gh_repos_dir", &cache_dir),
            ("repo_table", &table),
        ],
    )
}

/// The orchestrator's brief, appended to its system prompt.
#[must_use]
pub fn orchestrator_prompt(root: &Path, file_links: &str) -> String {
    fill(
        ORCHESTRATOR,
        &[
            ("root", &root.display().to_string()),
            ("file_links", file_links),
        ],
    )
}

/// The root config's values that pick the brief's wording: `(local_review, check_wake)`.
#[must_use]
pub fn wording_from_root(root_layers: Option<&Json>) -> (bool, bool) {
    let flag = |pointer: &str, fallback: bool| {
        root_layers
            .and_then(|json| json.pointer(pointer))
            .and_then(Json::as_bool)
            .unwrap_or(fallback)
    };

    (
        flag("/watch/localReview", root_layers.is_none()),
        flag("/checkWake/enabled", true),
    )
}
