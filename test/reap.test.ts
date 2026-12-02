import { describe, expect, test } from "bun:test";
import { mkdirSync, mkdtempSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { formatReap, holdsWorkspace, reap, reapCommand, type ReapDeps, stopWorkspaceProcs, terminate } from "../src/reap";
import { lastLaunch } from "../src/live-session";
import { pidAlive } from "../src/proc";
import { agent, procInfo, ROOT, tmuxServer } from "./helpers/proc-info";

const procs = [
  tmuxServer(20, "workspaces"),
  ...agent(21, 20, "live"),
  procInfo({ pid: 50, comm: "node", env: { OVERBRIDGE_ROOT: ROOT, OVERBRIDGE_NAME: "gone" } }),
];

const deps = (o: Partial<ReapDeps> = {}): ReapDeps & { killed: number[]; removed: string[] } => {
  const killed: number[] = [];
  const removed: string[] = [];

  return {
    procs: () => procs,
    root: ROOT,
    known: () => new Set(["live"]),
    holdsWorkspace: () => false,
    folderExists: () => false,
    removeFolder: (ws) => void removed.push(ws),
    kill: (pids) => void killed.push(...pids),
    removed,
    self: 999,
    dryRun: false,
    killed,
    ...o,
  };
};

describe("reap", () => {
  test("kills the gone workspace's processes", () => {
    const d = deps();
    const report = reap(d);
    expect(d.killed).toEqual([50]);
    expect(report?.orphans).toEqual([{ ws: "gone", pids: [50] }]);
  });

  test("a folder the gone workspace's process re-created does not shield it, and goes once the process is stopped", () => {
    const d = deps({ folderExists: (ws) => ws === "gone" });
    expect(reap(d)).toEqual({ orphans: [{ ws: "gone", pids: [50] }], husks: ["gone"] });
    expect(d.killed).toEqual([50]);
    expect(d.removed).toEqual(["gone"]);
  });

  test("a folder that still holds a workspace keeps its processes and its files", () => {
    const d = deps({ folderExists: () => true, holdsWorkspace: (ws) => ws === "gone" });
    expect(reap(d)).toEqual({ orphans: [], husks: [] });
    expect([d.killed, d.removed]).toEqual([[], []]);
  });

  test("a name that is not a workspace name never becomes a folder to remove", () => {
    const odd = [procInfo({ pid: 60, env: { OVERBRIDGE_ROOT: ROOT, OVERBRIDGE_NAME: "../x" } })];
    const d = deps({ procs: () => odd, folderExists: () => true });
    expect(reap(d)?.husks).toEqual([]);
    expect(d.removed).toEqual([]);
  });

  test("a dry run reports and kills nothing", () => {
    const d = deps({ dryRun: true, folderExists: () => true });
    expect(reap(d)).toEqual({ orphans: [{ ws: "gone", pids: [50] }], husks: ["gone"] });
    expect([d.killed, d.removed]).toEqual([[], []]);
  });

  test("unreadable state leaves orphans alone", () => {
    const d = deps({ known: () => undefined });
    expect(reap(d)).toEqual({ orphans: [], husks: [] });
    expect(d.killed).toEqual([]);
  });

  test("never touches the caller or its ancestors", () => {
    const d = deps({ self: 51, procs: () => [...procs, procInfo({ pid: 51, ppid: 50, env: { OVERBRIDGE_ROOT: ROOT } })] });
    reap(d);
    expect(d.killed).toEqual([]);
  });

  test("a failed process list stops nothing", () => {
    expect(reap(deps({ procs: () => undefined }))).toBeUndefined();
  });
});

describe("holdsWorkspace", () => {
  const dir = () => mkdtempSync(join(tmpdir(), "reap-"));

  test("a worktree or generated settings hold a workspace; a cache tree alone does not", () => {
    const cacheOnly = dir();
    mkdirSync(join(cacheOnly, "web", "libs", "ui", "node_modules", ".cache"), { recursive: true });
    const worktree = dir();
    mkdirSync(join(worktree, "web"));
    writeFileSync(join(worktree, "web", ".git"), "gitdir: /x\n");
    const settings = dir();
    mkdirSync(join(settings, ".claude"));
    expect([holdsWorkspace(cacheOnly), holdsWorkspace(worktree), holdsWorkspace(settings), holdsWorkspace(join(cacheOnly, "missing"))]).toEqual([false, true, true, false]);
  });
});

describe("stopWorkspaceProcs", () => {
  test("stops the workspace's processes and spares the caller's ancestry", () => {
    const killed: number[] = [];
    const list = [...procs, procInfo({ pid: 70, ppid: 50, env: { OVERBRIDGE_ROOT: ROOT } }), procInfo({ pid: 71, ppid: 50, env: { OVERBRIDGE_ROOT: ROOT } })];
    const pids = stopWorkspaceProcs("gone", { procs: () => list, root: ROOT, kill: (p) => void killed.push(...p), self: 71 });
    expect([pids, killed]).toEqual([[70], [70]]);
  });
});

describe("lastLaunch", () => {
  test("reads the session of the last line", () => {
    const log = "2026-12-01T00:00:00Z screen old create pid=1 ppid=2\n2026-12-01T01:00:00Z tmux workspaces fresh pid=3 ppid=4\n";
    expect(lastLaunch(log)).toEqual({ session: "workspaces" });
  });

  test("an empty or unknown line is no launch", () => {
    expect(lastLaunch("")).toBeUndefined();
    expect(lastLaunch("t screen s create")).toBeUndefined();
    expect(lastLaunch("t zellij s create")).toBeUndefined();
  });
});

describe("formatReap", () => {
  test("says what it stopped, or that there was nothing", () => {
    expect(formatReap({ orphans: [], husks: [] }, false)).toBe("nothing to reap");
    expect(formatReap({ orphans: [], husks: ["g"] }, false)).toBe("removed the folder of gone workspace g, which held no workspace");
    expect(formatReap({ orphans: [{ ws: "g", pids: [5] }], husks: [] }, true)).toBe("would kill 1 process of gone workspace g (5)");
  });
});

describe("reapCommand", () => {
  test("refuses an argument it does not know, before any pass", () => {
    expect(reapCommand(["--dryrun"])).toBe(2);
    expect(reapCommand(["--help"])).toBe(2);
  });
});

describe("terminate", () => {
  test("ends a process on SIGTERM, and kills one that ignores it once the grace is over", async () => {
    const polite = Bun.spawn({ cmd: ["sleep", "30"] });
    const stubborn = Bun.spawn({ cmd: ["sh", "-c", "trap '' TERM; sleep 30"] });
    await Bun.sleep(100);
    terminate([polite.pid, stubborn.pid], 300);
    await Promise.all([polite.exited, stubborn.exited]);
    expect([pidAlive(polite.pid), pidAlive(stubborn.pid)]).toEqual([false, false]);
    expect(stubborn.signalCode).toBe("SIGKILL");
  });
});
