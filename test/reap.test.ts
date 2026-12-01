import { describe, expect, test } from "bun:test";
import { formatReap, reap, reapCommand, type ReapDeps, terminate } from "../src/reap";
import { lastLaunch } from "../src/live-session";
import { pidAlive } from "../src/proc";
import { agent, procInfo, ROOT, tmuxServer } from "./helpers/proc-info";

const procs = [
  tmuxServer(20, "workspaces"),
  ...agent(21, 20, "live"),
  procInfo({ pid: 50, comm: "node", env: { OVERBRIDGE_ROOT: ROOT, OVERBRIDGE_NAME: "gone" } }),
];

const deps = (o: Partial<ReapDeps> = {}): ReapDeps & { killed: number[] } => {
  const killed: number[] = [];

  return {
    procs: () => procs,
    root: ROOT,
    known: () => new Set(["live"]),
    folderExists: () => false,
    kill: (pids) => void killed.push(...pids),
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

  test("a dry run reports and kills nothing", () => {
    const d = deps({ dryRun: true });
    expect(reap(d)?.orphans).toEqual([{ ws: "gone", pids: [50] }]);
    expect(d.killed).toEqual([]);
  });

  test("unreadable state leaves orphans alone", () => {
    const d = deps({ known: () => undefined });
    expect(reap(d)).toEqual({ orphans: [] });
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
    expect(formatReap({ orphans: [] }, false)).toBe("nothing to reap");
    expect(formatReap({ orphans: [{ ws: "g", pids: [5] }] }, true)).toBe("would stop 1 process of gone workspace g (5)");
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
