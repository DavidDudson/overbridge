// Records tests/golden/links.json from the TypeScript sidebar: run it from the repo root with `bun run crates/ob-sidebar/tests/golden/record-links.ts`.
import { writeFileSync } from "node:fs";
import { checksOf, prsOf, stacksOf } from "../../../../src/sidebar";
import { next, pick } from "./record-entries";

const STATUSES = [undefined, "conflict", "failing", "pending", "blocked", "mergeable", "merged", "closed", "unknown"] as const;
const link = () => {
  const stack = Array.from({ length: next(4) }, () => 1 + next(4));
  const pr = next(5) === 0 ? undefined : { repo: pick(["a", "b"]), number: 1 + next(4), stack, draft: next(2) === 0, ...(next(2) ? { behind: next(2) === 0 } : {}), ...(next(3) ? { claimed: next(4) !== 0 } : {}) };

  return { ...(pr ? { pr } : {}), ...(pick(STATUSES) ? { status: pick(STATUSES) } : {}) };
};
const cases = Array.from({ length: 150 }, () => {
  const links = Array.from({ length: next(6) }, link);

  return { links, stacks: stacksOf({ links } as never), prs: prsOf({ links } as never) };
});
const ticket = () => ({ ws: pick(["a", "b", "c"]) });
const queues = Array.from({ length: 60 }, () => {
  const queue = next(4) === 0 ? undefined : { running: Array.from({ length: next(3) }, ticket), waiting: Array.from({ length: next(3) }, ticket) };
  const ws = pick(["a", "b", "c"]);

  return { queue: queue ?? null, ws, out: checksOf(queue as never, ws) ?? null };
});

writeFileSync(new URL("./links.json", import.meta.url), `${JSON.stringify({ cases, queues })}\n`);
