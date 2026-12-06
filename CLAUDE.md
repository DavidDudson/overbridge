# overbridge

Bun + TypeScript CLI, no runtime deps. `just check` = typecheck + tests.

- `src/cli.ts` is a thin entry with no static imports; `src/main.ts` holds arg dispatch → `src/commands.ts`.
  `overbridge hook` (`src/agent-hook.ts`) runs on every tool call, so it is dispatched before `main.ts`
  loads; keep its imports to `gh-writes.ts` (no imports), `paths.ts`, `agent-state.ts`, `bg-tasks.ts`, `proc.ts`, `server-net.ts`, `version.ts`, `json.ts`, `history.ts`, `agent-kind.ts`, `agy-hook.ts` (both import only `json.ts`), `icons.ts` (no imports), `turn-snapshot.ts` (`json.ts`, `paths.ts` and node builtins), `denial.ts` (`history.ts` and `json.ts`), `watch-turn.ts` (node builtins only), `ask-rule.ts` (`json.ts` and node builtins), `bash-pattern.ts` (`history.ts`, `json.ts`, `shell-view.ts`), `shell-view.ts` (no imports), `read-nudge.ts` (node builtins only), `usage.ts` (`json.ts` and node builtins; `history.ts` imports it too) and node builtins. `history.ts` also imports the pure `prices.ts`; the hook's `SubagentStop` reads a subagent's transcript through `usage.ts`.
  Process lookups go through `src/proc.ts` (`/proc` on Linux, `ps` on macOS); never read `/proc` directly.
- Per-repo config: `src/project-config.ts` parses and validates `overbridge.yml` (`overbridge.schema.json` and
  `overbridge.example.yml` must track its keys). The root `config.yml` layers over it (`loadRootLayers`, `resolveConfig`:
  `defaults` < repo file < `repos.<name>`; `config.schema.json` describes it), and top-level `x-*` keys pass through
  for extensions. Load repo config through `loadRepoConfig`/`loadConfigFile` so the layers apply.
  Lifecycle hooks (`src/hooks.ts`, `runHooks`) come only from the root `config.yml`; `validateConfig` rejects them
  in a repo file. Call `runHooks` outside `withState` so a hook can run overbridge. Top panel `buttons` are
  root-only too (`validateConfig`'s `root` option): `refreshTop` runs their `status` into `TopCache.buttons`, reusing it while the PR view is unchanged (`refreshButtons`, `TopCache.buttonRuns`, `BUTTON_MAX_AGE_MS`; a forced refresh always runs) and never running it while `gh` is paused; buttons get the path of a file holding that view (`prViewFile`) as `OVERBRIDGE_PR_JSON` (empty with no PR view); a forced refresh reads PRs through a rate-limit pause but buttons still wait (`buttonsPaused`).
  Global config is `repos.toml` (`src/config.ts`, e.g. `[sidebar] width`).
  Keep code generic: no repo names, ports, URLs or branch conventions outside that config.
  This repo dogfoods its own `overbridge.yml` (checked by `test/config-errors.test.ts`).
- `src/server.ts` is `overbridge serve`: one Bun process per root (`<meta>/server.sock`, `server.pid` doubles as the single-instance lock),
  HTTP over the unix socket. `POST /refresh/top/<ws>` (`?force=1`, `?async=1`) runs `refreshTop` in a worker (`src/server-worker.ts`)
  through `src/server-cache.ts` (pure, fake-clock tested: single flight, TTL from fetch start, stale-while-revalidate, error backoff,
  in-flight cap); `GET /status` shows its counters. A client of another version gets 409; the server also exits only when that client's build is newer (`OVERBRIDGE_BUILD_TIME`, the flake's commit time, sent as `x-overbridge-build`) when both sides have one, else when its release version is (`shouldReplace` in `src/version.ts`). Without a build time on both sides, a rev or dev version is never newer, so builds side by side (older panes, a dev checkout) cannot keep killing each other's server. The server also exits when an upgrade deleted its worker file (`workerFileGone`), on a request (503) and on the sweep timer.
  `OVERBRIDGE_NO_SERVER` disables every client. A forced get (`force`) is always a fetch that starts after the call.
  `src/server-net.ts` is the node-only client (the hook imports it: `call`, `notifyRefresh`, `startServer` throttled by `server.start`);
  `src/server-client.ts` is `serverRefresh` for the panel and sweep. A caller that gets `undefined` runs its old path, so keep every
  new caller falling back, and keep panes reading cache files. Tests that call a client pass `start: false` so none starts a real server.
