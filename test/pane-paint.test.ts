import { describe, expect, test } from "bun:test";
import { EventEmitter } from "node:events";
import { createFaultCounter, FAULT_CAP, FAULT_WINDOW_MS, guardPane, isTerminalGone } from "../src/pane-paint";
import { recordRender, STATS_ENV } from "../src/render-stats";
import { existsSync, mkdtempSync, readFileSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";

describe("isTerminalGone", () => {
  test("EPIPE and EIO mean the terminal is gone; other errors do not", () => {
    expect(isTerminalGone(Object.assign(new Error("x"), { code: "EPIPE" }))).toBe(true);
    expect(isTerminalGone(Object.assign(new Error("x"), { code: "EIO" }))).toBe(true);
    expect(isTerminalGone(Object.assign(new Error("x"), { code: "ENOENT" }))).toBe(false);
    expect(isTerminalGone(new Error("x"))).toBe(false);
    expect(isTerminalGone("EPIPE")).toBe(false);
  });
});

describe("createFaultCounter", () => {
  test("a flood inside the window trips the cap", () => {
    const c = createFaultCounter();
    let tripped = false;

    for (let i = 0; i < FAULT_CAP; i++) tripped = c.record(1_000 + i);

    expect(tripped).toBe(true);
  });

  test("slow faults never trip it", () => {
    const c = createFaultCounter();

    for (let i = 0; i < FAULT_CAP * 3; i++) expect(c.record(i * FAULT_WINDOW_MS)).toBe(false);
  });
});

describe("recordRender", () => {
  test("appends one line per record, only when the env var names a file", () => {
    const dir = mkdtempSync(join(tmpdir(), "overbridge-render-"));
    const file = join(dir, "stats.jsonl");

    try {
      recordRender({ kind: "tmux", sub: "list-windows", ms: 3, ok: true }, {}, () => 1);
      expect(existsSync(file)).toBe(false);
      recordRender({ kind: "tmux", sub: "list-windows", ms: 3, ok: true }, { [STATS_ENV]: file }, () => 7);
      recordRender({ kind: "frame", bytes: 10, rows: 1, totalRows: 20, ok: true }, { [STATS_ENV]: file }, () => 8);
      const lines = readFileSync(file, "utf8").trim().split("\n").map((l) => JSON.parse(l));
      expect(lines).toHaveLength(2);
      expect(lines[0]).toMatchObject({ at: 7, kind: "tmux", sub: "list-windows" });
      expect(lines[1]).toMatchObject({ kind: "frame", bytes: 10 });
    } finally {
      rmSync(dir, { recursive: true, force: true });
    }
  });

  test("an unwritable file never throws", () => {
    expect(() => recordRender({ kind: "tmux", sub: "x", ms: 1, ok: true }, { [STATS_ENV]: "/nonexistent-dir/x/y" })).not.toThrow();
  });
});

describe("guardPane", () => {
  const setup = () => {
    const proc = new EventEmitter();
    const out = new EventEmitter();
    const exits: number[] = [];
    const logs: string[] = [];
    let nowMs = 1_000;
    guardPane("test", { proc, out, exit: (c) => void exits.push(c), log: (l) => void logs.push(l), now: () => nowMs });

    return { proc, out, exits, logs, tick: (ms: number) => void (nowMs += ms) };
  };

  test("a gone terminal on stdout exits 0 and logs nothing", () => {
    const { out, exits, logs } = setup();
    out.emit("error", Object.assign(new Error("write EPIPE"), { code: "EPIPE" }));
    expect(exits).toEqual([0]);
    expect(logs).toEqual([]);
  });

  test("an uncaught exception is logged and ends the pane", () => {
    const { proc, exits, logs } = setup();
    proc.emit("uncaughtException", new Error("boom"));
    expect(logs).toEqual(["uncaught: boom"]);
    expect(exits).toEqual([1]);
  });

  test("a rejection is logged and survived", () => {
    const { proc, exits, logs } = setup();
    proc.emit("unhandledRejection", new Error("late"));
    proc.emit("unhandledRejection", "plain text");
    expect(logs).toEqual(["late", "plain text"]);
    expect(exits).toEqual([]);
  });

  test("a flood of rejections inside the window exits 1", () => {
    const { proc, exits, logs, tick } = setup();

    for (let i = 0; i < FAULT_CAP; i++) {
      proc.emit("unhandledRejection", new Error("again"));
      tick(10);
    }

    expect(logs.at(-1)).toBe("too many errors, exiting");
    expect(exits).toEqual([1]);
  });
});
