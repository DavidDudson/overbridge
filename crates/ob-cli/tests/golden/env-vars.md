## Variables you set

| Variable | Default | Effect |
|---|---|---|
| `OVERBRIDGE_ROOT` | `~/workspaces` | the workspaces root |
| `OVERBRIDGE_NAME` | none | binds the process to a workspace |
| `OVERBRIDGE_SESSION` | `workspaces` | the tmux session name |
| `OVERBRIDGE_SELF` | the running executable | how generated hooks and layouts invoke `overbridge` |
| `OVERBRIDGE_PACKAGE` | the running build's own package | another package folder, the one holding `.claude-plugin/marketplace.json`, such as a checkout; a value ending `share/overbridge` is ignored when the build has its own |
| `OVERBRIDGE_GUI_BIN` | `ob-gui` beside `OVERBRIDGE_SELF`, else on `PATH` | the program `overbridge gui` opens |
| `OVERBRIDGE_OBD_BIN` | `obd` on `PATH` | the server binary |
| `OVERBRIDGE_OB` | `ob` on `PATH` | the binary that serves an agent its tools |
| `OVERBRIDGE_HOOK_BIN` | `ob-hook` on `PATH` | the hook binary |
| `OVERBRIDGE_BROWSER_BIN` | `chromium` | the browser panel's binary |
| `OVERBRIDGE_CHROME_DEVTOOLS_MCP` | `chrome-devtools-mcp` | the DevTools MCP program |
| `OVERBRIDGE_IDE` | none | the editor when `ide` is unset |
| `OVERBRIDGE_NEXT` | none | `1` turns on unreleased breaking changes |
| `OVERBRIDGE_NO_SERVER` | none | `1` starts and uses no server |
| `OVERBRIDGE_NO_SUPERVISOR` | none | runs agents unsupervised |
| `OVERBRIDGE_NO_HUMAN_TEXT` | none | ask history keeps only counts and times |
| `OVERBRIDGE_NO_HOOK_TIMING` | none | records no hook timing |
| `OVERBRIDGE_NO_TURN_SNAPSHOT` | none | takes no snapshot of a turn |
| `OVERBRIDGE_CALLS` | none | `off` records no calls |
| `OVERBRIDGE_BG_SESSION` | none | `parent` counts only the background shells of the hook's parent |
| `OVERBRIDGE_MCP_NATIVE` | `history,status,config,repo` | the commands the tool server answers in process, comma separated; empty serves none |
| `OVERBRIDGE_NO_READ_NUDGE` | none | turns off hook advice on partial reads |
| `OVERBRIDGE_NO_CD_NUDGE` | none | turns off hook advice on a redundant `cd` |
| `OVERBRIDGE_NO_REPL_CHAIN_NUDGE` | none | turns off hook advice on many Bash calls in one REPL script |
| `OVERBRIDGE_NO_POLL_NUDGE` | none | turns off hook advice on repeated or large `Poll` calls |
| `OVERBRIDGE_NO_MISSING_HINT` | none | turns off hook advice on missing files |
| `OVERBRIDGE_LSP_NUDGE` | none | advises using the language server |
| `OVERBRIDGE_NO_LSP_NUDGE` | none | overrides `OVERBRIDGE_LSP_NUDGE` |
| `OVERBRIDGE_NO_LSP_REFUSE` | none | stops refusing a first whole read of a long Rust or TypeScript file |
| `OVERBRIDGE_NO_TASK_HOLD` | none | doesn't hold a turn end while tasks are open |
| `OVERBRIDGE_RENDER_STATS` | none | a file that `overbridge widths` appends tmux call timings to |
| `OVERBRIDGE_WEBHOOK_SECRET` | none | the webhook signing secret, unless `secret-env` names another variable |
| `OB_GUI_LOG` | none | `info`, `debug` or `trace` makes the native window log more to stderr |

## Variables your commands get

Hooks, buttons, bindings and decorators get these. Each also gets `OVERBRIDGE_ROOT` or `OVERBRIDGE_NAME` where it applies; the [full manual](@/docs/reference/manual.md) says which.

| Variable | Given to | Value |
|---|---|---|
| `OVERBRIDGE_REPO` | hooks, buttons, bindings | the repo |
| `OVERBRIDGE_BRANCH` | hooks, buttons | the claimed branch |
| `OVERBRIDGE_PR` | hooks, buttons, bindings | the PR number |
| `OVERBRIDGE_ITEM` | hooks, buttons, bindings | the item id |
| `OVERBRIDGE_HOOK` | hooks | the name of the hook that is running |
| `OVERBRIDGE_WS` | `run` buttons pressed through the server | the workspace name, as `OVERBRIDGE_NAME` |
| `OVERBRIDGE_PR_JSON` | top panel `run` buttons and `status` commands | a file with the PR as `gh pr view --json` reports it, plus `unresolved` and `humanUnresolved` |
| `OVERBRIDGE_PR_URL` | bindings | the PR's URL |
| `OVERBRIDGE_ITEM_URL` | bindings | the item's URL |
| `OVERBRIDGE_INPUT` | bindings | the text typed at a binding's prompt |
| `OVERBRIDGE_DECORATOR` | decorators | the decorator's id |
| `OVERBRIDGE_DECORATOR_LIST` | decorators | the list being decorated |

The root `config.yml` holds `guard`, `sandbox`, `watch`, `agent` and the other root-only blocks. Its sections are in [Configuration sections](@/docs/reference/configuration.md).
