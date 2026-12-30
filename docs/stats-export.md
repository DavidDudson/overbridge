# Stats export, version 1

`ob stats export [--ws name] [--hours n] [--out path|-] [--offline] [--full-commands]` writes the stats history (the Perf screen's data) as JSON lines. It is the
contract with the analysis repo. Within version 1 changes only **add** line types, attributes and fields; nothing is renamed,
removed or re-typed. A reader must ignore what it does not know. A change that breaks that bumps `overbridge_export_version`,
and a reader rejects a major version it does not know.

Default output is `<meta>/export/overbridge-stats.jsonl` (`<meta>` is `.overbridge` under the workspaces root), written by
rename. `--out -` prints to stdout. `--offline` skips the `gh pr view` lookups (merge times come only from what was already kept). `--full-commands` puts each check's whole redacted command line in the CTRF `extra.command`; by default it is the short command label, since redaction is best effort. An export is a full re-read: ids are deterministic, so loading two exports of
the same window twice is idempotent when a reader keys on them.

## Live export

While `overbridge serve` runs, it keeps the default output current, so a reader can treat `<meta>/export/overbridge-stats.jsonl` as live without running the command. Every 15 seconds the server checks whether an export is due (`crates/obd/src/export.rs`):

- An offline export runs when a history file changed after the last export started, or a links snapshot changed after it finished. Every export rewrites the links snapshots, so a snapshot written during an export doesn't trigger the next one.
- An online export, which reads `gh`, runs once an hour so that PR state and lifecycle stay current. It waits while `gh` is paused by a rate limit. Offline exports still run during the pause.
- At most one export runs per minute, as an `ob stats export` child process. A full export of about 150 workspaces takes about 3 seconds.

Set `perf: {live-export: false}` in the root `config.yml` to turn this off. The server exits after 10 minutes with no client, and the file then stops changing. A reader that finds it stale can run `ob stats export --offline --out -` itself.

`<meta>/export/status.json` describes the file on disk. The server writes it after each attempt, and a full export run by hand (no `--ws`, `--hours`, or `--out`) writes it too. It is written by rename, with mode 0600:

```json
{"v":1,"path":"/root/.overbridge/export/overbridge-stats.jsonl","exportedAt":1764470000000,"mode":"offline","lines":3835,"durationMs":2900,"onlineAt":1764468000000}
```

- **`exportedAt`**: epoch ms when the export that wrote the file started.
- **`mode`**: `offline` or `online`.
- **`onlineAt`**: epoch ms when the last online export started, 0 before the first.
- **`error`** and **`failedAt`**: present when the last attempt failed. The other fields still describe the last export that succeeded.

`overbridge server status` shows the exporter's counters under `export`.

A small synthetic example of every line type is in [stats-export.sample.jsonl](stats-export.sample.jsonl) (a hand-kept sample of the real shape; the frozen goldens in `crates/ob-history/tests/golden/export` are the byte-exact record).

## Standards considered

| Standard | Used for | Why |
|---|---|---|
| OpenTelemetry traces (OTLP/JSON) with the GenAI semantic conventions | turns, tool calls, waits, tokens | A turn, its tool calls and its waits are intervals with attributes, which is what a span is. `gen_ai.*` are the standard token attribute names, and any OTel-aware tool can read it. **Used.** |
| CTRF (Common Test Report Format) | `overbridge check` runs | A standard shape for pass/fail/duration with a suite name. A check run is one command, so one test in one report. Queue wait and the command go in `extra`. **Used**, with one report per run. |
| OTLP metrics | totals | Totals are summed from spans; exporting both would let them disagree. **Rejected.** |
| Claude Code's own OTel telemetry | tokens | Needs a collector running while the agent works and has no workspace-to-PR link; this export reads what overbridge already keeps. **Rejected**; the attribute names match so the two can be joined. |
| OpenInference / OpenLLMetry | LLM traces | Same job as the GenAI conventions with a vendor schema; the OTel names are the neutral choice. **Rejected.** |
| Own JSON schema | link records | Only workspace-to-PR/item links have no standard home; they are OTel resource attributes (flat arrays) plus the full record as one JSON attribute. |

## Lines

Each line is one JSON object. Tell them apart by their top-level key:

| Key | Line |
|---|---|
| `overbridge_export_version` | the manifest: always the first line |
| `resourceSpans` | an OTLP `ExportTraceServiceRequest` for one workspace session |
| `reportFormat` | a CTRF report for one check run |
| `review` | one mob-review panel: each reviewer's findings |
| `reviewer` | one mob-review reviewer (a persona, or `code-review`) over the window: runs, time, findings, rates, cost |
| `stage` | one stretch of a workspace in one lifecycle stage, with what it cost |
| `denial` | one rule that refused tool calls, across the workspaces it hit |
| `usage` | one workspace's memory and CPU over the window: average, 95th percentile and maximum |
| `machine` | the whole machine's CPU, load, memory, swap and time under pressure over the window |
| `limit` | one Claude usage-limit window (session or weekly) over the window: percent used, burn rate and projection |

### Manifest

```json
{"overbridge_export_version":1,"type":"manifest","exported_at":"2026-11-29T12:00:00.000Z","since":"2026-11-22T12:00:00.000Z","generator":"overbridge 1.2.3","workspaces":["perf-stats"]}
```

`exported_at` is the time the export was built, and the export's timestamp. `since` is present only with `--hours`. `workspaces` lists every workspace exported.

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
| `overbridge.agent` | string | `claude` |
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
| `overbridge.links.json` | string | the whole link record as JSON: `{v,ws,observedAt,created?,agent,repos:[{repo,slug?,branch?,claimedPr?,prs:[{number,url?,state?,mergedAt?,createdAt?,triedAt?,layer?:{n,of},stack?:number[]}],reboundFrom?:{branch,pr?}}],items:[{id,provider,title?,url?}]}` |

Links are the workspace's latest known (one set per export), not per session. A workspace re-bound to another branch keeps the PRs it
left, and `reboundFrom` in the JSON names the previous claim. A workspace removed before this feature existed has no links.
A PR's merge time and state come from the server's own PR reads and from `gh` when an online export runs, so they can be `unknown`. A removed workspace's PRs are read 25 per online export, each at most once a day; `triedAt` (ms) is when one was last asked about.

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
| `overbridge.turn.working_ms` | int | duration − tool time − blocked time: the model burning tokens; checks are tool time, so they are not counted (parallel tool calls overlap once) |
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

One report per `overbridge check` run or answered-from-store call in the window: `reportFormat: "CTRF"`, `specVersion` `0.0.0`, a `reportId` derived from the run, `generatedBy: "overbridge"`.
`results.tool.name` is `overbridge check`. `results.tests` has one test: `name` is the command group (`check`, `lint`), `status` is `passed`,
`failed` or `other` (`other` is a killed run, such as a stop from the Checks queue view, one the queue gave up on with exit 75, or a reused or replayed call: none is a result of the command), `duration` is the
run time in ms, `flaky` is `true` (else absent) when the command both failed and passed on the run's worktree tree, `suite` is the repo, and `extra` is `{cls, command, exit, outcome, queue_ms, killed}` (a reused or replayed call has exactly those, with `queue_ms` 0 and `exit` 1 only when replayed; filter on `outcome`, one of `passed`, `failed`, `never-ran`, `timed-out`, `stalled`, `killed`, `missing-tool`, `reused`, `replayed`; a pass rate is `passed` over `passed`, `failed`, `timed-out`, `stalled` and `missing-tool`) plus, on a failed run, `reason` (`compile`, `test`, `lint`, `budget`, `environment`, `empty` for a run that left no output to read, or `unknown`; absent on records from before reasons) and, when the output counted them, `failed_tests`, plus the optional fields under [Added to version 1](#added-to-version-1-all-optional) (`command` is the short command label, or with `--full-commands` the redacted command line). `extra.rerun` is `true` (else absent) on a run that came after a failed run of the same command in its workspace.
`results.summary` has the CTRF counts and `start`/`stop` in epoch ms. `results.extra` is `{workspace, repo, queue_ms}`.

### Review panels

One line per `overbridge review aggregate` run in the window (added within version 1): `review` holds `workspace`, `time` (ISO 8601),
`own`, `reviewers` and `skipped`, and when known `repo`, `branch`, `head`, `tree`, `pr` and `lines` (added plus removed lines of the
reviewed diff). Each entry of `reviewers` is `{name, inScope, found, kept}`: `found` counts the reviewer's findings by severity
(`changeRequested`, `nit`, `future`), `kept` those left after the aggregate's filters. `skipped` names the personas whose guard or
`review.exclude` left them out. A rerun on the same tree writes another line; keep the newest per `repo` and `tree`, as `overbridge review stats` does.

### Stage spans

One line per stretch of a workspace in one stage of a workspace card's progress bar (added within version 1). The server appends a `stage` history
record each time a workspace's bar changes stage. A span runs from that record to the next, and the last span runs to the export time. Removing a workspace ends its span, and a workspace that is no longer listed ends at its last record.
Each turn, check run and subagent counts against the span it started in. Spans come from the whole history and are cut to the window, so a stage
entered before the window still owns the time inside it. History from before stages were recorded is one `unknown` span.

`stage` holds:

- **`workspace`, `stage`, `group`**: the workspace, the stage (`plan`, `implement`, `check`, `check-fix`, `mob-review`, `review-fix`, `pr`, `ci`,
  `ci-fix`, `ai-review`, `ai-fix`, `human-review`, `human-fix`, `sync-main`, `mergeable`, `merged` or `unknown`) and its group (`local`, `remote`,
  `people` or `land`; absent for `unknown`).
- **`entry`**: 1 the first time the workspace entered the stage, 2 the next, and so on. An entry above 1 is a stage that came back, such as a second
  round of CI fixes.
- **`from`, `cell`**: the stage before it, and the cell state when it was entered (`running`, `failed`, `pending` and so on). Each is absent when unknown.
- **`start`, `end`, `open`**: ISO 8601 times, cut to the window. `open` is true for the last span while it runs, and its `end` is the export time. A `merged` span is closed at the merge. Key a span on
  `workspace`, `stage` and `start`, since the open span's `end` changes between exports.
- **Time, in ms**: `wall_ms`, `turn_ms` (prompt to stop), `model_ms`, `tool_ms`, `permission_ms`, `question_ms`, `idle_ms` and `away_ms` (gaps
  before a turn, under and over 30 minutes), `check_queue_ms`, `check_run_ms`, and `external_wait_ms`: wall time minus turn time (checks mostly run inside turns), which is
  CI, reviewers or you. `idle_ms` and `away_ms` are part of `external_wait_ms`.
- **Counts and tokens**: `turns`, `tool_calls`, `input_tokens` (with cache reads and writes), `output_tokens`, `cache_read_tokens`,
  `cache_creation_tokens`, `checks`, `check_failures`, `subagents`, `subagent_tokens` and `subagent_cache_tokens` (the cache part of `subagent_tokens`).
- **Cost**: `cost_usd` and `subagent_cost_usd` in USD, each absent when nothing in the span had a price, and `unpriced_turns`.

### Mob review

A `review` line is one panel. Besides the fields above it holds, when known (added within version 1): `run` (one id per `review plan`), `base`, `trigger` (`ship-pr`, `review-pr` or `manual`), `startedAt` (epoch ms) and `wallMs` (plan to aggregate), `status` (`ok`, `failed`, `timed-out`, `skipped` or `mark-reused`; a `mark-reused` or `skipped` line has no reviewers and is no panel), `skippedWhy` (`{name, reason}` for each persona the plan left out), `codeReview` and `panel` (`review.personas` or the guards chose it). Each entry of `reviewers` may add `status`, `reason` (why it has no result or was skipped, one redacted line), `startedAt`, `endedAt` and `ms` (the plan to its result file, so it includes any wait in the agent gate), `effort` (`code-review`'s level), `tokens`, `costUsd` and `findings`: one `{id, severity, category, file, line, summary, outcome}` per finding, `outcome` being `open`, `fixed`, `skipped`, `duplicate`, `copilot-duplicate`, `style-dropped`, `confirmed` or `contradicted`. A summary is the report's one-line summary, cut to 160 characters, with code in fences or long backticks and anything that looks like a secret removed; the diff, the detail and the suggested fix are never kept.

`reviewer` lines come after the denial lines, one per reviewer over the window's panels (the newest per `repo` and `tree`): `name`, `runs`, `failed`, `skipped` and `skipped_rate`, `total_ms`, `median_ms` and `p95_ms` (absent with no timed run), `found` (with `found_change_requested`, `found_nit` and `found_future`), `kept`, `useful`, `hit_rate`, `fixed_rate` and `duplicate_rate` (absent when no finding has an outcome), `useful_per_minute`, `useful_per_usd` and `cost_usd` (absent without time or price), and `verdict` (`never-finds` or `only-duplicates` after five runs).

### Tool denials

One line per case (a `source` and a `rule`) that refused tool calls in the window, after every workspace's own lines, most refused first (added within version 1). The agent hook writes a `denial` history record when the guard blocks a call, and when a `PostToolUseFailure` is a refusal by the permission classifier, a permission rule or the user. A line sums those records over every exported workspace; nothing of the prompt or command is kept.

`denial` holds:

- **`source`**: `guard`, `classifier`, `permission` or `user`. Claude's failure text is matched best effort, so a refusal it words differently is not counted.
- **`rule`**: a stable id for the case. A guard rule is `guard:` and the first six words of its reason; the other sources use `<source>:<tool>`, such as `user:edit`. Key a case on `source` and `rule`, since its counts and times change between exports.
- **`reason`**: the newest reason, with paths, hashes and numbers collapsed (`<path>`, `<hash>`, `<n>`). Fixed wording for every source but the guard.
- **`count`**: refusals in the window. **`workspaces`**: how many workspaces it hit; **`workspace_names`**: which.
- **`tools`**: the Claude tools refused. **`command_classes`**: the classes of the Bash calls refused (`test`, `lint`, `build`, `typecheck`, `format`, `git`, `other`); empty when none was Bash.
- **`first_seen`**, **`last_seen`**: ISO 8601 times of the first and last refusal in the window.

### Internal errors

One line per internal-error fingerprint in the window, after the denial lines, most frequent first (added within version 1; absent when the engine recorded none). The engine's long-lived processes record an `engine-error` for each failure they swallow, crash on or time out on (`<meta>/engine-errors`; see "Engine logs" in the README). Repeats of one failure are counted, not repeated.

`error` holds:

- **`component`**: the process or job (`server`, `watch`, `sweep`, ...). **`message`**: the newest message, redacted.
- **`fingerprint`**: a stable id for component, normalised message and top stack frame. Key a case on it, since counts and times change between exports.
- **`count`**: occurrences in the window. **`first_seen`**, **`last_seen`**: ISO 8601 times.
- **`workspaces`**, **`workspace_names`**: the workspaces it was reported for, when it had one.
- **`build`**, **`frame`**, **`stack`**: the newest record's build, top frame and stack, when known. **`fatal`**: an occurrence took the process down.

### Resource usage

After the reviewer lines, when the server has recorded usage samples (`perf.usage-interval-seconds`, default 60; see "Resource usage series" in the README): one `usage` line per workspace with samples in the window, by name, then one `machine` line, then one `limit` line per Claude usage-limit window with samples (all added within version 1). Samples are folded time-weighted: each covers the time until the next, at most two and a half intervals, so a stretch where the server was down counts for nothing, and `covered_ms` is the time actually covered. Key a `usage` line on `workspace`; its numbers change between exports.

`usage` holds:

- **`workspace`**, **`samples`** (taken in the window), **`covered_ms`**.
- **`memory_kb`**: `{avg, p95, max}` of the workspace's resident memory, summed over its processes (pages shared between processes count more than once).
- **`cpu_percent`**: `{avg, p95, max}` of its CPU share, in percent of one core, over the seconds before each sample.
- **`processes_max`**: the most processes at once. **`last_seen`**: ISO 8601 time of the newest sample.

`machine` holds `samples`, `covered_ms`, `pressure_ms` (covered time under pressure: a memory, CPU or IO stall at or over 10, 50 or 50 percent where the kernel reports PSI, else memory at 90 percent or more), `cpu_percent` and `load1` (`{avg, p95, max}`; absent when no sample had one), `memory_used_percent` and `swap_used_percent` (`{avg, p95, max}`), `memory_available_min_kb`, `memory_total_kb` and `last_seen`.

The export carries no process spawns: the perf views alone hold each window's `spawns` (starts per minute by program, subcommand word, caller and bucket).

`limit` holds one window of Claude's usage limits, read from the statusline's `limits.json` and recorded only while a session writes it:

- **`window`**: `session` (the five-hour window) or `weekly`. **`samples`**, **`covered_ms`**: as for `usage`.
- **`percent_used`**: `{avg, p95, max}` of the percent of the limit used over the samples; `max` is the peak.
- **`current_percent`**, **`resets_at`** (ISO 8601): the newest sample's reading and when its window resets. **`windows`**: distinct windows (resets) the samples span.
- **`burn_percent_per_hour`**: percent used per hour averaged over the elapsed part of the newest window; absent in the first tenth of a window, where it is noise.
- **`hours_to_limit`**: hours from the newest sample until 100 percent at that burn (0 when already there); absent with no burn. **`projected_percent_at_reset`**: percent used at the reset if the burn holds.
- **`hits_limit`**: the limit would be reached before the reset. **`last_seen`**: ISO 8601 time of the newest sample.

### Added to version 1 (all optional)

Everything below is additive: a reader of the first version ignores it. A value that is unknown is **absent**, never 0. Cost needs the root `config.yml`'s
`prices` (USD per million tokens: `input`, `output`, optional `cache-write-5m`, `cache-write-1h`, `cache-read`, per model name or name prefix); a
turn is priced only when every kind of token it used has a price.

| Attribute | On | Type | Meaning |
|---|---|---|---|
| `overbridge.cost.usd` | turn span, subagent span, session resource | double | cost of the turn / subagent / the session's priced turns |
| `overbridge.cost.unpriced_turns` | session resource | int | turns with usage that had no price |
| `overbridge.workspace.cost_usd` | session resource | double | the workspace's priced total in the window |
| `overbridge.skill.tokens`, `overbridge.skill.cost_usd` | `execute_tool` span of a Skill call | int, double | the turn's input+output tokens and cost split equally between the skills it invoked (first call of each) |
| `overbridge.compaction.count` | session resource | int | compactions in the session |
| `overbridge.subagent.count` | session resource | int | subagents started in the session |
| `overbridge.idle.days`, `overbridge.idle.candidate` | session resource | double, bool | days since the last turn (or creation); true when over `perf.idle-days` (default 7) and the workspace still holds a claim |
| `overbridge.usage.by_model` | turn span | string | JSON object keyed by model name, each `{input, output, cacheCreate, cacheCreate1h, cacheRead, calls}`; absent on usage records from before per-model totals were kept |
| `overbridge.turn.interrupted_before` | turn span | bool | true when the prompt arrived before the previous turn stopped. The interrupted turn has no span, and its calls count in this turn's usage |
| `overbridge.tool.out_chars`, `overbridge.tool.err_chars`, `overbridge.tool.out_lines` | `execute_tool` span | int | what the call returned: characters of stdout (or all text), characters of stderr, lines of stdout; absent when the hook did not record them, and on a failed call |
| `overbridge.tool.fail` | `execute_tool` span | string | why a failed call failed, as a fixed class such as `exit 2: bad flag`; never the message or the command |

**Span `overbridge.compaction`**: `overbridge.compaction.trigger` (`auto`|`manual`), `overbridge.compaction.context_before_tokens`, `overbridge.compaction.context_after_tokens`
(the first main-thread call after it), `overbridge.compaction.turns_since_previous` (absent for the first), `overbridge.workspace`, `overbridge.session.id`. Sizes are
absent when the transcript did not say.

**Span `overbridge.subagent`**: `overbridge.subagent.id`, `overbridge.subagent.type`, `overbridge.subagent.duration_ms` (start to stop), the `gen_ai.usage.*` tokens
and `overbridge.usage.models` of the subagent's own transcript, `overbridge.cost.usd`, `overbridge.workspace`, `overbridge.session.id`. Fan-out cost is the sum over these spans.

**PR lifecycle**, session resource attributes aligned with `overbridge.links.prs` (same order, one entry per PR). The time arrays hold an ISO time or `""`; the
integer arrays hold `-1` for unknown (OTLP arrays cannot hold a null); `overbridge.pr.cost_usd` holds a decimal string or `""`.

| Attribute | Type | Meaning |
|---|---|---|
| `overbridge.pr.created_at`, `ready_at`, `first_green_at`, `first_review_at`, `approved_at`, `first_commit_at` | string[] | opened; marked ready (the opening time unless it was a draft); first CI pass (every check green, at the last completion; from the PR batch the server already reads, so no extra `gh` load); first review by someone other than the author; first approval; first commit of the branch |
| `overbridge.pr.open_to_green_ms`, `green_to_merge_ms`, `open_to_merge_ms` | int[] | time to green, green to merge, open to merge |
| `overbridge.pr.review_wait_ms`, `review_resolve_ms` | int[] | ready to first review; first review to approval |
| `overbridge.pr.turns` | int[] | turns while the PR was open (rework) |
| `overbridge.pr.check_reruns` | int[] | `overbridge check` runs of a command right after a failed run, while the PR was open |
| `overbridge.pr.commits_after_open` | int[] | commits committed after the PR opened |
| `overbridge.pr.cost_usd` | string[] | cost of the turns while the PR was open |

**Cycle time per item**, session resource: `overbridge.cycle.item.id` (string[]), `overbridge.cycle.created_at`, `first_commit_at`, `pr_opened_at`, `merged_at` (the last PR's merge; only once every PR merged),
`overbridge.cycle.to_first_commit_ms`, `to_pr_ms`, `to_merge_ms`, `total_ms`.

**CTRF `extra`** gains `run_mode` (`single`, `changed`, `pre-commit` or `graph-build`) with `detached` (bool: run by a holder after the asking call gave up waiting), and `turn_category` (the category of the turn that asked, such as `fixing CI`, or `unknown` when no recorded turn covers the run). `run_mode` and `detached` are absent for runs from before they were recorded, and `turn_category` when the workspace has no turn record.

**CTRF `extra`** gains `load_percent` (the 1-minute load average when the run started, in percent of the cores). Absent on runs from before it was recorded.

**CTRF `extra`** gains `queue_depth` (checks queued or running when the run joined the queue) and, with `check-queue.max-parallel` known, `cap_wait_ms` (wait with every slot taken) and `gate_wait_ms` (the rest: the load or CPU gate, or queue order). Absent when the run did not wait.
On an Nx task run whose output was read, it also gains `nx_hit` (tasks restored from the cache), `nx_miss` (tasks that ran), `nx_replay` (hits whose outputs
were already in place), `nx_startup_ms` (time before the first task header) and `nx_daemon` (bool, when the environment said). All absent on other runs.

The lifecycle fields come from one `gh pr view` and one events read per PR at export or workspace removal and are kept in the links snapshot; `--offline` uses the snapshot.

## What is not in version 1

The single tool calls of the Perf calls view. Lines changed per turn. Usage, compaction, subagent and lifecycle data exist only for history recorded after they were added; the export does not guess older values.
