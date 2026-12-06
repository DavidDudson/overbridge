import { describe, expect, test } from "bun:test";
import { parseWorktrees, psRows, worktreesFor } from "../src/ps-view";
import { agent, ROOT, procInfo, tmuxServer } from "./helpers/proc-info";

describe("psRows", () => {
  const procs = [
    tmuxServer(1000, "w"),
    ...agent(1002, 1000, "a"),
    ...agent(1010, 1000, "b"),
    procInfo({ pid: 1020, ppid: 1, comm: "x", command: "x", env: { OVERBRIDGE_ROOT: "/other", OVERBRIDGE_NAME: "a" } }),
  ];

  test("an agent sees its own workspace only, the orchestrator sees all", () => {
    expect(new Set(psRows(procs, ROOT, "a").map((r) => r.ws))).toEqual(new Set(["a"]));
    expect(new Set(psRows(procs, ROOT).map((r) => r.ws))).toEqual(new Set(["a", "b"]));
  });

  test("another root's processes are left out", () => {
    expect(psRows(procs, ROOT).some((r) => r.pid === 1020)).toBe(false);
  });

  test("a long command line is cut", () => {
    const long = [procInfo({ pid: 5, ppid: 1, comm: "x", command: "x".repeat(500), env: { OVERBRIDGE_ROOT: ROOT, OVERBRIDGE_NAME: "a" } })];

    expect(psRows(long, ROOT)[0]!.command).toHaveLength(160);
  });
});

describe("worktrees", () => {
  const text = "worktree /r/.bare/x.git\nbare\n\nworktree /r/ws1/x\nHEAD abcdef1234\nbranch refs/heads/feat/a\n\nworktree /r/ws2/x\nHEAD 1234567890\ndetached\nlocked reason\nprunable gone\n";

  test("parses branch, detached, locked and prunable, and skips the bare repo", () => {
    expect(parseWorktrees("x", text)).toEqual([
      { repo: "x", path: "/r/ws1/x", branch: "feat/a", head: "abcdef1", detached: false, locked: false, prunable: false },
      { repo: "x", path: "/r/ws2/x", branch: undefined, head: "1234567", detached: true, locked: true, prunable: true },
    ]);
  });

  test("a workspace sees its own folder only", () => {
    const rows = parseWorktrees("x", text);

    expect(worktreesFor(rows, "/r/ws1").map((r) => r.path)).toEqual(["/r/ws1/x"]);
    expect(worktreesFor(rows, "/r/ws").length).toBe(0);
    expect(worktreesFor(rows).length).toBe(2);
  });
});
