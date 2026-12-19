// Records tests/golden/gather.json from the TypeScript sidebar's `gather`: run it from the repo root with `OVERBRIDGE_ROOT=$(mktemp -d) bun run crates/ob-sidebar/tests/record-gather.ts`.
import { writeFileSync } from "node:fs";
import { gather, type Model, type SidebarReaders } from "../../../src/sidebar";
import { entry, next, NOW, pick } from "./entries";

const boom = (what: string) => new Error(`boom ${what}`);
const maybeThrow = (what: string, plan: Record<string, unknown>) => {
  if (next(6) === 0) {
    plan[what] = "throws";
    throw boom(what);
  }
};
const record = () => ({ ws: pick(["w0", "w1", "w9"]), label: pick(["", "#12 fix"]), atMs: NOW - pick([0, 5_000, 125_000]), outcome: pick(["removed", "removed", "failed"]), cause: pick(["cleanup", "merged", "kill"]) });
const listOf = () => Array.from({ length: next(5) }, entry);

const cases = Array.from({ length: 120 }, () => {
  const plan: Record<string, unknown> = {};
  const calls: string[] = [];
  const last: Model = { list: listOf(), limits: next(2) ? { at: NOW } : undefined, state: { version: 1, workspaces: { w0: {} } } as never, finished: [] };
  const lastFinished = Array.from({ length: next(3) }, record);
  last.finished = lastFinished as never;
  const stateIn = { version: 1, workspaces: Object.fromEntries(["w0", "w1"].slice(0, next(3)).map((ws) => [ws, {}])), cleanups: Array.from({ length: next(5) }, record) };
  const stateFault = next(5) === 0 ? "bad state file" : undefined;
  const listed = listOf();
  const unsaved = ["t0", "t1"].filter(() => next(3) === 0);
  const reapFaults = Object.fromEntries(["t1", "t2"].filter(() => next(4) === 0).map((tab) => [tab, "cannot remove"]));
  const verdicts = Object.fromEntries(["t0", "t1", "t2"].filter(() => next(2) === 0).map((tab) => [tab, pick(["finished", "stalled"])]));
  const decorated = pick([undefined, { list: listOf() }, { list: listOf(), error: "decorator x: failed" }]);
  const limits = pick([undefined, { at: NOW }]);
  const hours = pick([undefined, { days: ["mon"], startMin: 540, endMin: 1020 }]);
  const hint = pick([undefined, "new errors"]);
  const readers: SidebarReaders = {
    tabOrder: () => {
      calls.push("tabOrder");
      maybeThrow("tabs", plan);

      return ["t0", "t1"];
    },
    keepOrchestration: () => {
      calls.push("keepOrchestration");
      maybeThrow("orchestration tabs", plan);
    },
    keepAgent: () => {
      calls.push("keepAgent");
      maybeThrow("agent pane", plan);
    },
    sweep: () => {
      calls.push("sweep");
      maybeThrow("merge sweep", plan);
    },
    watch: () => {
      calls.push("watch");
      maybeThrow("watch", plan);
    },
    finish: () => {
      calls.push("finish");
      maybeThrow("finish", plan);

      return new Map(Object.entries(verdicts)) as never;
    },
    readState: () => {
      calls.push("readState");
      maybeThrow("state", plan);

      return { state: stateIn as never, ...(stateFault ? { fault: stateFault } : {}) };
    },
    queue: () => {
      calls.push("queue");
      maybeThrow("check queue", plan);

      return undefined as never;
    },
    entries: () => {
      calls.push("entries");
      maybeThrow("workspace list", plan);

      return listed;
    },
    reap: () => {
      calls.push("reap");
      maybeThrow("auto-remove", plan);

      return { unsaved: new Set(unsaved), faults: new Map(Object.entries(reapFaults)) };
    },
    limits: () => {
      calls.push("limits");
      maybeThrow("limits", plan);

      return limits as never;
    },
    workingHours: () => {
      calls.push("workingHours");
      maybeThrow("working hours", plan);

      return hours as never;
    },
    errors: () => {
      calls.push("errors");
      maybeThrow("errors", plan);

      return hint;
    },
    decorate: () => {
      calls.push("decorate");
      maybeThrow("decorators", plan);

      return decorated;
    },
    cards: () => {
      calls.push("cards");
      maybeThrow("state cards", plan);

      return new Map();
    },
  };
  const model = gather(readers, last);

  return { last, lastFinished, stateIn, stateFault: stateFault ?? null, listed, unsaved, reapFaults, verdicts, decorated: decorated ?? null, limits: limits ?? null, hours: hours ?? null, hint: hint ?? null, plan, calls, model };
});

writeFileSync(new URL("./golden/gather.json", import.meta.url), `${JSON.stringify({ cases })}\n`);
