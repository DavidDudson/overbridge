/**
 * Golden fixtures for the Rust port: each file in `proto/fixtures` holds one input and what the TypeScript
 * implementation did with it. `bun tools/record-fixtures.ts` records them; `test/proto-fixtures.test.ts`
 * replays every file, and the Rust crates read the same files. Inputs are synthetic: no real prompt or command text.
 */
import { mkdirSync, mkdtempSync, readdirSync, readFileSync, realpathSync, rmSync, statSync } from "node:fs";
import { tmpdir } from "node:os";
import { join, relative } from "node:path";
import { AgentKind } from "../src/agent-kind";
import { recordHook } from "../src/agent-hook";
import { check, type GuardCtx, type HookInput } from "../src/guard";
import type { JsonObject, JsonValue } from "../src/json";
import { handle, type Who } from "../src/mcp";

import type { NativePolicy } from "../src/native-tools";

export const FIXTURES_DIR = join(import.meta.dir, "..", "proto", "fixtures");

export type Verdict = { verdict: "allow" } | { verdict: "block"; reason: string } | { verdict: "nudge"; context: string };

export interface GuardCase {
  name: string;
  input: HookInput;
  ctx: { root: string; ws: string; home: string; review?: boolean; native?: Pick<NativePolicy, "mode" | "allow" | "who" | "loaded"> };
}

type HookPayload = Parameters<typeof recordHook>[0];

export interface HookCase {
  name: string;
  input: HookPayload;
}

type McpRequest = Parameters<typeof handle>[1];

export interface McpCase {
  name: string;
  who: Who;
  requests: McpRequest[];
}

const CTX = { root: "/w", ws: "ws1", home: "/home/u" };
const bash = (command: string, cwd = "/w/ws1/app"): HookInput => ({ hook_event_name: "PreToolUse", cwd, tool_name: "Bash", tool_input: { command } });
const tool = (tool_name: string, tool_input: JsonObject): HookInput => ({ hook_event_name: "PreToolUse", cwd: "/w/ws1/app", tool_name, tool_input });
const NATIVE = { mode: "nudge", allow: [], who: "workspace", loaded: true } as const;

const slug = (s: string) => s.toLowerCase().replace(/[^a-z0-9]+/g, "-").replace(/^-|-$/g, "").slice(0, 60);

const BASH_CASES: [string, Partial<GuardCase["ctx"]>?][] = [
  ["git status"],
  ["git commit -m 'fix checkout flow'"],
  ["git push -u origin feat"],
  ["git checkout -- src/x.ts"],
  ["git restore src/x.ts"],
  ["git worktree list"],
  ["git switch main"],
  ["git checkout feature"],
  ["git checkout -b feat"],
  ["gh pr checkout 12"],
  ["git worktree add ../x"],
  ["overbridge guard apply abc12345"],
  ["overbridge admin start x"],
  ["overbridge guard ls"],
  ["overbridge check app -- just test"],
  ["overbridge rm ws2"],
  ["overbridge up --fresh"],
  ["gh pr view 5", { review: true }],
  ["gh pr diff 5", { review: true }],
  ["gh pr comment 5 -b hi", { review: true }],
  ["gh pr merge 5", { review: true }],
  ["git push origin HEAD", { review: true }],
  ["gh pr comment 5 -b hi"],
  ["overbridge review post"],
  ["gh pr checks --watch"],
  ["gh run watch 123"],
  ["cat /w/.overbridge/tmp/ws1/mob/diff.patch"],
  ["cat /w/ws2/app/x.ts"],
  ["overbridge status", { native: NATIVE }],
  ["overbridge status --all --json", { native: NATIVE }],
  ["overbridge phase plan", { native: NATIVE }],
  ["overbridge status", { native: { ...NATIVE, mode: "ban" } }],
  ["overbridge status", { native: { ...NATIVE, mode: "ban", loaded: false } }],
  ["overbridge status", { native: { ...NATIVE, mode: "off" } }],
  ["overbridge status", { native: { ...NATIVE, mode: "ban", allow: ["status"] } }],
];

const FILE_CASES: [string, JsonObject][] = [
  ["Write", { file_path: "/w/ws1/app/x.ts" }],
  ["Edit", { file_path: "src/x.ts" }],
  ["Read", { file_path: "/w/ws1/other/y" }],
  ["Read", { file_path: "/nix/store/abc/README" }],
  ["Write", { file_path: "/w/ws1/app/.overbridge-plans/shiny-plan.md" }],
  ["Write", { file_path: "/home/u/.claude/plans/p.md" }],
  ["Write", { file_path: "/w/ws1/.claude/plans/p.md" }],
  ["Write", { file_path: "/w/ws2/app/.overbridge-plans/p.md" }],
  ["Write", { file_path: "/w/.overbridge/tmp/ws1/mob/security.json" }],
  ["Write", { file_path: "/w/.overbridge/tmp/ws2/x.json" }],
  ["Write", { file_path: "/w/.overbridge/state.json" }],
  ["Read", { file_path: "/w/ws2/app/x.ts" }],
  ["Read", { file_path: "/w/ws10/app" }],
  ["Grep", { path: "../../ws2" }],
  ["Glob", { pattern: "/w/ws2/**/*.ts" }],
  ["Write", { file_path: "/tmp/x" }],
  ["Edit", { file_path: "~/.bashrc" }],
  ["Edit", { file_path: "/w/ws1/.claude/settings.json" }],
];

