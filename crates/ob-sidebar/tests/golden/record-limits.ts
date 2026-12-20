// Records tests/golden/limits.json from the TypeScript limits rows: run it from the repo root with `TZ=Etc/GMT-5 bun run crates/ob-sidebar/tests/golden/record-limits.ts` (a zone five hours east of UTC, so the Rust side takes offsetMin 300).
import { writeFileSync } from "node:fs";
import { limitRows } from "../../../../src/limits";
import type { WorkingHours } from "../../../../src/working-hours";

if (new Date(0).getTimezoneOffset() !== -300) throw new Error("run with TZ=Etc/GMT-5");

const NOW = 1_800_000_000_000;
const secs = NOW / 1000;
const HOURS: WorkingHours = { days: ["mon", "tue", "wed", "thu", "fri"], startMin: 540, endMin: 1020, breaks: [{ startMin: 720, endMin: 780 }] };
const limit = (pct: number, resetsIn: number) => ({ pct, resetsAt: secs + resetsIn });

const LIMITS = [
  undefined,
  { at: NOW - 1_000 },
  { at: NOW - 7 * 3_600_000, fiveHour: limit(10, 3_600), weekly: limit(10, 86_400) },
  { at: NOW, fiveHour: limit(5, 17_000), weekly: limit(5, 600_000) },
  { at: NOW - 60_000, fiveHour: limit(42, 3_700), weekly: limit(62, 200_000) },
  { at: NOW, fiveHour: limit(95, 600), weekly: limit(50, 90_000) },
  { at: NOW, fiveHour: limit(70, 9_000), weekly: limit(80, 400_000) },
  { at: NOW, fiveHour: limit(30, -10), weekly: limit(30, 0) },
  { at: NOW, fiveHour: limit(100, 12_345), weekly: limit(12, 3_000) },
] as const;

const cases = LIMITS.flatMap((limits) =>
  [undefined, HOURS].flatMap((hours) =>
    [8, 14, 20, 40].map((width) => ({ limits: limits ?? null, hours: hours ?? null, width, now: NOW, rows: limitRows(limits, width, NOW, hours) })),
  ),
);

writeFileSync(new URL("./limits.json", import.meta.url), `${JSON.stringify({ offsetMin: 300, cases })}\n`);
