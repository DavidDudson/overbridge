//! The Settings screen's pages: which keys each shows and with which control. A new row is a data entry; a page with
//! no rows points at `config.yml`.

use crate::settings_buttons::BUTTON_LAYOUT;

/// The key that lists the mods switched off.
pub(crate) const MODS_OFF: &str = "mods-off";

/// The left nav's groups, in order.
pub const SETTINGS_GROUPS: [&str; 3] = ["How work gets done", "Checks and safety", "The app"];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SettingChoice {
    pub value: &'static str,
    pub label: &'static str,
    /// Said under a radio choice.
    pub detail: &'static str,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Control {
    /// On or off, with neither picked while unset.
    ByRole,
    Number {
        unit: &'static str,
        min: u64,
        /// The key whose number this one may not pass.
        at_most: Option<&'static str>,
        /// Whether it can be left empty.
        optional: bool,
    },
    Toggle,
    /// A list of `{pattern, reason}` whose patterns are edited; a new one takes this reason.
    Patterns {
        reason: &'static str,
    },
    Segmented(&'static [SettingChoice]),
    /// One of many, in a drop-down, or a value the files hold that is none of them.
    Choice(&'static [SettingChoice]),
    Radio(&'static [SettingChoice]),
    Text,
    List,
    /// The table of card states, each with its own label and colour.
    States,
    /// The configured buttons, each on or off and in order, under a preview of the header.
    Buttons,
    /// The Claude Code mods, each on or off.
    Mods,
    /// A hook's on and off switch, under the command `command` holds, which is read-only.
    Hook {
        command: &'static str,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Setting {
    /// Dotted, as the settings report spells it.
    pub key: &'static str,
    pub title: &'static str,
    pub detail: &'static str,
    pub control: Control,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Page {
    pub id: &'static str,
    /// An index into [`SETTINGS_GROUPS`].
    pub group: usize,
    pub title: &'static str,
    pub detail: &'static str,
    /// What to know before changing anything here; empty for none.
    pub warning: &'static str,
    pub settings: &'static [Setting],
}

const fn empty(id: &'static str, group: usize, title: &'static str) -> Page {
    Page {
        id,
        group,
        title,
        detail: "",
        warning: "",
        settings: &[],
    }
}

const fn number(
    key: &'static str,
    title: &'static str,
    detail: &'static str,
    unit: &'static str,
) -> Setting {
    Setting {
        key,
        title,
        detail,
        control: Control::Number {
            unit,
            min: 1,
            at_most: None,
            optional: false,
        },
    }
}

const MAX_PARALLEL: &str = "defaults.check-queue.max-parallel";

macro_rules! hook {
    ($name:literal, $title:literal, $detail:literal) => {
        Setting {
            key: concat!("defaults.hooks.enabled.", $name),
            title: $title,
            detail: $detail,
            control: Control::Hook {
                command: concat!("defaults.hooks.", $name),
            },
        }
    };
}

const HOOKS: &[Setting] = &[
    hook!(
        "post-add",
        "After a worktree is added",
        "Runs when a repo's worktree is added to a workspace."
    ),
    hook!(
        "post-checkout",
        "After a checkout",
        "Runs after overbridge checkout claims a branch or PR."
    ),
    hook!(
        "post-pr",
        "After a PR is recorded",
        "Runs after overbridge records an open PR."
    ),
    hook!(
        "pre-remove",
        "Before a workspace is removed",
        "A failing command stops the removal."
    ),
    hook!(
        "sync-conflict",
        "When a sync stops on conflicts",
        "Runs during a sync with the default branch that has conflicts."
    ),
];

const CHECK_QUEUE: &[Setting] = &[
    Setting {
        key: MAX_PARALLEL,
        title: "Commands at once",
        detail: "The most heavy checks, and the most light checks, that run together. Empty leaves the load as the only limit.",
        control: Control::Number {
            unit: "",
            min: 1,
            at_most: None,
            optional: true,
        },
    },
    Setting {
        key: "defaults.check-queue.heavy-max-parallel",
        title: "Builds or test suites at once",
        detail: "A tighter limit for heavy checks. 0 means no limit of their own.",
        control: Control::Number {
            unit: "",
            min: 0,
            at_most: Some(MAX_PARALLEL),
            optional: false,
        },
    },
    number(
        "defaults.check-queue.max-load-percent",
        "Start only below this load",
        "Load as a share of your cores. Above it, new checks wait.",
        "%",
    ),
    number(
        "defaults.check-queue.stall-seconds",
        "Kill a stalled run after",
        "Stalled means it has used no CPU for this long.",
        "seconds",
    ),
    number(
        "defaults.check-queue.timeout-seconds",
        "Kill any run after",
        "The usual time limit for one run. Heavy checks and ones that have passed before may get longer.",
        "seconds",
    ),
    number(
        "defaults.check-queue.wait-seconds",
        "Stop waiting after",
        "A check that can't start in this time stops waiting; an agent's keeps its place and reports back.",
        "seconds",
    ),
];

const MODELS: &[SettingChoice] = &[
    choice("opus", "Opus"),
    choice("sonnet", "Sonnet"),
    choice("haiku", "Haiku"),
    choice("fable", "Fable"),
];

const EFFORTS: &[SettingChoice] = &[
    choice("low", "Low"),
    choice("medium", "Medium"),
    choice("high", "High"),
    choice("xhigh", "Extra high"),
    choice("max", "Max"),
];

/// Two rows for each role, its model then its effort, which the Agents table draws as one line.
macro_rules! roles {
    ($(($role:literal, $name:literal, $does:literal)),+ $(,)?) => {
        &[$(
            Setting {
                key: concat!("agent-roles.", $role, ".model"),
                title: concat!($name, " model"),
                detail: $does,
                control: Control::Choice(MODELS),
            },
            Setting {
                key: concat!("agent-roles.", $role, ".effort"),
                title: concat!($name, " effort"),
                detail: $does,
                control: Control::Choice(EFFORTS),
            },
        )+]
    };
}

const AGENTS: &[Setting] = roles![
    (
        "orchestrator",
        "Orchestrator",
        "Runs the fleet. One for every repo."
    ),
    ("implementer", "Implementer", "Works in each workspace."),
    ("reviewer", "Reviewer", "Runs the review panel."),
    (
        "check-wake",
        "Check wake",
        "Reopened by a finished check. Unset takes the implementer's."
    ),
    (
        "planning",
        "Planning",
        "A run that starts with a plan. Unset takes the implementer's."
    ),
];

const fn toggle(key: &'static str, title: &'static str, detail: &'static str) -> Setting {
    row(key, title, detail, Control::Toggle)
}

const LIFECYCLE: &[Setting] = &[
    row(
        "defaults.agent.local-review",
        "Review locally before shipping",
        "With neither picked, each repo follows your role in it.",
        Control::ByRole,
    ),
    toggle(
        "defaults.agent.approvals.comments",
        "You approve code comments",
        "Agents propose them and wait.",
    ),
    toggle(
        "defaults.agent.approvals.agent-files",
        "You approve agent files",
        "Agents propose changes and wait.",
    ),
    toggle(
        "defaults.agent.approvals.readmes",
        "You approve READMEs",
        "Agents propose changes and wait.",
    ),
    toggle(
        "defaults.agent.approvals.docs",
        "You approve docs",
        "Agents propose changes and wait.",
    ),
    row(
        "defaults.loop.approve",
        "Plan approval",
        "Whether an item run waits for you to approve its plan.",
        Control::Segmented(&[choice("ask", "You approve"), choice("auto", "Automatic")]),
    ),
    row(
        "defaults.agent.pr-open",
        "New PRs open",
        "The state agents open a pull request in.",
        Control::Segmented(&[
            choice("draft", "Draft"),
            choice("ready", "Ready"),
            choice("ready-on-green", "Ready on green"),
        ]),
    ),
    toggle(
        "watch.automerge",
        "Merge ready PRs in your own repos",
        "The PR watch merges them with no step from you.",
    ),
    toggle(
        "defaults.agent.auto-merge",
        "Auto-merge on all your PRs",
        "Turns it on for every open pull request you authored, once it is not a draft.",
    ),
];

/// The page drawn as a table of roles.
pub const AGENTS_PAGE: &str = "agents";

const COMMENTS: &[Setting] = &[Setting {
    key: "defaults.comments.mode",
    title: "Comments on GitHub and Jira",
    detail: "What agents may write on PRs, issues and tickets.",
    control: Control::Radio(&[
        SettingChoice {
            value: "none",
            label: "None",
            detail: "Agents post no comments. They tell you what they would have said.",
        },
        SettingChoice {
            value: "all",
            label: "All",
            detail: "Agents comment and reply directly.",
        },
        SettingChoice {
            value: "proposal",
            label: "Pre-merge proposal",
            detail: "Agents draft comments in Proposals. You approve each one before it is posted, and merges wait.",
        },
    ]),
}];

/// The key the card states table edits: a list of rows, each a `key` with what it changes.
pub(crate) const STATE_ROWS: &str = "state.rows";

const CARD_STATES: &[Setting] = &[Setting {
    key: STATE_ROWS,
    title: "States",
    detail: "Cards, badges and counts use what you set. An empty label keeps the default.",
    control: Control::States,
}];

const fn row(
    key: &'static str,
    title: &'static str,
    detail: &'static str,
    control: Control,
) -> Setting {
    Setting {
        key,
        title,
        detail,
        control,
    }
}

const fn count(unit: &'static str, min: u64, optional: bool) -> Control {
    Control::Number {
        unit,
        min,
        at_most: None,
        optional,
    }
}

const fn choice(value: &'static str, label: &'static str) -> SettingChoice {
    SettingChoice {
        value,
        label,
        detail: "",
    }
}

const fn page(
    id: &'static str,
    group: usize,
    title: &'static str,
    detail: &'static str,
    settings: &'static [Setting],
) -> Page {
    Page {
        id,
        group,
        title,
        detail,
        warning: "",
        settings,
    }
}

const ICEBOX: &[Setting] = &[row(
    "defaults.icebox.idle-days",
    "Suggest freezing after",
    "Counts from the last activity, when every PR in the workspace is a draft. Empty turns it off.",
    count("days", 1, true),
)];

const CLEANUP: &[Setting] = &[
    row(
        "life.sweep-interval",
        "Look for merged PRs every",
        "Cleans up a workspace once its PR has merged. A time such as 1m.",
        Control::Text,
    ),
    row(
        "life.branches.interval",
        "Prune local branches every",
        "Only branches whose work has landed. A time such as 6h.",
        Control::Text,
    ),
    row(
        "life.branches.remote.repos",
        "Prune remote branches in",
        "Off until you list a repo here.",
        Control::List,
    ),
];

const STACKING: &[Setting] = &[row(
    "stack.max-depth",
    "PRs in one stack",
    "The deepest a stack can go. 0 means no limit.",
    count("", 0, false),
)];

const BROWSER: &[Setting] = &[row(
    "guard.browser-mcp",
    "Let agents use the browser",
    "The workspace's agent can click, type and read the page. It can't reach other workspaces' browsers.",
    Control::Toggle,
)];

const GUARD: &[Setting] = &[row(
    "guard.deny",
    "Also block",
    "Patterns matched against each command, checked after the built-in rules.",
    Control::Patterns {
        reason: "Blocked in Settings.",
    },
)];

const CACHED_RESULTS: &[Setting] = &[
    row(
        "checkq.cache.failure-max-age",
        "Reuse a failure for",
        "Any check except tests. A time such as 10m.",
        Control::Text,
    ),
    row(
        "checkq.cache.test-failure-max-age",
        "Reuse a test failure for",
        "Shorter, because tests can be flaky. A time such as 2m.",
        Control::Text,
    ),
];

const SANDBOX: &[Setting] = &[row(
    "sandbox.mode",
    "Sandbox",
    "Observe records what a sandbox would have blocked. It changes no call.",
    Control::Segmented(&[choice("off", "Off"), choice("observe", "Observe")]),
)];

const LANGUAGE_SERVERS: &[Setting] = &[row(
    "lsp.enabled",
    "Host language servers",
    "One per repo, instead of one per agent.",
    Control::Toggle,
)];

const EDITOR: &[Setting] = &[
    row(
        "defaults.ide",
        "Editor",
        "Used by the editor button and by file links.",
        Control::Segmented(&[
            choice("vscode", "VS Code"),
            choice("zed", "Zed"),
            choice("webstorm", "WebStorm"),
            choice("none", "None"),
        ]),
    ),
    row(
        "defaults.shell",
        "Shell",
        "Every command runs through this. One a file sets as a mapping is shown, not edited.",
        Control::Text,
    ),
];

const GITHUB: &[Setting] = &[
    row(
        "github-orgs",
        "GitHub owners",
        "The pull request lists search only these owners.",
        Control::List,
    ),
    row(
        "skill-extensions",
        "Skill folders",
        "Your own additions to the skills.",
        Control::List,
    ),
];

const WINDOW: &[Setting] = &[
    row(
        "gui-views.list-width",
        "List width",
        "The widest the workspace list gets.",
        count("px", 1, false),
    ),
    row(
        "gui-chat.enabled",
        "Chat pane",
        "Shows the agent as a structured chat instead of a terminal.",
        Control::Toggle,
    ),
];

const TOP_BUTTONS: &[Setting] = &[row(
    BUTTON_LAYOUT,
    "Buttons",
    "Turn each on or off and move it. What a button runs is set in config.yml.",
    Control::Buttons,
)];

const MODS: &[Setting] = &[row(
    MODS_OFF,
    "Mods",
    "A change applies at the next start or resume. What a mod draws shows only in the Claude Code view; its hooks run in both views.",
    Control::Mods,
)];

/// In nav order within each group.
pub const SETTINGS_PAGES: [Page; 22] = [
    page(
        "lifecycle",
        0,
        "Lifecycle",
        "How a task is reviewed, shipped and merged.",
        LIFECYCLE,
    ),
    empty("release", 0, "Releases"),
    page(
        AGENTS_PAGE,
        0,
        "Agents",
        "Model and effort per kind of agent. A change applies the next time that agent starts or is relaunched; running agents keep theirs, also through an automatic restart. A workspace with several repos starts with the first added one's; a review takes the reviewed repo's.",
        AGENTS,
    ),
    Page {
        id: "comments",
        group: 0,
        title: "Commenting",
        detail: "Choose what agents may write on GitHub and Jira.",
        warning: "",
        settings: COMMENTS,
    },
    page(
        "buttons",
        0,
        "Top buttons",
        "Buttons at the top of every workspace, in this order.",
        TOP_BUTTONS,
    ),
    page(
        "mods",
        0,
        "Mods",
        "Claude Code mods each workspace loads.",
        MODS,
    ),
    Page {
        id: "hooks",
        group: 0,
        title: "Hooks",
        detail: "Shell commands that run at set points. Switch one off here; write its command in config.yml.",
        warning: "A hook runs on this machine with your permissions. With the pre-remove hook off, workspaces are removed without its check.",
        settings: HOOKS,
    },
    page(
        "icebox",
        0,
        "Icebox",
        "Suggests freezing work that has gone quiet. It never freezes a workspace by itself.",
        ICEBOX,
    ),
    page(
        "cleanup",
        0,
        "Cleanup",
        "Removes merged work and prunes branches.",
        CLEANUP,
    ),
    page(
        "stack",
        0,
        "Stacking",
        "How many PRs one stack can hold.",
        STACKING,
    ),
    Page {
        id: "check-queue",
        group: 1,
        title: "Check queue",
        detail: "Paces builds and tests across all workspaces, so 12 agents don't start 12 builds at once.",
        warning: "",
        settings: CHECK_QUEUE,
    },
    page(
        "browser",
        1,
        "Browser",
        "The browser that shows your dev servers beside the agent.",
        BROWSER,
    ),
    page(
        "guard",
        1,
        "Guard",
        "Commands agents can't run. Yours are added to the built-in ones.",
        GUARD,
    ),
    page(
        "cached-results",
        1,
        "Cached results",
        "Reuses a recent check result instead of running it again.",
        CACHED_RESULTS,
    ),
    page(
        "sandbox",
        1,
        "Sandbox",
        "Records what a sandbox would have blocked.",
        SANDBOX,
    ),
    page(
        "lsp",
        1,
        "Language servers",
        "Lets the server host language servers, so agents share them.",
        LANGUAGE_SERVERS,
    ),
    Page {
        id: REPOS_PAGE,
        group: 2,
        title: "Repos",
        detail: "The repos Overbridge knows. Adding or dropping one rewrites repos.toml.",
        warning: "",
        settings: &[],
    },
    page(
        "editor",
        2,
        "Editor and shell",
        "What the editor button opens, and how commands get the repo's environment.",
        EDITOR,
    ),
    page(
        "github",
        2,
        "GitHub and skills",
        "Settings that apply to the whole app.",
        GITHUB,
    ),
    page(
        "window",
        2,
        "Window",
        "The workspace list, and which parts of the window are on.",
        WINDOW,
    ),
    Page {
        id: "states",
        group: 2,
        title: "Card states",
        detail: "Rename and recolour card states.",
        warning: "",
        settings: CARD_STATES,
    },
    page(
        OTHER_PAGE,
        2,
        "Everything else",
        "These sections have no page of their own yet. Edit them in config.yml.",
        &[],
    ),
];

/// The page that lists the registered repos instead of rows.
pub const REPOS_PAGE: &str = "repos";

/// The page that points at `config.yml` and the manual for what has no page.
pub const OTHER_PAGE: &str = "other";

/// The page open when the screen first shows.
pub(crate) const FIRST_PAGE: &str = "check-queue";

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;

    use super::*;

    #[test]
    fn page_ids_are_unique_and_every_group_has_pages() {
        let ids: BTreeSet<_> = SETTINGS_PAGES.iter().map(|page| page.id).collect();
        let groups: BTreeSet<_> = SETTINGS_PAGES.iter().map(|page| page.group).collect();

        assert_eq!(ids.len(), SETTINGS_PAGES.len());
        assert_eq!(groups.into_iter().collect::<Vec<_>>(), [0, 1, 2]);
    }
}
