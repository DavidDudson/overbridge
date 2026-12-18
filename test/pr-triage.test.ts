import { describe, expect, test } from "bun:test";
import { claimsOf } from "../src/pr-triage-run";
import type { Stack } from "../src/stack";
import type { WorkspaceState } from "../src/state";

const SLUG = "megaport/web-monorepo";

const workspace = (repos: WorkspaceState["repos"], over: Partial<WorkspaceState> = {}): WorkspaceState => ({ created: "2026-12-01T00:00:00Z", repos, ...over });

describe("claimsOf", () => {
  const twoLayers: Stack = { trunk: "main", layers: [{ branch: "feat/a", pr: 6 }, { branch: "feat/b", pr: 7 }] };
  const readers = { slugOf: (repo: string) => (repo === "web-monorepo" ? SLUG : undefined), stacksOf: () => [twoLayers] };

  test("a claim on one layer covers every layer of its stack", () => {
    const [only] = claimsOf({ workspaces: { ws1: workspace({ "web-monorepo": { branch: "feat/a", pr: 6 } }) } }, readers);

    expect(only).toMatchObject({ ws: "ws1", slug: SLUG, iceboxed: false });
    expect([...only!.prs].sort()).toEqual([6, 7]);
  });

  test("a removing workspace, an unregistered repo and an empty claim hold nothing", () => {
    const state = {
      workspaces: {
        gone: workspace({ "web-monorepo": { pr: 1 } }, { removing: { since: "2026-12-01T00:00:00Z", pid: process.pid } }),
        other: workspace({ elsewhere: { pr: 2 } }),
        empty: workspace({ "web-monorepo": {} }),
      },
    };

    expect(claimsOf(state, readers)).toEqual([]);
  });

  test("an unreadable stack catalog still counts the claimed PR, and an iceboxed workspace says so", () => {
    const failing = { ...readers, stacksOf: () => { throw new Error("catalog unreadable"); } };
    const [only] = claimsOf({ workspaces: { ws1: workspace({ "web-monorepo": { branch: "feat/a", pr: 6 } }, { iceboxed: { since: "2026-12-01T00:00:00Z" } }) } }, failing);

    expect([...only!.prs]).toEqual([6]);
    expect(only?.iceboxed).toBe(true);
  });
});
