// Records tests/golden/poll.json from the TypeScript sidebar: run it from the repo root with `bun run crates/ob-sidebar/tests/golden/record-poll.ts`.
import { writeFileSync } from "node:fs";
import { ORCHESTRATION_TABS, orchestrationTab } from "../../../../src/orchestration";
import { Finish } from "../../../../src/finish";
import { type Entry, withCounts, withFinish, withWaitingGlyph } from "../../../../src/sidebar";
import { entry, next, pick } from "./record-entries";

const FINISHES = [undefined, Finish.Finished, Finish.Stalled] as const;
const view = (e: Entry) => ({ tab: e.tab, section: e.section, glyph: e.glyph, finish: e.finish ?? null, counts: e.counts ?? null });
const HEADLINES = [undefined, "pending.permission", "pending.question", "failure.ci", "failure.unsaved", "wait.check", "run.check", "run.busy", "rest.watching", "rest.merged", "weird.key"] as const;
const named = (): Entry => {
  const base = entry();
  const key = pick(HEADLINES);
  const e: Entry = key === undefined ? base : { ...base, card: { headline: { key, class: key.split(".")[0]!, glyph: "g", color: "grey", text: key }, chips: [], pending: [] } as never };

  return e.section === "orchestration" && next(2) ? { ...e, tab: pick(ORCHESTRATION_TABS).tab } : e;
};

const finishes = Array.from({ length: 300 }, () => {
  const e = named();
  const finish = pick(FINISHES);

  return { entry: e, finish: finish ?? null, out: view(withFinish(e, finish)) };
});
const waits = Array.from({ length: 200 }, () => {
  const e = named();

  return { entry: e, out: view(withWaitingGlyph(e)) };
});
const counts = Array.from({ length: 120 }, () => {
  const list = Array.from({ length: next(9) }, named);

  return { list, orchestrators: list.filter((e) => e.section === "orchestration" && orchestrationTab(e.tab)?.pane === undefined).map((e) => e.tab), out: withCounts(list).map(view) };
});

writeFileSync(new URL("./poll.json", import.meta.url), `${JSON.stringify({ finishes, waits, counts })}\n`);
