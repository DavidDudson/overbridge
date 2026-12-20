// Records tests/golden/agent.json from the TypeScript: run it from the repo root with `bun run crates/ob-sidebar/tests/golden/record-agent.ts`.
import { mkdirSync, mkdtempSync, rmSync, utimesSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { glyphFor, readAgentDetail } from "../../../../src/agent-state";
import { metaDir } from "../../../../src/paths";
import { NOW, next, pick } from "./record-entries";

const root = mkdtempSync(join(tmpdir(), "agent-"));
process.env.OVERBRIDGE_ROOT = root;
const agent = join(metaDir(), "agent");
mkdirSync(agent, { recursive: true });
const STATES = ["empty", "idle", "busy", "done", "bg", "waiting", "end", "nope", 5, null];
const AGES = [undefined, 0, 5_000, 599_000, 601_000, 3_600_000, 86_300_000, 86_500_000, 90_000_000_000];
const TOOLS = [undefined, "Bash", "mcp__x:y.z-1", "has space", "", "a".repeat(64), "a".repeat(65), 5, "é"];
const GOALS = [undefined, "fixing CI", "resolving feedback", "1st", "", "a".repeat(32), "a".repeat(33), "has-dash", 7];
const ACTION_AGES = [undefined, 1_000, 1_799_000, 1_801_000];
const BG = [undefined, [], [2], [3], [2, 4, 5], "x", [null, 6]];
const REASONS = [undefined, "prompt_input_exit", "other", 3];
const build = () => {
  const at = pick(AGES);
  const raw: Record<string, unknown> = { state: pick(STATES) };

  if (at !== undefined) raw.at = NOW - at;

  if (next(2) === 0) raw.since = NOW - pick([1_000, 70_000]);

  for (const [key, values] of [["tool", TOOLS], ["goal", GOALS], ["bg", BG], ["reason", REASONS]] as const) {
    const value = pick(values as readonly unknown[]);

    if (value !== undefined) raw[key] = value;
  }

  const action = pick(TOOLS);
  const actionAge = pick(ACTION_AGES);

  if (action !== undefined) raw.action = action;

  if (actionAge !== undefined) raw.actionSince = NOW - actionAge;

  return raw;
};
const cases = Array.from({ length: 400 }, (_, i) => {
  const raw = i < 6 ? [null, [], "s", 5, {}, { state: "busy" }][i] : build();
  const file = join(agent, "w.json");
  const sub = join(agent, "w.sub");
  const fresh = next(3) === 0 ? 1 + next(2) : 0;
  const old = next(4) === 0 ? 1 : 0;

  rmSync(sub, { recursive: true, force: true });
  writeFileSync(file, JSON.stringify(raw));

  if (fresh + old > 0) mkdirSync(sub);

  for (let n = 0; n < fresh + old; n++) {
    const marker = join(sub, `m${n}`);
    const when = (NOW - (n < fresh ? 1_000 : 7 * 3_600_000)) / 1000;

    writeFileSync(marker, "");
    utimesSync(marker, when, when);
  }

  const detail = readAgentDetail("w", NOW, (pid) => pid % 2 === 0) ?? null;

  return { raw, fresh, detail, glyph: glyphFor(detail?.state) };
});

rmSync(root, { recursive: true, force: true });
writeFileSync(new URL("./agent.json", import.meta.url), `${JSON.stringify({ now: NOW, cases })}\n`);
