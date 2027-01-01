# Config sections reference

Generated from the section structs by `OB_CONFIG_BLESS=1 cargo test -p ob`. Do not edit. See [decisions/config-per-crate.md](decisions/config-per-crate.md).

## checkq

Check queue tunables beyond the `check-queue:` block.

Reload: restart. Set from: the root config.yml and a repo's overbridge.yml.

| key | type | default | description |
|---|---|---|---|
| `checkq.cache.kept-passes` | integer | `500` | Passes kept per store; the oldest are dropped past this. |
| `checkq.cache.failure-max-age` | string (such as 30s) | `"10m"` | How long a failure is replayed instead of rerun. |
| `checkq.cache.test-failure-max-age` | string (such as 30s) | `"2m"` | How long a failed test run is replayed (shorter: tests are more often flaky). |
| `checkq.cache.network-failure-patterns` | array | `["ECONNREFUSED","ECONNRESET","ETIMEDOUT","ENOTFOUND","EAI_AGAIN","ENETUNREACH","EHOSTUNREACH","ERR_SOCKET_TIMEOUT","socket hang up","FetchError","getaddrinfo","could not resolve host","network is unreachable","connection (?:refused\|reset\|timed out)","TLS handshake timeout"]` | Output fragments (matched without regard to case) that mark a failure as environmental, so it is never replayed. |
| `checkq.output.tail-lines` | integer | `40` | Lines of a failed run's tail shown and stored. |
| `checkq.output.tail-chars` | integer | `4000` | Characters of that tail, at most. |
| `checkq.output.keep-size` | string (such as 64MiB) | `"4000000B"` | Bytes of a captured run kept for `--capture`. |
| `checkq.history.kept-runs` | integer | `20` | Run times kept per repo and exact command. |
| `checkq.queue.load-settle` | string (such as 30s) | `"1m"` | How long the 1-minute load average takes to show a new run. |
| `checkq.queue.skip-min-runs` | integer | `3` | Passing runs of the exact command a queue skip needs. |

## warm

Builds run on each new default-branch commit of a repo, so checks find them in the cache.

Reload: hot. Set from: the root config.yml only.

| key | type | default | description |
|---|---|---|---|
| `warm.repos` | object | `{}` | A registered repo's name to its shell commands, run in order (dependency install, then the library builds). |

## life

Workspace lifecycle tunables.

Reload: hot. Set from: the root config.yml only.

| key | type | default | description |
|---|---|---|---|
| `life.cleanup.gh-timeout` | string (such as 30s) | `"30s"` | Kill a `gh` read after this long and count it as failed. |
| `life.cleanup.git-timeout` | string (such as 30s) | `"15m"` | How long any other read, a fetch included, may run. |
| `life.cleanup.fact-ttl` | string (such as 30s) | `"2m"` | How long a saved PR read is reused. Merged PRs never change and are kept for `immutable-max-age`. |
| `life.cleanup.immutable-max-age` | string (such as 30s) | `"30d"` | How long a merged PR read is kept in the saved file. |
| `life.cleanup.concurrency` | integer | `24` | How many `gh` reads run at once. |
| `life.cleanup.max-rounds` | integer | `6` | A scan reads a PR, then the PRs searched for its item, then each hit; more passes than this stop the scan. |
| `life.cleanup.pr-search-limit` | integer | `30` | PRs searched per work item. |
| `life.remove.git-timeout` | string (such as 30s) | `"15m"` | Kill one git call (a worktree list, remove or prune) after this long. |
| `life.remove.term-grace` | string (such as 30s) | `"3s"` | Time a workspace process gets to exit on SIGTERM before it is killed. |
| `life.remove.tab-gone-timeout` | string (such as 30s) | `"5s"` | How long the background worker waits for the removed workspace's tab to close, so nothing in it writes to the worktree. |
| `life.remove.tab-gone-poll` | string (such as 30s) | `"100ms"` | How often the worker looks at the tab list while it waits for the tab to close. |
| `life.start-many.max-jobs` | integer | `4` | Most parallel starts when `--jobs` is not given: half the CPUs, at least 1 and at most this. |
| `life.start-many.wait` | string (such as 30s) | `"2m"` | How long a batch waits for the machine-pressure loop to let starts go on before the rest are skipped. |
| `life.start-many.stagger` | string (such as 30s) | `"10s"` | Least time between two launches, so a batch does not queue every new agent's first checks at once; `0s` launches back to back. |
| `life.start-many.max-queue-waiting` | integer | `6` | Checks that may wait in the check queue before a launch is held (for at most `wait`); 0 never holds. |
| `life.start-many.child-timeout` | string (such as 30s) | `"10m"` | Kill one `overbridge start` child after this long and count it as failed. |
| `life.start-many.poll` | string (such as 30s) | `"1s"` | How long the scheduler sleeps between looks at the machine, the stagger gap and the queue. |
| `life.start-many.remove-timeout` | string (such as 30s) | `"15m"` | Time limit for `overbridge rm` on a workspace a failed start left half made. |
| `life.branches.enabled` | boolean | `true` | Whether the server's sweep runs `branches prune --auto` at all. |
| `life.branches.interval` | string (such as 30s) | `"6h"` | Least time between two automatic culls. |
| `life.branches.dry-run-first` | boolean | `true` | Whether the first automatic cull only reports what it would delete (in `<meta>/branches-prune.log`); later ones delete. |
| `life.branches.remote.repos` | array | `[]` | Repos whose remote branches the sweep deletes; empty (the default) deletes none. |
| `life.branches.remote.keep` | array | `[]` | Globs of branch names the cull never deletes, on top of the repo's branch-protection rules. |
| `life.branches.remote.grace` | string (such as 30s) | `"7d"` | How old a merge must be before its branch may go. |
| `life.sweep-interval` | string (such as 30s) | `"1m"` | Least time between two runs of the server's merged-PR sweep (`overbridge top sweep`); the server looks every 5s, so less than that runs every 5s. |

