# Test audit (#452)

Audit of `test/` against the unit-test rules from the testing spike (`docs/spikes/426-testing-rules.md`): behaviour names, outputs not internals, no needless mocks, no snapshots beyond small ones, literal expected values, table-driven cases, deterministic (no sleeps, wall clock), light (test lines under about 2x the unit's, spec under about 2 s), no assertion-free tests.

Method: `bun test --reporter=junit` over the whole suite (per-test time and assertion counts), plus a static pass over each file (non-blank lines; source = `src/<name>.ts` of the same name, so ratios exist for 166 of 222 files). Heuristics: exact and shape-normalised duplicate test bodies, duplicate names, computed expected values, mocks and snapshots.

## Totals (D)

| | Before | After |
|---|---|---|
| Test files | 222 | 222 |
| Tests | 4804 | 4801 |
| Assertions | 54542 | 54530 |
| Test lines (non-blank, `test/*.test.ts`) | 35152 | 35141 |
| Suite time (sum of files, `bun test`) | 73.2 s | 62.3 s |

The suite is 4804 tests, not the spike's 3,486: the spike counted source-level `test(` calls, and `test.each` tables expand to more. Source is 62271 non-blank lines in `src/*.ts`, so the whole-suite ratio is 0.56.

Per-file tables below are the baseline (before) measurement; the after figures are in the totals and in the e2e line of Fixes.

## Findings (A)

- **Zero-assertion tests: 0.** Every test makes at least one assertion; 2147 make exactly one.
- **Mocks:** 3 `spyOn` calls in 2 files, all on `console.error` to capture output (`test/start.test.ts`, `test/config-set.test.ts`). No `mock()`, no `jest.fn`. Injected fakes elsewhere.
- **Snapshots:** 2, in `test/layout-snapshot.test.ts` (a 6.7 kB `.snap` file). Left as is in this PR; replacing it with literal inline expectations is filed as a follow-up.
- **Ratio:** only 20 of 166 files with a same-named source exceed 2x, and the worst are small sources with many behaviours (table below). None is a clear trim.
- **Time:** one file, `test/e2e.test.ts`, is 51.2% of the suite (37.5 s); no other file exceeds 5.1 s, and 205 of 222 are under 0.5 s.

### Worst 20 by test/source line ratio

| File | Tests | Test lines | Src lines | Ratio | Time (s) | Asserts/test |
|---|---|---|---|---|---|---|
| `test/server-events.test.ts` | 12 | 169 | 35 | 4.8 | 0.25 | 2.5 |
| `test/sort-mode.test.ts` | 20 | 128 | 27 | 4.7 | 0.00 | 1.9 |
| `test/task-status.test.ts` | 29 | 204 | 57 | 3.6 | 0.01 | 2.0 |
| `test/sidebar-card.test.ts` | 72 | 237 | 68 | 3.5 | 0.07 | 586.7 |
| `test/native-guard.test.ts` | 40 | 157 | 47 | 3.3 | 0.00 | 2.5 |
| `test/server-sweep.test.ts` | 22 | 261 | 80 | 3.3 | 0.01 | 2.0 |
| `test/go.test.ts` | 12 | 126 | 42 | 3.0 | 0.01 | 3.1 |
| `test/status-goal.test.ts` | 21 | 173 | 60 | 2.9 | 0.00 | 3.9 |
| `test/value-cache.test.ts` | 13 | 166 | 63 | 2.6 | 0.00 | 3.2 |
| `test/hooks.test.ts` | 11 | 165 | 64 | 2.6 | 0.94 | 3.7 |
| `test/worklist-look.test.ts` | 9 | 57 | 23 | 2.5 | 0.00 | 2.0 |
| `test/diff-panel.test.ts` | 24 | 256 | 108 | 2.4 | 0.09 | 3.0 |
| `test/watch.test.ts` | 51 | 485 | 206 | 2.4 | 0.01 | 2.9 |
| `test/agent-rules.test.ts` | 14 | 55 | 24 | 2.3 | 0.00 | 1.4 |
| `test/merge-sweep.test.ts` | 27 | 288 | 135 | 2.1 | 2.04 | 2.2 |
| `test/runner-ban.test.ts` | 3 | 17 | 8 | 2.1 | 0.00 | 9.3 |
| `test/server-worklist.test.ts` | 9 | 124 | 59 | 2.1 | 0.00 | 3.0 |
| `test/agent-keep.test.ts` | 29 | 178 | 85 | 2.1 | 0.00 | 2.4 |
| `test/watch-turn.test.ts` | 4 | 35 | 17 | 2.1 | 0.00 | 3.8 |
| `test/workspace-class.test.ts` | 5 | 51 | 25 | 2.0 | 0.00 | 1.4 |

### Worst 20 by runtime

| File | Tests | Test lines | Src lines | Ratio | Time (s) | Asserts/test |
|---|---|---|---|---|---|---|
| `test/e2e.test.ts` | 56 | 924 | - | - | 37.46 | 6.3 |
| `test/start.test.ts` | 53 | 593 | 305 | 1.9 | 5.04 | 2.5 |
| `test/audited-cli.test.ts` | 18 | 232 | - | - | 3.37 | 3.8 |
| `test/icebox.test.ts` | 25 | 324 | 250 | 1.3 | 3.13 | 3.1 |
| `test/remove.test.ts` | 26 | 362 | 185 | 2.0 | 2.86 | 3.1 |
| `test/e2e-apps.test.ts` | 10 | 147 | - | - | 2.45 | 2.8 |
| `test/orphan.test.ts` | 9 | 142 | 80 | 1.8 | 2.09 | 4.9 |
| `test/merge-sweep.test.ts` | 27 | 288 | 135 | 2.1 | 2.04 | 2.2 |
| `test/server-ops.test.ts` | 32 | 379 | - | - | 1.83 | 3.4 |
| `test/stack-verify.test.ts` | 12 | 127 | 95 | 1.3 | 1.43 | 2.3 |
| `test/agent-hook.test.ts` | 33 | 288 | 417 | 0.7 | 1.19 | 2.6 |
| `test/request-flow.test.ts` | 91 | 616 | - | - | 1.13 | 2.4 |
| `test/agent-gate.test.ts` | 10 | 74 | 198 | 0.4 | 1.01 | 2.1 |
| `test/sync-main.test.ts` | 9 | 74 | 63 | 1.2 | 0.99 | 1.7 |
| `test/top.test.ts` | 75 | 676 | 1227 | 0.6 | 0.97 | 3.2 |
| `test/hooks.test.ts` | 11 | 165 | 64 | 2.6 | 0.94 | 3.7 |
| `test/apps.test.ts` | 17 | 211 | 236 | 0.9 | 0.81 | 2.6 |
| `test/reap.test.ts` | 24 | 183 | 247 | 0.7 | 0.40 | 1.8 |
| `test/server.test.ts` | 51 | 597 | 852 | 0.7 | 0.40 | 2.9 |
| `test/ext.test.ts` | 9 | 98 | 78 | 1.3 | 0.31 | 2.1 |

## Redundant and low-value tests (B)

| Where | What | Reason | Action |
|---|---|---|---|
| `test/focused-rules.test.ts`: "removing export is hidden, and --keep modifiers shows it" (second copy) | exact duplicate of the test above it | identical body, name and assertions | deleted |
| `test/focused-rules.test.ts`: "an argument threaded through call sites: first shown, the rest hidden" (second copy) | exact duplicate | identical body | deleted |
| `test/focused-rules.test.ts`: "lockfiles of any manager collapse as generated" (second copy) | exact duplicate | identical body | deleted |

A scan for exact duplicate bodies across all 222 files found only these three. Shape-normalised groups of 3 or more (`test/config-set.test.ts`, `test/request-policy.test.ts`, `test/sort-mode.test.ts`) differ in their literals and already use `test.each` or assert distinct behaviours, so they stay. Computed expected values (`expect(x).toBe(f(...))`) appear in `test/layout.test.ts`, `test/paths.test.ts` and `test/proc.test.ts`; they compare a result to the path helper the unit itself builds (the expectation is the specification), so they stay too.

## Fixes (C)

1. Deleted the 3 duplicate tests above .
2. `test/e2e.test.ts` check-queue tests slept for fixed times to hold a slot (rule: no sleeps). Four now hold until a signal (a release file, or the other run's log line), give up after about 10 s so a regression fails an assertion instead of hanging, and finish as soon as the assertion can be made: "two runs overlap while the load allows" (each run waits for the other's start line, a stronger proof of overlap), "a waiting check moved in order.state starts before the one queued ahead of it", "a check whose own passing runs were quick skips the queue" and "a waiter gives up with 75 after wait-seconds". Same assertions, same orders checked. Per-file time 37.5 s to 29.4 s.

**Coverage of risky paths (guard, state, check queue) did not drop**: deleted tests were byte-identical to kept ones; the e2e edits keep every assertion and the full suite passes (4801 pass, 0 fail) before and after. The assertion count fell by 12, the removed duplicates' share.

## Follow-ups (E)

Too big or needing a source change, so filed as their own items ([#463](https://github.com/DavidDudson/overbridge/issues/463), [#464](https://github.com/DavidDudson/overbridge/issues/464), [#465](https://github.com/DavidDudson/overbridge/issues/465), [#466](https://github.com/DavidDudson/overbridge/issues/466), in the order below):

- `test/e2e.test.ts`, "a killed check that ignores TERM keeps its ticket until KILL ends its group": 10 s waiting out `KILL_GRACE_MS` in `src/check-queue.ts`. Needs the grace to be injectable (env or option) so the test can shorten it.
- `test/e2e.test.ts` is one 1,000+ line file mixing the check queue, relaunch and workspace commands. Splitting by area would make the slow queue tests schedulable and the file readable.
- `test/layout-snapshot.test.ts`: replace the 6.7 kB external snapshot with literal inline expectations per tab.
- Remaining real-time waits (`stall-seconds`, `timeout-seconds`, `wait-seconds`, `max-parallel` turns, ~1 s each) test wall-clock behaviour of the queue itself; a fake clock in `check-queue.ts` would remove them.

## Per-file table

| File | Tests | Test lines | Src lines | Ratio | Time (s) | Asserts/test | Zero-assert |
|---|---|---|---|---|---|---|---|
| `test/admin-scaffold.test.ts` | 2 | 41 | - | - | 0.01 | 2.5 | 0 |
| `test/agent-gate.test.ts` | 10 | 74 | 198 | 0.4 | 1.01 | 2.1 | 0 |
| `test/agent-hook.test.ts` | 33 | 288 | 417 | 0.7 | 1.19 | 2.6 | 0 |
| `test/agent-keep.test.ts` | 29 | 178 | 85 | 2.1 | 0.00 | 2.4 | 0 |
| `test/agent-launch.test.ts` | 22 | 206 | 106 | 1.9 | 0.00 | 3.2 | 0 |
| `test/agent-rules.test.ts` | 14 | 55 | 24 | 2.3 | 0.00 | 1.4 | 0 |
| `test/agent-stop.test.ts` | 2 | 19 | - | - | 0.00 | 2.5 | 0 |
| `test/agent-verify.test.ts` | 9 | 86 | 66 | 1.3 | 0.00 | 1.7 | 0 |
| `test/agy.test.ts` | 37 | 309 | 203 | 1.5 | 0.03 | 2.4 | 0 |
| `test/apps.test.ts` | 17 | 211 | 236 | 0.9 | 0.81 | 2.6 | 0 |
| `test/artifacts.test.ts` | 15 | 159 | 258 | 0.6 | 0.00 | 2.7 | 0 |
| `test/ask-rule.test.ts` | 12 | 118 | 120 | 1.0 | 0.01 | 4.8 | 0 |
| `test/attention.test.ts` | 39 | 359 | - | - | 0.07 | 2.7 | 0 |
| `test/audited-cli.test.ts` | 18 | 232 | - | - | 3.37 | 3.8 | 0 |
| `test/auto-remove.test.ts` | 9 | 130 | 86 | 1.5 | 0.00 | 3.2 | 0 |
| `test/bash-pattern.test.ts` | 38 | 133 | 272 | 0.5 | 0.00 | 1.3 | 0 |
| `test/board-github.test.ts` | 15 | 130 | - | - | 0.00 | 3.0 | 0 |
| `test/board-jira.test.ts` | 9 | 125 | - | - | 0.00 | 2.8 | 0 |
| `test/board-project.test.ts` | 6 | 42 | - | - | 0.00 | 1.7 | 0 |
| `test/call-stats.test.ts` | 16 | 177 | 361 | 0.5 | 0.00 | 2.1 | 0 |
| `test/card-look.test.ts` | 19 | 119 | 70 | 1.7 | 0.00 | 2.9 | 0 |
| `test/check-command.test.ts` | 22 | 87 | 157 | 0.6 | 0.01 | 1.8 | 0 |
| `test/check-env.test.ts` | 6 | 41 | - | - | 0.00 | 2.2 | 0 |
| `test/check-estimate.test.ts` | 26 | 136 | 151 | 0.9 | 0.00 | 1.8 | 0 |
| `test/check-pass.test.ts` | 12 | 97 | 103 | 0.9 | 0.01 | 3.5 | 0 |
| `test/check-priority.test.ts` | 19 | 160 | 157 | 1.0 | 0.00 | 2.3 | 0 |
| `test/check-queue.test.ts` | 34 | 239 | 578 | 0.4 | 0.00 | 2.1 | 0 |
| `test/check-scope.test.ts` | 50 | 189 | 394 | 0.5 | 0.00 | 2.7 | 0 |
| `test/check-suggest.test.ts` | 38 | 100 | 69 | 1.4 | 0.01 | 2.4 | 0 |
| `test/check-summary.test.ts` | 18 | 169 | 184 | 0.9 | 0.00 | 3.3 | 0 |
| `test/checks.test.ts` | 21 | 242 | 194 | 1.2 | 0.16 | 2.4 | 0 |
| `test/ci-cmd.test.ts` | 7 | 92 | 52 | 1.8 | 0.00 | 2.4 | 0 |
| `test/ci-logs.test.ts` | 20 | 184 | 246 | 0.7 | 0.00 | 2.9 | 0 |
| `test/ci-wait.test.ts` | 23 | 154 | 150 | 1.0 | 0.01 | 1.9 | 0 |
| `test/claude-trust.test.ts` | 10 | 82 | 71 | 1.2 | 0.08 | 1.3 | 0 |
| `test/cleanup-gather.test.ts` | 24 | 210 | 342 | 0.6 | 0.00 | 1.9 | 0 |
| `test/cleanup-log.test.ts` | 1 | 20 | 26 | 0.8 | 0.00 | 3.0 | 0 |
| `test/cleanup-scan.test.ts` | 24 | 139 | 199 | 0.7 | 0.00 | 1.5 | 0 |
| `test/coderabbit-rerequest.test.ts` | 2 | 14 | - | - | 0.00 | 2.5 | 0 |
| `test/compact-work.test.ts` | 40 | 267 | - | - | 0.00 | 1.4 | 0 |
| `test/config-errors.test.ts` | 19 | 203 | - | - | 0.00 | 5.3 | 0 |
| `test/config-set.test.ts` | 88 | 264 | 339 | 0.8 | 0.01 | 1.1 | 0 |
| `test/cpu-priority.test.ts` | 25 | 224 | 151 | 1.5 | 0.00 | 2.0 | 0 |
| `test/denial.test.ts` | 30 | 250 | 145 | 1.7 | 0.23 | 2.6 | 0 |
| `test/diff-focus.test.ts` | 5 | 38 | 83 | 0.5 | 0.00 | 1.6 | 0 |
| `test/diff-pane.test.ts` | 1 | 8 | 38 | 0.2 | 0.00 | 2.0 | 0 |
| `test/diff-panel.test.ts` | 24 | 256 | 108 | 2.4 | 0.09 | 3.0 | 0 |
| `test/diff-viewer.test.ts` | 23 | 199 | 332 | 0.6 | 0.01 | 3.7 | 0 |
| `test/digits.test.ts` | 2 | 24 | 52 | 0.5 | 0.00 | 2.5 | 0 |
| `test/e2e-apps.test.ts` | 10 | 147 | - | - | 2.45 | 2.8 | 0 |
| `test/e2e.test.ts` | 56 | 924 | - | - | 37.46 | 6.3 | 0 |
| `test/explore.test.ts` | 25 | 190 | 216 | 0.9 | 0.00 | 2.3 | 0 |
| `test/ext.test.ts` | 9 | 98 | 78 | 1.3 | 0.31 | 2.1 | 0 |
| `test/external.test.ts` | 6 | 79 | 61 | 1.3 | 0.19 | 2.8 | 0 |
| `test/file-links.test.ts` | 16 | 104 | 67 | 1.6 | 0.00 | 2.3 | 0 |
| `test/finish.test.ts` | 4 | 34 | 76 | 0.4 | 0.00 | 2.5 | 0 |
| `test/focused-diff.test.ts` | 35 | 256 | 866 | 0.3 | 0.01 | 2.8 | 0 |
| `test/focused-facts.test.ts` | 21 | 204 | - | - | 0.00 | 2.6 | 0 |
| `test/focused-rules.test.ts` | 16 | 143 | 75 | 1.9 | 0.00 | 3.8 | 0 |
| `test/frozen.test.ts` | 10 | 91 | 60 | 1.5 | 0.00 | 2.0 | 0 |
| `test/gauge.test.ts` | 20 | 170 | 98 | 1.7 | 0.00 | 2.3 | 0 |
| `test/gh-bulk-cmd.test.ts` | 15 | 140 | 193 | 0.7 | 0.01 | 2.8 | 0 |
| `test/gh-bulk.test.ts` | 31 | 328 | 590 | 0.6 | 0.03 | 3.0 | 0 |
| `test/gh-nudge.test.ts` | 23 | 148 | 196 | 0.8 | 0.00 | 2.3 | 0 |
| `test/git-contained.test.ts` | 4 | 48 | - | - | 0.11 | 1.0 | 0 |
| `test/git-exclude.test.ts` | 4 | 59 | - | - | 0.02 | 1.5 | 0 |
| `test/git-stash.test.ts` | 7 | 58 | - | - | 0.09 | 1.1 | 0 |
| `test/go.test.ts` | 12 | 126 | 42 | 3.0 | 0.01 | 3.1 | 0 |
| `test/graph-build.test.ts` | 13 | 125 | 169 | 0.7 | 0.00 | 3.4 | 0 |
| `test/guard-orchestrator.test.ts` | 162 | 280 | 414 | 0.7 | 0.00 | 1.2 | 0 |
| `test/guard-proposals.test.ts` | 31 | 253 | - | - | 0.05 | 3.3 | 0 |
| `test/guard-view.test.ts` | 22 | 133 | - | - | 0.00 | 3.1 | 0 |
| `test/guard.test.ts` | 233 | 455 | 342 | 1.3 | 0.02 | 1.5 | 0 |
| `test/heavy.test.ts` | 22 | 31 | 25 | 1.2 | 0.00 | 1.1 | 0 |
| `test/help-keys.test.ts` | 8 | 51 | 52 | 1.0 | 0.00 | 13.9 | 0 |
| `test/help-panel.test.ts` | 18 | 109 | 90 | 1.2 | 0.00 | 3.2 | 0 |
| `test/history-split.test.ts` | 9 | 90 | - | - | 0.00 | 2.3 | 0 |
| `test/history.test.ts` | 52 | 226 | 1198 | 0.2 | 0.00 | 1.5 | 0 |
| `test/hooks.test.ts` | 11 | 165 | 64 | 2.6 | 0.94 | 3.7 | 0 |
| `test/icebox-suggest.test.ts` | 14 | 96 | 49 | 2.0 | 0.07 | 1.6 | 0 |
| `test/icebox.test.ts` | 25 | 324 | 250 | 1.3 | 3.13 | 3.1 | 0 |
| `test/icons.test.ts` | 2 | 17 | 46 | 0.4 | 0.00 | 2.5 | 0 |
| `test/isolate-mux.test.ts` | 1 | 8 | - | - | 0.00 | 4.0 | 0 |
| `test/isolation.test.ts` | 1 | 11 | - | - | 0.00 | 5.0 | 0 |
| `test/item.test.ts` | 11 | 68 | 80 | 0.8 | 0.00 | 1.8 | 0 |
| `test/keys.test.ts` | 8 | 57 | 170 | 0.3 | 0.00 | 9.6 | 0 |
| `test/layout-snapshot.test.ts` | 3 | 32 | - | - | 0.00 | 4.3 | 0 |
| `test/layout.test.ts` | 23 | 176 | 185 | 1.0 | 0.01 | 2.9 | 0 |
| `test/leader-config.test.ts` | 4 | 41 | - | - | 0.00 | 1.8 | 0 |
| `test/mcp-servers.test.ts` | 4 | 78 | - | - | 0.09 | 2.0 | 0 |
| `test/mcp.test.ts` | 17 | 126 | 143 | 0.9 | 0.05 | 11.7 | 0 |
| `test/merge-rest.test.ts` | 14 | 60 | 41 | 1.5 | 0.00 | 1.3 | 0 |
| `test/merge-sweep.test.ts` | 27 | 288 | 135 | 2.1 | 2.04 | 2.2 | 0 |
| `test/mods.test.ts` | 40 | 396 | 505 | 0.8 | 0.01 | 2.6 | 0 |
| `test/mux-view.test.ts` | 14 | 124 | 113 | 1.1 | 0.00 | 1.6 | 0 |
| `test/mux.test.ts` | 30 | 321 | 237 | 1.4 | 0.12 | 3.6 | 0 |
| `test/name-templates.test.ts` | 15 | 127 | - | - | 0.01 | 2.5 | 0 |
| `test/native-guard.test.ts` | 40 | 157 | 47 | 3.3 | 0.00 | 2.5 | 0 |
| `test/native-tools-cmd.test.ts` | 9 | 63 | 80 | 0.8 | 0.00 | 2.3 | 0 |
| `test/native-tools.test.ts` | 54 | 130 | 322 | 0.4 | 0.00 | 3.8 | 0 |
| `test/nudge.test.ts` | 33 | 339 | 184 | 1.8 | 0.00 | 3.0 | 0 |
| `test/open-file.test.ts` | 2 | 10 | 35 | 0.3 | 0.00 | 1.0 | 0 |
| `test/orchestration-keep.test.ts` | 8 | 120 | 134 | 0.9 | 0.00 | 2.9 | 0 |
| `test/orchestration-scaffold.test.ts` | 8 | 95 | - | - | 0.00 | 4.0 | 0 |
| `test/orphan.test.ts` | 9 | 142 | 80 | 1.8 | 2.09 | 4.9 | 0 |
| `test/pane-widths.test.ts` | 12 | 65 | 65 | 1.0 | 0.00 | 1.7 | 0 |
| `test/panels.test.ts` | 15 | 156 | - | - | 0.01 | 5.5 | 0 |
| `test/paths.test.ts` | 9 | 84 | 136 | 0.6 | 0.00 | 1.8 | 0 |
| `test/perf-procs.test.ts` | 5 | 52 | 123 | 0.4 | 0.00 | 2.2 | 0 |
| `test/perf-repo.test.ts` | 48 | 220 | - | - | 0.15 | 1.9 | 0 |
| `test/perf-review.test.ts` | 5 | 36 | 99 | 0.4 | 0.00 | 2.6 | 0 |
| `test/perf-stats.test.ts` | 37 | 419 | - | - | 0.00 | 3.1 | 0 |
| `test/perf-views.test.ts` | 32 | 132 | 218 | 0.6 | 0.00 | 1.9 | 0 |
| `test/perf.test.ts` | 7 | 72 | - | - | 0.00 | 3.4 | 0 |
| `test/persona-guard.test.ts` | 32 | 157 | 196 | 0.8 | 0.00 | 3.3 | 0 |
| `test/plugins.test.ts` | 8 | 59 | 149 | 0.4 | 0.00 | 1.6 | 0 |
| `test/pm-board.test.ts` | 32 | 187 | - | - | 0.01 | 14.4 | 0 |
| `test/pm-create.test.ts` | 8 | 79 | - | - | 0.00 | 1.4 | 0 |
| `test/pm-github.test.ts` | 25 | 154 | - | - | 0.00 | 1.9 | 0 |
| `test/pm-jira.test.ts` | 26 | 171 | - | - | 0.00 | 1.7 | 0 |
| `test/pm.test.ts` | 12 | 103 | - | - | 0.00 | 1.9 | 0 |
| `test/pr-actions.test.ts` | 11 | 76 | 118 | 0.6 | 0.00 | 2.7 | 0 |
| `test/pr-batch.test.ts` | 27 | 343 | 336 | 1.0 | 0.01 | 3.2 | 0 |
| `test/pr-checks.test.ts` | 21 | 128 | 134 | 1.0 | 0.00 | 1.8 | 0 |
| `test/pr-context-run.test.ts` | 7 | 85 | 113 | 0.8 | 0.00 | 2.0 | 0 |
| `test/pr-context-store.test.ts` | 17 | 213 | 126 | 1.7 | 0.00 | 1.8 | 0 |
| `test/pr-context.test.ts` | 20 | 172 | 358 | 0.5 | 0.00 | 2.0 | 0 |
| `test/pr-look.test.ts` | 11 | 85 | 61 | 1.4 | 0.00 | 3.2 | 0 |
| `test/pr-stage.test.ts` | 23 | 97 | 149 | 0.7 | 0.00 | 2.3 | 0 |
| `test/pr-thread.test.ts` | 22 | 169 | 157 | 1.1 | 0.00 | 2.5 | 0 |
| `test/pr-triage.test.ts` | 19 | 141 | 118 | 1.2 | 0.00 | 1.5 | 0 |
| `test/pr-workspace.test.ts` | 11 | 106 | 86 | 1.2 | 0.00 | 9.7 | 0 |
| `test/prereqs.test.ts` | 4 | 43 | - | - | 0.00 | 1.3 | 0 |
| `test/pressure.test.ts` | 41 | 435 | 242 | 1.8 | 0.01 | 3.4 | 0 |
| `test/prlist-probe.test.ts` | 9 | 116 | 65 | 1.8 | 0.00 | 3.9 | 0 |
| `test/prlist.test.ts` | 15 | 118 | - | - | 0.00 | 3.2 | 0 |
| `test/proc-tree.test.ts` | 12 | 75 | 150 | 0.5 | 0.00 | 1.3 | 0 |
| `test/proc-usage.test.ts` | 15 | 106 | 204 | 0.5 | 0.01 | 1.8 | 0 |
| `test/proc.test.ts` | 23 | 136 | 344 | 0.4 | 0.16 | 2.0 | 0 |
| `test/progress.test.ts` | 49 | 302 | 398 | 0.8 | 0.01 | 2.1 | 0 |
| `test/project-config-apps.test.ts` | 9 | 72 | - | - | 0.00 | 1.8 | 0 |
| `test/project-config.test.ts` | 28 | 196 | 1665 | 0.1 | 0.00 | 2.8 | 0 |
| `test/prs-panel.test.ts` | 31 | 243 | - | - | 0.00 | 3.2 | 0 |
| `test/prs-refresh.test.ts` | 18 | 143 | 133 | 1.1 | 0.00 | 1.9 | 0 |
| `test/ps-view.test.ts` | 5 | 37 | 62 | 0.6 | 0.00 | 1.6 | 0 |
| `test/read-nudge.test.ts` | 55 | 160 | 288 | 0.6 | 0.00 | 1.6 | 0 |
| `test/reap.test.ts` | 24 | 183 | 247 | 0.7 | 0.40 | 1.8 | 0 |
| `test/recent-calls.test.ts` | 5 | 62 | 111 | 0.6 | 0.00 | 4.0 | 0 |
| `test/reclaim-run.test.ts` | 4 | 89 | 173 | 0.5 | 0.00 | 4.3 | 0 |
| `test/reclaim.test.ts` | 14 | 138 | 130 | 1.1 | 0.00 | 4.5 | 0 |
| `test/relaunch.test.ts` | 22 | 218 | 175 | 1.2 | 0.01 | 2.2 | 0 |
| `test/remove.test.ts` | 26 | 362 | 185 | 2.0 | 2.86 | 3.1 | 0 |
| `test/repo-unlock.test.ts` | 25 | 213 | 154 | 1.4 | 0.02 | 2.0 | 0 |
| `test/request-flow.test.ts` | 91 | 616 | - | - | 1.13 | 2.4 | 0 |
| `test/request-policy.test.ts` | 224 | 179 | 232 | 0.8 | 0.01 | 1.1 | 0 |
| `test/requests-pane.test.ts` | 25 | 168 | - | - | 0.00 | 5.0 | 0 |
| `test/review-aggregate.test.ts` | 16 | 166 | 280 | 0.6 | 0.00 | 2.6 | 0 |
| `test/review-checklist.test.ts` | 9 | 59 | 111 | 0.5 | 0.01 | 2.3 | 0 |
| `test/review-enrich.test.ts` | 8 | 69 | 105 | 0.7 | 0.00 | 2.6 | 0 |
| `test/review-env.test.ts` | 12 | 89 | 187 | 0.5 | 0.00 | 1.8 | 0 |
| `test/review-held.test.ts` | 5 | 27 | 100 | 0.3 | 0.00 | 2.0 | 0 |
| `test/review-metrics.test.ts` | 12 | 85 | 183 | 0.5 | 0.00 | 2.6 | 0 |
| `test/review-outcome.test.ts` | 6 | 60 | - | - | 0.00 | 2.5 | 0 |
| `test/review-outdir.test.ts` | 2 | 27 | - | - | 0.00 | 2.5 | 0 |
| `test/review-plan.test.ts` | 21 | 228 | 321 | 0.7 | 0.00 | 3.0 | 0 |
| `test/review-post.test.ts` | 14 | 107 | 121 | 0.9 | 0.01 | 2.2 | 0 |
| `test/review-record.test.ts` | 5 | 30 | 40 | 0.8 | 0.00 | 1.8 | 0 |
| `test/review-rows.test.ts` | 6 | 43 | 39 | 1.1 | 0.00 | 2.3 | 0 |
| `test/review-run-personas.test.ts` | 1 | 29 | - | - | 0.00 | 3.0 | 0 |
| `test/review-stats.test.ts` | 11 | 86 | 150 | 0.6 | 0.00 | 2.0 | 0 |
| `test/reviewers.test.ts` | 14 | 92 | 170 | 0.5 | 0.00 | 2.2 | 0 |
| `test/root-config.test.ts` | 70 | 672 | - | - | 0.28 | 2.8 | 0 |
| `test/runner-ban.test.ts` | 3 | 17 | 8 | 2.1 | 0.00 | 9.3 | 0 |
| `test/send.test.ts` | 3 | 56 | 28 | 2.0 | 0.00 | 3.3 | 0 |
| `test/server-cache.test.ts` | 15 | 209 | 230 | 0.9 | 0.00 | 2.6 | 0 |
| `test/server-events.test.ts` | 12 | 169 | 35 | 4.8 | 0.25 | 2.5 | 0 |
| `test/server-export.test.ts` | 21 | 191 | 123 | 1.6 | 0.00 | 2.1 | 0 |
| `test/server-ops.test.ts` | 32 | 379 | - | - | 1.83 | 3.4 | 0 |
| `test/server-sweep.test.ts` | 22 | 261 | 80 | 3.3 | 0.01 | 2.0 | 0 |
| `test/server-worklist.test.ts` | 9 | 124 | 59 | 2.1 | 0.00 | 3.0 | 0 |
| `test/server.test.ts` | 51 | 597 | 852 | 0.7 | 0.40 | 2.9 | 0 |
| `test/shell.test.ts` | 18 | 143 | 134 | 1.1 | 0.02 | 2.1 | 0 |
| `test/ship-prepare.test.ts` | 10 | 111 | 115 | 1.0 | 0.00 | 2.2 | 0 |
| `test/sidebar-card.test.ts` | 72 | 237 | 68 | 3.5 | 0.07 | 586.7 | 0 |
| `test/sidebar-history.test.ts` | 9 | 84 | 79 | 1.1 | 0.00 | 2.3 | 0 |
| `test/sidebar-isolation.test.ts` | 17 | 269 | - | - | 0.02 | 8.8 | 0 |
| `test/sidebar-lanes.test.ts` | 11 | 110 | - | - | 0.02 | 2.8 | 0 |
| `test/sidebar-watching.test.ts` | 7 | 49 | - | - | 0.00 | 2.1 | 0 |
| `test/sidebar.test.ts` | 79 | 572 | 1457 | 0.4 | 0.01 | 3.2 | 0 |
| `test/silence.test.ts` | 41 | 307 | 167 | 1.8 | 0.01 | 2.3 | 0 |
| `test/skill-begin.test.ts` | 16 | 98 | 77 | 1.3 | 0.00 | 1.0 | 0 |
| `test/skills-lint.test.ts` | 16 | 99 | 168 | 0.6 | 0.07 | 1.4 | 0 |
| `test/sort-mode.test.ts` | 20 | 128 | 27 | 4.7 | 0.00 | 1.9 | 0 |
| `test/stack-verify.test.ts` | 12 | 127 | 95 | 1.3 | 1.43 | 2.3 | 0 |
| `test/stack.test.ts` | 16 | 98 | 144 | 0.7 | 0.00 | 1.3 | 0 |
| `test/stage-stats.test.ts` | 21 | 199 | 224 | 0.9 | 0.00 | 1.7 | 0 |
| `test/start-many.test.ts` | 15 | 215 | 199 | 1.1 | 0.04 | 2.9 | 0 |
| `test/start.test.ts` | 53 | 593 | 305 | 1.9 | 5.04 | 2.5 | 0 |
| `test/stats-export.test.ts` | 23 | 221 | 543 | 0.4 | 0.03 | 3.0 | 0 |
| `test/status-detail.test.ts` | 16 | 108 | - | - | 0.05 | 1.9 | 0 |
| `test/status-goal.test.ts` | 21 | 173 | 60 | 2.9 | 0.00 | 3.9 | 0 |
| `test/sync-main.test.ts` | 9 | 74 | 63 | 1.2 | 0.99 | 1.7 | 0 |
| `test/task-status.test.ts` | 29 | 204 | 57 | 3.6 | 0.01 | 2.0 | 0 |
| `test/term.test.ts` | 12 | 57 | 118 | 0.5 | 0.00 | 1.2 | 0 |
| `test/top-buttons.test.ts` | 20 | 286 | - | - | 0.02 | 2.0 | 0 |
| `test/top-fit.test.ts` | 7 | 55 | 37 | 1.5 | 0.00 | 3.4 | 0 |
| `test/top-press.test.ts` | 9 | 69 | 83 | 0.8 | 0.00 | 5.0 | 0 |
| `test/top.test.ts` | 75 | 676 | 1227 | 0.6 | 0.97 | 3.2 | 0 |
| `test/turn-diff.test.ts` | 13 | 131 | - | - | 0.13 | 2.8 | 0 |
| `test/upgrade.test.ts` | 23 | 283 | 168 | 1.7 | 0.01 | 2.4 | 0 |
| `test/usage.test.ts` | 10 | 91 | 207 | 0.4 | 0.03 | 2.2 | 0 |
| `test/util.test.ts` | 4 | 28 | 81 | 0.3 | 0.00 | 1.0 | 0 |
| `test/value-cache.test.ts` | 13 | 166 | 63 | 2.6 | 0.00 | 3.2 | 0 |
| `test/version.test.ts` | 13 | 65 | 51 | 1.3 | 0.00 | 2.5 | 0 |
| `test/watch-turn.test.ts` | 4 | 35 | 17 | 2.1 | 0.00 | 3.8 | 0 |
| `test/watch.test.ts` | 51 | 485 | 206 | 2.4 | 0.01 | 2.9 | 0 |
| `test/worklist-class.test.ts` | 7 | 90 | 48 | 1.9 | 0.00 | 2.7 | 0 |
| `test/worklist-filter.test.ts` | 10 | 65 | - | - | 0.00 | 2.5 | 0 |
| `test/worklist-look.test.ts` | 9 | 57 | 23 | 2.5 | 0.00 | 2.0 | 0 |
| `test/worklist-view.test.ts` | 17 | 147 | - | - | 0.00 | 2.5 | 0 |
| `test/worklist.test.ts` | 9 | 103 | - | - | 0.00 | 14.3 | 0 |
| `test/workspace-class.test.ts` | 5 | 51 | 25 | 2.0 | 0.00 | 1.4 | 0 |
