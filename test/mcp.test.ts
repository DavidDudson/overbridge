import { mkdtempSync, readFileSync, rmSync, statSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { isJsonObject, type JsonValue } from "../src/json";
import { describe, expect, test } from "bun:test";
import { call, compact, definition, handle, MAX_REPLY, type Exec, spillToTmp, toolsFor, whoIs } from "../src/mcp";
import { TOOLS } from "../src/native-tools";

const ran: string[][] = [];

const exec = (code = 0, stdout = "", stderr = ""): Exec => async (argv) => {
  ran.push(argv);

  return { code, stdout, stderr };
};

describe("tool lists by caller", () => {
  const names = (who: "workspace" | "orchestrator") => toolsFor(who).map((t) => t.tool);

  test("a workspace gets no orchestrator tool, the orchestrator no workspace one", () => {
    for (const t of ["send", "rm", "tab", "cleanup", "prs_triage", "ahead", "worklist"]) {
      expect(names("workspace")).not.toContain(t);
      expect(names("orchestrator")).toContain(t);
    }

    for (const t of ["phase", "checkout", "pr_record", "item_create", "ship_prepare", "review_plan", "prereqs"]) {
      expect(names("orchestrator")).not.toContain(t);
      expect(names("workspace")).toContain(t);
    }

    for (const t of ["status", "start", "whoami", "ext", "pr_checks", "item_view", "config_get", "history"]) {
      expect(names("workspace")).toContain(t);
      expect(names("orchestrator")).toContain(t);
    }
  });

  test("nothing user-only has a tool", () => {
    const cli = TOOLS.map((t) => t.cli.join(" "));

    for (const banned of ["new", "up", "claude", "init", "layout", "spinup", "checks", "config set", "mods install", "review post", "review approve", "watch wake", "watch toggle", "repo unlock"]) expect(cli).not.toContain(banned);
  });

  test("whoIs reads the environment", () => {
    expect(whoIs({ OVERBRIDGE_TAB: "@root" })).toBe("orchestrator");
    expect(whoIs({ OVERBRIDGE_TAB: "@root", OVERBRIDGE_NAME: "" })).toBe("orchestrator");
    expect(whoIs({ OVERBRIDGE_NAME: "ws1" })).toBe("workspace");
    expect(whoIs({})).toBe("workspace");
  });
});

const anyOf = (p: JsonValue | undefined): JsonValue[] => {
  const list = isJsonObject(p) ? p.anyOf : undefined;

  if (!Array.isArray(list)) throw new Error("no anyOf in " + JSON.stringify(p));

  return list;
};

describe("definitions", () => {
  test("every tool has a closed object schema whose required fields exist", () => {
    for (const s of TOOLS) {
      const d = definition(s);

      expect(d.inputSchema.additionalProperties).toBe(false);

      for (const r of d.inputSchema.required) expect(Object.keys(d.inputSchema.properties)).toContain(r);
      expect(d.description.length).toBeGreaterThan(10);
    }
  });

  test("a tool that always answers in JSON takes a json argument, as its CLI form does; others do not", () => {
    expect(definition(TOOLS.find((t) => t.tool === "status")!).inputSchema.properties.json).toMatchObject({ type: "boolean" });
    expect(definition(TOOLS.find((t) => t.tool === "pr_status")!).inputSchema.properties.json).toBeUndefined();
  });

  test("a rest positional is an array, a flag keeps its type", () => {
    const start = definition(TOOLS.find((t) => t.tool === "start")!);

    expect(anyOf(start.inputSchema.properties.ids)[0]).toMatchObject({ type: "array" });
    expect(anyOf(start.inputSchema.properties.ids)).toContainEqual({ type: "string" });
    expect(start.inputSchema.properties.stack).toMatchObject({ type: "boolean" });
  });
});

describe("call", () => {
  test("runs the CLI argv and compacts JSON", async () => {
    ran.length = 0;
    const r = await call("workspace", "status", { all: true }, exec(0, '{\n  "a": 1\n}\n'));

    expect(ran).toEqual([["status", "--all", "--json"]]);
    expect(r).toEqual({ content: [{ type: "text", text: '{"a":1}' }], isError: false });
  });

  test("text that is not JSON is kept; empty output is ok", async () => {
    expect((await call("workspace", "whoami", {}, exec(0, "ws1 on branch x\n"))).content[0]!.text).toBe("ws1 on branch x");
    expect((await call("workspace", "release", {}, exec(0, ""))).content[0]!.text).toBe("ok");
  });

  test("a failing command is a tool error carrying stderr", async () => {
    const r = await call("workspace", "status", {}, exec(2, "", "overbridge: no workspace\n"));

    expect(r.isError).toBe(true);
    expect(r.content[0]!.text).toBe("overbridge: no workspace");
  });

  test("a bad argument is a tool error and nothing runs", async () => {
    ran.length = 0;
    const r = await call("workspace", "item_view", {}, exec());

    expect(r.isError).toBe(true);
    expect(r.content[0]!.text).toBe('item_view: missing id (Item id: a number or key). Example: mcp__overbridge__item_view {"id":"123"}');
    expect(ran).toEqual([]);
  });

  test("whoami from the orchestrator root answers instead of failing", async () => {
    const r = await call("orchestrator", "whoami", {}, exec(1, "", "overbridge: not inside a workspace\n"));

    expect(r.isError).toBe(false);
    expect(r.content[0]!.text).toContain("orchestrator root");
  });

  test("a CLI usage failure carries a working example call", async () => {
    const r = await call("workspace", "phase", {}, exec(1, "", "overbridge: usage: overbridge phase <plan|implement|mob-review> [--stack n/m] | --clear\n"));

    expect(r.isError).toBe(true);
    expect(r.content[0]!.text).toContain('{"phase":"implement"}');
  });

  test("numbers and hours as numbers reach the CLI", async () => {
    ran.length = 0;
    await call("workspace", "gh_issues", { numbers: [12, 34], repo: "a/b" }, exec(0, "x"));
    await call("workspace", "history", { hours: 24 }, exec(0, "x"));

    expect(ran).toEqual([["gh", "issues", "--repo", "a/b", "12", "34"], ["history", "--hours", "24", "--json"]]);
  });

  test("every schema property advertises its type and numbers where an id is natural", () => {
    const gh = definition(TOOLS.find((t) => t.tool === "gh_issues")!).inputSchema.properties;

    expect(anyOf(gh.numbers)).toContainEqual({ type: "number" });
    expect(isJsonObject(gh.numbers) && gh.numbers.description).toContain("e.g. [12,34]");
    expect(anyOf(definition(TOOLS.find((t) => t.tool === "history")!).inputSchema.properties.hours)).toContainEqual({ type: "number" });
  });

  test("the parent flag advertises numbers as well as keys", () => {
    const create = definition(TOOLS.find((t) => t.tool === "item_create")!).inputSchema.properties;

    expect(anyOf(create.parent)).toContainEqual({ type: "number" });
    expect(anyOf(create.parent)).toContainEqual({ type: "string" });
  });

  test("a tool outside the caller's scope is unknown, and runs nothing", async () => {
    ran.length = 0;
    const r = await call("workspace", "send", { workspace: "ws2", text: "hi" }, exec());

    expect(r.isError).toBe(true);
    expect(r.content[0]!.text).toContain("unknown tool send for workspace");
    expect((await call("orchestrator", "phase", { phase: "plan" }, exec())).isError).toBe(true);
    expect(ran).toEqual([]);
  });

  test("send passes the text as one argument, quotes and all", async () => {
    ran.length = 0;
    const text = "don't \"stop\" $HOME " + String.fromCharCode(96) + "x" + String.fromCharCode(96);

    await call("orchestrator", "send", { workspace: "ws1", text }, exec());
    expect(ran).toEqual([["send", "ws1", "--", text]]);
  });

  test("a long reply is cut with a note", () => {
    const out = compact("x".repeat(MAX_REPLY + 50));

    expect(out.startsWith("x".repeat(MAX_REPLY))).toBe(true);
    expect(out).toContain("[cut: 50 more characters]");
  });

  test("a long successful reply is saved whole and the note names the file", async () => {
    const body = JSON.stringify({ rows: "y".repeat(MAX_REPLY) });
    const saved: [string, string][] = [];
    const longExec: Exec = async () => ({ code: 0, stdout: body + "\n", stderr: "" });

    const r = await call("workspace", "history", {}, longExec, (tool, text) => {
      saved.push([tool, text]);

      return "/tmp/ws/overbridge-replies/history-1.json";
    });

    expect(saved).toEqual([["history", body]]);
    expect(r.content[0]!.text).toContain("[cut: " + (body.length - MAX_REPLY) + " more characters; the whole reply is in /tmp/ws/overbridge-replies/history-1.json]");
  });

  test("spillToTmp writes the reply once, private to the user, under TMPDIR", () => {
    const before = process.env.TMPDIR;
    const tmp = mkdtempSync(join(tmpdir(), "mcp-spill-"));

    process.env.TMPDIR = tmp;

    try {
      const first = spillToTmp("history", "{\"a\":1}");
      const second = spillToTmp("history", "plain");

      expect(first?.startsWith(join(tmp, "overbridge-replies", "history-"))).toBe(true);
      expect(first?.endsWith(".json")).toBe(true);
      expect(second?.endsWith(".txt")).toBe(true);
      expect(first).not.toBe(second);
      expect(readFileSync(first!, "utf8")).toBe("{\"a\":1}");
      expect(statSync(first!).mode & 0o777).toBe(0o600);
      expect(statSync(join(tmp, "overbridge-replies")).mode & 0o777).toBe(0o700);
    } finally {
      if (before === undefined) delete process.env.TMPDIR;
      else process.env.TMPDIR = before;
      rmSync(tmp, { recursive: true, force: true });
    }
  });

  test("spillToTmp answers undefined when it cannot write", () => {
    const before = process.env.TMPDIR;
    const tmp = mkdtempSync(join(tmpdir(), "mcp-spill-"));
    const notADir = join(tmp, "file");

    writeFileSync(notADir, "x");
    process.env.TMPDIR = notADir;

    try {
      expect(spillToTmp("history", "text")).toBeUndefined();
    } finally {
      if (before === undefined) delete process.env.TMPDIR;
      else process.env.TMPDIR = before;
      rmSync(tmp, { recursive: true, force: true });
    }
  });

  test("a short reply is never saved", async () => {
    const r = await call("workspace", "history", {}, async () => ({ code: 0, stdout: "{\"a\":1}", stderr: "" }), () => {
      throw new Error("spilled a short reply");
    });

    expect(r.content[0]!.text).toBe("{\"a\":1}");
  });

  test("a reply that cannot be saved is still cut with the plain note", async () => {
    const r = await call("workspace", "history", {}, async () => ({ code: 0, stdout: "z".repeat(MAX_REPLY + 5), stderr: "" }), () => undefined);

    expect(r.content[0]!.text.endsWith("[cut: 5 more characters]")).toBe(true);
  });
});

describe("protocol", () => {
  test("initialize echoes the client's protocol version and offers tools", async () => {
    const r = await handle("workspace", { jsonrpc: "2.0", id: 1, method: "initialize", params: { protocolVersion: "2025-03-26" } }, exec());

    expect(r).toMatchObject({ id: 1, result: { protocolVersion: "2025-03-26", capabilities: { tools: {} }, serverInfo: { name: "overbridge" } } });
  });

  test("notifications get no reply", async () => {
    expect(await handle("workspace", { jsonrpc: "2.0", method: "notifications/initialized" }, exec())).toBeUndefined();
  });

  test("tools/list, ping and tools/call", async () => {
    const list = await handle("workspace", { jsonrpc: "2.0", id: 2, method: "tools/list" }, exec());

    expect(list).toMatchObject({ id: 2, result: { tools: expect.any(Array) } });
    expect(await handle("workspace", { jsonrpc: "2.0", id: 3, method: "ping" }, exec())).toMatchObject({ id: 3, result: {} });
    expect(await handle("workspace", { jsonrpc: "2.0", id: 4, method: "tools/call", params: { name: "whoami" } }, exec(0, "ws1"))).toMatchObject({ id: 4, result: { isError: false } });
  });

  test("a malformed call and an unknown method are protocol errors", async () => {
    expect(await handle("workspace", { jsonrpc: "2.0", id: 5, method: "tools/call", params: { arguments: {} } }, exec())).toMatchObject({ error: { code: -32602 } });
    expect(await handle("workspace", { jsonrpc: "2.0", id: 6, method: "tools/call", params: { name: "status", arguments: [] } }, exec())).toMatchObject({ error: { code: -32602 } });
    expect(await handle("workspace", { jsonrpc: "2.0", id: 7, method: "resources/list" }, exec())).toMatchObject({ error: { code: -32601 } });
  });
});

describe("overbridge mcp over stdio", () => {
  test("answers initialize and lists the workspace tools", async () => {
    const p = Bun.spawn({ cmd: [process.execPath, "src/cli.ts", "mcp"], stdin: "pipe", stdout: "pipe", stderr: "pipe", env: { ...process.env, OVERBRIDGE_NAME: "ws1" } });

    p.stdin.write(JSON.stringify({ jsonrpc: "2.0", id: 1, method: "initialize", params: {} }) + "\n");
    p.stdin.write(JSON.stringify({ jsonrpc: "2.0", method: "notifications/initialized" }) + "\n");
    p.stdin.write(JSON.stringify({ jsonrpc: "2.0", id: 2, method: "tools/list" }) + "\n");
    p.stdin.end();
    const lines = (await new Response(p.stdout).text()).trim().split("\n");

    expect(lines).toHaveLength(2);
    expect(lines[1]).toContain('"name":"phase"');
    expect(lines[1]).not.toContain('"name":"send"');
  });
});