## lsp

The language server host.

Reload: restart. Set from: the root config.yml only.

| key | type | default | description |
|---|---|---|---|
| `lsp.enabled` | boolean | `false` | Whether obd hosts language servers at all. Off by default. |
| `lsp.max-servers` | integer | `2` | The most servers alive at once across the machine. Servers start only for workspaces that opted in (`overbridge lsp enable`). |
| `lsp.on-full` | mapping | `"refuse"` | What a call that needs a new server does when `max-servers` are already running. |
| `lsp.idle-timeout` | string (such as 30s) | `"3m"` | obd stops a server with no query for this long, freeing its memory. |
| `lsp.max-target-size` | string (such as 64MiB) | `"12GiB"` | All servers' build folders together may take this much disk; the quietest workspace's folder goes first. |
| `lsp.max-rss` | string (such as 64MiB) | `"4GiB"` | A server whose resident memory passes this is stopped (the next query starts it again), so a leak never grows without bound. A server entry's own `max-rss` replaces it for that language. |
| `lsp.start-wait` | string (such as 30s) | `"5s"` | How long a call that starts a server waits for readiness before it answers "not ready". |
| `lsp.query-timeout` | string (such as 30s) | `"30s"` | How long one query to a ready server may take. |
| `lsp.watch-interval` | string (such as 30s) | `"2s"` | How often obd looks for files changed behind a server's back (a formatter, a generator, a shell edit, a branch switch) and tells the server. Zero turns the look off. |
| `lsp.watch-max-files` | integer | `20000` | A project with more watched files than this is not watched: the look would cost more than it saves. |
| `lsp.watch-skip` | array | `[".git","target","node_modules","dist","build",".next",".nx"]` | Folder names the look never enters. |
| `lsp.restart.backoff` | string (such as 30s) | `"2s"` | The wait before the first restart; it doubles after each crash. |
| `lsp.restart.backoff-max` | string (such as 30s) | `"1m"` | The longest wait between restarts. |
| `lsp.restart.give-up-after` | integer | `5` | Crashes inside `window` after which the server stays failed and calls answer "unavailable". |
| `lsp.restart.window` | string (such as 30s) | `"10m"` | How far back a crash counts toward `give-up-after`. |
| `lsp.polite` | boolean | `true` | Index with a lowered priority and refuse a cold start while `check` jobs saturate the machine. |
| `lsp.servers` | array | `[{"lang":"rust","command":"rust-analyzer","args":[],"root-markers":["Cargo.toml"],"extensions":["rs"],"outermost-root":true,"ready-after-handshake":false,"init-options":{"checkOnSave":false,"cargo":{"targetDir":"{target-dir}"},"files":{"watcher":"server"}},"language-ids":{}},{"lang":"typescript","command":"typescript-language-server","args":["--stdio"],"root-markers":["tsconfig.json","jsconfig.json","package.json"],"extensions":["ts","tsx","mts","cts","js","jsx","mjs","cjs"],"outermost-root":false,"ready-after-handshake":true,"init-options":{"tsserver":{"useSyntaxServer":"never"}},"language-ids":{"cjs":"javascript","js":"javascript","jsx":"javascriptreact","mjs":"javascript","tsx":"typescriptreact"}}]` | The servers, one entry per language. A list in the user's file replaces this one. |

