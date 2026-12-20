// Records tests/golden/sidecars.json from the TypeScript: run it from the repo root with `bun run crates/ob-sidebar/tests/golden/record-sidecars.ts`.
import { mkdirSync, mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { readBatch } from "../../../../src/change-proposal-store";
import { isOpen, Status } from "../../../../src/change-proposal";
import { readPriorityReportCached } from "../../../../src/cpu-priority";
import { readAsleepCached } from "../../../../src/pressure-state";
import { next, pick } from "./record-entries";

const root = mkdtempSync(join(tmpdir(), "sidecars-"));
const file = (name: string) => join(root, name);
const priority = () => (next(3) > 0 ? { class: "a", nice: 0, background: true, procs: 1, stuck: pick([0, 2]), backgroundPids: [] } : { class: pick(["a", 5]), nice: pick([0, "x"]), background: pick([true, 1]), procs: pick([1, null]), stuck: pick([0, 0, 2, "1"]), backgroundPids: pick([[], [1], [1, "x"], "x"]) });
const reports = Array.from({ length: 80 }, (_, index) => {
  const raw = pick([{ at: 5, workspaces: { a: priority(), b: priority(), c: priority() } }, { at: "5", workspaces: { a: priority() } }, { at: 5, workspaces: [] }, { at: 5 }, [], null, "x", { at: 5, workspaces: { a: 1, b: priority() } }]);

  writeFileSync(file(`p${index}.json`), JSON.stringify(raw));

  return { raw, stuck: Object.entries(readPriorityReportCached(file(`p${index}.json`)).workspaces).filter(([, w]) => w.stuck).map(([ws]) => ws).toSorted() };
});
const sleeper = () => pick([{ ws: "a", pids: [2] }, { ws: "b", pids: "x" }, { ws: 5, pids: [] }, { ws: "c" }, "x", null, { ws: "d", pids: [], label: 3 }]);
const sleeping = Array.from({ length: 60 }, (_, index) => {
  const raw = pick([{ asleep: [sleeper(), sleeper(), sleeper()] }, { asleep: "x" }, { asleep: [] }, {}, [], null, { asleep: [sleeper()] }]);

  writeFileSync(file(`s${index}.json`), JSON.stringify(raw));

  return { raw, asleep: [...readAsleepCached(file(`s${index}.json`))].toSorted() };
});
const proposal = () => ({ id: pick([1, "x"]), dir: "d", file: pick(["f", 3]), kind: pick(["rules", "docs", "bogus", "code"]), why: "w", diff: "x", status: pick(["pending", "pending", "changed", "approved", "bogus"]), rev: pick([1, null]), applied: false });
const metaDir = join(root, "meta");
mkdirSync(join(metaDir, "propose"), { recursive: true });
const batches = Array.from({ length: 100 }, (_, index) => {
  const raw = pick([{ v: 1, nextId: 3, proposals: Array.from({ length: next(5) }, proposal) }, { v: 2, proposals: [proposal()] }, { v: 1 }, { v: 1, proposals: "x" }, [], null]);

  writeFileSync(join(metaDir, "propose", `w${index}.json`), JSON.stringify(raw));

  return { raw, pending: readBatch(metaDir, `w${index}`).proposals.filter((p) => p.status === Status.Pending).length, open: readBatch(metaDir, `w${index}`).proposals.filter(isOpen).length };
});

rmSync(root, { recursive: true, force: true });
writeFileSync(new URL("./sidecars.json", import.meta.url), `${JSON.stringify({ reports, sleeping, batches })}\n`);
