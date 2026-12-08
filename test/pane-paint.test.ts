import { describe, expect, test } from "bun:test";
import { createFaultCounter, FAULT_CAP, FAULT_WINDOW_MS, isTerminalGone } from "../src/pane-paint";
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
      recordRender({ kind: "frame", bytes: 10, rows: 1, total: 20, ok: true }, { [STATS_ENV]: file }, () => 8);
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
