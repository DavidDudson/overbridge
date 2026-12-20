// Records tests/golden/meters.json from the TypeScript: run it from the repo root with `bun run crates/ob-sidebar/tests/golden/record-meters.ts`.
import { mkdirSync, mkdtempSync, rmSync, utimesSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { markTooling, readTooling } from "../../../../src/agent-state";
import { readGauge, readReceipt } from "../../../../src/gauge";
import { metaDir } from "../../../../src/paths";
import { NOW, next, pick } from "./record-entries";

const root = mkdtempSync(join(tmpdir(), "meters-"));
process.env.OVERBRIDGE_ROOT = root;
const meta = metaDir();
mkdirSync(join(meta, "context"), { recursive: true });
mkdirSync(join(meta, "agent"), { recursive: true });
const AGES = [undefined, 0, 1_000, 599_000, 601_000, 3_600_000];
const PCTS = [undefined, 0, 0.4, 0.5, 49.5, 62, 62.4, 99.5, 100, 140, -5, "x", null];
const TURN_AGES = [undefined, 0, 60_000, 1_799_000, 1_801_000];
const COUNTS = [undefined, 0, 1, 3];
const context = () => {
  const raw: Record<string, unknown> = {};
  const at = pick(AGES);
  const pct = pick(PCTS);

  if (at !== undefined) raw.at = NOW - at;

  if (pct !== undefined) raw.pct = pct;

  return raw;
};
const turn = () => {
  const raw: Record<string, unknown> = {};
  const started = pick(TURN_AGES);
  const ended = pick(TURN_AGES);
  const compacted = pick(TURN_AGES);

  if (started !== undefined) raw.startedAt = NOW - started;

  if (ended !== undefined) raw.endedAt = NOW - ended;

  if (compacted !== undefined) raw.compactedAt = NOW - compacted;

  for (const key of ["edits", "errors"]) {
    const count = pick(COUNTS);

    if (count !== undefined) raw[key] = count;
  }

  return raw;
};
const cases = Array.from({ length: 300 }, (_, index) => {
  const ws = `w${index}`;
  const ctx = context();
  const summary = next(4) === 0 ? undefined : turn();

  writeFileSync(join(meta, "context", `${ws}.json`), JSON.stringify(ctx));

  if (summary) writeFileSync(join(meta, "agent", `${ws}.turn.json`), JSON.stringify(summary));

  return { context: ctx, turn: summary ?? null, gauge: readGauge(ws, NOW) ?? null, receipt: summary ? (readReceipt(ws) ?? null) : null };
});
const tooling = Array.from({ length: 40 }, (_, index) => {
  const ws = `t${index}`;
  const ages = Array.from({ length: next(4) }, () => pick([1_000, 1_799_000, 1_801_000, 7_200_000]));

  ages.forEach((age, n) => {
    markTooling(meta, ws, `m${n}`);
    const when = (NOW - age) / 1000;

    utimesSync(join(meta, "agent", `${ws}.tooling`, `m${n}`), when, when);
  });

  return { ages, running: readTooling(ws, NOW) };
});

rmSync(root, { recursive: true, force: true });
writeFileSync(new URL("./meters.json", import.meta.url), `${JSON.stringify({ now: NOW, cases, tooling })}\n`);