export const GUARD_CASES: GuardCase[] = [
  ...BASH_CASES.map(([cmd, over]): GuardCase => ({ name: "bash-" + slug(cmd) + (over?.native ? "-" + over.native.mode + (over.native.loaded ? "" : "-unloaded") + (over.native.allow.length ? "-allowed" : "") : over?.review ? "-review" : ""), input: bash(cmd), ctx: { ...CTX, ...over } })),
  ...FILE_CASES.map(([name, input]): GuardCase => ({ name: slug(name + "-" + String(input.file_path ?? input.path ?? input.pattern)), input: tool(name, input), ctx: CTX })),
];

export const HOOK_CASES: HookCase[] = [
  { name: "session-start-startup", input: { hook_event_name: "SessionStart", source: "startup", cwd: "/w/ws1/app", session_id: "s1" } },
  { name: "session-start-resume", input: { hook_event_name: "SessionStart", source: "resume", cwd: "/w/ws1/app", session_id: "s1" } },
  { name: "user-prompt-submit", input: { hook_event_name: "UserPromptSubmit", prompt: "synthetic prompt", cwd: "/w/ws1/app", session_id: "s1" } },
  { name: "pre-tool-use-bash", input: { hook_event_name: "PreToolUse", tool_name: "Bash", tool_input: { command: "ls" }, tool_use_id: "t1", cwd: "/w/ws1/app", session_id: "s1" } },
  { name: "pre-tool-use-read", input: { hook_event_name: "PreToolUse", tool_name: "Read", tool_input: { file_path: "/w/ws1/app/a.ts" }, tool_use_id: "t2", cwd: "/w/ws1/app", session_id: "s1" } },
  { name: "post-tool-use-bash", input: { hook_event_name: "PostToolUse", tool_name: "Bash", tool_input: { command: "ls" }, tool_response: { stdout: "a\nb\n" }, tool_use_id: "t1", cwd: "/w/ws1/app", session_id: "s1" } },
  { name: "post-tool-use-edit", input: { hook_event_name: "PostToolUse", tool_name: "Edit", tool_input: { file_path: "/w/ws1/app/a.ts", old_string: "a", new_string: "b" }, tool_response: { filePath: "/w/ws1/app/a.ts" }, tool_use_id: "t3", cwd: "/w/ws1/app", session_id: "s1" } },
  { name: "post-tool-use-failure", input: { hook_event_name: "PostToolUseFailure", tool_name: "Bash", tool_input: { command: "false" }, error: "exit 1", tool_use_id: "t4", cwd: "/w/ws1/app", session_id: "s1" } },
  { name: "notification-permission", input: { hook_event_name: "Notification", notification_type: "permission_prompt", message: "needs permission to use Bash", cwd: "/w/ws1/app", session_id: "s1" } },
  { name: "notification-idle", input: { hook_event_name: "Notification", notification_type: "idle_prompt", message: "waiting for your input", cwd: "/w/ws1/app", session_id: "s1" } },
  { name: "stop", input: { hook_event_name: "Stop", stop_hook_active: false, cwd: "/w/ws1/app", session_id: "s1" } },
  { name: "session-end", input: { hook_event_name: "SessionEnd", reason: "other", cwd: "/w/ws1/app", session_id: "s1" } },
  { name: "pre-compact-manual", input: { hook_event_name: "PreCompact", trigger: "manual", cwd: "/w/ws1/app", session_id: "s1" } },
  { name: "post-compact", input: { hook_event_name: "PostCompact", trigger: "manual", cwd: "/w/ws1/app", session_id: "s1" } },
  { name: "subagent-start", input: { hook_event_name: "SubagentStart", agent_id: "a1", cwd: "/w/ws1/app", session_id: "s1" } },
  { name: "subagent-stop", input: { hook_event_name: "SubagentStop", agent_id: "a1", cwd: "/w/ws1/app", session_id: "s1" } },
];

