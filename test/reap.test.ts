import { describe, expect, test } from "bun:test";
import { MuxKind } from "../src/mux";
import type { MuxHost } from "../src/proc-tree";
import { formatReap, reap, reapCommand, type ReapDeps, terminate } from "../src/reap";
import { lastLaunch } from "../src/live-session";
import { zellijListsRunning } from "../src/mux";
import { pidAlive } from "../src/proc";
import { agent, procInfo, ROOT, tmuxServer, zellijServer } from "./helpers/proc-info";

const procs = [
  tmuxServer(20, "workspaces"),
  ...agent(21, 20, "live"),
  zellijServer(10, "workspaces"),
  ...agent(11, 10, "live"),
  procInfo({ pid: 50, comm: "node", env: { OVERBRIDGE_ROOT: ROOT, OVERBRIDGE_NAME: "gone" } }),
];

const deps = (o: Partial<ReapDeps> = {}): ReapDeps & { stopped: MuxHost[]; killed: number[] } => {
  const stopped: MuxHost[] = [];
  const killed: number[] = [];

  return {
    procs: () => procs,
    root: ROOT,
    live: () => ({ kind: MuxKind.Tmux, session: "workspaces", reachable: true }),
    known: () => new Set(["live"]),
    folderExists: () => false,
    stopHost: (h) => void stopped.push(h),
    kill: (pids) => void killed.push(...pids),
    self: 999,
    dryRun: false,
    stopped,
    killed,
    ...o,
  };
};

describe("reap", () => {
  test("stops the stray session and kills the gone workspace's processes", () => {
    const d = deps();
    const report = reap(d);
    expect(d.stopped.map((h) => h.pid)).toEqual([10]);
    expect(d.killed).toEqual([50]);
    expect(report?.orphans).toEqual([{ ws: "gone", pids: [50] }]);
  });

  test("a dry run reports and stops nothing", () => {
    const d = deps({ dryRun: true });
    expect(reap(d)?.hosts.map((h) => h.pid)).toEqual([10]);
    expect(d.stopped).toEqual([]);
    expect(d.killed).toEqual([]);
  });

  test("unreadable state leaves orphans alone, and no launch leaves sessions alone", () => {
    const d = deps({ known: () => undefined, live: () => undefined });
    expect(reap(d)).toEqual({ hosts: [], orphans: [] });
    expect(d.killed).toEqual([]);
  });

  test("never touches the caller or its ancestors", () => {
    const d = deps({ self: 12 });
    reap(d);
    expect(d.stopped).toEqual([]);
  });

  test("a failed process list stops nothing", () => {
    expect(reap(deps({ procs: () => undefined }))).toBeUndefined();
  });
});

describe("lastLaunch", () => {
  test("reads the kind and session of the last line", () => {
    const log = "2026-12-01T00:00:00Z zellij workspaces create pid=1 ppid=2\n2026-12-01T01:00:00Z tmux workspaces fresh pid=3 ppid=4\n";
    expect(lastLaunch(log)).toEqual({ kind: MuxKind.Tmux, session: "workspaces" });
  });

  test("an empty or unknown line is no launch", () => {
    expect(lastLaunch("")).toBeUndefined();
    expect(lastLaunch("t screen s create")).toBeUndefined();
  });
});

describe("formatReap", () => {
  test("says what it stopped, or that there was nothing", () => {
    expect(formatReap({ hosts: [], orphans: [] }, false)).toBe("nothing to reap");
    expect(formatReap({ hosts: [{ pid: 10, kind: MuxKind.Zellij, session: "w", exe: "zellij", elapsedSeconds: 1 }], orphans: [{ ws: "g", pids: [5] }] }, true)).toBe(
      "would stop stray zellij session w (server pid 10)\nwould stop 1 process of gone workspace g (5)",
    );
  });
});

describe("zellijListsRunning", () => {
  test("a listed session is running unless zellij says it exited", () => {
    const out = "workspaces [Created 1day ago] (EXITED - attach to resurrect)\nother [Created 2h ago]\n";
    expect(zellijListsRunning(out, "other")).toBe(true);
    expect(zellijListsRunning(out, "workspaces")).toBe(false);
    expect(zellijListsRunning(out, "work")).toBe(false);
  });

  test("reads the exited marker only after the name", () => {
    expect(zellijListsRunning("work_EXITED [Created 2h ago]\n", "work_EXITED")).toBe(true);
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
