//! The Settings screen's pages: which keys each shows and with which control. A new row is a data entry; a page with
//! no rows points at `config.yml`.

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
    Number {
        unit: &'static str,
        min: u64,
        /// The key whose number this one may not pass.
        at_most: Option<&'static str>,
        /// Whether it can be left empty.
        optional: bool,
    },
    Toggle,
    Segmented(&'static [SettingChoice]),
    /// One of many, in a drop-down, or a value the files hold that is none of them.
    Choice(&'static [SettingChoice]),
    Radio(&'static [SettingChoice]),
    Text,
    List,
    /// The table of card states, each with its own label and colour.
    States,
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
    pub settings: &'static [Setting],
}

const fn empty(id: &'static str, group: usize, title: &'static str) -> Page {
    Page {
        id,
        group,
        title,
        detail: "",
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

const fn choice(value: &'static str, label: &'static str) -> SettingChoice {
    SettingChoice {
        value,
        label,
        detail: "",
    }
}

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

/// The page drawn as a table of roles.
pub const AGENTS_PAGE: &str = "agents";

/// The key the card states table edits: a list of rows, each a `key` with what it changes.
pub(crate) const STATE_ROWS: &str = "state.rows";

const CARD_STATES: &[Setting] = &[Setting {
    key: STATE_ROWS,
    title: "States",
    detail: "Cards, badges and counts use what you set. An empty label keeps the default.",
    control: Control::States,
}];

/// In nav order within each group.
pub const SETTINGS_PAGES: [Page; 21] = [
    empty("lifecycle", 0, "Lifecycle"),
    empty("release", 0, "Releases"),
    Page {
        id: AGENTS_PAGE,
        group: 0,
        title: "Agents",
        detail: "Model and effort per kind of agent. A change applies the next time that agent starts or is relaunched; running agents keep theirs. A workspace with several repos starts with its first repo's; a review takes the reviewed repo's.",
        settings: AGENTS,
    },
    empty("comments", 0, "Comments"),
    empty("buttons", 0, "Top buttons"),
    empty("hooks", 0, "Hooks"),
    empty("icebox", 0, "Icebox"),
    empty("cleanup", 0, "Cleanup"),
    empty("stack", 0, "Stacking"),
    Page {
        id: "check-queue",
        group: 1,
        title: "Check queue",
        detail: "Paces builds and tests across all workspaces, so 12 agents don't start 12 builds at once.",
        settings: CHECK_QUEUE,
    },
    empty("browser", 1, "Browser"),
    empty("guard", 1, "Guard"),
    empty("cached-results", 1, "Cached results"),
    empty("sandbox", 1, "Sandbox"),
    empty("lsp", 1, "Language servers"),
    Page {
        id: REPOS_PAGE,
        group: 2,
        title: "Repos",
        detail: "The repos Overbridge knows. Adding or dropping one rewrites repos.toml.",
        settings: &[],
    },
    empty("editor", 2, "Editor and shell"),
    empty("github", 2, "GitHub and skills"),
    empty("window", 2, "Window"),
    Page {
        id: "states",
        group: 2,
        title: "Card states",
        detail: "Rename and recolour card states.",
        settings: CARD_STATES,
    },
    empty("refresh", 2, "Refresh rates"),
];

/// The page that lists the registered repos instead of rows.
pub const REPOS_PAGE: &str = "repos";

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
