# Stats export, version 1

`overbridge stats export [--ws name] [--hours n] [--out path|-] [--offline] [--full-commands]` writes the performance history as JSON lines. This is the
contract with the analysis repo. Within version 1 changes only **add** line types, attributes and fields; nothing is renamed,
removed or re-typed. A reader must ignore what it does not know. A change that breaks that bumps `overbridge_export_version`,
and a reader rejects a major version it does not know.

Default output is `<meta>/export/overbridge-stats.jsonl` (`<meta>` is `.overbridge` under the workspaces root), written by
rename. `--out -` prints to stdout. `--offline` skips the `gh pr view` lookups (merge times come only from what was already kept). `--full-commands` puts each check's whole redacted command line in the CTRF `extra.command`; by default it is the short command label, since redaction is best effort. An export is a full re-read: ids are deterministic, so loading two exports of
the same window twice is idempotent when a reader keys on them.

A small synthetic example of every line type is in [stats-export.sample.jsonl](stats-export.sample.jsonl) (built with `buildExport` from fixed records, so its shape is the real one).

## Standards considered

| Standard | Used for | Why |
|---|---|---|
| OpenTelemetry traces (OTLP/JSON) with the GenAI semantic conventions | turns, tool calls, waits, tokens | Spans are intervals with attributes: a turn, its tool calls and its waits are exactly that. The `gen_ai.*` token attributes are the standard names, and any OTel-aware tool can read it. **Used.** |
| CTRF (Common Test Report Format) | `overbridge check` runs | It is a standard shape for pass/fail/duration with a suite name. A check run is one command, so it is one test in one report. Queue wait and the command go in `extra`. **Used**, with one report per run. |
| OTLP metrics | totals | Totals are derived by summing spans; exporting both would let them disagree. **Rejected.** |
| Claude Code's own OTel telemetry | tokens | It needs a collector running while the agent works and has no workspace-to-PR link; this export reads what overbridge already keeps. **Rejected**; the attribute names match so the two can be joined. |
| OpenInference / OpenLLMetry | LLM traces | Same job as the GenAI conventions with a vendor schema; the OTel names are the neutral choice. **Rejected.** |
| Own JSON schema | link records | Only the workspace-to-PR/item links have no standard home; they are OTel resource attributes (flat arrays) plus the full record as one JSON attribute. |

## Lines

Each line is one JSON object. Tell them apart by their top-level key:

| Key | Line |
|---|---|
| `overbridge_export_version` | the manifest: always the first line |
| `resourceSpans` | an OTLP `ExportTraceServiceRequest` for one workspace session |
| `reportFormat` | a CTRF report for one check run |

### Manifest

```json
{"overbridge_export_version":1,"type":"manifest","exported_at":"2026-11-29T12:00:00.000Z","since":"2026-11-22T12:00:00.000Z","generator":"overbridge 1.2.3","workspaces":["perf-stats"]}
```

`since` is present only with `--hours`. `workspaces` lists every workspace exported.

### Traces

One request per workspace and Claude session (`overbridge.session.id`; `unknown` for history from before sessions were kept). Times are
UTC `unixNano` strings and integers are OTLP `intValue` strings. Trace id = first 32 hex of sha256(`workspace|session`); span ids are
sha256 of the trace id, kind and start time, so they are stable between exports. Scope name `overbridge.stats`.

**Resource attributes**

| Attribute | Type | Meaning |
|---|---|---|
| `service.name` | string | `overbridge` |
| `overbridge.workspace` | string | the workspace name |
| `overbridge.session.id` | string | Claude's session id |
| `overbridge.agent` | string | `claude` or `agy` |
| `overbridge.repo` | string[] | `owner/name` of each claimed repo (the overbridge name when it has no GitHub remote) |
| `overbridge.repo.name` | string[] | the repos' names in overbridge |
| `overbridge.branch` | string[] | the claimed branches |
| `overbridge.pr.number` | int[] | every PR the workspace was seen with |
| `overbridge.pr.repo` | string[] | aligned with `pr.number`: the PR's repo |
| `overbridge.pr.url` | string[] | aligned; `""` unknown |
| `overbridge.pr.state` | string[] | aligned: `open`, `draft`, `merged`, `closed`, `unknown` (as of the last read) |
| `overbridge.pr.merged_at` | string[] | aligned: ISO time, `""` when not merged or unknown |
| `overbridge.pr.stack_layer` | string[] | aligned: `n/of` in a gh-stack stack, `""` unstacked |
| `overbridge.pr.claimed` | bool[] | aligned: the PR the workspace's claim names |
| `overbridge.item.id` | string[] | work item ids (`ENG-12`, `owner/repo#12`) |
| `overbridge.item.provider` | string[] | aligned: `jira`, `github`, `unknown` |
| `overbridge.item.title` | string[] | aligned; `""` unknown |
| `overbridge.links.json` | string | the whole link record as JSON: `{v,ws,observedAt,created?,agent,repos:[{repo,slug?,branch?,claimedPr?,prs:[{number,url?,state?,mergedAt?,createdAt?,layer?:{n,of},stack?:number[]}],reboundFrom?:{branch,pr?}}],items:[{id,provider,title?,url?}]}` |

