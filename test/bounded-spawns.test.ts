import { describe, expect, test } from "bun:test";
import { readdirSync, readFileSync } from "node:fs";
import { join } from "node:path";

/** A spawn call: Bun.spawn, Bun.spawnSync, spawnSync, execFileSync, execSync, execFile. */
const SPAWN = /\b(?:Bun\.spawnSync|Bun\.spawn|spawnSync|execFileSync|execSync|execFile)\(/;

/** What bounds a call: a `timeout` option, a `setTimeout` kill, or the shared helper (`src/bounded.ts`) within the next lines. */
const BOUND = /\btimeout\b|\bbounded\(|\bwatchdog\(|\btimeoutMs\(|killSignal|setTimeout\(/;

const WINDOW = 12;

/**
 * Spawns that may stay unbounded, per file: interactive children (a pager, an editor, the agent itself), launchers that
 * detach and are not awaited, and one-shot user commands. A periodic job, a `gh` or `git` read or a server-side child is
 * never one of them: bound it with `bounded`/`watchdog` from `src/bounded.ts` (limits from `src/timeouts.ts`).
 * The count may only go down: lower it when a spawn here gets a limit.
 */
const ALLOWED = new Map(Object.entries({
  "src/agent-hook.ts": 1,
  "src/apps.ts": 3,
  "src/check-queue.ts": 1,
  "src/child.ts": 1,
  "src/commands.ts": 3,
  "src/git-hook.ts": 3,
  "src/hooks.ts": 1,
  "src/main.ts": 1,
  "src/mcp.ts": 1,
  "src/panes.ts": 8,
  "src/pressure-run.ts": 1,
  "src/prlist-run.ts": 1,
  "src/proposal-cmd.ts": 2,
  "src/remove.ts": 1,
  "src/request-run.ts": 1,
  "src/server-net.ts": 1,
  "src/server-watchdog-worker.ts": 1,
  "src/shell.ts": 1,
  "src/top-run.ts": 2,
  "src/util.ts": 1,
}));

const filesUnder = (dir: string): string[] => readdirSync(dir, { withFileTypes: true }).flatMap((e) => (e.isDirectory() ? filesUnder(join(dir, e.name)) : e.name.endsWith(".ts") ? [join(dir, e.name)] : []));

/** Per file, the spawn calls with nothing in the next `WINDOW` lines that bounds them. */
export function unboundedSpawns(files: Record<string, string>): Map<string, number> {
  const out = new Map<string, number>();

  for (const [name, text] of Object.entries(files)) {
    const lines = text.split("\n");

    lines.forEach((line, i) => {
      if (!SPAWN.test(line) || /^\s*(?:\/\/|\*|\/\*)/.test(line)) return;

      if (!BOUND.test(lines.slice(i, i + WINDOW).join("\n"))) out.set(name, (out.get(name) ?? 0) + 1);
    });
  }

  return out;
}

describe("unboundedSpawns", () => {
  test("a bare spawn counts, a timeout option or the helper bounds it", () => {
    const found = unboundedSpawns({
      "a.ts": 'const p = Bun.spawn({ cmd: ["x"] });\nawait p.exited;',
      "b.ts": 'const r = Bun.spawnSync({ cmd: ["x"], timeout: 5000 });',
      "c.ts": 'const p = Bun.spawn(["x"]);\nreturn bounded(p, 1000);',
      "d.ts": '// Bun.spawn({ cmd }) in a comment\n * spawnSync(',
    });

    expect([...found]).toEqual([["a.ts", 1]]);
  });
});

describe("every spawn in src has a limit", () => {
  const sources = Object.fromEntries(filesUnder("src").map((f) => [f, readFileSync(f, "utf8")]));
  const found = unboundedSpawns(sources);

  test("no file has more unbounded spawns than its allowance", () => {
    const over = [...found].flatMap(([file, n]) => (n > (ALLOWED.get(file) ?? 0) ? [`${file}: ${n} unbounded (allowed ${ALLOWED.get(file) ?? 0})`] : []));

    expect(over, "bound the new spawn with bounded()/watchdog() from src/bounded.ts or a timeout option; see test/bounded-spawns.test.ts").toEqual([]);
  });

  test("the allowance is not higher than what is there", () => {
    const stale = [...ALLOWED].flatMap(([file, n]) => (n > (found.get(file) ?? 0) ? [`${file}: allows ${n}, has ${found.get(file) ?? 0}`] : []));

    expect(stale, "lower the allowance in test/bounded-spawns.test.ts").toEqual([]);
  });
});
