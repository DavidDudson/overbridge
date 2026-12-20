// Records tests/golden/hints.json from the TypeScript: run it from the repo root with `bun run crates/ob-sidebar/tests/golden/record-hints.ts`.
import { writeFileSync } from "node:fs";
import { idleDaysFor } from "../../../../src/icebox-suggest";
import { keptFindings, parseHeld } from "../../../../src/review-held";
import { reviewLine } from "../../../../src/sidebar";
import { NOW, next, pick } from "./record-entries";

const DAY = 86_400_000;
const idle = Array.from({ length: 200 }, () => {
  const facts = {
    idleDays: pick([undefined, 0, 1, 3, 7]),
    draftOnly: pick([undefined, true, false]),
    activityMs: Array.from({ length: next(4) }, () => pick([undefined, NOW, NOW - 2 * DAY, NOW - 3 * DAY - 5, NOW - 8 * DAY, NOW - DAY / 2])),
    now: NOW,
  };

  return { facts, days: idleDaysFor(facts) ?? null };
});
const finding = () => ({ id: next(9), severity: pick(["change-requested", "nit", "future", "bogus", 5]), keep: pick([true, false, "yes", undefined]) });
const heldText = () => {
  const raw: Record<string, unknown> = { slug: pick(["o/r", "", 5, undefined]), pr: pick([12, 0, "x", undefined]), findings: pick([[], [finding()], [finding(), finding(), finding()], "x", undefined]) };

  return pick([JSON.stringify(raw), "not json", "[]", "null", JSON.stringify({ ...raw, summary: "s" })]);
};
const lines = Array.from({ length: 200 }, () => {
  const text = heldText();
  const held = parseHeld(text);
  const status = pick(["preparing", "queued", "approved", "posted", "ready", "other"]);
  const review = { slug: "o/r", pr: 12, status } as never;

  return { text, status, counts: held ? { kept: keptFindings(held).length, total: held.findings.length } : null, line: reviewLine(review, held) };
});

writeFileSync(new URL("./hints.json", import.meta.url), `${JSON.stringify({ now: NOW, idle, lines })}\n`);
