import { describe, expect, test } from "bun:test";
import { chmodSync, existsSync, mkdirSync, mkdtempSync, readdirSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { deadTmpFiles, TMP_GRACE_MS, formatReap, holdsWorkspace, moveAside, pruneReaped, REAPED_KEEP_MS, reap, reapCommand, type ReapDeps, stopWorkspaceProcs, sweepDeadTmp, terminate } from "../src/reap";
import { metaDir, wsDir } from "../src/paths";
import { lastLaunch } from "../src/live-session";
import { pidAlive } from "../src/proc";
import { agent, procInfo, ROOT, tmuxServer } from "./helpers/proc-info";

const procs = [
  tmuxServer(20, "workspaces"),
  ...agent(21, 20, "live"),
  procInfo({ pid: 50, comm: "node", env: { OVERBRIDGE_ROOT: ROOT, OVERBRIDGE_NAME: "gone" } }),
];

const deps = (o: Partial<ReapDeps> = {}): ReapDeps & { killed: number[]; removed: string[]; calls: string[] } => {
  const killed: number[] = [];
  const removed: string[] = [];
  const calls: string[] = [];

  return {
    procs: () => procs,
    root: ROOT,
    known: () => new Set(["live"]),
    holdsWorkspace: () => false,
    folderExists: () => false,
    removeFolder: (ws) => void (removed.push(ws), calls.push(`rm:${ws}`)),
    prune: () => void calls.push("prune"),
    pending: () => [],
    setPending: (ws) => void calls.push(`pending:${ws.join(",")}`),
    kill: (pids) => void (killed.push(...pids), calls.push(...pids.map((p) => `kill:${p}`))),
    removed,
    calls,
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
    expect(reap(d)).toEqual({ orphans: [{ ws: "gone", pids: [50] }], husks: ["gone"], failed: [] });
    expect(d.calls).toEqual(["kill:50", "rm:gone", "prune", "pending:"]);
  });

  test("a folder that cannot be moved is reported and kept for the next pass, and the kills before it still are", () => {
    const d = deps({ folderExists: () => true, removeFolder: () => { throw new Error("EBUSY"); } });
    expect(reap(d)).toEqual({ orphans: [{ ws: "gone", pids: [50] }], husks: [], failed: [{ ws: "gone", error: "EBUSY" }] });
    expect(d.killed).toEqual([50]);
    expect(d.calls).toContain("pending:gone");
  });

  test("a pending folder is moved once its processes are gone, unless state lists the name again", () => {
    const quiet = deps({ procs: () => [], pending: () => ["was", "back"], known: () => new Set(["back"]), folderExists: () => true });
    expect(reap(quiet)).toEqual({ orphans: [], husks: ["was"], failed: [] });
    expect(quiet.removed).toEqual(["was"]);
  });

  test("a folder that still holds a workspace keeps its processes and its files", () => {
    const d = deps({ folderExists: () => true, holdsWorkspace: (ws) => ws === "gone" });
    expect(reap(d)).toEqual({ orphans: [], husks: [], failed: [] });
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
    expect(reap(d)).toEqual({ orphans: [{ ws: "gone", pids: [50] }], husks: ["gone"], failed: [] });
    expect([d.killed, d.removed]).toEqual([[], []]);
  });

  test("unreadable state leaves orphans alone", () => {
    const d = deps({ known: () => undefined });
    expect(reap(d)).toEqual({ orphans: [], husks: [], failed: [] });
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

  const folder = (setup: (d: string) => void) => {
    const d = dir();
    setup(d);

    return d;
  };

  test.each([
    ["a cache tree alone", false, (d: string) => mkdirSync(join(d, "web", "libs", "ui", "node_modules", ".cache"), { recursive: true })],
    ["a worktree", true, (d: string) => (mkdirSync(join(d, "web")), writeFileSync(join(d, "web", ".git"), "gitdir: /x\n"))],
    [".claude", true, (d: string) => mkdirSync(join(d, ".claude"))],
    [".agents", true, (d: string) => mkdirSync(join(d, ".agents"))],
  ])("%s: holds a workspace is %p", (_name, holds, setup) => {
    expect(holdsWorkspace(folder(setup))).toBe(holds);
  });

  test("a child whose .git cannot be checked counts as a worktree", () => {
    const d = dir();
    mkdirSync(join(d, "repo"));
    writeFileSync(join(d, "repo", ".git"), "gitdir: /x\n");
    chmodSync(join(d, "repo"), 0o000);
    expect(holdsWorkspace(d)).toBe(true);
    chmodSync(join(d, "repo"), 0o755);
  });

  test("a missing folder holds none; one that cannot be read counts as holding one", () => {
    expect(holdsWorkspace(join(dir(), "missing"))).toBe(false);
    const locked = dir();
    chmodSync(locked, 0o000);
    expect(holdsWorkspace(locked)).toBe(true);
    chmodSync(locked, 0o755);
  });
});

describe("moveAside and pruneReaped", () => {
  test("a husk moves into the reaped folder, and a prune deletes only the ones past their keep time", () => {
    const nowMs = 10 * REAPED_KEEP_MS;
    const reaped = join(metaDir(), "reaped");
    mkdirSync(join(reaped, `old-${nowMs - REAPED_KEEP_MS - 1}`), { recursive: true });
    mkdirSync(join(reaped, `recent-${nowMs - 1}`), { recursive: true });
    mkdirSync(join(wsDir("husk"), "cache"), { recursive: true });
    moveAside("husk", nowMs);
    expect(existsSync(wsDir("husk"))).toBe(false);
    expect(existsSync(join(reaped, `husk-${nowMs}`, "cache"))).toBe(true);
    pruneReaped(nowMs);
    expect(readdirSync(reaped).toSorted()).toEqual([`husk-${nowMs}`, `recent-${nowMs - 1}`]);
  });
});

describe("stopWorkspaceProcs", () => {
  test("stops the workspace's processes and spares the caller's ancestry", () => {
    const killed: number[] = [];
    const list = [...procs, procInfo({ pid: 70, ppid: 50, env: { OVERBRIDGE_ROOT: ROOT } }), procInfo({ pid: 71, ppid: 50, env: { OVERBRIDGE_ROOT: ROOT } })];
    const pids = stopWorkspaceProcs("gone", { procs: () => list, root: ROOT, kill: (p) => void killed.push(...p), self: 71 });
    expect([pids, killed]).toEqual([[70], [70]]);
  });

  test("a failed process list is reported, not read as no processes", () => {
    expect(stopWorkspaceProcs("gone", { procs: () => undefined, root: ROOT, kill: () => {}, self: 1 })).toBeUndefined();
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

describe("dead temp files", () => {
  const NOW_MS = Date.parse("2026-12-01T00:00:00.000Z");
  const old = (name: string) => ({ name, mtimeMs: NOW_MS - TMP_GRACE_MS });

  test("only an old temp file whose writer pid is gone is picked", () => {
    const alive = (pid: number) => pid === 7;
    const files = [old("ENG-1.json"), old("ENG-1.json.48479.tmp"), old("ENG-2.json.7.tmp"), old("ENG-3.json.tmp"), old("x.12.tmpl")];

    expect(deadTmpFiles(files, alive, NOW_MS)).toEqual(["ENG-1.json.48479.tmp"]);
  });

  test("a fresh temp file is kept even when its pid reads as dead, so a failed ps cannot delete a write in flight", () => {
    expect(deadTmpFiles([{ name: "ENG-1.json.48479.tmp", mtimeMs: NOW_MS - 1_000 }], () => false, NOW_MS)).toEqual([]);
  });

  test("sweepDeadTmp deletes those files and keeps the rest; a missing folder is no error", () => {
    const dir = mkdtempSync(join(tmpdir(), "reap-tmp-"));
    ["ENG-1.json", "ENG-1.json.48479.tmp", "ENG-2.json.7.tmp"].forEach((f) => writeFileSync(join(dir, f), "{}"));

    expect(sweepDeadTmp(dir, (pid) => pid === 7, Date.now() + TMP_GRACE_MS + 1_000)).toEqual(["ENG-1.json.48479.tmp"]);
    expect(sweepDeadTmp(dir, () => false)).toEqual([]);
    expect(readdirSync(dir).toSorted()).toEqual(["ENG-1.json", "ENG-2.json.7.tmp"]);
    expect(sweepDeadTmp(join(dir, "gone"))).toEqual([]);
  });
});

describe("formatReap", () => {
  test("says what it stopped, or that there was nothing", () => {
    expect(formatReap({ orphans: [], husks: [], failed: [] }, false)).toBe("nothing to reap");
    expect(formatReap({ orphans: [], husks: ["g"], failed: [] }, false)).toContain("moved the folder of gone workspace g, which held no workspace, to ");
    expect(formatReap({ orphans: [], husks: ["g"], failed: [] }, true)).toContain("would move the folder of gone workspace g");
    expect(formatReap({ orphans: [], husks: [], failed: [{ ws: "g", error: "EBUSY" }] }, false)).toBe("could not move the folder of gone workspace g: EBUSY");
    expect(formatReap({ orphans: [{ ws: "g", pids: [5] }], husks: [], failed: [] }, true)).toBe("would kill 1 process of gone workspace g (5)");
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
