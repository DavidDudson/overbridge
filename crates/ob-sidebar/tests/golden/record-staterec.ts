// Records tests/golden/staterec.json from the TypeScript: run it from the repo root with `bun run crates/ob-sidebar/tests/golden/record-staterec.ts`.
import { writeFileSync } from "node:fs";
import { workspaceFault } from "../../../../src/state";
import { pick } from "./record-entries";

const ISO = "2026-12-20T01:02:03.456Z";
const WHOLE: unknown[] = [undefined, null, "w", 1, true, [], {}, { repos: [] }, { repos: null }, { repos: "x" }];
const FIELDS: [string, unknown[]][] = [
  ["repos", [{}, { app: { branch: "b" } }, [], null, "s", 3]],
  ["removing", [{ since: ISO }, { since: ISO, pid: 4 }, { since: "garbage" }, { since: "" }, {}, { since: 5 }, [], null, "s", { since: "2026-13-45" }, { since: "2026-12-20" }]],
  ["removeError", ["boom", "", 5, null, {}, []]],
  ["removeErrorAt", [ISO, "2026-12-20", "nope", 5, null, "2026-12-20T25:00:00Z", "2026-12-20T10:00:00+05:30"]],
  ["removeFailures", [0, 3, -1, 1.5, "2", null, 2.0]],
  ["removalBlocked", ["merged-unsaved", "other", 5, null, ""]],
  ["cleanup", [{ reason: "r", at: ISO, heads: {} }, { reason: "r", at: ISO }, { reason: 1, at: ISO, heads: {} }, [], null, "s", {}]],
  ["localReview", [{ summary: "s", at: ISO, heads: {} }, { summary: "s", at: ISO, heads: {}, risks: [] }, { summary: "s", at: ISO, heads: {}, risks: [{ repo: "r", file: "f", why: "w" }] }, { summary: "s", at: ISO, heads: {}, risks: [{ repo: "r", file: "f", why: "w", lines: [1, 3] }] }, { summary: "s", at: ISO, heads: {}, risks: [{ repo: "r", file: "f", why: "w", lines: [3, 1] }] }, { summary: "s", at: ISO, heads: {}, risks: [{ repo: "r", file: "f", why: "w", lines: [0, 2] }] }, { summary: "s", at: ISO, heads: {}, risks: [{ repo: "r", file: "f", why: "w", lines: [1.5, 2] }] }, { summary: "s", at: ISO, heads: {}, risks: [{ repo: "r", file: "f", why: 3 }] }, { summary: "s", at: ISO, heads: {}, risks: {} }, { summary: "s", at: ISO, heads: {}, risks: [1] }, { summary: "s" }, [], null]],
  ["agent", ["claude", "agy", "codex", 5, null, false]],
  ["launch", [{ env: {}, args: [] }, { env: { A_1: "x" }, args: ["--x"] }, { env: { "1A": "x" }, args: [] }, { env: { OVERBRIDGE_X: "x" }, args: [] }, { env: { A: 1 }, args: [] }, { env: {}, args: [1] }, { env: {} }, { args: [] }, [], null, "s", { env: { "a-b": "x" }, args: [] }]],
];
const record = () => ({ repos: {} }) as Record<string, unknown>;
const cases = [
  ...WHOLE.map((raw) => ({ raw })),
  { raw: record() },
  ...FIELDS.flatMap(([field, values]) => values.map((value) => ({ raw: { ...record(), [field]: value } }))),
  ...Array.from({ length: 150 }, () => {
    const raw = record();

    for (const [field, values] of [pick(FIELDS), pick(FIELDS)]) raw[field] = pick(values);

    return { raw };
  }),
].map(({ raw }) => ({ raw: raw ?? null, missing: raw === undefined, fault: workspaceFault(raw as never) ?? null }));

writeFileSync(new URL("./staterec.json", import.meta.url), `${JSON.stringify({ cases })}\n`);