export const MCP_CASES: McpCase[] = [
  { name: "initialize-and-list-workspace", who: "workspace", requests: [{ jsonrpc: "2.0", id: 1, method: "initialize", params: { protocolVersion: "2024-11-05" } }, { jsonrpc: "2.0", id: 2, method: "tools/list" }] },
  { name: "list-orchestrator", who: "orchestrator", requests: [{ jsonrpc: "2.0", id: 1, method: "tools/list" }] },
  { name: "call-status", who: "workspace", requests: [{ jsonrpc: "2.0", id: 1, method: "tools/call", params: { name: "mcp__overbridge__status", arguments: { all: true } } }] },
  { name: "call-unknown-tool", who: "workspace", requests: [{ jsonrpc: "2.0", id: 1, method: "tools/call", params: { name: "nope", arguments: {} } }] },
  { name: "call-bad-params", who: "workspace", requests: [{ jsonrpc: "2.0", id: 1, method: "tools/call", params: { arguments: {} } }] },
  { name: "ping-and-unknown-method", who: "workspace", requests: [{ jsonrpc: "2.0", id: 1, method: "ping" }, { jsonrpc: "2.0", id: 2, method: "nope" }, { jsonrpc: "2.0", method: "notifications/initialized" }] },
];

/** The guard's verdict on `c`: a block reason wins over advice, which makes it a nudge. */
export function runGuard(c: GuardCase): Verdict {
  const advice: string[] = [];
  const ctx: GuardCtx = { ...c.ctx, native: c.ctx.native && { policy: c.ctx.native, advise: (t) => advice.push(t) } };
  const reason = check(c.input, ctx);

  if (reason) return { verdict: "block", reason };

  return advice.length ? { verdict: "nudge", context: advice.join("\n") } : { verdict: "allow" };
}

/** A plain-JSON copy of `value`: what a fixture file holds and what a replay compares. */
export function toJson<T extends object | null>(value: T): JsonValue {
  // SAFETY: JSON.parse of JSON.stringify output is JSON by construction
  return JSON.parse(JSON.stringify(value));
}

const exec = async (argv: string[]) => ({ code: 0, stdout: JSON.stringify({ argv }), stderr: "" });

/** The replies to `c.requests`, in order (a notification has none). The CLI is faked: it echoes its argv. */
export async function runMcp(c: McpCase): Promise<JsonValue> {
  const out: JsonValue[] = [];

  for (const req of c.requests) {
    const reply = await handle(c.who, req, exec);

    if (reply) out.push(toJson(reply));
  }

  return out;
}

/** Clock readings and generated ids, so a recorded file never differs between runs. */
const normalize = (text: string) => text.replace(/[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}/g, "<uuid>").replace(/\d{12,}/g, "<ms>").replace(/\d{4}-\d{2}-\d{2}T[\d:.]+Z/g, "<iso>");

/** Every file under `dir` as relative path → normalized text. */
export function snapshot(dir: string): JsonObject {
  const out: JsonObject = {};

  const walk = (d: string) => {
    for (const name of readdirSync(d).sort()) {
      const p = join(d, name);

      if (statSync(p).isDirectory()) walk(p);
      else out[relative(dir, p)] = normalize(readFileSync(p, "utf8"));
    }
  };

  walk(dir);

  return out;
}

export interface HookResult {
  reply: JsonValue;
  files: JsonObject;
}

const ENV_KEYS = ["OVERBRIDGE_ROOT", "OVERBRIDGE_NAME"] as const;

/** Run one hook payload in a fresh workspace root; the reply is what the hook prints, `files` is what it wrote under `.overbridge`. */
export async function runHook(c: HookCase): Promise<HookResult> {
  const tmp = realpathSync(mkdtempSync(join(tmpdir(), "proto-hook-")));
  const saved = ENV_KEYS.map((k) => process.env[k]);

  try {
    mkdirSync(join(tmp, ".overbridge"), { recursive: true });
    process.env.OVERBRIDGE_ROOT = tmp;
    process.env.OVERBRIDGE_NAME = "ws1";

    const reply = await recordHook(c.input, AgentKind.Claude);

    return { reply: reply === undefined ? null : toJson(reply), files: snapshot(join(tmp, ".overbridge")) };
  } finally {
    ENV_KEYS.forEach((k, i) => {
      const v = saved[i];

      if (v === undefined) delete process.env[k];
      else process.env[k] = v;
    });
    rmSync(tmp, { recursive: true, force: true });
  }
}

/** One fixture file: its path under `proto/fixtures` and its JSON. */
export interface Fixture {
  path: string;
  json: JsonValue;
}

export async function record(): Promise<Fixture[]> {
  const out: Fixture[] = [];

  for (const c of GUARD_CASES) out.push({ path: `guard/${c.name}.json`, json: toJson({ name: c.name, input: c.input, ctx: c.ctx, expect: runGuard(c) }) });

  for (const c of HOOK_CASES) out.push({ path: `hook/${c.name}.json`, json: toJson({ name: c.name, input: c.input, expect: await runHook(c) }) });

  for (const c of MCP_CASES) out.push({ path: `mcp/${c.name}.json`, json: toJson({ name: c.name, who: c.who, requests: c.requests, expect: await runMcp(c) }) });

  return out;
}
