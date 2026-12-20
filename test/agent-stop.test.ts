import { describe, expect, test } from "bun:test";
import { mkdirSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { stopLauncherProcs } from "../src/agent-supervisor";
import { metaDir } from "../src/paths";

const writeLauncher = (ws: string, l: { pid: number; child: number }) => {
  mkdirSync(join(metaDir(), "agent"), { recursive: true });
  writeFileSync(join(metaDir(), "agent", `${ws}.launcher.json`), JSON.stringify(l) + "\n");
};

describe("stopLauncherProcs", () => {
  test("signals the supervisor first, then the agent, skipping dead pids", () => {
    const ws = `stop-${process.pid}`;
    writeLauncher(ws, { pid: 11, child: 22 });
    const killed: number[] = [];
    expect(stopLauncherProcs(ws, () => true, (p) => void killed.push(p))).toEqual([11, 22]);
    expect(killed).toEqual([11, 22]);
    killed.length = 0;
    expect(stopLauncherProcs(ws, (p) => p === 22, (p) => void killed.push(p))).toEqual([22]);
  });

  test("does nothing without a launcher, and survives a kill that throws", () => {
    expect(stopLauncherProcs("no-such-ws", () => true, () => {})).toEqual([]);
    const ws = `stop2-${process.pid}`;
    writeLauncher(ws, { pid: 1, child: 2 });
    expect(stopLauncherProcs(ws, () => true, () => { throw new Error("ESRCH"); })).toEqual([1, 2]);
  });
});
