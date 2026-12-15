// Regenerates crates/ob-history/tests/golden/perf: a seeded multi-workspace history, the usage and engine-error
// stores, the deps the views read, and the perf.json the TypeScript computePerf writes over them.
// Run: TZ=UTC bun tools/perf-golden.ts
import { rmSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { fileStore } from "../src/history";
import { computeViews, type ViewDeps } from "../src/history-report";
import { idleWorkspaces } from "../src/idle-workspaces";
import { gapMsFor, readSeries } from "../src/usage-stats";
import type { WorkspaceLinks } from "../src/stats-links";
import { asRecord, DAY, errors, HOUR, MIN, NOW, PRICES, usageStore, workspace } from "./perf-golden-gen";

export { NOW };

const out = join(import.meta.dir, "..", "crates", "ob-history", "tests", "golden", "perf");

function links(ws: string, n: number): WorkspaceLinks {
  const iso = (ms: number) => new Date(ms).toISOString();

  const value = {
    v: 1, ws, observedAt: NOW, created: iso(NOW - 6 * DAY), agent: "claude", items: [{ id: "#" + n, provider: "github", title: "item" }],
    repos: [{ repo: "overbridge", slug: "o/overbridge", branch: ws, claimedPr: n, prs: [{ number: n, url: "https://github.com/o/overbridge/pull/" + n, state: "MERGED", createdAt: iso(NOW - 5 * DAY), readyAt: iso(NOW - 5 * DAY + HOUR), firstGreenAt: iso(NOW - 4 * DAY), firstReviewAt: iso(NOW - 3 * DAY), approvedAt: iso(NOW - 2 * DAY), mergedAt: iso(NOW - 2 * DAY + HOUR), firstCommitAt: iso(NOW - 5 * DAY - HOUR), commits: 4, commitsAfterOpen: 1, lifecycleAt: NOW - DAY }] }],
  };

  // SAFETY: the object lists the fields of `WorkspaceLinks` that the views read; the remaining fields are optional.
  return value as WorkspaceLinks;
}

const WS = [
  { ws: "alpha", start: NOW - 8 * DAY, turns: 60, pr: true },
  { ws: "beta-2", start: NOW - 3 * DAY, turns: 40, pr: true },
  { ws: "gamma", start: NOW - 20 * HOUR, turns: 25, pr: false },
  { ws: "delta", start: NOW - 50 * MIN, turns: 6, pr: false },
];

rmSync(out, { recursive: true, force: true });

const history = fileStore(join(out, "meta", "history"));
const usage = fileStore(join(out, "meta", "usage-history"), 1e9);
const errs = fileStore(join(out, "meta", "engine-errors"));

for (const w of WS) for (const rec of workspace(w.ws, w.start, w.turns, w.pr)) history.append(w.ws, asRecord(rec));

for (const [key, recs] of Object.entries(usageStore())) for (const rec of recs) usage.append(key, rec);

for (const e of errors()) errs.append("@engine", e);

const linkMap = Object.fromEntries(WS.slice(0, 2).map((w, i) => [w.ws, links(w.ws, 100 + i)]));

const workingHours = { days: ["mon", "tue", "wed", "thu", "fri"], startMin: 540, endMin: 1020, breaks: [{ startMin: 720, endMin: 780 }] };

const claims = [{ ws: "alpha", created: new Date(NOW - 30 * DAY).toISOString(), paused: false }, { ws: "beta-2", created: new Date(NOW - 9 * DAY).toISOString(), paused: true }, { ws: "delta", created: new Date(NOW - 2 * HOUR).toISOString(), paused: false }];

const deps = { prices: PRICES, links: linkMap, maxParallel: 3, utcOffsetMinutes: 0, usageGapMs: gapMsFor(60), workingHours, idleDays: 7, claims, errorsKey: "@engine" };

// SAFETY: `workingHours` has the day list, minute bounds and breaks that `UsageWorkingHours` describes.
const viewDeps: ViewDeps = { prices: PRICES, links: (ws) => linkMap[ws], maxParallel: 3, hourOf: (ms) => new Date(ms).getUTCHours(), usage: { series: () => readSeries(usage), gapMs: deps.usageGapMs, workingHours: workingHours as never }, errors: () => errs.read("@engine") };

const lastTurn = (ws: string) => history.read(ws).filter((r) => r.kind === "claude" && (r.event === "Stop" || r.event === "UserPromptSubmit")).reduce<number | undefined>((m, r) => (m === undefined || r.at > m ? r.at : m), undefined);

const idle = idleWorkspaces(claims.map((c) => ({ ...c, lastTurnAt: lastTurn(c.ws) })), NOW, deps.idleDays);

const perf = { at: NOW, windows: computeViews(history, NOW, viewDeps), idle, idleDays: deps.idleDays };

writeFileSync(join(out, "deps.json"), JSON.stringify(deps, null, 2) + "\n");

writeFileSync(join(out, "perf.json"), JSON.stringify(perf));

console.log("wrote", out, Object.keys(perf.windows).join(","));
