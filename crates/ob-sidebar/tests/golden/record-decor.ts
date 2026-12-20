// Records tests/golden/decor.json from the TypeScript sidebar: run it from the repo root with `bun run crates/ob-sidebar/tests/golden/record-decor.ts`.
import { writeFileSync } from "node:fs";
import type { DecorRecord, DecorRow } from "../../../../src/decorators";
import { decorError } from "../../../../src/decorators";
import type { DecoratorSpec } from "../../../../src/project-config";
import { decorInput, type Entry, withDecor } from "../../../../src/sidebar";
import type { State } from "../../../../src/state";
import { entry, next, pick } from "./record-entries";

const IDS = ["rank", "oli", "zed"];
const TABS = ["t0", "t1", "t2"];
const COLORS = ["red", "green", undefined] as const;
const BRANCHES = ["feat/x", "", undefined, "fix-1"];
const withAdmin = (): Entry => ({ ...entry(), ...(next(5) === 0 ? { admin: true } : {}) });

const row = (): DecorRow => {
  const out: DecorRow = {};

  if (next(2)) out.badges = Array.from({ length: next(4) }, () => ({ text: pick(["a", "bb", "ccc"]), ...(pick(COLORS) ? { color: pick(COLORS) } : {}) })) as never;

  if (next(3) === 0) out.sort = pick([-1, 0, 2.5, 7]);

  if (next(3) === 0) out.group = pick(["alpha", "beta"]);

  return out;
};
const record = (): DecorRecord => ({ key: "k", at: 1, rows: Object.fromEntries(TABS.filter(() => next(2)).map((tab) => [tab, row()])), ...(next(4) === 0 ? { error: pick(["timed out after 10s", "bad"]) } : {}) });

const decor = Array.from({ length: 150 }, () => {
  const list = Array.from({ length: next(6) }, withAdmin);
  const claims = Object.fromEntries(TABS.filter(() => next(3)).map((tab) => [tab, Array.from({ length: next(4) }, (_, n) => ({ repo: `${pick(["r", "x", "r1"])}${pick([10, 9, 2])}-${n}`, branch: pick(BRANCHES), ...(next(2) ? { pr: 10 + n } : {}) }))]));
  const state = { version: 1, workspaces: Object.fromEntries(Object.entries(claims).map(([tab, repos]) => [tab, { repos: Object.fromEntries(repos.map((c) => [c.repo, { ...(c.branch === undefined ? {} : { branch: c.branch }), ...(c.pr === undefined ? {} : { pr: c.pr }) }])) }])) } as unknown as State;
  const ids = IDS.filter(() => next(3) !== 0);
  const specs = ids.map((id) => ({ id }) as DecoratorSpec);
  const records = Object.fromEntries(IDS.map((id) => [id, record()]));
  const map = new Map(Object.entries(records));
  const input = decorInput(list, state);
  const viewOf = (e: Entry) => ({ tab: e.tab, decor: e.decor ?? null });

  return { list, claims, ids, records, input, decorated: withDecor(list, specs, map).map(viewOf), error: decorError(specs, map) ?? null };
});

writeFileSync(new URL("./decor.json", import.meta.url), `${JSON.stringify({ decor })}\n`);
