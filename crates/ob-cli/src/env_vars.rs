//! The registry of the environment variables overbridge reads or sets. The docs site's Environment page is
//! [`page`], frozen in `tests/golden/env-vars.md` for `site/scripts/gen-reference.sh`.

/// A user-facing variable.
#[derive(Clone, Copy, Debug)]
pub struct EnvVar {
    pub name: &'static str,
    /// The default of a variable in [`SET_BY_YOU`]; who gets one in [`SET_FOR_COMMANDS`].
    pub default: &'static str,
    pub effect: &'static str,
}

const fn var(name: &'static str, default: &'static str, effect: &'static str) -> EnvVar {
    EnvVar {
        name,
        default,
        effect,
    }
}

/// What a user may set.
pub const SET_BY_YOU: &[EnvVar] = &[
    var("OVERBRIDGE_ROOT", "`~/workspaces`", "the workspaces root"),
    var(
        "OVERBRIDGE_NAME",
        "none",
        "binds the process to a workspace",
    ),
    var(
        "OVERBRIDGE_SESSION",
        "`workspaces`",
        "the tmux session name",
    ),
    var(
        "OVERBRIDGE_SELF",
        "the running executable",
        "how generated hooks and layouts invoke `overbridge`",
    ),
    var(
        "OVERBRIDGE_PACKAGE",
        "the running build's own package",
        "another package folder, the one holding `.claude-plugin/marketplace.json`, such as a checkout; a value ending `share/overbridge` is ignored when the build has its own",
    ),
    var(
        "OVERBRIDGE_GUI_BIN",
        "`ob-gui` beside `OVERBRIDGE_SELF`, else on `PATH`",
        "the program `overbridge gui` opens",
    ),
    var("OVERBRIDGE_OBD_BIN", "`obd` on `PATH`", "the server binary"),
    var(
        "OVERBRIDGE_OB",
        "`ob` on `PATH`",
        "the binary that serves an agent its tools",
    ),
    var(
        "OVERBRIDGE_HOOK_BIN",
        "`ob-hook` on `PATH`",
        "the hook binary",
    ),
    var(
        "OVERBRIDGE_BROWSER_BIN",
        "`chromium`",
        "the browser panel's binary",
    ),
    var(
        "OVERBRIDGE_CHROME_DEVTOOLS_MCP",
        "`chrome-devtools-mcp`",
        "the DevTools MCP program",
    ),
    var("OVERBRIDGE_IDE", "none", "the editor when `ide` is unset"),
    var(
        "OVERBRIDGE_NEXT",
        "none",
        "`1` turns on unreleased breaking changes",
    ),
    var(
        "OVERBRIDGE_NO_SERVER",
        "none",
        "`1` starts and uses no server",
    ),
    var(
        "OVERBRIDGE_NO_SUPERVISOR",
        "none",
        "runs agents unsupervised",
    ),
    var(
        "OVERBRIDGE_NO_HUMAN_TEXT",
        "none",
        "ask history keeps only counts and times",
    ),
    var(
        "OVERBRIDGE_NO_HOOK_TIMING",
        "none",
        "records no hook timing",
    ),
    var(
        "OVERBRIDGE_NO_TURN_SNAPSHOT",
        "none",
        "takes no snapshot of a turn",
    ),
    var("OVERBRIDGE_CALLS", "none", "`off` records no calls"),
    var(
        "OVERBRIDGE_BG_SESSION",
        "none",
        "`parent` counts only the background shells of the hook's parent",
    ),
    var(
        "OVERBRIDGE_MCP_NATIVE",
        "`history,status,config,repo`",
        "the commands the tool server answers in process, comma separated; empty serves none",
    ),
    var(
        "OVERBRIDGE_NO_READ_NUDGE",
        "none",
        "turns off hook advice on partial reads",
    ),
    var(
        "OVERBRIDGE_NO_CD_NUDGE",
        "none",
        "turns off hook advice on a redundant `cd`",
    ),
    var(
        "OVERBRIDGE_NO_REPL_CHAIN_NUDGE",
        "none",
        "turns off hook advice on many Bash calls in one REPL script",
    ),
    var(
        "OVERBRIDGE_NO_POLL_NUDGE",
        "none",
        "turns off hook advice on repeated or large `Poll` calls",
    ),
    var(
        "OVERBRIDGE_NO_MISSING_HINT",
        "none",
        "turns off hook advice on missing files",
    ),
    var(
        "OVERBRIDGE_LSP_NUDGE",
        "none",
        "advises using the language server",
    ),
    var(
        "OVERBRIDGE_NO_LSP_NUDGE",
        "none",
        "overrides `OVERBRIDGE_LSP_NUDGE`",
    ),
    var(
        "OVERBRIDGE_NO_LSP_REFUSE",
        "none",
        "stops refusing a first whole read of a long Rust or TypeScript file",
    ),
    var(
        "OVERBRIDGE_NO_TASK_HOLD",
        "none",
        "doesn't hold a turn end while tasks are open",
    ),
    var(
        "OVERBRIDGE_RENDER_STATS",
        "none",
        "a file that `overbridge widths` appends tmux call timings to",
    ),
    var(
        "OVERBRIDGE_WEBHOOK_SECRET",
        "none",
        "the webhook signing secret, unless `secret-env` names another variable",
    ),
    var(
        "OB_GUI_LOG",
        "none",
        "`info`, `debug` or `trace` makes the native window log more to stderr",
    ),
];

