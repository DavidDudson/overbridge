import { describe, expect, test } from "bun:test";
import { adminName, ADMIN_ASK, adminPrompt, isAdmin } from "../src/admin";
import { startAdmin } from "../src/admin-cmd";
import { createReaper } from "../src/auto-remove";
import { targets } from "../src/cleanup-gather";
import { watchedClaims } from "../src/watch";
import type { State, WorkspaceState } from "../src/state";

describe("admin workspace", () => {
  const harness = (underAgent = false) => {
    const calls: string[] = [];

    return {
      calls,
      d: {
        underAgent,
        create: (n: string, r: string[]) => void calls.push("create " + n + " " + r.join(",")),
        mark: (n: string) => void calls.push("mark " + n),
        open: (n: string) => void calls.push("open " + n),
        now: () => new Date(0),
      },
    };
  };

  test("is named admin-<name>, marked before its tab opens", () => {
    const h = harness();

    expect(startAdmin(["start", "home", "-r", "nix-home"], h.d)).toBe("admin-home");
    expect(h.calls).toEqual(["create admin-home nix-home", "mark admin-home", "open admin-home"]);
    expect(adminName("admin-x")).toBe("admin-x");
    expect(startAdmin(["start"], harness().d)).toBe("admin-home");
  });

  test("an agent cannot start one", () => {
    const h = harness(true);

    expect(() => startAdmin(["start", "x"], h.d)).toThrow("outside Claude");
    expect(h.calls).toEqual([]);
  });

  test("usage errors start nothing", () => {
    const h = harness();

    for (const args of [[], ["stop"], ["start", "a", "b"], ["start", "-r"], ["start", "--x"]]) expect(() => startAdmin(args, h.d)).toThrow();
    expect(h.calls).toEqual([]);
  });

  test("the brief and the ask rules say what is stricter", () => {
    expect(adminPrompt()).toContain("secrets");
    expect(adminPrompt()).toContain("cannot approve");
    expect(ADMIN_ASK).toContain("Bash(git push:*)");
    expect(ADMIN_ASK).toContain("Write");
  });

  const ws = (over: Partial<WorkspaceState> = {}): WorkspaceState => ({ created: "x", repos: { app: { branch: "b", pr: 3 } }, ...over });

  test("it is not watched, reaped or listed for cleanup", () => {
    expect(isAdmin(ws({ admin: { since: "x" } }))).toBe(true);
    expect(watchedClaims(ws())).not.toEqual([]);
    expect(watchedClaims(ws({ admin: { since: "x" } }))).toEqual([]);

    const state: State = { version: 1, workspaces: { a: ws({ admin: { since: "x" } }), b: ws() } };
    expect(targets(state).map((t) => t.ws)).toEqual(["b"]);

    const removed: string[] = [];
    const reap = createReaper({ now: () => 0, endedForGood: () => true, gitClean: () => true, remove: (t) => void removed.push(t), openProposals: () => 0 });
    reap([{ tab: "adm", admin: true }, { tab: "plain" }]);

    expect(removed).toEqual(["plain"]);
  });
});
