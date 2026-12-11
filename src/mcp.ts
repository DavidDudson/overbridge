/**
 * `overbridge mcp`: a stdio MCP server (JSON-RPC 2.0, one message per line) whose tools are the rows of
 * `native-tools.ts`. A call builds an argv from structured arguments and runs the CLI as a child with the agent's own
 * environment, so it has the authority the same Bash call had and nothing more; there is no shell, so nothing to quote.
 *
 * Which tools exist depends on who asks: an orchestration tab's Claude sees the `any` and `orchestrator` rows, a workspace's
 * the `any` and `workspace` rows. `handle` is pure over an injected `Exec`.
 */
import { randomUUID } from "node:crypto";
import { mkdirSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { clearMcpMarker, writeMcpMarker } from "./native-guard";
import { isJsonNumber, isJsonObject, isJsonString, type JsonObject, type JsonValue, parseJson } from "./json";
import { allowedFor, describeParam, failureText, type Flag, kindOf, mcpName, MCP_SERVER, type Positional, softFailure, type ToolSpec, TOOLS, toArgv } from "./native-tools";

export const PROTOCOL_VERSION = "2024-11-05";

/** Longest reply sent back to the model; the rest is cut with a note, so one call cannot flood the context. */
export const MAX_REPLY = 30_000;

export type Who = "workspace" | "orchestrator";

export interface Ran {
  code: number;
  stdout: string;
  stderr: string;
}

/** Runs the overbridge CLI with `argv`. */
export type Exec = (argv: string[]) => Promise<Ran>;

interface Request {
  jsonrpc?: string;
  id?: string | number | null;
  method?: string;
  params?: JsonObject;
}

type Reply = { jsonrpc: "2.0"; id: string | number | null; result: JsonValue } | { jsonrpc: "2.0"; id: string | number | null; error: { code: number; message: string } };

const WORD = { anyOf: [{ type: "string" }, { type: "number" }] };

/** The JSON schema of one argument: numbers and numeric strings where an id is natural, a bare word where a list is expected. */
function property(p: Positional | Flag): JsonObject {
  const description = describeParam(p);

  switch (kindOf(p)) {
    case "boolean":
      return { type: "boolean", description };
    case "number":
    case "id":
      return { ...WORD, description };
    case "list":
      return { anyOf: [{ type: "array", items: WORD }, { type: "string" }, { type: "number" }], description };
    default:
      return { type: "string", description };
  }
}

/** The MCP tool definition of `s`. */
export function definition(s: ToolSpec) {
  const properties: JsonObject = {};
  const required: string[] = [];

  for (const p of s.positionals) {
    properties[p.name] = property(p);

    if (p.required) required.push(p.name);
  }

  for (const f of s.flags) properties[f.name] = property(f);

  if (s.json) properties.json = { type: "boolean", description: "Accepted and ignored: this tool always answers in JSON" };

  return {
    name: s.tool,
    description: s.description,
    inputSchema: { type: "object", properties, required, additionalProperties: false },
    annotations: { readOnlyHint: s.readOnly },
  };
}

/** The tools `who` may call. */
export const toolsFor = (who: Who): ToolSpec[] => TOOLS.filter((s) => allowedFor(s, who));

/** Compact a JSON reply; anything else is returned as it is. Cut at `MAX_REPLY`. */
export function compact(stdout: string): string {
  return cut(normalize(stdout));
}

const looksJson = (text: string): boolean => /^[[{]/.test(text);

function normalize(stdout: string): string {
  const text = stdout.trim();

  if (!looksJson(text)) {
    return text;
  }

  try {
    return JSON.stringify(JSON.parse(text));
  } catch {
    return text;
  }
}

function cut(out: string, save: () => string | undefined = () => undefined): string {
  if (out.length <= MAX_REPLY) {
    return out;
  }

  const savedAt = save();
  const where = savedAt === undefined ? "" : "; the whole reply is in " + savedAt;

  return out.slice(0, MAX_REPLY) + "\n[cut: " + (out.length - MAX_REPLY) + " more characters" + where + "]";
}

export type Spill = (tool: string, text: string) => string | undefined;

export const spillToTmp: Spill = (tool, text) => {
  try {
    const dir = join(process.env.TMPDIR || tmpdir(), "overbridge-replies");
    const path = join(dir, tool + "-" + randomUUID() + (looksJson(text) ? ".json" : ".txt"));

    mkdirSync(dir, { recursive: true, mode: 0o700 });
    writeFileSync(path, text, { mode: 0o600, flag: "wx" });

    return path;
  } catch {
    return undefined;
  }
};

interface ToolResult {
  [key: string]: JsonValue;
  content: { type: string; text: string }[];
  isError: boolean;
}

const textResult = (text: string, isError = false): ToolResult => ({ content: [{ type: "text", text }], isError });

/** Run one tool call. A bad argument or a failing command comes back as a tool error the model can read, never a protocol error. */
export async function call(who: Who, name: string, args: JsonObject, exec: Exec, spill: Spill = spillToTmp) {
  const s = toolsFor(who).find((t) => t.tool === name);

  if (!s) return textResult("unknown tool " + name + " for " + who + "; tools: " + toolsFor(who).map((t) => t.tool).join(", "), true);

  const built = toArgv(s, args);

  if ("why" in built) return textResult(name + ": " + built.why, true);

  const ran = await exec(built.argv);

  if (ran.code !== 0) {
    const text = compact(ran.stderr.trim() || ran.stdout) || "exit " + ran.code;
    const soft = softFailure(s, text);

    return soft === undefined ? textResult(failureText(s, text), true) : textResult(soft);
  }

  return textResult(cut(normalize(ran.stdout), () => spill(s.tool, ran.stdout.trim())) || "ok");
}

/** The reply to one request, or undefined for a notification. */
export async function handle(who: Who, req: Request, exec: Exec): Promise<Reply | undefined> {
  const id = req.id ?? null;
  const ok = (result: JsonValue): Reply => ({ jsonrpc: "2.0", id, result });
  const fail = (code: number, message: string): Reply => ({ jsonrpc: "2.0", id, error: { code, message } });

  if (req.id === undefined) return undefined;

  switch (req.method) {
    case "initialize": {
      const asked = req.params?.protocolVersion;

      return ok({ protocolVersion: isJsonString(asked) ? asked : PROTOCOL_VERSION, capabilities: { tools: {} }, serverInfo: { name: MCP_SERVER, version: "1" } });
    }

    case "ping":
      return ok({});
    case "tools/list":
      return ok({ tools: toolsFor(who).map(definition) });
    case "tools/call": {
      const name = req.params?.name;
      const args = req.params?.arguments ?? {};

      if (!isJsonString(name) || !isJsonObject(args)) return fail(-32602, "tools/call needs a name and an arguments object");

      return ok(await call(who, name, args, exec));
    }

    default:
      return fail(-32601, "method not found: " + String(req.method));
  }
}

/** Which kind of caller this process serves, from the environment Claude gave it. */
export const whoIs = (env: Record<string, string | undefined>): Who => (env.OVERBRIDGE_TAB && !env.OVERBRIDGE_NAME ? "orchestrator" : "workspace");

/** The CLI run as a child: same environment and folder, no stdin, stderr kept. */
export const spawnExec = (self: readonly string[]): Exec => async (argv) => {
  const p = Bun.spawn({ cmd: [...self, ...argv], stdin: "ignore", stdout: "pipe", stderr: "pipe" });
  const [stdout, stderr, code] = await Promise.all([new Response(p.stdout).text(), new Response(p.stderr).text(), p.exited]);

  return { code, stdout, stderr };
};

/** Serve stdin until it closes. */
export async function serve(who: Who, exec: Exec, key = ""): Promise<number> {
  // the guard bans the CLI in Bash only while this marker names a live server: a session started before the tools existed is not stranded
  if (key) writeMcpMarker(key, process.pid);
  const decoder = new TextDecoder();
  let buffer = "";
  const pending: Promise<void>[] = [];

  const answer = async (line: string) => {
    let req: Request;

    try {
      const parsed = parseJson(line);

      if (!isJsonObject(parsed)) throw new Error("not an object");
      const { id, method, params } = parsed;

      req = { id: isJsonString(id) || isJsonNumber(id) ? id : id === undefined ? undefined : null, method: isJsonString(method) ? method : undefined, params: isJsonObject(params) ? params : undefined };
    } catch {
      process.stdout.write(JSON.stringify({ jsonrpc: "2.0", id: null, error: { code: -32700, message: "parse error" } }) + "\n");

      return;
    }

    const reply = await handle(who, req, exec);

    if (reply) process.stdout.write(JSON.stringify(reply) + "\n");
  };

  for await (const chunk of Bun.stdin.stream()) {
    buffer += decoder.decode(chunk, { stream: true });
    const lines = buffer.split("\n");

    buffer = lines.pop() ?? "";

    for (const line of lines) if (line.trim()) pending.push(answer(line));
  }

  if (buffer.trim()) pending.push(answer(buffer));
  await Promise.all(pending);

  if (key) clearMcpMarker(key, process.pid);

  return 0;
}

export { mcpName };