Links are the workspace's latest known (one set per export), not per session. A workspace re-bound to another branch keeps the PRs it
left, and `reboundFrom` in the JSON names the previous claim. A workspace removed before this feature existed has no links.
A PR's merge time and state are read from `gh` when the export runs (or when the workspace is removed), so they can be `unknown`.

**Span `invoke_agent`: one finished turn** (prompt to stop). An interrupted turn has no span.

| Attribute | Type | Meaning |
|---|---|---|
| `gen_ai.operation.name` | string | `invoke_agent` |
| `gen_ai.provider.name` | string | `anthropic` |
| `gen_ai.request.model` | string | the model with most calls in the turn |
| `gen_ai.usage.input_tokens` | int | **uncached** input tokens (Claude's `input_tokens`; it excludes cache reads and writes) |
| `gen_ai.usage.output_tokens` | int | output tokens, thinking included |
| `gen_ai.usage.cache_creation.input_tokens` | int | input tokens written to the prompt cache |
| `gen_ai.usage.cache_read.input_tokens` | int | input tokens served from the cache |
| `overbridge.usage.input_total_tokens` | int | input + cache creation + cache read: everything the model read |
| `overbridge.usage.cache_creation_1h_tokens` | int | the part of cache creation with the one-hour lifetime |
| `overbridge.usage.thinking_tokens` | int | output tokens spent thinking (a part of output) |
| `overbridge.usage.calls` | int | API calls in the turn |
| `overbridge.usage.sidechain_calls` | int | calls by subagents (a part of calls; counted in the token attributes) |
| `overbridge.usage.web_search_requests`, `overbridge.usage.web_fetch_requests` | int | server tool requests |
| `overbridge.usage.cache_hit_rate` | double | cache read / input_total, 0..1 |
| `overbridge.usage.models` | string[] | `model=calls` |
| `overbridge.context.tokens` | int | context size of the main thread's last call in the turn (input + cache creation + cache read) |
| `overbridge.context.peak_tokens` | int | the largest context of any main-thread call in the turn |
| `overbridge.turn.index` | int | 1-based among the workspace's finished turns in the export window |
| `overbridge.turn.tool_calls` | int | tool calls in the turn |
| `overbridge.turn.tool_failures` | int | calls that failed or were denied |
| `overbridge.turn.working_ms` | int | duration − tool time − blocked time: the model working (parallel tool calls overlap once) |
| `overbridge.turn.tool_ms` | int | tool time, apart from waits on the user |
| `overbridge.turn.blocked_ms` | int | `permission_ms + question_ms` |
| `overbridge.turn.permission_ms`, `overbridge.turn.question_ms` | int | the two kinds of blocked time |
| `overbridge.turn.gap_before_ms` | int | idle or away time before the prompt; absent for a session's first turn |

The `gen_ai.usage.*`, `overbridge.usage.*` and `overbridge.context.*` attributes are **absent** (not 0) on turns with no usage record: history from
before tokens were kept, or an agent that is not Claude. A turn's usage covers the transcript lines since the previous Stop, so a turn
that follows an interrupted one also carries the interrupted turn's calls.

**Span `execute_tool`**, child of its turn: `gen_ai.operation.name`, `gen_ai.tool.name`, `overbridge.tool.cls` (Bash only: `test`, `lint`, ...),
`overbridge.tool.label` (Bash: program and subcommand; Skill: its name). Status code 2 (error) when the call failed or was denied. Command
text and arguments are never exported.

**Span `overbridge.wait`**: `overbridge.wait.kind`, `overbridge.wait.tool` (the tool the prompt was for), `overbridge.workspace`, `overbridge.session.id`.

| Kind | Where | Meaning |
|---|---|---|
| `blocked_permission` | child of a turn | a permission or elicitation prompt, from the notification to the tool running |
| `blocked_question` | child of a turn | an `AskUserQuestion` or `ExitPlanMode` call, start to answer. A prompt inside it is the same wait |
| `idle` | no parent | the turn ended and nothing runs until someone sends more: Stop to the next prompt, up to 30 minutes |
| `away` | no parent | the same gap when longer than 30 minutes. Not part of idle |

The working time is not a span: it is `overbridge.turn.working_ms`.

### CTRF reports

One report per `overbridge check` run in the window: `reportFormat: "CTRF"`, `specVersion` `0.0.0`, a `reportId` derived from the run, `generatedBy: "overbridge"`.
`results.tool.name` is `overbridge check`. `results.tests` has one test: `name` is the command group (`check`, `lint`), `status` is `passed`,
`failed` or `other` (a killed run, such as a stop from the @checks tab or a timeout, is not a failure of the command), `duration` is the
run time in ms, `suite` is the repo, and `extra` is `{cls, command, exit, queue_ms, killed}` (`command` is the short command label, or with `--full-commands` the redacted command line).
`results.summary` has the CTRF counts and `start`/`stop` in epoch ms. `results.extra` is `{workspace, repo, queue_ms}`.

## What is not in version 1

Compaction events, subagent timing, cost in currency (token counts are exported; prices go stale, so a reader applies its own), lines changed
per turn, PR lifecycle (CI reruns, review rounds): the PR numbers and urls let a reader get the lifecycle from GitHub.
Usage and links exist only for history recorded after they were added; the export does not guess older values.
