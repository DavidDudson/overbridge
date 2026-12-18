# Config constants inventory

Audit of hard-coded tunables across all Rust crates and the live TypeScript, for the per-crate config system in [decisions/config-per-crate.md](decisions/config-per-crate.md). The full table is [config-inventory-table.md](config-inventory-table.md) (1328 rows).

## Method

Six parallel read-only sweeps (one per crate group) over `const`/`static` items, `Duration` literals, env var names, file names, regexes, tool/command/extension lists, colours and URL bases. Inline magic numbers inside function bodies are only partly covered; file:line values came from grep and may be a few lines off. Treat the table as a work list to spot-check per crate before migrating it, not as ground truth.

## Verdicts

- **configurable**: a real tunable. 799 rows. Not all are worth a key: rows whose `who_tunes` is `dev` are *candidates* a crate adopts only when a user need appears; the migration order uses `user`/`operator` rows first.
- **keep**: invariant, protocol constant, format version, security boundary, or arch/lint ceiling. 517 rows. Reasons are in the `notes` column; the keep list policy is in the decision record.
- **delete**: dead or duplicated. 12 rows.

Columns of the table: crate, file:line, name or expression, value, what it controls, who tunes it (user, operator, dev, nobody), risk of changing it, verdict, proposed key (dotted, under the owning crate's section) and notes.

## Summary by crate

| crate | configurable | keep | delete | user-tuned | operator-tuned | dev-tuned |
|---|---:|---:|---:|---:|---:|---:|
| ts:src/guard+request+review+history+ui | 137 | 66 | 0 | 82 | 56 | 2 |
| obd | 71 | 24 | 0 | 12 | 50 | 19 |
| ts:src/watch+server+gh | 71 | 13 | 1 | 9 | 63 | 1 |
| ts:src/check* | 53 | 20 | 0 | 18 | 35 | 1 |
| ob-hook | 51 | 29 | 2 | 15 | 23 | 23 |
| ob-gh | 51 | 44 | 0 | 19 | 31 | 16 |
| ts:src/config+project-config | 41 | 27 | 2 | 24 | 15 | 6 |
| ob-work | 36 | 22 | 0 | 13 | 23 | 4 |
| ob-checkq | 25 | 10 | 0 | 18 | 5 | 6 |
| ob-guard | 22 | 28 | 0 | 10 | 12 | 10 |
| ob-diff | 19 | 9 | 0 | 17 | 0 | 5 |
| ob-history | 19 | 29 | 3 | 10 | 11 | 4 |
| ob-cli | 16 | 12 | 0 | 9 | 7 | 2 |
| ob-request-cmd | 15 | 15 | 0 | 8 | 4 | 7 |
| ts:tools+mods+plugin+xtask+arch | 15 | 18 | 0 | 13 | 2 | 17 |
| ob-turn | 14 | 5 | 0 | 6 | 8 | 0 |
| ob-ws | 14 | 8 | 1 | 9 | 5 | 2 |
| ob-watch | 13 | 6 | 0 | 10 | 3 | 0 |
| ob-life | 13 | 3 | 0 | 5 | 8 | 1 |
| ob-check | 12 | 11 | 0 | 8 | 4 | 4 |
| ob-config | 12 | 25 | 0 | 4 | 8 | 8 |
| ob-shellview | 8 | 8 | 0 | 1 | 7 | 2 |
| ob-sweep | 7 | 1 | 0 | 1 | 6 | 0 |
| ob-findings | 6 | 7 | 0 | 3 | 3 | 1 |
| ob-apps | 6 | 5 | 0 | 5 | 1 | 2 |
| ob-recommend | 5 | 2 | 0 | 5 | 0 | 0 |
| ob-history-native | 5 | 6 | 0 | 2 | 3 | 0 |
| ob-pty | 5 | 4 | 0 | 1 | 3 | 1 |
| ob-request-policy | 4 | 8 | 1 | 0 | 6 | 1 |
| ob-git | 4 | 3 | 0 | 1 | 3 | 3 |
| ob-prlist | 4 | 6 | 0 | 1 | 4 | 1 |
| ob-mux | 4 | 2 | 0 | 1 | 3 | 0 |
| obd-client | 3 | 5 | 0 | 0 | 1 | 3 |
| ob-proc | 3 | 4 | 0 | 1 | 2 | 0 |
| ob-request | 2 | 5 | 1 | 0 | 2 | 2 |
| ob-localreview | 2 | 4 | 0 | 2 | 0 | 1 |
| ob-stacks | 2 | 1 | 0 | 1 | 1 | 0 |
| ob | 2 | 1 | 0 | 0 | 2 | 1 |
| ob-view | 2 | 1 | 0 | 1 | 1 | 0 |
| ob-mcp | 2 | 2 | 0 | 1 | 1 | 0 |
| obd-cmd | 1 | 4 | 0 | 1 | 0 | 0 |
| ob-job | 1 | 1 | 0 | 0 | 1 | 0 |
| ob-fs | 1 | 1 | 0 | 0 | 1 | 0 |
| ob-cache | 0 | 2 | 0 | 1 | 0 | 0 |
| ob-proto | 0 | 2 | 0 | 0 | 0 | 1 |
| ob-meter | 0 | 1 | 0 | 0 | 0 | 0 |
| ob-ids | 0 | 4 | 0 | 0 | 0 | 0 |
| ob-units | 0 | 1 | 0 | 0 | 0 | 0 |
| ob-testkit | 0 | 1 | 0 | 0 | 0 | 1 |
| ob-smoke | 0 | 0 | 1 | 0 | 0 | 1 |
| ob-spawn | 0 | 1 | 0 | 0 | 0 | 1 |
| **total** | 799 | 517 | 12 | 348 | 424 | 160 |

`ts:*` rows are the live TypeScript under `src/`, `tools/`, `mods/`, `plugin*/`. Their proposed keys name the section that will own the value once the module is ported; TS is inventoried only and not migrated.

## Cross-cutting findings

- **Duplicated constants.** The same value is defined in several crates and in TS: the 6 h subagent max age (ob-ws, ob-life, ob-proc, ob-view, ob-hook), the 30 s removing grace (three places), the 120 s git timeout, tail limits (40 lines / 4000 chars), the heavy-program list (obd, ob-check, `src/heavy.ts`), request limits (ob-request, ob-request-policy, ob-request-cmd, ob-hook), `away-after` (two files in ob-history), tool-name sets (four TS files), CI failed-state sets (four TS files). Migration dedupes each into one key owned by one section.
- **Already-configurable keys with duplicated defaults.** Several root blocks (`timeouts`, `logs`, `check-scope`, `request`, `agentGate`, watch keys) have their defaults written in TS, in Rust and in the schema. The generated schema removes the schema copy; the section struct becomes the one Rust copy.
- **Lists that want to be tables.** Guard rules (`BASH_RULES`), test runners and heavy tools, comment syntaxes, language/lexer tables, lockfiles, reviewer bots and logins, finding reasons and sources, keybindings, orchestration tabs. All become lists of small objects or maps keyed by name.
- **Security-adjacent lists** (admin-ask and auto-mode allow lists, `ob-request-policy` denies, redaction patterns): user config may only *add* entries (`extend` semantics); the base list stays compiled in.
- **Platform constants** (`CLOCK_TICKS=100`, `PAGE_KB=4` in `src/proc.ts`) should come from `sysconf`, not config.

## Highest-value first slice (low risk, user/operator tuned)

- ts:src/guard+request+review+history+ui: 122 rows
- ts:src/watch+server+gh: 61 rows
- ob-gh: 42 rows
- obd: 41 rows
- ts:src/check*: 38 rows
- ts:src/config+project-config: 31 rows
- ob-work: 28 rows
- ob-hook: 27 rows
- ob-history: 19 rows
- ob-diff: 16 rows
- ob-checkq: 14 rows
- ts:tools+mods+plugin+xtask+arch: 13 rows
- ob-watch: 11 rows
- ob-cli: 11 rows
- ob-turn: 10 rows

First slice migrated in the foundation stack: `checkq`, then `watch` and `obd`, then `guard`/`hook` nudges.
