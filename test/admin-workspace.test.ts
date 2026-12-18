import { describe, expect, test } from "bun:test";
import { ADMIN_ASK, adminPrompt, isAdmin } from "../src/admin";
import { createReaper } from "../src/auto-remove";
import { watchedClaims } from "../src/watch";
import type { WorkspaceState } from "../src/state";

describe("admin workspace", () => {
  test("the brief and the ask rules say what is stricter", () => {
    expect(adminPrompt()).toContain("secrets");
    expect(adminPrompt()).toContain("cannot approve");
    expect(ADMIN_ASK).toContain("Bash(git push:*)");
    expect(ADMIN_ASK).toContain("Write");
  });

  const ws = (over: Partial<WorkspaceState> = {}): WorkspaceState => ({ created: "x", repos: { app: { branch: "b", pr: 3 } }, ...over });

  test("it is not watched or reaped", () => {
    expect(isAdmin(ws({ admin: { since: "x" } }))).toBe(true);
    expect(watchedClaims(ws())).not.toEqual([]);
    expect(watchedClaims(ws({ admin: { since: "x" } }))).toEqual([]);

    const removed: string[] = [];
    const reap = createReaper({ now: () => 0, endedForGood: () => true, gitClean: () => true, remove: (t) => void removed.push(t), openProposals: () => 0 });
    reap([{ tab: "adm", admin: true }, { tab: "plain" }]);

    expect(removed).toEqual(["plain"]);
  });
});
