import { afterEach, beforeEach, describe, expect, spyOn, test } from "bun:test";
import { mkdirSync, mkdtempSync, readFileSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { AgentKind } from "../src/agent-kind";
import { GUARD_DEADLINE_MS, guardArgs, guardMain, RECORD_BUDGET_MS, timedOut } from "../src/guard";
import { GUARD_TIMEOUT_SECONDS, HOOK_TIMEOUT_SECONDS, STATE_HOOK_TIMEOUT_SECONDS } from "../src/scaffold";
import { waitNotice, WAIT_NOTICE_MS } from "../src/agent-gate";
import { call } from "../src/server-net";
import type { JsonObject } from "../src/json";

const CLI = join(import.meta.dir, "..", "src", "cli.ts");
let tmp: string;
const savedRoot = process.env.OVERBRIDGE_ROOT;

beforeEach(() => {
  tmp = mkdtempSync(join(tmpdir(), "overbridge-guard-timeout-"));
  process.env.OVERBRIDGE_ROOT = tmp;
});

afterEach(() => {
  savedRoot === undefined ? delete process.env.OVERBRIDGE_ROOT : (process.env.OVERBRIDGE_ROOT = savedRoot);
  rmSync(tmp, { recursive: true, force: true });
});

describe("guardArgs", () => {
  test("reads the flags", () => {
    expect(guardArgs([])).toEqual({ agent: AgentKind.Claude, record: false });
    expect(guardArgs(["--record"])).toEqual({ agent: AgentKind.Claude, record: true });
    expect(guardArgs(["--agy"])).toEqual({ agent: AgentKind.Agy, record: false });
  });
});

describe("timedOut", () => {
  const capture = (fn: () => number) => {
    const out = spyOn(console, "log").mockImplementation(() => undefined);
    const err = spyOn(console, "error").mockImplementation(() => undefined);

    try {
      return { code: fn(), out: out.mock.calls.flat().join("\n"), err: err.mock.calls.flat().join("\n") };
    } finally {
      out.mockRestore();
      err.mockRestore();
    }
  };

  test("a Bash command is blocked: it can do anything", () => {
    const r = capture(() => timedOut(AgentKind.Claude, "Bash"));

    expect(r.code).toBe(2);
    expect(r.err).toContain("timed out");
  });

  test("a call the guard could not read is blocked", () => {
    expect(capture(() => timedOut(AgentKind.Claude, undefined)).code).toBe(2);
  });

  test("a write is blocked too: it can touch what the guard protects", () => {
    expect(capture(() => timedOut(AgentKind.Claude, "Write")).code).toBe(2);
    expect(capture(() => timedOut(AgentKind.Claude, "mcp__x__y")).code).toBe(2);
  });

  test("a tool that only reads goes ahead, with a note Claude shows", () => {
    const r = capture(() => timedOut(AgentKind.Claude, "Read"));

    expect(r.code).toBe(0);
    expect(JSON.parse(r.out).hookSpecificOutput.additionalContext).toContain("Read");
  });
});

describe("the timeouts line up", () => {
  test("the guard answers, record included, before Claude kills it, and the other hooks have room", () => {
    expect(GUARD_DEADLINE_MS + RECORD_BUDGET_MS).toBeLessThan(GUARD_TIMEOUT_SECONDS * 1000);
    expect(HOOK_TIMEOUT_SECONDS).toBeLessThan(GUARD_TIMEOUT_SECONDS);
    expect(STATE_HOOK_TIMEOUT_SECONDS).toBeGreaterThanOrEqual(HOOK_TIMEOUT_SECONDS);
  });
});

describe("guardMain deadline", () => {
  test("a payload that never arrives is blocked once the deadline passes", async () => {
    const err = spyOn(console, "error").mockImplementation(() => undefined);

    try {
      const code = await guardMain(AgentKind.Claude, { deadlineMs: 30, readStdin: () => new Promise<string>(() => undefined) });

      expect(code).toBe(2);
      expect(err.mock.calls.flat().join("\n")).toContain("timed out");
    } finally {
      err.mockRestore();
    }
  });
});

describe("overbridge guard --record", () => {
  const run = (args: string[], input: JsonObject) => {
    const p = Bun.spawnSync({
      cmd: [process.execPath, CLI, "guard", ...args],
      env: { ...process.env, OVERBRIDGE_ROOT: tmp, OVERBRIDGE_NAME: "w1", OVERBRIDGE_SELF: "true", OVERBRIDGE_NO_SERVER: "1" },
      stdin: Buffer.from(JSON.stringify(input)),
      stdout: "pipe",
      stderr: "pipe",
    });

    return { code: p.exitCode, out: p.stdout.toString(), err: p.stderr.toString() };
  };

  const readPayload = (): JsonObject => {
    mkdirSync(join(tmp, "w1"), { recursive: true });

    return { hook_event_name: "PreToolUse", tool_name: "Read", tool_use_id: "t1", tool_input: { file_path: join(tmp, "w1", "x") }, cwd: join(tmp, "w1") };
  };

  const lines = (file: string) => readFileSync(file, "utf8").trim().split("\n").map((l) => JSON.parse(l));

  test("records the call as the hook would, and its own timing, in one process", () => {
    const r = run(["--record"], readPayload());

    expect(r.code).toBe(0);
    const history = lines(join(tmp, ".overbridge", "history", "w1.jsonl"));
    expect(history).toMatchObject([{ kind: "claude", event: "PreToolUse", tool: "Read", id: "t1" }]);
    expect(history.length).toBe(1);
    expect(lines(join(tmp, ".overbridge", "hook-timing", "w1.jsonl"))).toMatchObject([{ kind: "hook", hook: "guard", event: "PreToolUse", tool: "Read", outcome: "ok" }]);
  });

  test("without --record it records nothing but its timing: the older settings also run the hook", () => {
    run([], readPayload());

    expect(() => readFileSync(join(tmp, ".overbridge", "history", "w1.jsonl"), "utf8")).toThrow();
    expect(lines(join(tmp, ".overbridge", "hook-timing", "w1.jsonl"))).toHaveLength(1);
  });

  test("a guard subcommand still reaches the CLI, not the guard: no hook timing is written", () => {
    run(["ls"], {});

    expect(() => readFileSync(join(tmp, ".overbridge", "hook-timing", "w1.jsonl"), "utf8")).toThrow();
  });
});

describe("the agent gate's wait notice", () => {
  test("says how long the subagent waited, and only a wait this long gets one", () => {
    expect(waitNotice(12_400)).toContain("12s");
    expect(WAIT_NOTICE_MS).toBeGreaterThan(0);
  });
});

describe("call", () => {
  test("gives up on a reply that trickles in, at its total deadline, and closes the socket", async () => {
    const { createServer } = await import("node:net");
    const sock = join(tmp, "t.sock");
    let closed = false;

    const server = createServer((c) => {
      c.write("HTTP/1.1 200 OK\r\ncontent-length: 1000\r\n\r\n");
      const beat = setInterval(() => c.write("x"), 30);
      c.on("close", () => {
        closed = true;
        clearInterval(beat);
      });
      c.on("error", () => undefined);
    });

    await new Promise<void>((resolve) => server.listen(sock, resolve));

    try {
      const start = Date.now();
      const reply = await call("POST", "/x", { timeoutMs: 200, sock });

      expect(reply).toBeUndefined();
      expect(Date.now() - start).toBeLessThan(900);
      await Bun.sleep(100);
      expect(closed).toBe(true);
    } finally {
      server.close();
    }
  });

  test("gives up on a server that never answers, at its timeout", async () => {
    const { createServer } = await import("node:net");
    const sock = join(tmp, "s.sock");
    const server = createServer(() => undefined);
    await new Promise<void>((resolve) => server.listen(sock, resolve));

    try {
      const start = Date.now();
      const reply = await call("POST", "/x", { timeoutMs: 100, sock });

      expect(reply).toBeUndefined();
      expect(Date.now() - start).toBeLessThan(1500);
    } finally {
      server.close();
    }
  });
});
