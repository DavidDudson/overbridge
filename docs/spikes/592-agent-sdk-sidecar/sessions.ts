// Two ways to host one Claude session: the Agent SDK (the candidate sidecar) and `claude -p` stream-json driven by hand
// (what a Rust server would do). Both yield the same stream-json objects and take the same permission callback.
import { spawn } from "node:child_process";
import { query, type SDKUserMessage } from "@anthropic-ai/claude-agent-sdk";

export type Json = Record<string, unknown>;
export type Decision = { behavior: "allow"; updatedInput?: Json } | { behavior: "deny"; message: string };
export type Decide = (tool: string, input: Json) => Promise<Decision>;

export type Session = {
  pids: () => number[];
  send: (text: string) => void;
  interrupt: () => Promise<void>;
  setMode: (mode: string) => Promise<void>;
  messages: AsyncIterable<Json>;
  close: () => void;
};

export type Start = {
  cwd: string;
  model: string;
  permissionMode: string;
  resume?: string;
  decide: Decide;
  settingSources: boolean;
  // The workspace settings.json sits above the repo folder and is not found by the settings sources: pass it.
  settings?: string;
};

function userMessage(text: string): SDKUserMessage {
  return { type: "user", message: { role: "user", content: text }, parent_tool_use_id: null };
}

export function startSdk(start: Start): Session {
  const inbox: SDKUserMessage[] = [];
  let wake: (() => void) | undefined;
  let closed = false;
  const pids: number[] = [];
  async function* input(): AsyncGenerator<SDKUserMessage> {
    while (!closed) {
      const next = inbox.shift();
      if (next) yield next;
      else await new Promise<void>((resolve) => (wake = resolve));
    }
  }
  const run = query({
    prompt: input(),
    options: {
      cwd: start.cwd,
      model: start.model,
      permissionMode: start.permissionMode as "default",
      resume: start.resume,
      includePartialMessages: true,
      includeHookEvents: true,
      settings: start.settings,
      settingSources: start.settingSources ? ["user", "project", "local"] : [],
      canUseTool: async (tool, toolInput) => start.decide(tool, toolInput),
      spawnClaudeCodeProcess: (options) => {
        const child = spawn(options.command, options.args, { cwd: options.cwd, env: options.env, stdio: ["pipe", "pipe", "pipe"], signal: options.signal });
        if (child.pid !== undefined) pids.push(child.pid);
        return child;
      },
    },
  });
  return {
    pids: () => pids,
    send: (text) => {
      inbox.push(userMessage(text));
      wake?.();
    },
    interrupt: async () => {
      await run.interrupt();
    },
    setMode: async (mode) => {
      await run.setPermissionMode(mode as "default");
    },
    messages: run as AsyncIterable<Json>,
    close: () => {
      closed = true;
      wake?.();
      run.close();
    },
  };
}

export function startCli(start: Start): Session {
  const args = ["-p", "--input-format", "stream-json", "--output-format", "stream-json", "--verbose", "--include-partial-messages", "--include-hook-events", "--permission-prompt-tool", "stdio", "--permission-mode", start.permissionMode, "--model", start.model];
  if (start.resume) args.push("--resume", start.resume);
  if (start.settings) args.push("--settings", start.settings);
  if (!start.settingSources) args.push("--setting-sources", "");
  const child = Bun.spawn(["claude", ...args], { cwd: start.cwd, stdin: "pipe", stdout: "pipe", stderr: "ignore" });
  const write = (message: Json) => {
    child.stdin.write(`${JSON.stringify(message)}\n`);
    child.stdin.flush();
  };
  let counter = 0;
  const control = (request: Json) => write({ type: "control_request", request_id: `host-${(counter += 1)}`, request });
  async function* lines(): AsyncGenerator<Json> {
    const decoder = new TextDecoder();
    let pending = "";
    for await (const chunk of child.stdout) {
      pending += decoder.decode(chunk, { stream: true });
      for (let cut = pending.indexOf("\n"); cut >= 0; cut = pending.indexOf("\n")) {
        const line = pending.slice(0, cut);
        pending = pending.slice(cut + 1);
        if (!line.trim()) continue;
        const message = JSON.parse(line) as Json;
        const request = message.request as Json | undefined;
        if (message.type === "control_request" && request?.subtype === "can_use_tool") {
          const decision = await start.decide(String(request.tool_name), (request.input ?? {}) as Json);
          const body = decision.behavior === "allow" ? { behavior: "allow", updatedInput: decision.updatedInput ?? request.input } : decision;
          write({ type: "control_response", response: { subtype: "success", request_id: message.request_id, response: body } });
          continue;
        }
        yield message;
      }
    }
  }
  return {
    pids: () => [child.pid],
    send: (text) => write(userMessage(text) as unknown as Json),
    interrupt: async () => control({ subtype: "interrupt" }),
    setMode: async (mode) => control({ subtype: "set_permission_mode", mode }),
    messages: lines(),
    close: () => child.kill(),
  };
}
