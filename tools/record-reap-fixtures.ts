/**
 * Records the TypeScript reap pass (`src/reap.ts`) as golden fixtures for the Rust port (`crates/obd/src/reap.rs`): which
 * processes of gone workspaces it kills, which folders it moves aside or keeps for a retry, and which temp files of dead
 * writers it sweeps. Run: `bun tools/record-reap-fixtures.ts`. The Rust tests read `proto/fixtures/reap/cases.json`;
 * `test/reap-fixtures.test.ts` fails when it no longer matches what this code records.
 */
import { writeFileSync } from "node:fs";
import { join } from "node:path";
import type { ProcInfo } from "../src/proc";
import { deadTmpFiles, reap, type ReapDeps } from "../src/reap";

export const FIXTURE = join(import.meta.dir, "../proto/fixtures/reap/cases.json");

const ROOT = "/ws";

const proc = (pid: number, ppid: number, comm: string, env: Record<string, string> = {}): ProcInfo => ({ pid, ppid, comm, command: comm, cpuPercent: 0, cpuSeconds: 0, rssKb: 1000, elapsedSeconds: 60, env: { OVERBRIDGE_ROOT: ROOT, ...env } });

const inWs = (name: string) => ({ OVERBRIDGE_NAME: name });

const PROCS: ProcInfo[] = [
  proc(1, 0, "init", {}),
  proc(10, 1, "tmux"),
  proc(20, 10, "claude", inWs("live")),
  proc(21, 20, "node", inWs("live")),
  proc(30, 1, "node", inWs("gone")),
  proc(31, 30, "vite", inWs("gone")),
  proc(40, 1, "node", inWs("husk")),
  proc(50, 1, "node", inWs("kept")),
  proc(60, 1, "node", inWs("@root")),
  proc(70, 1, "node", inWs("../escape")),
  proc(80, 1, "node", inWs("iceboxed")),
  proc(90, 1, "node", { OVERBRIDGE_ROOT: "/elsewhere", OVERBRIDGE_NAME: "gone" }),
  proc(100, 1, "bash", inWs("gone")),
  proc(101, 100, "caller", inWs("gone")),
];

interface Scenario {
  name: string;
  known: string[] | null;
  /** Folders that exist under the root. */
  folders: string[];
  /** Folders that still hold a workspace. */
  holds: string[];
  pending: string[];
  /** Folders the move fails for, with the error. */
  moveFails: Record<string, string>;
  self: number;
  dryRun: boolean;
}

const BASE: Omit<Scenario, "name"> = { known: ["live", "iceboxed"], folders: ["gone", "husk", "kept", "iceboxed", "live"], holds: ["kept", "live", "iceboxed"], pending: [], moveFails: {}, self: 101, dryRun: false };

const scenarios = (): Scenario[] => [
  { name: "a gone workspace's processes die and its empty folder moves aside", ...BASE },
  { name: "a dry run kills and moves nothing", ...BASE, dryRun: true },
  { name: "unreadable state leaves every process alone", ...BASE, known: null, pending: ["husk"] },
  { name: "a failed move is retried next pass", ...BASE, moveFails: { gone: "EXDEV: cross-device link", husk: "EACCES" } },
  { name: "a retry whose workspace came back is dropped, one still gone is moved", ...BASE, known: ["live", "husk"], pending: ["husk", "old"], folders: ["gone", "husk", "old", "live"], holds: ["live"] },
  { name: "a retry with no process left still moves its folder", ...BASE, known: ["live"], pending: ["old"], folders: ["old", "live"], holds: ["live"], self: 1 },
  { name: "no gone workspace has nothing to do", ...BASE, known: ["live", "gone", "husk", "kept"], holds: [] },
  { name: "the caller's own tree is never killed", ...BASE, self: 31 },
  { name: "a name that is no workspace name never reaches a path", ...BASE, folders: ["../escape", "gone"], pending: ["../escape", ".hidden"] },
];

const run = (s: Scenario) => {
  const killed: number[][] = [];
  const removed: string[] = [];
  let pruned = 0;
  let pending: string[] | null = null;
  const holds = new Set(s.holds);
  const folders = new Set(s.folders);

  const deps: ReapDeps = {
    procs: () => PROCS,
    root: ROOT,
    known: () => (s.known ? new Set(s.known) : undefined),
    holdsWorkspace: (ws) => holds.has(ws),
    folderExists: (ws) => folders.has(ws),
    removeFolder: (ws) => {
      const error = s.moveFails[ws];

      if (error !== undefined) throw new Error(error);

      removed.push(ws);
    },
    prune: () => {
      pruned += 1;
    },
    pending: () => s.pending,
    setPending: (ws) => {
      pending = [...ws];
    },
    kill: (pids) => {
      killed.push([...pids]);
    },
    self: s.self,
    dryRun: s.dryRun,
  };

  const report = reap(deps);

  return { name: s.name, input: { procs: PROCS, root: ROOT, known: s.known, folders: s.folders, holds: s.holds, pending: s.pending, moveFails: s.moveFails, self: s.self, dryRun: s.dryRun }, report: report ?? null, killed, removed, pruned, pending };
};

const tmpCases = () => {
  const files = [
    { name: "alive.100.tmp", mtimeMs: 0 },
    { name: "dead.200.tmp", mtimeMs: 0 },
    { name: "fresh.200.tmp", mtimeMs: 950_000 },
    { name: "exactly.200.tmp", mtimeMs: 940_000 },
    { name: "no-pid.tmp", mtimeMs: 0 },
    { name: "dead.300.json", mtimeMs: 0 },
    { name: "a.b.400.tmp", mtimeMs: 0 },
    { name: "x.12ab.tmp", mtimeMs: 0 },
  ];

  const alive = [100];

  return { files, alive, now: 1_000_000, dead: deadTmpFiles(files, (pid) => alive.includes(pid), 1_000_000) };
};

export async function record() {
  return { reap: scenarios().map(run), tmp: tmpCases() };
}

if (import.meta.main) {
  writeFileSync(FIXTURE, JSON.stringify(await record(), null, 1) + "\n");
}
