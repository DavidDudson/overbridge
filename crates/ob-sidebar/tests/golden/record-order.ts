// Records tests/golden/order.json from the TypeScript sidebar: run it from the repo root with `bun run crates/ob-sidebar/tests/golden/record-order.ts`.
import { writeFileSync } from "node:fs";
import { workspaceOrder } from "../../../../src/sidebar";
import { next, NOW, pick } from "./record-entries";

const NAMES = ["ws1", "ws2", "ws10", "ws02", "alpha", "beta-3", "beta-20", "gamma", "a1b2", "a1b10", "Alpha", "ws1B", "ws1b"];
const cases = Array.from({ length: 150 }, () => {
  const names = NAMES.filter(() => next(3) !== 0);
  const order = NAMES.filter(() => next(3) === 0).sort(() => next(3) - 1);
  const records = names.map((ws) => {
    const kind = pick(["plain", "plain", "plain", "iced", "removing", "stale-removing", "review"]);
    const extra = kind === "iced" ? { iceboxed: { at: "x" } } : kind === "removing" ? { removing: { since: new Date(NOW - 1_000).toISOString() } } : kind === "stale-removing" ? { removing: { since: new Date(NOW - 36 * 3_600_000).toISOString() } } : kind === "review" ? { review: { slug: "s", pr: 1, status: "ready" } } : {};

    return { ws, kind, record: { repos: {}, ...extra } };
  });
  const state = { version: 1, workspaces: Object.fromEntries(records.map((r) => [r.ws, r.record])) };

  return { order, records: records.map((r) => ({ ws: r.ws, hidden: r.kind === "iced" || r.kind === "removing", review: r.kind === "review" })), out: workspaceOrder(order, state as never) };
});

writeFileSync(new URL("./order.json", import.meta.url), `${JSON.stringify({ cases })}\n`);
