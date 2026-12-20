import { afterEach, beforeEach, describe, expect, test } from "bun:test";
import { mkdirSync, mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { metaDir } from "../src/paths";
import { entries } from "../src/sidebar";
import { type State } from "../src/state";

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
    mkdirSync(join(metaDir(), "phase"), { recursive: true });
    writeFileSync(join(metaDir(), "phase", "w.json"), JSON.stringify({ phase: "plan", at: 1 }));
    expect(card().fault).toBeDefined();
    expect(card().task).toBeUndefined();
  });
});

