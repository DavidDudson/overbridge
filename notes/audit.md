# Open-issue audit, origin/main 897b0300c, 2026-12-19

Prior verdict comments (2026-12-18/19) exist on most issues; this pass re-verified against main and added only what changed.

| Issue | Verdict | Evidence | Action |
|---|---|---|---|
| #590 epic: GUI mode (native, fast, low CPU) | OPEN | epic; GUI default not flipped (docs/gui/parity.json blocking rows) | none |
| #591 spike(gui): GPUI window and perf budget harness | PARTIAL | gui-bench + ob-gui on main; macOS/X11, wakeups cause remain (earlier audit comment) | none |
| #592 [deferred] spike(gui): Agent SDK sidecar and structured chat protocol | OPEN | [deferred] Agent SDK spike; record #1223 keeps deferred | none |
| #593 [deferred] spike(gui): chat transcript and composer rendering in GPUI | OPEN | [deferred] | none |
| #594 spike(gui): native diff pane vs CLI diff tool | PARTIAL | ob-gui-diff exists, no delta/viewer comparison numbers (earlier comment) | none |
| #595 spike(gui): terminal pane for shell and claude TUI escape hatch | PARTIAL | real-claude, kitty, p99 latency missing (earlier comment) | none |
| #596 docs(gui): spike decision record | PARTIAL | record merged in #1223 but author says close after #595 numbers (earlier comment) | none |
| #598 [deferred] feat(server): agent session host | OBSOLETE | superseded by obd session host #825 and TUI decision; record #1223 | closed not planned + comment |
| #601 [deferred] feat(gui): chat transcript pane | OPEN | [deferred] chat story | none |
| #602 [deferred] feat(gui): chat composer | OPEN | [deferred] chat story | none |
| #603 [deferred] feat(gui): permission, AskUserQuestion and plan-approval prompts | OPEN | [deferred] chat story | none |
| #604 [deferred] feat(gui): tool-call cards with inline diffs | OPEN | [deferred] chat story | none |
| #605 feat(gui): diff pane | PARTIAL | ob-gui-diff + gpui pane exist, not mounted in window | none |
| #606 feat(gui): shell terminal pane and claude TUI escape hatch | PARTIAL | shell pane #1201 on main, not mounted | none |
| #618 feat(gui): PTY host daemon (production) | PARTIAL | ptyd #1030/#1125 on main; GUI reattach, CI idle gate remain (earlier comment) | none |
| #619 feat(gui): Claude pane (real claude TUI in the embedded terminal) | PARTIAL | TerminalPane #1201; not mounted, acceptance unmeasured | remaining-work comment |
| #620 feat(gui): top panel view (worklist, ticket lineage, buttons) | IN-FLIGHT | workspace gui-top-pane-draw; #1231 merged, rest being drawn | none |
| #622 chore(gui): cutover checklist and tmux-parity gate | PARTIAL | parity gate #1188/#1222; blocking rows open (earlier comment) | none |
| #623 epic: Rust port of the overbridge server, hook and CLI (strangler) | OPEN | epic; children #801, #698 open; ts-final-sweep running | none |
| #672 chore(rust): remove ported TS modules and flip defaults | OPEN | TS modules remain; ts-final-sweep running | none |
| #673 epic: Rust strictness and architecture rules | OPEN | epic; #674 #678 #859 #861 open | none |
| #674 spike(rust): strict lint trial on the GPUI prototype | PARTIAL | findings in record #1223, remaining list in earlier comment | none |
| #678 chore(rust): compile-time and dependency budget gate | PARTIAL | crate/proc-macro gate blocks since #1227; time-mode flip after 2026-12-29 | comment |
| #681 epic(gui): browser panel that replaces the diff pane when an app launches | PARTIAL | epic; children open | comment |
| #682 spike(browser): Chromium --app window host over CDP, swapped with the diff pane in tmux mode | PARTIAL | ob-browser, bench on main; adopt decision and CiC check missing (earlier comment) | none |
| #683 spike(gui): CDP screencast browser pane in GPUI (gated) | PARTIAL | no pass-bar numbers (earlier comment) | none |
| #684 feat(browser): BrowserHost module, config and lifecycle | PARTIAL | crate, config, CLI done; tool rows, reclaim, view-model missing | comment |
| #685 feat(browser): compositor adapters for swap-in-place (Hyprland, sway/i3, macOS, X11) | PARTIAL | Hyprland, sway/i3, X11 done; macOS missing | comment |
| #686 feat(gui): browser slot in the diff pane | PARTIAL | slot exists, not mounted in ob-gui | comment |
| #687 chore(browser): CI perf budget rows for the browser panel | PARTIAL | bench + informational CI job; CiC row, budgets, blocking flip missing | comment |
| #698 epic: Rust port M10: Retire the TS paths | OPEN | epic; #672 open | none |
| #801 epic: Rust port M11: port the remaining TS CLI commands | OPEN | epic; #802-#807 #900 open; #901 ticked in body | body edit |
| #802 feat(rust): port workspace lifecycle commands (init, new, add, rm, checkout, release, start, sync, icebox, thaw, relaunch, layout) | PARTIAL | start, rm, icebox, relaunch, block, thaw ported; up/claude/shell/admin TS remain | comment |
| #803 feat(rust): port item, PR and ship commands (item, pr, ship, stack, review, findings, ci, gh, ahead) | IN-FLIGHT | port-review-artifacts-skills, port-propose-tools; earlier comments | none |
| #805 feat(rust): port the check queue client and native-tools, guard and mcp entry points | PARTIAL | guard, mods, upgrade ported #1282-#1285; check, config set remain | comment |
| #806 feat(rust): port server, watch and obd-owned commands (server, serve, watch, pass-tick, usage, reap, reclaim, priority, permission-gate, agent-gate) | PARTIAL | TS server + webhook deleted; watch/pass-tick/usage/reap remain | comment |
| #807 feat(rust): port the view-model commands the Bun panes call (top, sidebar, worklist, prs, reviews, requests, turns, explore, logs) | IN-FLIGHT | port-panes-ts-delete; earlier comments | none |
| #809 chore(rust): make obd the default server front and delete the TS webhook and server modules | DONE | #1236 (TS server deleted), #1025 (webhook), #812 (obd packaged) | closed completed + comment |
| #859 chore(rust): lint ratchet, tier 2 (casts, arithmetic, docs, allow to expect) | PARTIAL | missing_docs waits on #861; thresholds (earlier comments) | none |
| #861 refactor(rust): shrink the pub surface of obd, ob-gh and ob-history | IN-FLIGHT | workspace gh-overbridge-861 (iceboxed, claimed); #1255-#1257 merged, ob-check/ob-checkq budgets not lowered | none |
| #888 feat(rust): close the fallback gaps of the ported view-model commands | IN-FLIGHT | port-panes-ts-delete; earlier comments | none |
| #889 refactor: delete the TS view-model modules the Rust port replaced | IN-FLIGHT | port-panes-ts-delete; earlier comments | none |
| #900 feat(rust): merge diff-pane, diff-viewer, diff-panel, diff-focus and open-file into `diff <sub>` and port it | PARTIAL | diff pane/viewer TUI renderers remain (earlier comment) | none |
| #1060 feat(gui): terminal pane on alacritty_terminal | PARTIAL | terminal crates on main, not mounted, acceptance unmeasured | comment |
| #1061 feat(gui): Chromium browser tab via CDP screencast | PARTIAL | screencast code on main, no numbers or recommendation | comment |
| #1064 feat(rust): cut the panes over to ob view and delete the TS view readers | IN-FLIGHT | port-panes-ts-delete; #1145 merged, TS readers remain | none |
| #1077 feat(gui): fast focused diff view pane on our own renderer | PARTIAL | diff state/pane on main, not mounted, no tree-sitter | comment |
| #1078 feat(gui): Helix editor pane for occasional edits | PARTIAL | editor pane #1216/#1219, not mounted | comment |
| #1081 spike(gui): terminal key latency and 14 px text, iced_term vs our alacritty element | DONE | #1063 decision comment fills both rows; GPUI kept (#1149) | closed completed + comment |
| #1109 chore(config): split ob-config root/mod.rs below the file ceiling | IN-FLIGHT | #1254 split merged; lsp block in open PR #1267 | none |
| #1111 feat(obd): LSP host, one supervised rust-analyzer per worktree | IN-FLIGHT | open PRs #1267, #1268 (lsp-stack-rebase) | none |
| #1112 feat(mcp): lsp_definition, lsp_references, lsp_hover, lsp_symbols, lsp_rename_preview and lsp_status native tools | IN-FLIGHT | open PR #1270 | none |
| #1113 feat(hook): post-edit diagnostics rule, with file watching for shell edits and branch switches | PARTIAL | #1262 merged; rest blocked on obd host PR #1268 (earlier comment) | none |
| #1115 feat(lsp): TypeScript server, syntax-only mode off, memory measured | IN-FLIGHT | open PR #1271 | none |
| #1117 feat(obd): LSP worktree lifecycle, target dirs and cleanup on remove | IN-FLIGHT | open PR #1269 | none |

Counts (55 open at start): OPEN 12, PARTIAL 28, OBSOLETE 1, IN-FLIGHT 12, DONE 2
