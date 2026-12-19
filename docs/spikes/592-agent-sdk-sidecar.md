# #592: Agent SDK sidecar vs Rust-driven stream-json

Spike for [#592 spike(gui): Agent SDK sidecar and structured chat protocol](https://github.com/DavidDudson/overbridge/issues/592), under the GUI epic [#590](https://github.com/DavidDudson/overbridge/issues/590). The Rust port question it feeds is [#623 epic: Rust port of the overbridge server, hook and CLI (strangler)](https://github.com/DavidDudson/overbridge/issues/623).
Measured 2026-12-19 on Linux (the GUI dev box), model `haiku`, `@anthropic-ai/claude-agent-sdk` 0.3.353 (bundled Claude Code) against the installed `claude` 2.1.330, bun 1.4.2.
Harness: [592-agent-sdk-sidecar/](592-agent-sdk-sidecar/) (`bun spike.ts --host sdk|cli --scenario basic|tool|question|plan|interrupt|resume|hooks|guard`). Schemas: [chat-event](../../proto/schemas/chat-event.schema.json), [chat-command](../../proto/schemas/chat-command.schema.json); recorded events: [session.jsonl](../../proto/fixtures/chat/session.jsonl), checked by `bun check-schema.ts` (59 of 59 events match).

**Decision: drive `claude -p --input-format stream-json --output-format stream-json` from Rust; do not ship an Agent SDK sidecar.** Both hosts produce the same stream, take the same permission and interrupt requests, load the same settings and cost the same latency. The sidecar adds a bun process of about 65 MB per server and a second language to the GUI path for nothing the control protocol lacks. The `ChatEvent` schema is the contract; a host is whatever emits it. Keep the harness as the reference for the wire protocol.

This does not reopen the embedded-TUI decision in the epic. Structured chat stays unscheduled until the cutover shows a need; this is the measured option for when it does.

## What the two hosts have in common

The SDK's `SDKMessage` and the CLI's stream-json lines are the same objects, so one mapper (`chat-event.ts`) serves both. The SDK is a typed wrapper over the CLI's control protocol:

| Need | SDK | `claude -p` stream-json |
| --- | --- | --- |
| Send a user turn | `query({prompt: asyncIterable})` | one `{"type":"user",...}` line on stdin |
| Tool permission | `canUseTool(tool, input)` | `--permission-prompt-tool stdio`; `control_request` `can_use_tool`, answer with a `control_response` |
| `AskUserQuestion` | `canUseTool` with tool `AskUserQuestion`; answer in `updatedInput.answers` | the same request over stdio |
| Plan mode | `permissionMode: "plan"`; `ExitPlanMode` arrives as a permission request | `--permission-mode plan`; the same |
| Interrupt | `query.interrupt()` | `control_request` `interrupt` |
| Mode switch | `setPermissionMode()` | `control_request` `set_permission_mode` |
| Resume | `resume: sessionId` | `--resume <id>` |
| Hook events | `includeHookEvents` | `--include-hook-events` |
| Settings file | `settings: path` | `--settings <path>` |

Every row was run on both hosts except mode switch: the plan scenario starts in plan mode, and `set_permission_mode` is written in both drivers but never called.

## Numbers

Three runs of `basic` ("reply with exactly the word: ok") per host, run one at a time (a first batch run in parallel gave lower PSS from shared pages and is discarded). Times are from the script's send to the event.

| Metric | SDK sidecar | stream-json | Notes |
| --- | --- | --- | --- |
| Spawn to `init` message | 140 to 368 ms (median 183) | 384 to 785 ms (median 401) | the two use different `claude` builds |
| First text delta | 1,251 to 1,375 ms (median 1,269) | 1,133 to 1,528 ms (median 1,197) | the API's own `ttft_ms` was 890 to 1,010 in both |
| Turn done | 1,276 to 1,390 ms | 1,145 to 1,572 ms | one token of output |
| Interrupt to `result` | 17 to 35 ms | 36 to 41 ms | 5 deltas in, 300-line answer asked |
| CPU during the turn | 18 to 28 % of one core | 59 to 60 % | includes spawn and init |
| RSS after the turn | 216 to 221 MB (bun host 66 MB, claude 155 MB) | 295 to 331 MB (bun harness 64 MB, claude 231 to 267 MB) | a Rust host is about 0 MB, so stream-json costs the claude column only |
| PSS after the turn | 195 to 207 MB | 199 to 237 MB | PSS of host plus child, read from `smaps_rollup` |
| Idle CPU, session open, 10 s | 0.8 to 1.0 % | 1.3 to 2.1 % | all of it in the claude child; no host timers |
| Idle RSS | 216 to 219 MB | 289 to 296 MB | |

What it says:

- **Latency is the API.** First delta minus `ttft_ms` is 200 to 400 ms, mostly process start. A sidecar hop is not measurable under that noise.
- **Memory is the claude child.** The bundled build is 100 MB lighter than the installed one; that is a Claude Code build difference, not a host one. The sidecar's own cost is its 65 MB bun host, shared by every session on the server, so it is a fixed cost, not a per-session one. A Rust driver removes it.
- **Idle is not zero.** 1 to 2 % of a core per open session, from the child. Over the GUI's idle budget with ten sessions open; the cure is closing idle sessions' processes and resuming them (resume works, below), not a different host.
- **Interrupt is fast** on both, a few tens of ms.

## Compatibility matrix

Run against the generated workspace `settings.json` (guard, session hooks, `overbridge`, `overbridge-review` and `compact-work` plugins).

| Piece | Carries over | Evidence |
| --- | --- | --- |
| `overbridge guard` PreToolUse hook | **Yes, only when the file is passed** (`settings` option or `--settings`) | `npx --version` is refused with exit 2 and the guard's message on both hosts. Without the flag no hook runs at all: the workspace `.claude/settings.json` sits above the repo folder, and neither host's setting sources find it |
| SessionStart, UserPromptSubmit, PermissionRequest, PostToolUse, Stop hooks | Yes, with the file passed | `hook` events in the fixture, exit 0 |
| Plugins and skills (`overbridge`, `overbridge-review`, `compact-work`) | Yes | listed in `init.plugins`; 117 (SDK) and 120 (stream-json) slash commands loaded |
| Permission mode (`default`, `plan`) | Yes | plan scenario ended on an `ExitPlanMode` permission request |
| `AskUserQuestion` | Yes | a `question` event; answered through the permission callback |
| Resume | Yes | both hosts answered "pelican" after a restart with the session id |
| `mcp__overbridge__*` native tools | **No** | `init.tools` of both hosts has no overbridge tool and `mcp_servers` is empty; the TUI gets them from the launcher. A host has to pass an MCP config. Not tried |
| TUI mods (`compact-work` status, tabs), status line, TUI-only slash commands | **No** | there is no screen; the plugin loads but its TUI surfaces do not exist headless. Not rendered, so untested beyond the list |
| User-level permission rules | Yes, with `settingSources` user | a Bash `pwd` ran without asking in the first run, because the user settings allow it. A host that wants a prompt must drop that source |

## Event schema

[`chat-event.schema.json`](../../proto/schemas/chat-event.schema.json) has eleven events: `session_started`, `text_delta`, `text`, `thinking`, `tool_use`, `tool_result`, `permission_request`, `question`, `hook`, `turn_result`, `error`. [`chat-command.schema.json`](../../proto/schemas/chat-command.schema.json) has the five the GUI sends back: `send`, `interrupt`, `set_permission_mode`, `permission_reply`, `question_reply`. Hand-written, unlike the `ob-proto` schemas, because no Rust type exists yet; when the host moves to Rust the types in `ob-proto` become the source and `OB_PROTO_BLESS` takes it over.
Dropped on purpose: sub-agent progress, rate-limit events, usage detail beyond token counts and cost, partial tool input. Add them when a pane draws them.

## Not measured

- Streaming throughput on a long answer (the longest was a 47-delta plan).
- More than one concurrent session on one sidecar.
- The `mcp__overbridge__*` tools and `compact-work` mod surfaces in a headless session.
- macOS.
- Auth: both hosts used the machine's existing login.

## What follows

- The server's GUI chat endpoint (when scheduled) spawns `claude` with these flags from Rust and maps lines with the same table as `chat-event.ts`; replay `session.jsonl` as its golden.
- Always pass the workspace `settings.json` explicitly; add a test that a session without it is refused by the host.
- No dependency changes in the repo: the harness has its own `package.json` and is excluded from the root `tsconfig.json` and `oxlint`.