/// What overbridge passes to the commands you configure, beside `OVERBRIDGE_ROOT`, `OVERBRIDGE_SELF` and
/// `OVERBRIDGE_NAME`.
pub const SET_FOR_COMMANDS: &[EnvVar] = &[
    var("OVERBRIDGE_REPO", "hooks, buttons, bindings", "the repo"),
    var("OVERBRIDGE_BRANCH", "hooks, buttons", "the claimed branch"),
    var("OVERBRIDGE_PR", "hooks, buttons, bindings", "the PR number"),
    var("OVERBRIDGE_ITEM", "hooks, buttons, bindings", "the item id"),
    var(
        "OVERBRIDGE_HOOK",
        "hooks",
        "the name of the hook that is running",
    ),
    var(
        "OVERBRIDGE_WS",
        "`run` buttons pressed through the server",
        "the workspace name, as `OVERBRIDGE_NAME`",
    ),
    var(
        "OVERBRIDGE_PR_JSON",
        "top panel `run` buttons and `status` commands",
        "a file with the PR as `gh pr view --json` reports it, plus `unresolved` and `humanUnresolved`",
    ),
    var("OVERBRIDGE_PR_URL", "bindings", "the PR's URL"),
    var("OVERBRIDGE_ITEM_URL", "bindings", "the item's URL"),
    var(
        "OVERBRIDGE_INPUT",
        "bindings",
        "the text typed at a binding's prompt",
    ),
    var("OVERBRIDGE_DECORATOR", "decorators", "the decorator's id"),
    var(
        "OVERBRIDGE_DECORATOR_LIST",
        "decorators",
        "the list being decorated",
    ),
];

/// Names that overbridge passes to itself, its builds and its tests. Not documented.
pub const INTERNAL: &[&str] = &[
    "OB_GUI_APP_BIN",
    "OB_GUI_BENCH",
    "OB_GUI_BUILD_TIME",
    "OB_GUI_BUILD_VERSION",
    "OB_GUI_EDIT",
    "OB_GUI_EXIT",
    "OB_GUI_IDLE_SECONDS",
    "OB_GUI_LEADER",
    "OB_GUI_ROOT",
    "OB_GUI_SOCKET",
    "OB_GUI_STUB",
    "OB_GUI_THEME",
    "OB_GUI_THEME_WATCH",
    "OB_GUI_VISIT_ROUNDS",
    "OVERBRIDGE_ACTION_LOCAL",
    "OVERBRIDGE_BUILD_TIME",
    "OVERBRIDGE_CALLER",
    "OVERBRIDGE_CALL_RECORDED",
    "OVERBRIDGE_CHECK_CAPTURE",
    "OVERBRIDGE_CHECK_HELD",
    "OVERBRIDGE_CHECK_HOLD",
    "OVERBRIDGE_CHECK_KILL_GRACE_MS",
    "OVERBRIDGE_IO_REPORT",
    "OVERBRIDGE_NO_AGENT_CHECK",
    "OVERBRIDGE_PROGRAMS",
    "OVERBRIDGE_TAB",
    "OVERBRIDGE_VERSION",
    "OVERBRIDGE_VIA_OB",
    "OVERBRIDGE_X",
];

/// The Markdown body of the Environment page.
#[must_use]
pub fn page() -> String {
    let mut out =
        String::from("## Variables you set\n\n| Variable | Default | Effect |\n|---|---|---|\n");
    rows(&mut out, SET_BY_YOU);
    out.push_str("\n## Variables your commands get\n\n");
    out.push_str(
        "Hooks, buttons, bindings and decorators get these. Each also gets `OVERBRIDGE_ROOT` or `OVERBRIDGE_NAME` where it applies; the [full manual](@/docs/reference/manual.md) says which.\n\n",
    );
    out.push_str("| Variable | Given to | Value |\n|---|---|---|\n");
    rows(&mut out, SET_FOR_COMMANDS);
    out.push_str(
        "\nThe root `config.yml` holds `guard`, `sandbox`, `watch`, `agent` and the other root-only blocks. Its sections are in [Configuration sections](@/docs/reference/configuration.md).\n",
    );
    out
}

fn rows(out: &mut String, vars: &[EnvVar]) {
    out.extend(vars.iter().flat_map(|var| {
        [
            "| `",
            var.name,
            "` | ",
            var.default,
            " | ",
            var.effect,
            " |\n",
        ]
    }));
}
