import { expect, test } from "bun:test";
import { readFileSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { PROC_ENV_NAMES, parseCpuTime, parseEnvPsLine, parseGroupLine, parseInfoPsLine, parsePsLine, parseStat, withoutEnv, type ProcInfo } from "../src/proc";
import { liveHostOf, muxHostOf, orphanProcs, workspaceOwners, workspacePids } from "../src/proc-tree";
import { shortLabel, usageSnapshot, type UsageInput, type UsageSnapshot } from "../src/proc-usage";
import { agent, pane, procInfo, ROOT, tmuxServer } from "./helpers/proc-info";

/**
 * The golden fixture the Rust crate ob-proc is tested against: this file computes every expected value with the
 * TypeScript implementation, so the two cannot drift. UPDATE_GOLDEN=1 just test test/proc-golden.test.ts rewrites it.
 */
const FIXTURE = join(import.meta.dir, "../crates/ob-proc/tests/fixtures/golden.json");

type Json = null | boolean | number | string | Json[] | { [key: string]: Json };

// SAFETY: the value went through JSON.stringify, so JSON.parse yields only JSON values.
const plain = <T>(v: T): Json => JSON.parse(JSON.stringify(v ?? null)) as Json;

const statCases: [number, string][] = [
  [1, "1 (bash) S 0 1 1 0"],
  [42, "42 (a (b) c) R 7 42 42 0"],
  [9, "9 (x y) Z 3 9 9 0 -1"],
  [5, "garbage"],
  [6, "6 (open S 1"],
  [7, "7 ) x ( S 1"],
  [8, "8 (nokids) S"],
];

const parsers = {
  parseStat: statCases.map(([pid, text]) => ({ args: [pid, text], out: plain(parseStat(pid, text)) })),
  parsePsLine: [
    "  123   1 Ss   /usr/bin/tmux",
    "45 7 R+ /Applications/My App.app/Contents/MacOS/My App",
    "12 3 Z  -zsh",
    "x 1 S foo",
    "12 3 S",
    "",
  ].map((line) => ({ args: [line], out: plain(parsePsLine(line)) })),
  parseCpuTime: ["00:00:01", "1:02:03", "1-02:03:04", "05:30", "123:45.67", "0:00.50", "1-05:30", "x", "", "1:2:3:4", " 10:00 ", "-1:00", "1.5:00", "00:00:1.", "12-"].map((text) => ({
    args: [text],
    out: plain(Number.isNaN(parseCpuTime(text)) ? null : parseCpuTime(text)),
  })),
  parseGroupLine: ["  100 Ss 00:00:01", "100 Z 1:00", "100 S x", "100 S", "a S 00:01", "100 S 00:01 extra"].map((line) => ({ args: [line], out: plain(parseGroupLine(line)) })),
  parseEnvPsLine: [
    ["  10     1  0 Ss   /usr/bin/node /x/server.js OVERBRIDGE_NAME=ws-a OVERBRIDGE_ROOT=/r", "OVERBRIDGE_NAME"],
    ["10 1 -5 S bun a b OVERBRIDGE_ROOT=/my root/dir HOME=/h", "OVERBRIDGE_ROOT"],
    ["10 1 5 S bun OVERBRIDGE_NAME=", "OVERBRIDGE_NAME"],
    ["10 1 5 S bun OVERBRIDGE_NAME= X=1", "OVERBRIDGE_NAME"],
    ["10 1 5 S bun FOO=1 OVERBRIDGE_NAME=a OVERBRIDGE_NAME=b", "OVERBRIDGE_NAME"],
    ["10 1 5 S bun XOVERBRIDGE_NAME=a", "OVERBRIDGE_NAME"],
    ["10 1 x S bun", "OVERBRIDGE_NAME"],
    ["10 1 5 S", "OVERBRIDGE_NAME"],
  ].map(([line, name]) => ({ args: [line, name], out: plain(parseEnvPsLine(line!, name!)) })),
  parseInfoPsLine: [
    "  10     1  1.5  2048  01:02.50  3-04:05:06 /usr/bin/bun /x/cli.ts serve OVERBRIDGE_ROOT=/r OVERBRIDGE_NAME= PATH=/bin",
    "11 10 0.0 100 00:00.01 05:07 sleep 9",
    "12 10 0.0 100 00:00.01 59 node /a/node_modules/x/y.js OVERBRIDGE_NAME=a OVERBRIDGE_TAB=@root",
    "13 10 0.0 100 bad 59 node",
    "14 10 abc 100 00:00.01 59 node",
    "15 10 0.0 100 00:00.01 59",
    "16 10 0.0 100 00:00.01 59 sh -c echo A=1 B=2",
  ].map((line) => ({ args: [line], out: plain(parseInfoPsLine(line, PROC_ENV_NAMES)) })),
  withoutEnv: ["bun a b OVERBRIDGE_ROOT=/r", "sh -c echo A=1", "plain", "x lower=1 Y=2", ""].map((text) => ({ args: [text], out: plain(withoutEnv(text)) })),
  shortLabel: [
    "bun /x/src/cli.ts sidebar --ws a",
    "/usr/lib/node /x/node_modules/nx/dist/daemon/start.js",
    "node /a/node_modules/.bin/foo/ /b/node_modules/x/y/z.js",
    "node /node_modules/node_modules/x",
    "node a/node_modules/b/",
    "run \x07bell\x1b[31mred \x9fx",
    "x".repeat(200),
    "/p/" + "y".repeat(170) + " z",
    "emoji 😀" + "é".repeat(170),
    "",
  ].map((command) => ({ args: [command], out: plain(shortLabel(command)) })),
  muxHostOf: [
    procInfo({ pid: 5, ppid: 1, comm: "tmux", command: "tmux -f /r/.overbridge/tmux.conf start-server ; source-file /l.tmux ; attach-session -t =workspaces" }),
    procInfo({ pid: 5, ppid: 1, comm: "tmux", command: "tmux new -s main" }),
    procInfo({ pid: 5, ppid: 1, comm: "tmux", command: "tmux new-session ; attach -t late" }),
    procInfo({ pid: 5, ppid: 1, comm: "tmux", command: "tmux start-server" }),
    procInfo({ pid: 5, ppid: 1, comm: "tmux", command: "tmux renew -t x" }),
    procInfo({ pid: 5, ppid: 1, comm: "tmux", command: "tmux attach -t" }),
    procInfo({ pid: 5, ppid: 1, comm: "tmux", command: "tmux attach -t =" }),
    procInfo({ pid: 5, ppid: 1, comm: "tmux", command: "tmux attach -s =a;b" }),
    procInfo({ pid: 5, ppid: 2, comm: "tmux", command: "tmux attach -t x" }),
    procInfo({ pid: 5, ppid: 1, comm: "zsh", command: "zsh" }),
  ].map((p) => ({ args: [p], out: plain(muxHostOf(p)) })),
};

interface Sub {
  id: string;
  type: string;
  startedMs: number;
}

const subagentTable = new Map<string, Sub[]>([
  ["a", [{ id: "s1", type: "persona-x", startedMs: 1 }]],
  [
    "w3",
    [
      { id: "s2", type: "", startedMs: 5 },
      { id: "s3", type: "Explore", startedMs: 9 },
    ],
  ],
]);

const baseProcs = (): ProcInfo[] => [
  tmuxServer(20, "w"),
  pane(21, 20, "sidebar", "a"),
  ...agent(22, 20, "a"),
  procInfo({ pid: 30, ppid: 23, comm: "node", command: "node /x/node_modules/nx/dist/daemon/start.js", cpuPercent: 40, cpuSeconds: 12.5, rssKb: 200_000, env: { OVERBRIDGE_ROOT: ROOT, OVERBRIDGE_NAME: "a" } }),
  pane(24, 20, "sidebar", "@prs"),
  procInfo({ pid: 25, ppid: 20, command: "bun /x/src/cli.ts worklist" }),
  procInfo({ pid: 40, comm: "bun", command: "bun /x/src/cli.ts serve", env: { OVERBRIDGE_ROOT: ROOT, OVERBRIDGE_NAME: "" } }),
  tmuxServer(50, "w"),
  pane(51, 50, "sidebar", "a"),
  procInfo({ pid: 60, comm: "node", env: { OVERBRIDGE_ROOT: ROOT, OVERBRIDGE_NAME: "removed" } }),
  procInfo({ pid: 70, comm: "chrome", env: {} }),
  procInfo({ pid: 90, ppid: 20, comm: "claude", command: "claude", env: { OVERBRIDGE_ROOT: ROOT, OVERBRIDGE_NAME: "", OVERBRIDGE_TAB: "@root" } }),
  procInfo({ pid: 91, ppid: 90, comm: "sleep", command: "sleep 9", env: {} }),
  procInfo({ pid: 92, ppid: 22, comm: "sh", command: "sh -c sleep 9 # overbridge claude deleted", env: { OVERBRIDGE_ROOT: ROOT, OVERBRIDGE_NAME: "a" } }),
  procInfo({ pid: 93, ppid: 1, comm: "bun", command: "/opt/bin/overbridge claude w9 -- --continue", env: { OVERBRIDGE_ROOT: ROOT } }),
  procInfo({ pid: 94, ppid: 1, comm: "bun", command: "bun /x/cli.ts top --ws loose extra --ws other", env: { OVERBRIDGE_ROOT: ROOT } }),
  procInfo({ pid: 95, ppid: 1, comm: "bun", command: "overbridge claude -x", env: { OVERBRIDGE_ROOT: ROOT } }),
  procInfo({ pid: 96, ppid: 96, comm: "loop", command: "loop", env: { OVERBRIDGE_ROOT: ROOT, OVERBRIDGE_NAME: "cycle" } }),
];

/** A deterministic 300-process machine: a live tmux server with workspaces, a stray server, gone workspaces and strangers. */
function bigProcs(): ProcInfo[] {
  const procs: ProcInfo[] = [tmuxServer(1000, "w"), procInfo({ pid: 1001, comm: "bun", command: "bun /x/src/cli.ts serve", env: { OVERBRIDGE_ROOT: ROOT, OVERBRIDGE_NAME: "" } })];
  let pid = 2000;

  for (let w = 0; w < 24; w++) {
    const ws = "w" + w;
    const name = w % 6 === 5 ? "gone" + w : ws;
    const base = pid;
    procs.push(pane(pid++, 1000, "sidebar", name), pane(pid++, 1000, "top", name), ...agent(pid, 1000, name));
    const claude = pid + 1;
    pid += 2;

    for (let k = 0; k < 8; k++) {
      procs.push(procInfo({ pid, ppid: k === 0 ? claude : pid - 1, comm: k % 2 ? "node" : "bash", command: "node /x/node_modules/pkg" + k + "/dist/run.js --n " + k, cpuPercent: (w * 7 + k) % 13, cpuSeconds: w * 3.25 + k, rssKb: 1000 * (k + 1) + w, elapsedSeconds: 10 + k, env: { OVERBRIDGE_ROOT: ROOT, OVERBRIDGE_NAME: name } }));
      pid++;
    }

    procs.push(procInfo({ pid: pid++, ppid: base, comm: "git", command: "git status", env: {} }));
  }

  procs.push(tmuxServer(1500, "w"), pane(1501, 1500, "sidebar", "w1"), pane(1502, 1500, "sidebar", "w2"));

  for (let k = 0; procs.length < 300; k++) {
    procs.push(procInfo({ pid: 5000 + k, ppid: 1, comm: "chrome", command: "chrome --tab " + k, env: k % 5 === 0 ? { OVERBRIDGE_ROOT: "/other" } : {} }));
  }

  return procs;
}

const knownWs = ["a", ...Array.from({ length: 24 }, (_, i) => "w" + i)];

const usageCase = (name: string, procs: ProcInfo[], extra: Partial<UsageInput> = {}) => {
  const input: UsageInput = { procs, root: ROOT, serverPid: 40, liveHost: 20, known: new Set(knownWs), subagents: (ws) => subagentTable.get(ws) ?? [], now: 10_000, ...extra };

  return {
    name,
    input: { procs: plain(procs), root: ROOT, serverPid: plain(input.serverPid), liveHost: plain(input.liveHost), now: input.now, previous: plain(input.previous), known: knownWs.toSorted(), subagents: Object.fromEntries(subagentTable) },
    out: plain(usageSnapshot(input)),
  };
};

const treeCase = (name: string, procs: ProcInfo[], known: string[], holds: string[], keep: number[], session: string) => {
  const owners = workspaceOwners(procs);
  const ws = known[0] ?? "a";

  return {
    name,
    input: { procs: plain(procs), root: ROOT, known, holds, keep, session, ws },
    owners: plain(Object.fromEntries(owners)),
    orphans: plain(orphanProcs({ procs, root: ROOT, known: new Set(known), holdsWorkspace: (w) => holds.includes(w), keep: new Set(keep) })),
    workspacePids: plain(workspacePids({ procs, root: ROOT, ws, keep: new Set(keep) })),
    liveHost: plain(liveHostOf({ procs, root: ROOT, session })),
  };
};

function build() {
  const base = baseProcs();
  const big = bigProcs();
  const previous: UsageSnapshot = { at: 8_000, groups: [], cpuSeconds: { "30": 10, "22": 99, "23": 0 } };
  const bigBefore = usageSnapshot({ procs: big, root: ROOT, serverPid: 1001, liveHost: 1000, known: new Set(), subagents: () => [], now: 5_000 });
  const bigLater = big.map((p) => ({ ...p, cpuSeconds: p.cpuSeconds + 2.5 }));

  return {
    parsers,
    usage: [
      usageCase("existing-scenarios", base),
      usageCase("cpu-share-from-previous", base, { previous }),
      usageCase("no-live-host-no-server", base, { liveHost: undefined, serverPid: undefined }),
      usageCase("big-300", big, { serverPid: 1001, liveHost: 1000 }),
      usageCase("big-300-later", bigLater, { serverPid: 1001, liveHost: 1000, previous: bigBefore, now: 9_000 }),
    ],
    tree: [
      treeCase("existing-scenarios", base, ["a"], ["w9"], [22], "w"),
      treeCase("big-300", big, knownWs.slice(1), ["gone5"], [2000], "w"),
    ],
  };
}

test("the golden fixture matches the TypeScript implementation", () => {
  const next = JSON.stringify(build(), null, 1) + "\n";

  if (process.env["UPDATE_GOLDEN"]) {
    writeFileSync(FIXTURE, next);
  }

  expect(JSON.parse(readFileSync(FIXTURE, "utf8"))).toEqual(JSON.parse(next));
});
