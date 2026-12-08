import { afterEach, beforeEach, describe, expect, spyOn, test } from "bun:test";
import { mkdirSync, mkdtempSync, readFileSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { AgentKind } from "../src/agent-kind";
import { guardArgs, guardMain, timedOut } from "../src/guard";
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

  test("another tool goes ahead, with a note Claude shows", () => {
    const r = capture(() => timedOut(AgentKind.Claude, "Read"));

    expect(r.code).toBe(0);
    expect(JSON.parse(r.out).hookSpecificOutput.additionalContext).toContain("Read");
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

  const call_ = (): JsonObject => {
    mkdirSync(join(tmp, "w1"), { recursive: true });

    return { hook_event_name: "PreToolUse", tool_name: "Read", tool_use_id: "t1", tool_input: { file_path: join(tmp, "w1", "x") }, cwd: join(tmp, "w1") };
  };

  const lines = (file: string) => readFileSync(file, "utf8").trim().split("\n").map((l) => JSON.parse(l));

  test("records the call as the hook would, and its own timing, in one process", () => {
    const r = run(["--record"], call_());

    expect(r.code).toBe(0);
    const history = lines(join(tmp, ".overbridge", "history", "w1.jsonl"));
    expect(history).toMatchObject([{ kind: "claude", event: "PreToolUse", tool: "Read", id: "t1" }]);
    expect(history.length).toBe(1);
    expect(lines(join(tmp, ".overbridge", "hook-timing", "w1.jsonl"))).toMatchObject([{ kind: "hook", hook: "guard", event: "PreToolUse", tool: "Read", outcome: "ok" }]);
  });

  test("without --record it records nothing but its timing: the older settings also run the hook", () => {
    run([], call_());

    expect(() => readFileSync(join(tmp, ".overbridge", "history", "w1.jsonl"), "utf8")).toThrow();
    expect(lines(join(tmp, ".overbridge", "hook-timing", "w1.jsonl"))).toHaveLength(1);
  });

  test("a guard subcommand still reaches the CLI, not the guard", () => {
    const r = run(["ls"], {});

    expect(r.err + r.out).not.toContain("internal error");
  });
});

describe("the agent gate's wait notice", () => {
  test("says how long the subagent waited, and only a wait this long gets one", () => {
    expect(waitNotice(12_400)).toContain("12s");
    expect(WAIT_NOTICE_MS).toBeGreaterThan(0);
  });
});

describe("call", () => {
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
