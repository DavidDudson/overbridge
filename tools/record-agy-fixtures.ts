/**
 * Records the agy payload translation (`src/agy-hook.ts`: `fromAgy`, `agyToolDecision`) as golden fixtures for `crates/ob-hook/src/agy.rs`.
 * Run: `bun tools/record-agy-fixtures.ts`. The Rust tests read `proto/fixtures/agy/cases.json`;
 * `test/agy-fixtures.test.ts` fails when it no longer matches what this code records.
 */
import { writeFileSync } from "node:fs";
import { join } from "node:path";
import { agyToolDecision, fromAgy } from "../src/agy-hook";
import type { JsonValue } from "../src/json";

export const FIXTURE = join(import.meta.dir, "../proto/fixtures/agy/cases.json");

const call = (name: string, args: JsonValue, extra: Record<string, JsonValue> = {}): JsonValue => ({ hookEventName: "PreToolUse", conversationId: "c1", cwd: "/w/ws1", toolCall: { id: "t1", name, args }, ...extra });

const noCwd = (name: string, args: JsonValue): JsonValue => ({ hookEventName: "PreToolUse", conversationId: "c1", toolCall: { id: "t1", name, args } });

const TRANSLATE: JsonValue[] = [
  // events
  { hookEventName: "SessionStart", conversationId: "c1", cwd: "/w/ws1" },
  { hookEventName: "Stop", conversationId: "c1", continuationActive: true },
  { hookEventName: "Stop", continuation_active: true },
  { hookEventName: "Stop", continuationActive: "yes" },
  { hookEventName: "PostToolUse", toolCall: { id: "t1", name: "view_file", args: { AbsolutePath: "/w/ws1/a.ts" } } },
  { hookEventName: "PostToolUse", error: "boom", toolCall: { name: "view_file", args: { AbsolutePath: "/w/ws1/a.ts" } } },
  { hookEventName: "PostToolUse", error: "", toolCall: { name: "view_file", args: { AbsolutePath: "/w/ws1/a.ts" } } },
  { hookEventName: "PostToolUse", error: null },
  { hookEventName: "PreInvocation", invocationNum: 1 },
  { hookEventName: "PreInvocation", invocationNum: 0 },
  { hookEventName: "PreInvocation", invocationNum: 2 },
  { hookEventName: "PreInvocation", invocationNum: "1" },
  { hookEventName: "PreInvocation" },
  { hookEventName: "SomethingNew", conversationId: "c1" },
  { conversationId: "c1" },
  { hookEventName: "Stop", conversationId: "", cwd: "" },
  "not an object",
  ["array"],
  null,
  { hookEventName: "PreToolUse", toolCall: "nope" },
  { hookEventName: "PreToolUse", toolCall: { args: {} } },
  { hookEventName: "PreToolUse", toolCall: { name: "" } },
  // shell
  call("run_command", { CommandLine: "ls -la" }),
  call("run_command", { CommandLine: "ls", Cwd: "/w/ws1/sub" }),
  call("run_command", { CommandLine: "ls", Cwd: "sub" }),
  call("run_command", { CommandLine: "ls", Cwd: "~/x" }),
  noCwd("run_command", { CommandLine: "ls", Cwd: "sub" }),
  call("run_command", { CommandLine: "ls", Cwd: "/w/ws1" }),
  call("run_command", {}),
  call("run_command", { CommandLine: "" }),
  call("run_command", { CommandLine: 7 }),
  call("run_command", "args not an object"),
  // scripts
  call("run_workflow", { Script: "const a = '/etc/passwd'; run(\"ls ../x\"); cat(`~/y`)" }),
  call("run_workflow", { ScriptPath: "/w/ws1/s.js", Cwd: "sub" }),
  call("run_workflow", { Script: "echo hi; a/b.c /tmp/z;(/opt/q)" }),
  call("run_workflow", { Script: "touch .agents/hooks.json" }),
  call("run_workflow", { Script: "touch .agentsx/y, ./not.agents" }),
  call("run_workflow", { Script: "ls", Cwd: "/w/ws1/.agents" }),
  call("run_workflow", { Script: "ls", Args: ["/a", ["--x=~/b"], { k: "\"q\"" }] }),
  call("run_workflow", {}),
  call("run_workflow", { Script: "" }),
  // known file tools
  call("read_file", { AbsolutePath: "/w/ws1/a.ts" }),
  call("view_file", { TargetFile: "/w/ws1/a.ts", Query: "/not/a/path" }),
  call("list_dir", { DirectoryPath: "file:///w/ws1" }),
  call("grep_search", { SearchPath: "/w/ws1", Query: "/x/", Includes: ["a", "b"] }),
  call("find_by_name", { SearchDirectory: "/w/ws1", Pattern: "*.ts" }),
  call("write_file", { Files: [{ TargetFile: "/w/ws1/a" }, { TargetFile: "/w/ws1/b", CodeContent: "/etc/x" }] }),
  call("multi_replace_file_content", { TargetFile: "/w/ws1/a.ts", ReplacementChunks: [{ TargetContent: "/tmp/x" }] }),
  call("edit_file", { target_path: "/w/ws1/a.ts", Workspaces: ["/w/ws1"] }),
  call("replace_file_content", { Description: "/not", Prompt: "/not" }),
  call("write_to_file", {}),
  call("read_file", { AbsolutePath: "" }),
  // no-path tools
  call("search_web", { query: "/not/a/path" }),
  call("ask_question", { Question: "ok?" }),
  call("manage_subagents", {}),
  // unknown tools: paths by key and by value
  call("mystery", { Target: "/etc/passwd", Note: "plain" }),
  call("mystery", { Other: "../up", Blob: "a\n/b", Message: "/free/text", systemPrompt: "/free", Title: "~/free" }),
  call("mystery", { Anything: "x/../y", Home: "~", Uri: "file:///etc/p", Deep: { a: ["/one", { fileX: "rel" }] } }),
  call("mystery", { Nothing: "plain", N: 4, B: true, Z: null }),
  call("mystery", "scalar"),
];

const DECIDE: (string | undefined)[] = [undefined, "", "workspace .agents config is managed by overbridge", 'a "quoted" é reason'];

/** What the Rust translation must equal, case by case. */
export function record() {
  return {
    translate: TRANSLATE.map((raw) => ({ raw, out: fromAgy(raw) })),
    decide: DECIDE.map((reason) => ({ reason: reason ?? null, text: agyToolDecision(reason) })),
  };
}

if (import.meta.main) {
  writeFileSync(FIXTURE, JSON.stringify(record(), null, 2) + "\n");
}
