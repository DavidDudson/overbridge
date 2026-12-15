// The TypeScript writer for crates/ob-hook/tests/two_writer.rs: N Bash calls (start, then end) through the real `recordHook`,
// while the Rust hook binary does the same to the same root. Call ids are `ts-<i>`.
// Usage: OVERBRIDGE_ROOT=<root> OVERBRIDGE_NAME=ws1 bun tools/hook-hammer.ts <count>
import { AgentKind } from "../src/agent-kind";
import { recordHook } from "../src/agent-hook";

const count = Number(Bun.argv[2]);

if (!Number.isInteger(count) || count < 1) throw new Error("usage: bun tools/hook-hammer.ts <count>");

const call = (hook_event_name: "PreToolUse" | "PostToolUse", i: number) => {
  const payload = {
    hook_event_name,
    tool_name: "Bash",
    tool_input: { command: "ls" },
    tool_use_id: `ts-${i}`,
    cwd: "/w/ws1/app",
    session_id: "s1",
  };

  return hook_event_name === "PostToolUse" ? { ...payload, tool_response: { stdout: "a\nb\n" } } : payload;
};

for (let i = 0; i < count; i++) {
  await recordHook(call("PreToolUse", i), AgentKind.Claude);
  await recordHook(call("PostToolUse", i), AgentKind.Claude);
}
