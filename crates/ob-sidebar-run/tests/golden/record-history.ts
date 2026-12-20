// Records tests/golden/history.json from the TypeScript tab history: run it from the repo root with `bun run crates/ob-sidebar-run/tests/golden/record-history.ts`.
import { writeFileSync } from "node:fs";
import { type History, Travel, travel, visit } from "../../../../src/sidebar-history";

const tabs = ["a", "b", "c", "d", "e"];
let seed = 7;
const next = (n: number) => {
  seed = (seed * 1103515245 + 12345) % 2147483648;

  return seed % n;
};
const pick = <T>(items: readonly T[]): T => items[next(items.length)]!;
const list = (n: number) => Array.from({ length: next(n) }, () => pick(tabs));

const visits = Array.from({ length: 40 }, () => {
  const history: History = { back: list(6), forward: list(4) };
  const leaving = pick(tabs);

  return { history, leaving, out: visit(history, leaving) };
});
const long = Array.from({ length: 49 }, (_, i) => `t${i}`);
visits.push({ history: { back: long, forward: ["x"] }, leaving: "z", out: visit({ back: long, forward: ["x"] }, "z") });
visits.push({ history: { back: [...long, "t49"], forward: [] }, leaving: "z", out: visit({ back: [...long, "t49"], forward: [] }, "z") });

const travels = Array.from({ length: 120 }, () => {
  const history: History = { back: list(6), forward: list(6) };
  const way = pick([Travel.Back, Travel.Forward]);
  const here = pick(tabs);
  const open = tabs.filter(() => next(3) > 0);
  const out = travel(history, way, here, new Set(open));

  return { history, way, here, open, out: { history: out.history, target: out.target ?? null } };
});

writeFileSync(new URL("./history.json", import.meta.url), `${JSON.stringify({ visits, travels })}\n`);
