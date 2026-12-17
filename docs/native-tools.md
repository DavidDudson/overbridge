# Native tools instead of `overbridge` through Bash

Agents used to reach overbridge by running the CLI through the Bash tool (or `$` in a Code Mode REPL, which is the same Bash tool
to the guard). Each call costs a model round trip, text to parse, and quoting traps. The `overbridge` MCP server
(`overbridge mcp`) gives the same commands as tools with structured arguments and compact results.

## What the history showed

`overbridge history --by commands --hours 720 --json`, Bash rows whose label starts with `overbridge` (about 7,100 calls of 39,365 Bash calls):

| Command | Calls | Failed | Mean ms | Note |
| --- | ---: | ---: | ---: | --- |
| check | 2,553 | 616 | 6,265 | runs the user's heavy command; stays shell |
| shell | 1,921 | 96 | 7,614 | arbitrary command in the dev shell; stays shell |
| ext | 418 | 6 | 802 | skill preamble, empty most of the time |
| phase | 318 | 17 | 1,690 | status marker, one per skill step |
| start | 260 | 7 | 15,486 | opens a workspace |
| status | 209 | 1 | 766 | output then parsed with jq or read whole |
| prereqs | 190 | 3 | 1,009 | skill preamble |
| review | 163 | 11 | 1,269 | plan, aggregate, mark |
| pr-checks | 152 | 2 | 9,307 | |
| item | 134 | 20 | 1,614 | highest failure rate: quoting of `--body` |
| whoami | 120 | 1 | 1,425 | |
| pr | 90 | 1 | 4,048 | |
| config | 78 | 12 | 407 | |
| checkout | 76 | 11 | 7,365 | |
| ci | 70 | 5 | 373,248 | `ci wait`: minutes each |
| ship | 70 | 1 | 1,916 | |

The rest (relaunch, history, repo, release, tab, stack, sync-main, app, rm, prs, cleanup and a tail of one-offs) are under 40 calls each.

Patterns the skills produce:

- Chains: `status --all` then `start` then `send` (orchestrator); `ship prepare` then `pr` then `pr-checks` (ship-pr); `ext` then `phase` at every skill step (about 700 calls that return nothing or one word).
- Output parsed after the call: `status --json | jq`, `item view | jq .title`, `cleanup --json | jq`; the structured result is what the agent wanted.
- Failures: `check` fails mostly because the user's command fails (correct), the rest are quoting (`item create --body`, `start --prompt`, `send`: a single quote in the text), and a flag the agent guessed.
- In Code Mode a `$` call is a Bash call to the guard and the history, so it is counted above and banned the same way. MCP tools are also on `tools.<name>` in a REPL script, so a script can call several in one round trip.

## What replaces it

`proto/native-tools.json` (hand-edited; `proto/mcp-tools.json` adds the hints and examples for `ob mcp`) is one table: each row is a tool name, the CLI words it replaces, its arguments and its scope (any agent, or the orchestrator only). The MCP server lists the table, the call builds an argv from structured arguments (no shell, so nothing to quote), and the guard reads the same table to say which tool to call. Tools run the CLI as a child with the agent's own environment, so they have the same authority as the Bash call had and no more: only forms the guard already allows have a tool, and the user-only commands (`new`, `up`, `review post`, `watch wake`, `config set`, `mods`) have none.

## What stays shell

- `overbridge check` and `overbridge shell` stay the allowed Bash forms. They run the user's own command in the repo's dev shell, stream its output, and `check` is killed by process group on a timeout or a CPU stall. A request/response tool has no stream, loses the partial output on a kill, and its timeout is the client's. They are also 64% of the calls (4,558 of 7,144), so the ban's coverage is measured without them.
- A form a tool cannot carry (an unmapped flag such as `--body-file`) stays allowed.

## The ban

Root `native-tools.mode` (root-only, like `guard`): `off`, `nudge` (the call runs, with advice naming the tool) or `ban`. A subcommand with no tool yet is allowed in every mode; `overbridge native-tools coverage` says how much of the history the table catches (93.9% of the 2,586 calls that could move, hence the default). A session whose tool server is not running is advised, not refused. Hooks, the statusline, the sidebars and the user's own terminal never pass through the agent guard, so they are unaffected.

## Coordination with the other branches

New tools wrap the CLI, so a command another branch adds becomes a row, not a second implementation: `ci logs` (the failing steps), `start --many` (a `many` field on `start`), the request channel (`request ...`), the `gh` bulk reads beyond `issues` and the call-transparency stats (`history` fields) are each listed in `PLANNED` or are one `spec(...)` line to add when they merge. The bulk-read nudge and the `cat`/`sed` nudge keep their own rules; the native-tools verdict runs after them.