## state

Overrides of the card rows, by key.

Reload: hot. Set from: the root config.yml only.

| key | type | default | description |
|---|---|---|---|
| `state.rows` | array | `[]` | One entry per card row to change; a field left out keeps the compiled-in label, glyph or colour. A key that names no row is refused. |
| `state.kinds` | array | `[]` | More labels and title types that make an item a spike, performance or bug item, which sets its step list. |

## gui-views

How the GUI shell reads and refreshes the data views.

Reload: restart. Set from: the root config.yml only.

| key | type | default | description |
|---|---|---|---|
| `gui-views.request-timeout` | string (such as 30s) | `"5s"` | Time limit for one read or refresh request to the server. |
| `gui-views.reconnect-delay` | string (such as 30s) | `"1s"` | Wait before the shell reopens a closed change stream; doubles on each failure up to `reconnect-max`. |
| `gui-views.reconnect-max` | string (such as 30s) | `"30s"` | The longest wait between two attempts to open the change stream while the server is away. |
| `gui-views.config-timeout` | string (such as 30s) | `"10s"` | How long a button press may take: the server reads the repo's config before it answers. |
| `gui-views.agent-attach` | boolean | `false` | Whether an agent pane attaches to the session the server owns for the workspace instead of starting its own `claude`. |
| `gui-views.cursor-blink` | boolean | `true` | Whether the cursor of the focused terminal pane blinks. |
| `gui-views.animate` | boolean | `true` | Whether the state glyphs of a machine at work move. |
| `gui-views.pane-cap` | integer | `1` | How many terminal panes, and how many diffs, the window keeps at once; the least recently used go first. |
| `gui-views.list-width` | integer | `360` | The widest the workspace list gets, in logical pixels; a window 1100 wide or less caps it at 272. |
| `gui-views.top-height` | integer | `300` | Unused: the top pane is one row. Still accepted, so a config that sets it keeps loading. |

## gui-chat

How the GUI shell offers the chat pane.

Reload: restart. Set from: the root config.yml only.

| key | type | default | description |
|---|---|---|---|
| `gui-chat.enabled` | boolean | `false` | Whether the shell offers the structured chat pane; off keeps only the terminal Claude pane. |
| `gui-chat.sessions` | boolean | `false` | Whether obd may run a workspace's agent as a message stream instead of a terminal. |
| `gui-chat.tool-output-lines` | integer | `8` | How many lines of a tool call's output show before the rest folds into a count. |
| `gui-chat.history-size` | integer | `100` | How many sent messages the composer remembers for recall with up. |
| `gui-chat.suggestions` | integer | `5` | How many matches the composer offers while a `/command` or an `@file` is typed. |

## screensaver

When the window's screensaver starts and what it shows.

Reload: restart. Set from: the root config.yml only.

| key | type | default | description |
|---|---|---|---|
| `screensaver.enabled` | boolean | `true` | Whether it starts by itself; off, only the command palette starts it. |
| `screensaver.idle` | string | `"5m"` | How long without input starts it, such as `5m`; more than zero. |
| `screensaver.labels` | boolean | `true` | Whether craft show their item id or workspace name, and mother ships their armada name. |
| `screensaver.races` | object | `{}` | The race a repo flies, by repo name; a repo not listed gets one from its name. |

## stack

The `stack:` section.

Reload: hot. Set from: the root config.yml and a repo's overbridge.yml.

| key | type | default | description |
|---|---|---|---|
| `stack.style` | mapping | `"gh-stack"` | How a stack is built. |
| `stack.max-depth` | integer | `4` | The most layers one stack may have; `0` is unlimited. Sibling PRs on the default branch do not count. |
| `stack.on-depth` | mapping | `"squash"` | What to do with a stack past `max-depth`. |
| `stack.intensity` | mapping | `"medium"` | How hard to push work into small PRs and stacks. |
| `stack.thresholds.single-pr-lines` | integer or null | `` | A change of at most this many lines (added plus removed) is one PR with several commits, not a stack. |
| `stack.thresholds.target-lines` | integer or null | `` | The size a layer aims for, in changed lines. |
| `stack.thresholds.min-lines` | integer or null | `` | A layer with fewer changed lines than this is merged into a neighbour: too small for its own PR. |
| `stack.thresholds.max-lines` | integer or null | `` | A layer with more changed lines than this must be split. |
| `stack.thresholds.max-files` | integer or null | `` | A layer touching more files than this must be split. |
| `stack.thresholds.siblings` | boolean or null | `` | Independent changes become sibling PRs on the default branch, not stack layers. |

