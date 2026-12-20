import { afterEach, beforeEach, describe, expect, test } from "bun:test";
import { mkdirSync, mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import { metaDir } from "../src/paths";
import { entries } from "../src/sidebar";
import { type State } from "../src/state";
import { clearPhase, type PhaseRecord, phasePath, readPhase, writePhase } from "../src/task-status";

let tmp: string;
const saved = { root: process.env.OVERBRIDGE_ROOT, name: process.env.OVERBRIDGE_NAME };

beforeEach(() => {
  tmp = mkdtempSync(join(tmpdir(), "overbridge-task-"));
  process.env.OVERBRIDGE_ROOT = tmp;
});

afterEach(() => {
  saved.root === undefined ? delete process.env.OVERBRIDGE_ROOT : (process.env.OVERBRIDGE_ROOT = saved.root);
  saved.name === undefined ? delete process.env.OVERBRIDGE_NAME : (process.env.OVERBRIDGE_NAME = saved.name);
  rmSync(tmp, { recursive: true, force: true });
});

describe("phase store", () => {
  const raw = (ws: string, text: string) => {
    mkdirSync(dirname(phasePath(ws)), { recursive: true });
    writeFileSync(phasePath(ws), text);
  };

  test("round-trips and clears", () => {
    writePhase("w1", "implement", { n: 1, of: 2 }, 5);
    expect(readPhase("w1")).toEqual({ phase: "implement", layer: { n: 1, of: 2 }, at: 5 });
    clearPhase("w1");
    expect(readPhase("w1")).toBeUndefined();
  });
  test.each([
    ["not json", "not json"],
    ["an unknown phase", '{"phase":"bogus","at":1}'],
    ["no phase", "{}"],
  ])("junk reads as none: %s", (_name, text) => {
    raw("w", text);
    expect(readPhase("w")).toBeUndefined();
  });
  test("a bad layer is dropped, the phase kept", () => {
    for (const layer of ['{"n":"x","of":2}', '{"n":5,"of":2}', '{"n":0,"of":3}', '{"n":1.5,"of":3}']) {
      raw("w", `{"phase":"implement","layer":${layer},"at":1}`);
      expect(readPhase("w")).toEqual<PhaseRecord>({ phase: "implement", at: 1 });
    }
  });
});

describe("sidebar card", () => {
  const state = (): State => ({ version: 1, workspaces: { w: { created: "t", repos: {} } } });
  const card = () => entries([], state()).find((c) => c.tab === "w")!;
  test("a stacked card gets a glyph per layer for the group its PR reached", () => {
    const pr = (number: number, claimed: boolean) => ({ repo: "app", number, title: "t", draft: false, dir: "/x", stack: [1, 2], layer: { n: number, of: 2 }, claimed });

    const links = [
      { label: "PR #1", url: "u1", status: "mergeable", pr: pr(1, false) },
      { label: "PR #2", url: "u2", status: "pending", pr: pr(2, true) },
    ];

    mkdirSync(join(metaDir(), "top"), { recursive: true });
    writeFileSync(join(metaDir(), "top", "w.json"), JSON.stringify({ links, at: Date.now() }));
    expect(card().stacks).toEqual([{ prs: [1, 2], current: 2, reached: { 1: "●", 2: "◑" } }]);
  });
  test("a card whose cache is unreadable has a fault and no task", () => {
    mkdirSync(join(metaDir(), "top"), { recursive: true });
    writeFileSync(join(metaDir(), "top", "w.json"), "{ not json");
    writePhase("w", "plan");
    expect(card().fault).toBeDefined();
    expect(card().task).toBeUndefined();
  });
});