- Bulk GitHub reads: `src/gh-bulk.ts` is `overbridge gh`'s pure core (`buildItemsQuery`: one `issueOrPullRequest` alias per number, `buildHeadsQuery`, `buildSearchQuery`;
  `GhBulk`, the server's item store: `read` splits a request into hits, stale entries and misses, and every miss of a repo inside one window is one query; `ttlOf`
  and `GhBulkPolicy` are the per-data-type TTLs, immutable items (merged, closed) never expire by default, `seed` takes the claimed-PR batch's views, `invalidate`
  takes a write; `hold` is the rate-limit pause (hard, no call) or too few points left (soft, only misses are read)). `src/gh-bulk-api.ts` is the request/reply
  shape (`POST /gh/read`, `runGhRequest` runs it on the server's store or a throwaway one with no server), `src/gh-bulk-cmd.ts` the arg parsing and rendering,
  `src/gh-bulk-run.ts` the real server and stdio. `POST /gh/invalidate` is called by the agent hook on a `gh` write or a push (`src/gh-writes.ts`, imports
  nothing). `src/gh-nudge.ts` is the guard's nudge (`GuardCtx.ghNudge`, run last in `shellReason`): a loop or chain of per-item reads is refused with the exact
  bulk command, a second read of a kind in the window once (state in `<meta>/gh-nudge/<ws>.json`). Config is the root-only `gh-bulk` block (`GhBulkConfig`; keep
  `config.schema.json` and the README's Bulk GitHub reads section in step). A new bulk field goes in the fragments of `gh-bulk.ts`, `mapItem` and `ITEM_FIELDS`.
- `src/read-nudge.ts` is the hook's advice, after the call, for a Bash command that only reads part of a file (`cat`, `head`, `tail`, `sed -n 'a,bp'` on a named file → Read with offset and limit; a `sed -n` on a file a recent `rg`/`grep` searched → `rg -C`): `readAdviceFor` runs in `recordHook`'s `PostToolUse` over `shellView` text and returns a `HookContext` (`additionalContext`, never a block; Claude only). Pipelines, redirects, `sed` edits, follows and file-less commands never match; searches are kept per workspace in `<meta>/read-nudge/<ws>.json` for `WINDOW_MS`; `hookAdvice` is its one entry and `OVERBRIDGE_NO_READ_NUDGE` turns it off. A new rule goes in `fileRead`/`searchOf` with a case in `test/read-nudge.test.ts`.
- Work items: `src/pm/` (`Provider` interface, `github.ts`, `jira.ts`, title cache); `src/item.ts` is `overbridge item`.
  `Provider.lineage` returns an item and its parents, top first (Initiative, Epic, Task, Subtask). `refreshLineage` in `src/pm/cache.ts`
  keeps it in `<meta>/lineage.json` for `TITLE_TTL_MS`, and the top panel shows one link row per level, with `i` on the claimed item.
  `jira issue list --raw` gives a parent's key only, so `ancestorsOf` in `src/pm/board-jira.ts` reads the tickets above the listed
  ones, one `jira issue list` per level, and each work row can name its epic.
  Providers and apps take injectable runners so tests never need `gh`, `jira` or real processes.
- Apps: `src/apps.ts` (launch, teardown, port pool, status) and `src/app-command.ts` (`overbridge app`).
- Panes: `src/top.ts` (pure model, layout, cache) + `src/top-run.ts` (tty loop); `src/sidebar.ts`; shared terminal
  helpers in `src/term.ts`; both panes read the multiplexer's tab order and focused tab through `src/mux-view.ts`
  (`readView`: one shared file, refreshed by one pane per second), do their full poll only on the focused tab
  (`shouldPoll`, every `HIDDEN_POLL_MS` when hidden), and write a frame only when it changed (`createPainter`); the sidebar's bottom border shows `src/version.ts`'s version (package.json's when real,
  else `OVERBRIDGE_VERSION`, which the flake sets to the git rev, else `dev`), read once when the pane starts; `src/agent-state.ts` reads what `src/agent-hook.ts` writes; `src/panes.ts` is the terminal/diff/claude pane toggles and `overbridge diff`; `src/pr-actions.ts` is the top panel's Ready/Draft and Merge (PR or `gh stack`); `src/next.ts` picks the next tab needing attention; `src/go.ts` is `overbridge go` (tab by sidebar number, name, next/prev; `sessionExec` in `src/tab.ts` reaches the session by name from outside tmux); `src/limits.ts` reads the usage limits Claude's statusline writes. `src/gauge.ts` reads the per-card context gauge (`<meta>/context/<ws>.json`, statusline) and the selected card's last-turn receipt (`<meta>/agent/<ws>.turn.json`, kept by `recordTurn` in `src/agent-state.ts`) through `cachedRead`, an mtime cache. Pure parts are unit-tested.
  `src/top-fit.ts` fits the top pane's height to its buttons: `topRowsNeeded` in `src/top.ts` gives the rows, `planFit` picks a
  `Mux.resizePane` step, and the pane steps only while its tab is focused and only when that height changes, so a resize by hand stays.
  `src/card-look.ts` is the pure card look (elapsed-time tint, glyph pulse, title tone, PR state as `HealthInput`); it reuses `pr-look.ts`/`anim.ts`/`tab-badge.ts` from the PR tabs, so colours and icons mean the same everywhere.
- `src/pr-stage.ts` is the pure stage of one of my PRs (`stageOf`, `nextOf`, `actionsOf`, `sectionsOf`, `STAGE_LOOK`): the `@prs` sections, its `next` column, the keys the footer offers and the sidebar badge (`stageBadge` in `src/my-badges.ts`, a `TabBadge.summary`) all read it, so a new stage goes there once. `@prs` keys `m y u R A` stay in the pane (`actionForKey`, not `src/keys.ts`, whose keys top-panel buttons must avoid) and run `overbridge prs act` (`src/pr-panel-actions.ts` over `src/pr-actions.ts`, with `PrTarget.repo` naming the repo since the tab has no worktree) in a child. `readMyPrs` reads recent merges in the same GraphQL call (`recent:`), so the probe is unchanged. A view that draws more lines than rows implements `PrView.scroll`.
- `src/progress.ts` is the pure progress bar on each sidebar card: `progressOf` turns `ProgressFacts` into a `Cell` per `Stage` (each gate followed by its fix cell), `withSkips` marks cells passed over, `currentOf` picks the stage the text names, and `workspaceProgress` takes the least advanced claimed PR. The local facts come from `src/progress-facts.ts` (`<meta>/progress/<ws>.json`, written under a mkdir lock by `overbridge check`, `review aggregate` and `review mark`; read through `cachedRead`). A new stage goes in `Stage`, `GROUP_OF` and `STAGE_LABEL`. `src/stage-track.ts` (`createStageTracker`, run from the sidebar's `workspaceEntry`) appends a `StageRecord` to history when a card's stage changes, deduped across sidebars by `<meta>/progress/<ws>.stage.json` under its lock, which it tries once per poll and never waits on. `src/stage-stats.ts` is the pure fold: `stageSpans` (unknown before the first record; a `merged` span takes no time), `spanStats` (turns, checks and subagents count against the span they started in; `externalWaitMs` is wall minus turn time), `stageTallies`/`mergeTallies` (entries count only spans that began in the window); `WindowView.stages` and `WorkspaceSummary.stages` feed the `@perf` dashboard, the sessions view and `overbridge history`, `stageTableLines` in `src/history-report.ts` draws their rows, and `stageExportLines` in `src/stats-export.ts` builds the export's `stage` lines. Check outcomes are keyed by repo and redacted command (`checkKey`, file format `v: 2`), so another command or repo passing does not clear a failure.
- `src/shell.ts` resolves a repo's dev shell (`shell` key): prefix or cached env (`$XDG_CACHE_HOME/overbridge/shell`); used by `overbridge shell`, `claude()` (one repo: agent starts inside it, marker `<meta>/agent/<ws>.shell`), the terminal pane and the generated CLAUDE.md. Keep it tool-agnostic.
- `src/check-queue.ts` is `overbridge check`: tickets in `<meta>/check-queue/`, no lock. `gateFor` starts a ticket once every live
  ticket ahead is running, fewer than `max-parallel` are, and either none is running or both the load and the CPU measured over the last poll
  allow (`loadAllows`, `cpuAllows`, `cpuBusyPercent`; `unsettledLoad` counts runs neither shows yet). A check whose own passing runs took under
  `skip-queue-seconds` skips the gate (`skipsQueue` over `estimateFor`, exact command only; only exit 0 records a run time). `src/check-command.ts` refuses a
  `sh -c` script that chains commands (`chainRefusal`) and runs a bare program from the repo's `bin-dirs` (`withLocalBin`); owners are looked up in one batch per poll (`splitLive`, `pidsAlive`), never one `ps` per ticket; then the command runs in its own process group, killed on `timeout-seconds` or a CPU stall
  (`groupCpuSeconds` in `src/proc.ts`). Its pure parts are unit-tested; `test/e2e.test.ts` drives the real queue.
  Tickets sort by `queueComparator`: the workspace's class rank (`src/workspace-class.ts` over `check-queue.priority` and
  `priority-rules`; classes are the root-only `priority-classes`, `src/check-priority.ts`), recorded in the ticket when
  queued, then queue time, unless `order.state` (written only by the `@perf` tab's checks view, `src/checks.ts` pure rows/render +
  `src/checks-run.ts` controller, `createChecksController`, which `src/perf-run.ts` hosts as its `checks` and `check runs` views) holds an override key. The view kills a check with `stopTicket` (the owner kills the group, records the run as killed and keeps its ticket until the group is gone; `stopChecksFor` awaits that) and
  the `check runs` view lists finished runs from history (`recentChecks`, `renderRecent`). The time limit (`timeout-seconds`) is read only from the root config (`resolveConfig` drops a repo file's value) and `--timeout-seconds` can only lower it (`timeoutRefusal`); `timedOutMessage` tells the agent to split the work. `src/check-estimate.ts` keeps the last run times per repo and command (`<meta>/check-estimates.json`, written as each run ends) and simulates the queue into ETAs (`queueEtas`) for the tab and the wait message. A ticket with no `rank` is from an older build: `comparatorFor`
  then sorts everyone by time, as that build does. The caps in `gateFor` count every running ticket, not only those
  ahead. `refreshTop` stores the workspace class in `TopCache.priority`/`priorityIcon` for the sidebar card.
- `src/check-scope.ts` is the pure refusal rules `check()` runs before queueing (`scopeRefusal`, `invocations`, which unwraps
  `sh -c`, `npx`, `pnpm exec`, env prefixes and the like). Its settings, `check-scope` (`mode`, `max-projects`), are root-only like
  `hooks` and `buttons`, so a checked-out branch can't loosen the check; add any new scope rule there, not in `check()`.
- Heavy checks: `src/heavy.ts` (`isHeavy`, `HEAVY_PROGRAMS`, pure) marks a ticket `heavy`; `gateFor` holds it under `Gate.Heavy` past `check-queue.heavy-max-parallel`, and `checkEnv` gives it `heavy-threads` and `heavy-memory-mb` (`NODE_OPTIONS`). `src/graph-build.ts` is `overbridge check --graph-build <target>` (`commands.checkGraphBuild`): `nx graph --file` as one check, then `nx run <p>:<target>` per project as its own check in `buildOrder`, stopping at the first failure. The guard's block message comes from `src/check-suggest.ts` (`suggestCheck`: the exact `overbridge check` command, `--graph-build` for build targets); `invocations` in `src/check-scope.ts` unwraps `direnv exec`, `overbridge shell`, `nix develop -c`, `nix-shell --run`, `devenv`/`mise` and `node <script>`, never `overbridge check`, so a new wrapper goes in `wrappedCommand`.
- Machine pressure: `reclaim.machine` (`MachineConfig`) is a second loop in the same `overbridge reclaim apply` child (`reclaimCommand`, so the server's 20 s timer needs no new interval). `src/machine-load.ts` reads CPU/memory/swap/PSI (pure parsers, `sampleOf`), `src/pressure.ts` is the pure ladder (`assess` hot/calm with hysteresis, `victimsOf`/`rankVictims`, `planPressure`: renice → SIGSTOP → kill, one step per cooldown, one sleeper resumed per `clear-samples`, `pressureMessage` for the agent), `src/pressure-run.ts` applies it over injectable `PressureDeps` (dry run only logs), and `src/pressure-state.ts` (`<meta>/pressure.json`: what is asleep, read by the sidebar through `readAsleepCached`) is what `resumeAll` continues on the server's exit. A stop also starts a detached `sh` that SIGCONTs the same pids after the cap, so nothing stays stopped if everything dies. A stopped check's wrapper (`overbridge check`) is stopped with it so its stall timer does not kill it. Only build trees are reniced, never a workspace (a non-root user cannot lower a nice again). Steps are `reclaim` history records with `action`. Keep `config.schema.json` and the README in step with `MACHINE_KEYS`.
- Reclaim: `src/reclaim.ts` is the pure decision (`planReclaim`: per-workspace CPU/memory streaks over the root-only `reclaim` block; only `GroupKind.Workspace` groups; `heavyRoots` picks the topmost build/test process per tree, never the agent, overbridge or a multiplexer), `src/reclaim-run.ts` the pass (`overbridge reclaim apply`, run by the server every `RECLAIM_PASS_MS`: TERM, grace, KILL, `typeInto` the agent, a `ReclaimRecord` in history; state in `<meta>/reclaim.json`), `src/reclaim-stats.ts` the @perf dashboard rows (`WindowView.reclaims`).
- CPU priority: `src/cpu-priority.ts` is the pure pass (`planPriority`): a process belongs to the workspace whose
  `OVERBRIDGE_NAME` it set (not inherited), descendants follow, and the multiplexer, its ancestors and the server are
  never touched, so they stay at nice 0 above every workspace. Each class has a `nice` (`classTargets` in `src/check-priority.ts`, 1 + 4 × rank
  by default) and, on macOS, `background` (`taskpolicy -b/-B`, reversible). Only root lowers a nice, so a class that
  rose leaves `stuck` processes, which the sidebar card shows. `src/cpu-priority-run.ts` runs it (`overbridge priority`,
  the server every `PRIORITY_PASS_MS`, the sidebar's sweep fallback) and writes `<meta>/cpu-priority.json`.
  A workspace with no class in its top cache yet gets no target, and the root `cpu-priority: false` stops every pass.
  Processes come from `listEnvProcs` in `src/proc.ts`. Never pass a workspace's `OVERBRIDGE_NAME` to the server.
- Process reads: `listProcInfo` in `src/proc.ts` (command, CPU, RSS, age, `OVERBRIDGE_ROOT`/`OVERBRIDGE_NAME`) feeds `src/proc-tree.ts`, the pure
  attribution (`workspaceOwners`: a set `OVERBRIDGE_NAME` or a pane's `--ws`, stopping at a multiplexer server), `liveHostOf` (the live session's server) and `orphanProcs` (processes of a root whose workspace has no state entry and no folder that `holdsWorkspace`; a folder a leftover process re-created holds none) and `workspacePids` (one workspace's processes).
  `src/reap.ts` is `overbridge reap`: the server runs it every `REAP_PASS_MS` and `up` before it attaches; unreadable state leaves orphans alone,
  root `reap: false` turns it off, and `src/live-session.ts` reads the live session from `launch.log`. A pass moves the folder of a gone workspace to `<meta>/reaped`
  (`moveAside`, deleted after `REAPED_KEEP_MS`) once its processes stop, only when it holds no workspace (`holdsWorkspace`, `ReapReport.husks`); a move that fails is retried from `<meta>/reap-pending.json`. `removeWorkspace` and `removeOrphan` run `stopWorkspaceProcs` before removing worktrees.
  The server exits once `serverHold` (`src/server-net.ts`) finds its pid file or socket taken, and removes only files still its own.
- Usage: `src/proc-usage.ts` (pure) groups a `listProcInfo` sample into `UsageGroup`s (workspace, orchestration, session, server,
  stray, gone) with process trees and running subagents (`listSubagents`; the SubagentStart hook writes the type into the marker).
  `src/usage-sample.ts` is `overbridge usage` and `<meta>/usage.json`, written by the server every `USAGE_PASS_MS`; the `@perf` procs view
  (`src/perf-procs.ts`) samples itself every `PROCS_REFRESH_MS` while focused. `src/usage-file.ts` reads and writes `usage.json` (light: the top
  panel imports it); `snapshotTop` sets `TopSnapshot.usage` from it (`usageTitle`) and `layoutTop` puts it in the top border. CPU is the CPU seconds gained since the previous sample (`cpuShares`).
- `src/agent-gate.ts` is `overbridge agent-gate`, a PreToolUse hook on `Agent|Task` (`agentStateHooks` in `src/scaffold.ts`, timeout past `wait-seconds`):
  `agentGateFor` is pure; the hook counts every workspace's subagent markers plus starts reserved in the last 15 s, under an mkdir lock, and
  waits or refuses per the root-only `agent-gate` (`AgentGate`). A gate that cannot run allows the call. `uncheckedTool` in `src/guard.ts`
  blocks the root `guard.require-check` programs and `guard.require-check-scripts` package scripts (`pnpm build`) outside `overbridge check`; `checkEnv` in `src/check-queue.ts` caps each check's threads (`check-queue.threads`), turns the nx daemon off and shares one nx cache per repo.
- `src/mux.ts` is the only code that runs `tmux`: the `Mux` interface (tabs, panes, sessions) with `tmuxMux`, built by `defaultMux`.
  Call sites take an injectable `Mux`; tests fake the exec with `tmuxMux(fake)`. tmux
  addresses windows by id or index, never by name: a name starting with `@` (an orchestration tab) reads as a window id even
  after `=`. Read tabs and panes through `-F` formats, never by parsing text. `src/tmux-layout.ts` renders a `TabSpec` as
  tmux commands (`tabOpen`, `tabFill`), the `overbridge layout` script and the server config. `PaneSpec.frame` puts the pane's
  title in the border above it (`pane-border-format`, `tmuxConf`).
- `src/layout.ts` describes each tab as data (`TabSpec`: `workspaceTabSpec`, `orchestrationTabSpec`, `layoutSpecs`); `chooseLayout`
  renders them as the tmux script and config. There is no user layout file.
- `src/orchestration.ts` lists the orchestration tabs (`@root`: Claude in the root). Their names start with `@` so they never
  match `NAME_RE`. Their sidebar cards have no digit or glyph (digits count workspaces only: `stepFor`, `commitDigit`, `pickGo` take the pinned count), and `@root` is one line (`isOneLine`). `RETIRED_TABS` are closed by `ensureOrchestrationTabs`. The sidebar pins them in its Orchestration frame; their Claude gets the agent-state hooks, the orchestrator guard
  (`src/guard-orchestrator.ts`: an allow list, fail closed) and a brief (`orchestratorPrompt`) through `claude --settings`
  (`scaffoldOrchestration`); `OVERBRIDGE_TAB` with no `OVERBRIDGE_NAME` selects that guard.
  The brief routes a PR request to the workspace already claiming its head branch (`overbridge status --all`, then
  `SendMessage` `/pickup #<pr> ...` with `notify_when_idle`) and starts a workspace only when none holds it.
  They never go away: every removal path checks `isOrchestrationTab` (`removeWorkspace`, `cleanable`, `beginRemoval`, `verdictFor`; add it to any
  new one), `claudeOrchestration` restarts Claude when it exits (`restartAfter`), and the sidebar poll reopens a closed tab
  (`ensureOrchestrationTabs` in `src/orchestration-keep.ts`, one owner per tab through a reopen lock).
- `src/start.ts` is `overbridge start <repo> <id>` (or `--task <slug>` for work with no item, on `task/<slug>`, or `--stack <id>...`, bottom first:
  `startStack` claims the bottom branch, runs `gh stack init` for every layer, and leaves HEAD on layer 1; the catalog then makes the claim cover all
  layers, and a failed init is undone by `undoStack`; layers already on origin are refused): one workspace per work item, named by `Provider.workspaceName`,
  added to the running session with `openTab`. Cleanup (`cleanable`, `pressCleanup` in `src/top.ts`; `beginRemoval`, `finishRemoval` in `src/remove.ts`)
  offers to remove a workspace whose PRs are open with nothing uncommitted or unpushed. `beginRemoval` marks it `removing` in state
  (the sidebar hides it), switches to `landingTab` (`src/next.ts`), closes its tab by id, and starts a detached `rm --background-finish` worker.
  A failed worker sets `removeError` (shown on the sidebar card) and reopens the tab.
  A session the user exits on purpose (`endedForGood`, reason `prompt_input_exit`) also makes a workspace cleanable.
  Each sidebar's poll runs `createReaper` (`src/auto-remove.ts`), which calls `beginRemoval` with `Landing.IfFocused`
  once git is clean, or marks the card `ended · unsaved work`.
  Every sidebar card is its own failure domain: `entries` builds each card in a guard (`workspaceFault`, `readTopCacheChecked`),
  the reaper reports a throw per workspace (`ReapResult.faults`), and the pane's poll is `gather` over injectable `SidebarReaders`,
  keeping the last good `Model` and putting the first failure in the footer. The sidebar reads state through `tryReadState`;
  writers keep `readState`, so a file `withState` cannot parse is never overwritten. A reader that can be fed a bad file must
  report, not throw.
  A re-bind (`rebind` in `src/start.ts`) records `Claim.reboundFrom` (the old branch and PR; `overbridge status` shows it). `TopCache.branches`
  records the branches `merged` and `prsOpen` were built for, and `claimedCache` drops both once a claim has moved, so the sweep and Cleanup
  never act on the PR a workspace was re-bound away from.
  Once every claimed PR has merged (`TopCache.merged`, the PR head commits), `src/merge-sweep.ts` (`overbridge top sweep`) removes the workspace
  through `beginRemoval` with `Landing.IfFocused`, after `mergedClean` checks that each HEAD is its PR head. A squash merge
  leaves no remote branch holding those commits, so `hasUnpushed` cannot do that check. Unsaved work sets `removalBlocked`, which the sidebar card shows.
  When GraphQL could not read a claimed PR (rate limited, or `gh` paused), `refreshTop` asks REST (`restMergedHeads` in `src/merge-rest.ts`),
  whose budget is separate, at most every `REST_MERGE_CHECK_MS`; a failed REST read leaves `merged` unset. The gate skips it only when REST is limited too (`RateGate.restMessage`).
  The sidebar starts the sweep; `claimSweep` (`src/sweep-trigger.ts`) lets one sidebar run it per `MERGE_SWEEP_MS`.
  Every removal is recorded: `beginRemoval` stores its `CleanupCause` in `removing`, `finishRemoval` appends the outcome to
  `State.cleanups` (`src/cleanup-log.ts`).
- GitHub rate limit: every steady `gh` read is sized for 20+ sessions on one 5,000-point GraphQL budget.
  The `@prs`/`@reviews` lists (`src/prlist-refresh.ts`) run a one-point probe first (`src/prlist-probe.ts`) and read in full,
  sized to the probe's count, only when it changed or the rows are `FULL_MAX_AGE_MS` old; the panes refresh through the
  server (`POST /refresh/prlist/<kind>`, worker `src/server-prlist-worker.ts`) so the rate-limit pause applies, with a child as
  the fallback. The batcher keeps a repo's reply for `PR_SETTLED_TTL_MS` once every PR in it `isSettled` and each caller's
  local HEAD is its PR's head (`ttlFor`, heads from `prefetchFor`). `overbridge pr-checks` (`src/pr-checks.ts`, `GET /pr-checks`)
  serves an agent's CI poll from the batch; the skills poll with it, not `gh pr checks`. The mention scan skips a set of
  watched items whose update times have not changed (`mentionSignature`). Who `gh` is signed in as comes from `src/gh-login.ts`.
- Silenced items: `src/silence.ts` is the pure rule (`isSilenced` decides from the user's toggle, a team review's `seenAt`, and the newest mention) plus the `silenced.json`/`mentions.json` I/O.
  Only `toggleSilence` in `src/silence-refresh.ts` writes `silenced.json` (a pane's `x` or `overbridge silence toggle`), reading it with `readStoreForWrite` so a file it cannot parse is never overwritten.
  Only `refreshMentions` there writes `mentions.json` (`overbridge silence refresh`, and the claim `spawnMentionRefresh` takes first); `src/mention-scan.ts` builds the GraphQL query and parses the reply.
  `src/prlist-data.ts` holds the PR list caches so the scan reads them without loading the panes. The badges (`src/my-badges.ts`) leave silenced rows out.
- How a workspace finishes: `src/ask-rule.ts` is the Stop rule the hook applies (a turn that ends on a plain-text question is blocked once with
  `ASK_TOOL_REASON`, so the agent asks through `AskUserQuestion` and shows `waiting`). `src/finish.ts` judges a stopped agent
  finished or stalled (`finishOf`, memoised per workspace by `createFinisher`, the sidebar's `finish` reader); a stalled stop wants you
  (`wantsYou`). `src/watch.ts` is the pure watch rules (`State.watching`, keyed `owner/name#n`): `shouldWatch`, `idleExpired`,
  `triggersFor` (Bot-typed activity after `noticedAt`, open bot review threads by count, a conflict or failed CI once per head; the last three read the PR as it is now, so they fire for what predates enrollment) and `promptFor`. `enrollListed` in `src/watch-run.ts` watches every open PR on the @prs list that no entry holds (`WatchEntry.listed`: its workspace is never reaped as idle; a PR with no workspace gets `watch-<repo>-<n>`, recreated at most `MAX_RESPAWNS_PER_TICK` per tick), whatever its workspace does and whether or not it is silenced (silence only mutes badges); only `watch toggle`/`watch rm` stop it. Tick detection reads the @prs list only (`PR_FRAGMENT`'s one search: threads, `mergeable`, checks), never a per-PR `gh` call. A PR it cannot hold, or an unreadable list, lands in `<meta>/watch-status.json` (`watch ls`). A sidebar's first poll takes a tick after `WATCH_STARTUP_MS`. Existing claimed workspaces get the task typed in once their agent rests (`idle`/`done`/`empty`/`end`); a running, `bg` or asking agent finishes first. The @prs pane's `w`/`W` (`WATCH_KEY` in `src/pr-stage.ts`) run `watch toggle` (`toggleWatch`: `WatchEntry.paused` stops triggers and idle removal) and `watch wake` (`wakeWatched` over `manualTriggers`, under the watch lock; user-only in `BASH_RULES`), and rows show `watchMarks`. The older path still enrolls a claimed workspace whose agent stopped after `State.watchSince` (it alone is reaped as idle),
  a failed delivery waits `WATCH_RETRY_MS`, and `State.watchPid` keeps ticks single-flight. `src/watch-run.ts` is `watchTick`
  over injectable `WatchDeps` (enroll, remove idle with `CleanupCause.Watching`, fire triggers from the @prs cache, whose rows carry
  `head` and `activity`), and `sendWatchTask` types the task into a live agent (`typeInto` in `src/send.ts`), reopens its pane or tab with
  `--continue`, or recreates the removed workspace under the same name. A sidebar runs it (`watchTurn` in `src/watch-trigger.ts`, one per
  `WATCH_TICK_MS` through `State.watchAt`), not the server, since it opens tabs. Its settings are the root-only `watch` block (`WatchConfig`).
  Watched workspaces sort into `Section.Watching` after the rest, under a header row that `entryHeights` counts.
  Nudges: `src/nudge.ts` is pure (`needsOf` from a @prs row, `needHash`, `decideNudge` over cooldown/`nudge-max`, `nudgeMessage`, `routeMainFix`, `duplicatesOf`) and `src/nudge-run.ts`'s `nudgeTick` (run by `watchTick` after `fire`, over optional `WatchDeps` so a tick without them nudges no one) types the message into an idle agent's pane (`typeInto`: never reopens or recreates) and records `State.nudges`; a flagged record shows `WatchMark.Stuck`. `src/main-red.ts` reads each repo's default-branch failures in one call; `PrRow.failing` comes from the batch's check contexts, so detection costs no extra read. `pr-triage.ts`'s `duplicateHolders` reports workspaces another one's PRs cover. Keep the `watch.nudge*` keys in step with `config.schema.json` and the README.
- Review environments: `src/review-env.ts` (`reviewPlan` pure, `reviewTick` over `ReviewDeps`) opens a `review-<repo>-<n>` workspace per direct review request from the @reviews cache, run by `runWatchTick` (one sidebar per `WATCH_TICK_MS`) under the root-only `review-env` block. `WorkspaceState.review` marks one: it gets `Section.Reviews`, and the merge sweep, Cleanup and the watch skip it. The agent runs `mob-review` in hold mode and `overbridge review hold` writes `<meta>/review-held/<ws>.json` (`src/review-held.ts`). `src/review-post.ts` is the only thing that posts (`gh` injected): `post|approve|toggle|dismiss` are user-only in `BASH_RULES`, and `GuardCtx.review` blocks `gh` writes. `src/review-checklist.ts` (pure) is the post overlay in `prlist-run.ts`; `src/review-rows.ts` decorates @reviews rows and `src/review-marks.ts` marks findings in the diff viewer. Keep any new posting path behind a confirm step.
- Audited privileged commands (`src/repo-unlock.ts`, `src/pr-thread.ts`, `src/scratch-tree.ts`; `src/audit.ts` writes their `AuditRecord` to history, refusals included, and `auditedWs` refuses an `OVERBRIDGE_NAME` that disagrees with the cwd's workspace): each takes no path or id beyond what it validates, and each splits a pure refusal (`unlockRefusal`/`holdersOf`, `threadRefusal`, `REV_RE`) from an I/O half over injected deps. `repo unlock` derives the one lock path from the worktree's `.git` file (never runs git) and needs `listProcInfo(names, true)`'s `cwd`; a git whose cwd is unreadable counts as a holder. `pr reply|resolve` take bot-opened threads on claimed PRs only, with `-f` (never `-F`) fields. `scratch-tree` trees live in `wsTmpPath/scratch` and `removeFolder` runs `dropScratchTrees` before deleting it, since they are registered in the shared bare clone. A new audited command needs an `AuditAction`, a refusal test and a line in the README and the workspace skill.
- `src/pr-triage.ts` is the pure decision for every open PR of mine (`Triage`: silenced, claimed, watched, waiting, pickup, unregistered), so none falls through the watch; `src/pr-triage-run.ts` is `overbridge prs triage`, which reads the @prs cache, state (claims widened by `cover`), the watch and silence, and writes `<meta>/pr-triage.json`. The orchestrator's first session runs it (`firstSessionArgs`, `orchestratorLaunchPrompt`), and `whip` starts a workspace per `pickup`.
- `src/icebox.ts` is `overbridge icebox`/`thaw`: a paused workspace keeps its claims and worktrees, has `iceboxed` in state and no
  tab. `icebox` refuses on `unsavedRepos`, stops apps (`stopApps`) and checks (`stopChecksFor`), writes a handoff (`src/handoff.ts`)
  and closes the tab last (`leaveTab`); `thaw` reopens it with `--continue` and `/read-handoff`. `entries()` leaves iceboxed
  workspaces out (they have no tab, so no digit), and `workspaceNames()` skips them for
  `up`/`layout`. Any new code that lists workspaces for tabs must skip `isIceboxed`.
  `z` in a sidebar runs `icebox` on its own workspace in a child (`runFreeze`); the Tickets tab's frozen view (`v` in `@work`; `src/frozen.ts` pure rows and
  render, `createFrozenController` in `src/frozen-run.ts`, hosted by `src/worklist-run.ts`) lists iceboxed workspaces from state and `z` runs `thaw` in a child (`runThaw`).
- `src/relaunch.ts` is `overbridge relaunch`: a handoff, the workspace's `WorkspaceState.launch`, then a restart. `claude()` in
  `src/commands.ts` supervises the agent (async spawn, one `RELAUNCH_SIGNAL` handler for its life, `<meta>/agent/<ws>.launcher.json`)
  and restarts it when that signal arrives with a request file; it stops the agent's whole process tree, since a dev-shell
  `enter` prefix makes the child a wrapper. `OVERBRIDGE_NO_SUPERVISOR` runs the agent plainly. `src/agent-launch.ts` is the pure
  launch settings (state and config import it); `src/agent-supervisor.ts` is the supervisor protocol (files, signal, process tree).
  Launch settings are the root-only `agent-launch.<kind>` under the workspace's own (`agentLaunchOf`), so `up`, `tab`, and `thaw` keep them.
  An agent (under a supervisor, or `CLAUDECODE=1`) may relaunch only its own workspace and only with `onlyShorthands`; both guards block `--env` and `--` args.
  `overbridge model` (`switchModel`) relaunches with `LaunchChange.Model`, where an agent may pass only the launch `onlyModelChanged` accepts: the stored one with a new valid model (`withModel`). A workspace model replaces the root's (`layerLaunch`).
- `src/explore.ts` is the `@explore` tab (`overbridge explore`, panes in `src/explore-run.ts`), split like the diff viewer:
  the repo list (`exploreList`) stays on the left and opens the chosen repo's panel beside it (`showPanel`, a pane running
  `overbridge explore panel <repo>`: `topPanel` with `PanelOptions`, its own `TopScope`, only the terminal pane, which opens
  below it). The list finds the open panel by pane title (`openPanelRepo`) and closes it on quit. The panel is over a detached
  checkout of the default branch at `<root>/@explore/<repo>`. `syncPlan` moves that checkout only while it is clean and on
  the default branch's history (untracked files do not block it); syncs are single-flight and run only while the tab is focused. App ports count `EXPLORE_TAB` (in `src/orchestration.ts`) as a holder (`holders` in `src/apps.ts`); leaving a repo stops its explore apps.
- `overbridge cleanup` reports what the sweep leaves behind and removes nothing: `src/cleanup-scan.ts` is the pure `classify`
  (facts → `CleanupVerdict` + `CleanupReason`; blockers turn a removal into a review, a failed read into `keep`),
  `src/cleanup-gather.ts` reads the facts through injectable `GatherDeps` (git, `gh`, `Provider.status`), and `src/orphan.ts`
  finds orphans (a folder state does not list that holds a registered worktree or `.claude`). `removeWorkspace` passes an
  orphan to `removeOrphan`. The `cleanup` skill keeps the judgement; keep its verdict table in sync with `CleanupReason`.
- `src/bash-pattern.ts` (pure; run by the hook through `enrichCall`) adds to Claude records what the call looked like, never its text: `pattern` (programs, subcommands and flag names, other words collapsed to `P`/`A`/`N`/`S`/`URL`), `segs`/`pipes`, a `script` profile (interpreter, bytes, module names, read/write counts, JSON use), `out`/`err`/`lines` (response size) and `fail` (a fixed class such as `exit 2: bad flag`). `src/call-stats.ts` folds them at read time (`callRows` pairs starts with ends and finds REPL parents by span containment; retries and chains are computed from neighbours) into `overbridge history --by patterns|output|retries|repl|chains|failures`; records from before these fields group by label. A new field goes in `ClaudeRecord`, `enrichCall` and its test.
- `src/history.ts` is where each workspace's time goes: the agent hook (`recordHistory`) appends Claude events and `overbridge check` appends
  each run, to `<meta>/history/<ws>.jsonl` behind `HistoryStore` (the seam for the bun server the refresh spike proposes; `historyStore()` picks
  the implementation). It stores Claude's tool names and a command class, never prompt or Bash text; only `overbridge check` records keep a command line, through best-effort `redactCommand` (a secret passed as a bare positional argument is kept). `summarize` is the pure fold into turn/model/tool/
  permission/user time, and `summarizeRepos` the fold of check runs per repo (groups from `commandGroup`; check records keep the full command, blanked by `redactCommand`);
  `src/history-report.ts` formats it (`overbridge history`) and `src/perf-run.ts` is the Stats tab (id `@perf`, kept so a running session and `p`/`go perf` still work; shown as Stats, `ORCHESTRATION_TABS`; `p` in the sidebar; `v` cycles dashboard/sessions/commands/denials, `g` toggles workspace/repo in sessions) over the pure renderers in `src/perf-views.ts`. Claude Bash calls store `label` (`bashLabel`: program plus task/subcommand, no other words) and Skill calls the skill name; `perf.json` without a `dashboard` or `denials` per window is stale and recomputed.
  `src/denial.ts` is the tool-denial record and fold: `overbridge guard` writes a `DenialRecord` for each call it blocks (`guardDenial`), and the hook turns a `PostToolUseFailure` that Claude's wording marks as the classifier, a permission rule or the user into one (`failureDenial`, best effort). A record keeps the rule id (`ruleId`), the guard's reason with paths/hashes/numbers collapsed (`normalizeReason`) and the Bash class, never the command or Claude's failure text. `denialRows` folds records into one row per source+rule (`WindowView.denials`, the Stats denials view, `history --by denials`, the export's `denial` lines via `denialExportLines`); keep `docs/stats-export.md` and its sample in step.
  `src/perf-cache.ts` computes every window x grouping into `<meta>/perf.json` (0600): the server writes it from a worker (`POST /refresh/perf`), the tab reads it while young and computes itself otherwise.
  `src/server-export.ts` (pure, fake-clock tested; worker `src/server-export-worker.ts`) keeps `stats export`'s default file current from the server: offline after a history change, at most every `EXPORT_MIN_INTERVAL_MS`, and online every `EXPORT_ONLINE_INTERVAL_MS` unless `gh` is paused (a failed online attempt waits out the same interval). It re-reads `status.json` every tick, since a full export by hand writes it too. Root `perf.live-export: false` turns it off. Links snapshots count only when newer than the last export's end, because every export rewrites them. `src/export-status.ts` writes `<meta>/export/status.json` after each attempt and after a full export by hand.
  Like the hook, `history.ts` imports node builtins, `paths.ts` and `json.ts` only.
- Diff views: `src/diff-view.ts` is the `DiffView` (scope `branch`|`turn`, mode `focused`|`full`, `relaxed`), kept for a following `overbridge diff` in `<meta>/diff-view/<ws>.json` (the pager's `t`/`m`/`c` keys run `diff --toggle`) plus the coloured header (`headerLine`). `src/turn-snapshot.ts` is the turn scope's start: the agent hook (`UserPromptSubmit`) writes each repo's worktree tree to `<meta>/turn/<ws>.json` from a throwaway `GIT_INDEX_FILE`, and `diffTargets` in `src/panes.ts` diffs it against the tree now; keep it hook-light. Focused is the default everywhere; `diff.context`/`diff.relaxed-context` (root-only, like `diff.generated`) set the lines kept round a change, and git is asked for `-U` of the larger so relaxing needs no second read.
- The diff button opens `overbridge diff-viewer` as an overlay (`openDiffOverlay`; the tab's own `diff --follow` column is left alone): `src/diff-viewer.ts` is pure (layout, `step` key handling, summary), `src/diff-viewer-data.ts` reads git and builds the lines, side by side for the overlay and inline for the tab's diff column (`ViewerLayout`; focused rows from `sideRows` in `src/focused-diff.ts`, full from difft per file), `src/diff-viewer-run.ts` is the tty loop. The list only jumps the diff to a file; the diff scrolls as a whole.
- `src/focused-diff.ts` is `overbridge diff --focused`: pure and deterministic, diff text in (`parseDiff`) → `analyze` (tags each change block with a `Noise`, whole files with generated, tests, renamed, mode or repeated) → `renderFocused`/`statsOf`. `src/panes.ts` feeds it `git diff -U<n>`, the root config's `diff.generated` globs and `src/difft-facts.ts`'s `FileFacts` (which lines `difft --display json` reports as changed, via `GIT_EXTERNAL_DIFF`; a file with none falls back to the lexer, so keep both paths working). A new noise rule goes in `classify`/`analyze` with a test in `test/focused-diff.test.ts` or `test/focused-facts.test.ts`; keep it conservative (show what you cannot prove is noise, and never trust a marker the diff itself adds) and keep `Noise` in step with the README.
- Agents: `src/agent-kind.ts` (`claude` | `agy`). A workspace's agent is chosen once, at creation (`overbridge start --agent`,
  else the first root `agent-rules` entry matching the item, else the root `config.yml`'s `agent`), and kept in `WorkspaceState.agent` (unset = Claude; read through `agentOf`).
  `agentFor` in `src/start.ts` applies that order; `src/agent-rules.ts` is the pure match over `Provider.facts` (`ItemFacts`: priority, labels, ancestor ids, GitHub ones as `owner/repo#n`), read only when rules exist.
  `src/agy.ts` holds what an agy workspace gets instead of Claude's settings: it starts in the workspace folder
  (`agentDir`), where `scaffold` writes `AGENTS.md` and `.agents/hooks.json` and copies the skills into `.agents/skills/` (`copyAgySkills`: agy ignores skill paths outside the workspace and symlinks), and its folder goes in agy's
  `trustedWorkspaces` (`agyTrust`, `OVERBRIDGE_AGY_SETTINGS` in tests). `src/agy-hook.ts` translates agy hook payloads to Claude's shape
  (`fromAgy`) for `guard --agy` (one decision per agy entry, so it records the call too through `recordHook`) and `hook --agy`;
  the hook imports it, so it imports only `json.ts`. `guard --agy` prints nothing to allow a call, since agy reads `{}` as a deny. `src/send.ts` (`overbridge send`) types into an agent pane (`Mux.sendText`),
  which is how the orchestrator reaches agy, since agy has no `SendMessage`.
- `src/ps-view.ts` (pure) is `overbridge ps` (`psRows` over `listProcInfo`, scoped to the caller's workspace) and `overbridge worktree ls` (`parseWorktrees`, `worktreesFor`); both are in the orchestrator's allow list.
- `src/guard.ts` is the Claude PreToolUse hook; pure `check()` is unit-tested in `test/guard.test.ts` and `test/guard-view.test.ts`.
  `src/shell-view.ts` (pure, no imports) is what its text rules read: `shellView` drops data (heredoc bodies not fed to a shell, `-m`/`--body`/`--title`
  values, `echo` strings; unterminated or quoted `<<`, shell heredocs and substitutions stay), `pathView` also blanks quoted phrases for the path scan,
  and `cdTarget` lets the scan resolve relative paths after a `cd`. A rule that must see quoted scripts (`bash -c '...'`) reads `shellView`, never `pathView`.
  Each workspace has a scratch folder, `wsTmpPath` (`<meta>/tmp/<ws>`, 0700, made by `ensureWsTmp`): `claude()` and the workspace settings set it as the agent's `TMPDIR`, so `review plan` and every tool that uses the temp dir land in it, and the guard lets that workspace (and no other) read and write it. `removeWorkspace` deletes it.
  Exit 2 = block. Fail closed on internal errors. The root `config.yml`'s `guard` block (`GuardConfig`) adds
  `read-paths` (reads only) and `deny` rules; it is never read from a repo file, so a branch can't loosen the guard.
- `src/claude-trust.ts` records Claude folder trust in `~/.claude.json` (`$CLAUDE_CONFIG_DIR` when set) for workspace
  folders only: `createWorkspace` and `claude()` trust, `removeWorkspace` untrusts. Claude rewrites that file while
  it runs, so change only the one key and write it with an atomic rename. Tests run through `test/run.ts` (`just test [files]`,
  `bun run test [files]`), which starts `bun test` with a temp `OVERBRIDGE_ROOT`, Claude config and agy settings, and without
  the workspace's `OVERBRIDGE_NAME`/`SELF`/`TAB`, `$TMUX*`, and with a per-run `OVERBRIDGE_SESSION`. Bun builds a child's environment from the one it
  started with, so only the runner reaches the CLIs a test spawns; the `bunfig.toml` preload (`test/helpers/isolate-env.ts`)
  refuses a plain `bun test`.
- `src/state.ts`: all claim mutations go through `withState()` (lockfile + atomic rename; throw = no write).
- `test/e2e.test.ts` drives the real CLI against a temp `OVERBRIDGE_ROOT` and a local bare "remote".
- Generated files (`<ws>/.claude/settings.json`, `<ws>/CLAUDE.md`, layout) come from
  `src/scaffold.ts` / `src/layout.ts`; they must stay idempotent.
  The agent starts in `agentDir` (`src/layout.ts`: the first repo's worktree, so `overbridge.yml`, `item`, `config` and `ext`
  resolve; the workspace root with no repo or only root transcripts) and loads `<meta>/workspaces/<ws>.settings.json`
  through `--settings`, since Claude reads `.claude/settings.json` only from its own folder.
- `src/stack.ts` reads gh-stack's catalogs (`<bare>/worktrees/*/gh-stack`, then the older shared `<bare>/gh-stack`); claims cover whole stacks via `cover()`.
- Installed from nix-home's `ws` flake input (to be renamed `overbridge`), which is pinned. After a PR merges to `main`, bump it in
  nix-home (`nix flake update ws`, own commit + PR) or the installed `ws` stays on the old rev.
- `src/plugins.ts` enables both plugins from the installed package (`packageRoot()`) as a directory marketplace,
  through each workspace's settings.json and `claude --settings` (`scaffoldPlugins`); `start` refuses when the
  package ships no plugins. The flake copies `.claude-plugin`, `plugin`, `plugin-review` and `mods` beside `src`.
- Plugin skills in `plugin/skills/`; keep them in sync with CLI commands/flags. Skills mark extension points with
  `ext: <phase>` lines (`src/ext.ts`, `overbridge ext`); a new or renamed phase goes in the skill's Extensions
  section and the README's phase table.
- Neither `plugin.json` has a `version`, on purpose. Claude Code then versions each plugin by its git commit, so
  `claude plugin update` picks up every push to `main`. A fixed version makes it skip new commits until someone bumps it.
- `src/mods.ts` is `overbridge mods` (thin arg parsing in `src/mods-cmd.ts`): Claude Code mods in the mods folder (root-only `mods-dir`, else
  `$CLAUDE_CONFIG_DIR/mods` or `~/.claude/mods`). Only install/update/rm write `<mods>/.claude-plugin/marketplace.json` (`writeModsMarketplace`),
  after `checkMod` (plugin name, `claude plugin validate`, name clash); a launch only reads it (`modsSettings`), so an unchecked folder never loads.
  `workspacePluginSettings` in `src/plugins.ts` merges it with `pluginSettings` for workspace Claudes; orchestration tabs get no mods.
  Bundled mods are the package's `mods/` folder (shipped in `package.json` `files` and the flake): its own `mods/.claude-plugin/marketplace.json`, loaded
  in place as `BUNDLED_MODS_MARKETPLACE` (`bundledModsSettings`), so an upgrade brings new versions with no install step. A user mod with the same
  marketplace name overrides one (`userModNames`); the root-only `bundled-mods: false` turns them off; `mods ls` lists them after the user's.
  A new bundled mod needs an entry in that marketplace.json (`test/mods.test.ts` checks it).
  An agent may only run `mods ls`: `agentModsRefusal` refuses on `CLAUDECODE` or a `claude` ancestor (`ancestorNames`), and the guard blocks the rest, since a mod's hooks run outside the guard. git and `claude plugin
  validate` go through an injectable `Runner`. `rm` unlinks a linked mod and never deletes its target.
- Review panel is a second plugin, `plugin-review/` (`overbridge-review`): `mob-review`, `review-pr`, `update-personas`,
  `persona-*`. A new persona needs a row in the panel table in `mob-review/panel.md`; keep its README list in sync.
- Deterministic skill steps are commands, each pure with injected `git`/`gh`: `src/ci-wait.ts` (+ `ci-wait-run.ts`, `ci-cmd.ts`: `overbridge ci wait|rerun`, rerun budget in `<meta>/ci-reruns.json`, gate regexes from `ci.gates`; the guard refuses `ci wait`, `gh pr checks --watch` and `gh run watch` (`CI_WAIT_RULES`) unless `ciWaitAllowed` in `src/watch-scope.ts`: a turn the watch started (`src/watch-turn.ts`: the hook writes `<meta>/agent/<ws>.watch-turn` when a `UserPromptSubmit` prompt holds `WATCH_MARKER`, which `promptFor` puts in every task) or a PR `watchTakes` does not cover);
  `src/review-plan.ts` / `src/review-aggregate.ts` (+ `review-run.ts`, `review-cmd.ts`: `overbridge review plan|aggregate|mark`; the panel is picked by `src/persona-guard.ts`
  from each persona's `guard-*` frontmatter, and a persona with `extends` is an addendum that rides with its base (`PanelEntry.addenda`); personas come from the built-ins, the root-only `persona-dirs` (`sharedPersonas`, `persona-*` folders only) and `review.local-dir`, later replacing earlier; the scratch dir holds `diff.patch`, `files.txt`, `plan.json`, `copilot.jsonl`, `<persona>.json`; the reviewed tree is `<meta>/review/<ws>.json`;
  `review aggregate` appends a `ReviewRecord` (`kind: "review"`) to the workspace history and `src/review-stats.ts` is `overbridge review stats` over those records, the newest per reviewed tree; `review plan`'s `size` replaces the old pr-size persona);
  `src/skills-lint.ts` (+ `skills-cmd.ts`, run by `just check` as `lint-skills`); `src/ship-prepare.ts`, `src/sync-main.ts`, `src/stack-verify.ts` (+ `ship-run.ts`, `stack-verify-run.ts`, `ship-cmd.ts`).
  `src/check-pass.ts` skips a repeat `overbridge check` whose command passed on the same `worktreeTree` (`--force` reruns), and the guard denies `gh` poll loops (`BASH_RULES`).
  A skill that describes shell for one of these steps should call the command instead; a new persona guard key goes in `GUARD_KEYS` (`skills-lint` reads it).