## sandbox

The sandbox policy.

Reload: hot. Set from: the root config.yml only.

| key | type | default | description |
|---|---|---|---|
| `sandbox.mode` | mapping | `"observe"` | `off` or `observe`. |
| `sandbox.web-ports` | array | `["47821"]` | Local ports of the internal web server and workspace apps, the only ones allowed on localhost: `"47821"` or `"3000-3999"`. |
| `sandbox.allow-exec` | array | `["overbridge","ob","cd","echo","printf","pwd","true","false","test","[","export","set","unset","read","ls","cat","head","tail","wc","sort","uniq","cut","tr","diff","rg","grep","fd","find","jq","git","gh","date","basename","dirname","stat","file","which","sleep"]` | Programs that run without a prompt. |
| `sandbox.allow-paths` | array | `["/nix/store","/dev/null","/dev/stdin","/dev/stdout","/dev/stderr","/proc/self"]` | Paths a workspace may use besides its own folder and scratch folder; a leading `~/` is the home folder. |
| `sandbox.allow-mcp` | array | `[]` | MCP servers whose tools pass. `claude-in-chrome` is recorded as would-block unless listed here. |
| `sandbox.log-allowed` | boolean | `false` | Keep allowed accesses too, so the Stats counts show the share that passes. |
| `sandbox.rules` | array | `[]` | Rules tried before the built-in ones. |

## armada

The `armada:` section.

Reload: hot. Set from: the root config.yml only.

| key | type | default | description |
|---|---|---|---|
| `armada.mode` | mapping | `"merge"` | What unblocks an item when `armada create` names no `--mode`. |
| `armada.max-parallel` | integer | `4` | The most items of one armada with an agent working at once; an open PR and a blocked item do not count. |

## automation

How long and how much of the automation log is kept. Only the root `config.yml` sets it.

Reload: hot. Set from: the root config.yml only.

| key | type | default | description |
|---|---|---|---|
| `automation.max-age` | string (such as 30s) | `"30d"` | Entries older than this are dropped. |
| `automation.max-size` | string (such as 64MiB) | `"16MiB"` | The most the log holds on disk. A quarter is for no-op scans, the rest for actions. |

## release

The `release:` section.

Reload: hot. Set from: the root config.yml only, for every repo or one of them.

| key | type | default | description |
|---|---|---|---|
| `release.start` | mapping | `` | How a release starts; unset shows no release information. |
| `release.workflow` | string or null | `` | The workflow file that releases, such as `release.yml`. |
| `release.tag-pattern` | string | `"v*"` | The tags that are releases, `*` matching any text. |
| `release.ask-before-production` | boolean | `true` | Whether a person approves before a change reaches production. |
| `release.released-when` | mapping | `"published"` | When a change counts as released. |
| `release.production-environment` | string | `"production"` | The deployment environment that `released-when: deployed` and the Production step read. |
| `release.staging-environment` | string or null | `` | The deployment environment shown as a staging step; unset shows none. |
| `release.stale-after` | string (such as 30s) | `"7d"` | How long a merged change may stay unreleased before it is flagged. |

## work

The `work:` section.

Reload: hot. Set from: the root config.yml only.

| key | type | default | description |
|---|---|---|---|
| `work.handoff.context-pct` | integer or null | `` | A phase change with more than this percentage of the context window used tells the agent to write a handoff. Unset is off. |

## private

The `private:` section: what else must stay out of public repos. Root-only, since `allow` loosens the check.

Reload: hot. Set from: the root config.yml only.

| key | type | default | description |
|---|---|---|---|
| `private.terms` | array | `[]` | More words or phrases to refuse, matched whole and ignoring case. |
| `private.patterns` | array | `[]` | More regular expressions to refuse, ignoring case. |
| `private.allow` | array | `[]` | Derived or listed terms that are fine to publish, such as an owner name that is also an ordinary word, and the ids of findings a person has let through. |

## schedules

The `schedules:` section.

Reload: hot. Set from: the root config.yml only.

| key | type | default | description |
|---|---|---|---|
| `schedules.time-zone` | string | `"UTC"` | The IANA time zone every cron expression is read in. |
| `schedules.jobs` | object | `{}` | The schedules by name. None by default. |
