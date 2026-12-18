import { describe, expect, test } from "bun:test";
import { callLines, callRows, chainTallies, failureTallies, gateTallies, outputTallies, replTally, retryTallies, patternTallies, scriptTallies } from "../src/call-stats";
import type { ClaudeRecord, HistoryRecord } from "../src/history";

let n = 0;

/** What the PostToolUse hook added to a call, and whether it failed. */
interface Result {
  post?: Partial<ClaudeRecord>;
  failed?: boolean;
}

/** A finished call: its start, its end, and what the hook added. */
function call(tool: string, start: number, end: number, pre: Partial<ClaudeRecord> = {}, { post = {}, failed = false }: Result = {}): HistoryRecord[] {
  const id = `t${n++}`;

  return [
    { kind: "claude", at: start, event: "PreToolUse", tool, id, ...pre },
    { kind: "claude", at: end, event: failed ? "PostToolUseFailure" : "PostToolUse", tool, id, ...post },
  ];
}

const prompt = (at: number): HistoryRecord => ({ kind: "claude", at, event: "UserPromptSubmit" });

const bash = (start: number, end: number, label: string, pattern?: string, result: Result = {}) => {
  const pre: Partial<ClaudeRecord> = { label };

  if (pattern) pre.pattern = pattern;

  return call("Bash", start, end, pre, result);
};

describe("gateTallies", () => {
  test("counts commit and push calls, bare or chained (a chain under each gate), and those after a passing check in the turn", () => {
    const records = [
      prompt(0),
      ...bash(1000, 3000, "overbridge check"),
      ...bash(3100, 3500, "git add", "git add -A && git commit -m S && git push"),
      ...bash(4000, 4200, "git commit", "git commit -m S"),
      prompt(10_000),
      ...bash(11_000, 12_000, "overbridge check", undefined, { failed: true }),
      ...bash(12_100, 12_600, "git commit", "git commit -m S"),
    ];

    const tallies = gateTallies(callRows("w", records));

    expect(tallies.map((t) => t.gate)).toEqual(["git commit", "git push"]);
    expect(tallies[0]).toMatchObject({ calls: 3, ms: 1100, p50: 400, p95: 500, afterCheck: 2, afterCheckMs: 600 });
    expect(tallies[1]).toMatchObject({ calls: 1, ms: 400, afterCheck: 1, afterCheckMs: 400 });
  });

  test("a call with no pattern matches by label; git commit-tree and git status do not match", () => {
    const records = [prompt(0), ...bash(0, 100, "git commit"), ...bash(200, 300, "git commit-tree", "git commit-tree S"), ...bash(400, 500, "git status")];

    expect(gateTallies(callRows("w", records)).map((t) => [t.gate, t.calls])).toEqual([["git commit", 1]]);
  });

  test("git flags between git and the subcommand still match", () => {
    expect(gateTallies(callRows("w", [prompt(0), ...bash(0, 100, "git", "git -C P push")])).map((t) => t.gate)).toEqual(["git push"]);
  });

  test("a check in another workspace, or one still running when the commit starts, does not count", () => {
    const other = callRows("x", [prompt(0), ...bash(0, 100, "overbridge check")]);
    const own = callRows("w", [prompt(0), ...bash(50, 900, "overbridge check"), ...bash(200, 400, "git commit", "git commit -m S")]);

    expect(gateTallies([...other, ...own])[0]).toMatchObject({ calls: 1, afterCheck: 0, afterCheckMs: 0 });
  });

  test("renders a row per gate", () => {
    const rows = callRows("w", [prompt(0), ...bash(0, 1000, "overbridge check"), ...bash(1100, 3100, "git commit", "git commit -m S")]);

    expect(callLines("gates", rows).at(-1)).toBe("      1    2.0s   2.0s   2.0s            1       2.0s  git commit");
  });

  test("no commit or push calls gives no rows", () => {
    expect(gateTallies(callRows("w", bash(0, 10, "rg")))).toEqual([]);
  });
});

describe("callRows", () => {
  test("pairs a start with its end and carries the fields", () => {
    const rows = callRows("w", bash(0, 500, "rg", "rg -n S P", { post: { out: 120, lines: 4 } }));

    expect(rows).toHaveLength(1);
    expect(rows[0]).toMatchObject({ ws: "w", tool: "Bash", label: "rg", pattern: "rg -n S P", start: 0, end: 500, failed: false, out: 120, lines: 4 });
  });

  test("a call still running or an end with no start is left out", () => {
    const records: HistoryRecord[] = [
      { kind: "claude", at: 1, event: "PreToolUse", tool: "Bash", id: "open" },
      { kind: "claude", at: 2, event: "PostToolUse", tool: "Bash", id: "orphan" },
    ];

    expect(callRows("w", records)).toEqual([]);
  });

  test("a Bash call inside a REPL call's span is its child", () => {
    const records = [...call("REPL", 0, 10_000), ...bash(1000, 2000, "rg"), ...bash(3000, 4000, "gh"), ...bash(11_000, 12_000, "git")];
    const rows = callRows("w", records);
    const repl = rows.find((r) => r.tool === "REPL")!;

    expect(rows.filter((r) => r.repl === repl.id).map((r) => r.label)).toEqual(["rg", "gh"]);
    expect(rows.find((r) => r.label === "git")!.repl).toBeUndefined();
  });

  test("a prompt starts a new turn", () => {
    const rows = callRows("w", [...bash(0, 1, "a"), prompt(5), ...bash(6, 7, "b")]);

    expect(rows.map((r) => r.turn)).toEqual([0, 1]);
  });
});

describe("patternTallies", () => {
  test("groups by pattern with counts, failures and REPL share; old records group by label", () => {
    const records = [
      ...call("REPL", 0, 10_000),
      ...bash(100, 200, "rg", "rg -n S P"),
      ...bash(300, 500, "rg", "rg -n S P", { failed: true }),
      ...bash(20_000, 20_100, "rg", "rg -n S P"),
      ...bash(21_000, 21_100, "sed"),
    ];

    const [rg, sed] = patternTallies(callRows("w", records));

    expect(rg).toMatchObject({ pattern: "rg -n S P", count: 3, failed: 1, inRepl: 2 });
    expect(sed).toMatchObject({ pattern: "(sed)", count: 1 });
  });
});

describe("outputTallies", () => {
  test("ranks by what came back, every tool, and skips calls with no size", () => {
    const records = [
      ...bash(0, 1, "cat", "cat P", { post: { out: 7000 } }),
      ...bash(2, 3, "cat", "cat P", { post: { out: 3500 } }),
      ...call("Read", 4, 5, {}, { post: { out: 100 } }),
      ...bash(6, 7, "ls", "ls"),
    ];

    const out = outputTallies(callRows("w", records));

    expect(out.map((t) => t.key)).toEqual(["cat P", "Read"]);
    expect(out[0]).toMatchObject({ count: 2, chars: 10_500, tokens: 3000, max: 7000 });
  });
});

describe("retryTallies", () => {
  test("says whether the next call repeated, tweaked or changed course", () => {
    const records = [
      ...bash(0, 1, "overbridge check", "overbridge check A -- nx", { failed: true }),
      ...bash(2, 3, "overbridge check", "overbridge check A -- nx"),
      prompt(10),
      ...bash(11, 12, "overbridge check", "overbridge check A -- nx run", { failed: true }),
      ...bash(13, 14, "overbridge check", "overbridge check A -- vitest"),
      prompt(20),
      ...bash(21, 22, "overbridge check", "x", { failed: true }),
      ...bash(23, 24, "git", "git status"),
      prompt(30),
      ...bash(31, 32, "overbridge check", "x", { failed: true }),
    ];

    const [t] = retryTallies(callRows("w", records));

    expect(t).toMatchObject({ label: "overbridge check", failed: 4, same: 1, tweaked: 1, other: 1, last: 1 });
  });

  test("a retry in the next turn is not counted as one", () => {
    const records = [...bash(0, 1, "a", "a", { failed: true }), prompt(5), ...bash(6, 7, "a", "a")];

    expect(retryTallies(callRows("w", records))[0]).toMatchObject({ last: 1, same: 0 });
  });
});

describe("replTally", () => {
  test("shares and the biggest REPL call", () => {
    const records = [
      ...call("REPL", 0, 10_000),
      ...bash(1, 2, "rg", "rg"),
      ...bash(3, 4, "rg", "rg"),
      ...bash(5, 6, "rg", "rg"),
      ...bash(20_000, 20_001, "git", "git status"),
    ];

    expect(replTally(callRows("w", records))).toMatchObject({ replCalls: 1, bashCalls: 4, innerBash: 3, maxInner: 3 });
  });
});

describe("chainTallies", () => {
  test("runs of the same pattern in one turn, not across a prompt or another call", () => {
    const records = [
      ...bash(0, 1, "rg", "rg P"), ...bash(2, 3, "rg", "rg P"), ...bash(4, 5, "rg", "rg P"), ...bash(6, 7, "rg", "rg P"),
      ...bash(8, 9, "ls", "ls"),
      ...bash(10, 11, "rg", "rg P"), ...bash(12, 13, "rg", "rg P"),
      prompt(20),
      ...bash(21, 22, "rg", "rg P"),
    ];

    expect(chainTallies(callRows("w", records))).toEqual([{ pattern: "rg P", runs: 1, calls: 4, max: 4, ms: 4 }]);
  });
});

describe("workspace boundaries", () => {
  test("a retry or a chain never spans two workspaces", () => {
    const a = callRows("a", bash(0, 1, "x", "x", { failed: true }));
    const b = callRows("b", [...bash(2, 3, "x", "x"), ...bash(4, 5, "x", "x"), ...bash(6, 7, "x", "x")]);

    expect(retryTallies([...a, ...b])[0]).toMatchObject({ same: 0, last: 1 });
    expect(chainTallies([...a, ...b])).toMatchObject([{ calls: 3 }]);
  });
});

describe("failureTallies", () => {
  test("by program and class; an old record is unclassified", () => {
    const records = [
      ...bash(0, 1, "overbridge item", "x", { post: { fail: "exit 1: not found" }, failed: true }),
      ...bash(2, 3, "overbridge item", "x", { post: { fail: "exit 1: not found" }, failed: true }),
      ...bash(4, 5, "git", "y", { failed: true }),
      ...bash(6, 7, "git", "y"),
    ];

    expect(failureTallies(callRows("w", records))).toEqual([
      { label: "overbridge item", fail: "exit 1: not found", count: 2 },
      { label: "git", fail: "unclassified", count: 1 },
    ]);
  });
});

describe("scriptTallies", () => {
  const py = (start: number, end: number, script: Partial<NonNullable<ClaudeRecord["script"]>> | undefined, failed = false) =>
    bash(start, end, "python3", "python3 <<H", { failed }).map((r) => (r.kind === "claude" && r.event === "PreToolUse" && script ? { ...r, script: { interp: "python3", bytes: 200, imports: [], reads: 0, writes: 0, ...script } } : r));

  test("splits JSON rewrites from JSON reads and counts the rest", () => {
    const rows = callRows("a", [
      ...py(0, 4000, { json: true, imports: ["json", "os"], reads: 2, writes: 1 }),
      ...py(5000, 5400, { json: true, imports: ["json"], reads: 1 }),
      ...py(6000, 6100, { bytes: 90, imports: ["re"], writes: 1 }, true),
      ...py(7000, 7100, undefined),
      ...py(7500, 7600, { bytes: 0 }),
      ...bash(8000, 8100, "rg", "rg P"),
    ]).concat(callRows("b", py(0, 30_000, { json: true, writes: 2 })));

    const [t] = scriptTallies(rows);

    expect(scriptTallies(rows)).toHaveLength(1);
    expect(t).toMatchObject({ interp: "python3", calls: 6, workspaces: 2, json: 3, jsonRewrites: 2, jsonReads: 1, writes: 3, unprofiled: 2, failed: 1, ms: 4000 + 400 + 100 + 100 + 100 + 30_000 });
    expect(t!.p50).toBe(400);
    expect(t!.p95).toBe(30_000);
    expect(t!.imports[0]).toEqual(["json", 2]);
  });

  test("an interpreter label with a version still counts when there is no profile", () => {
    expect(scriptTallies(callRows("a", bash(0, 10, "python3.12")))[0]).toMatchObject({ interp: "python3.12", calls: 1, unprofiled: 1 });
  });

  test("the printed row names the interpreter, its counts and its imports", () => {
    const rows = callRows("a", py(0, 400, { json: true, imports: ["json"], writes: 1 }));
    const line = callLines("scripts", rows)[2]!;

    expect(line).toContain("python3: json 1");
    expect(line.trim().startsWith("1")).toBe(true);
  });
});

describe("callLines", () => {
  test("each view prints a header and its rows, or says there is nothing", () => {
    const rows = callRows("w", [...bash(0, 1, "rg", "rg P", { post: { out: 10 } }), ...bash(2, 3, "rg", "rg P", { post: { out: 10 }, failed: true })]);

    for (const view of ["patterns", "output", "retries", "repl", "chains", "failures", "scripts", "gates"] as const) {
      expect(callLines(view, rows).length).toBeGreaterThan(1);
    }

    expect(callLines("patterns", [])).toEqual(["no calls recorded yet"]);
    expect(callLines("patterns", rows)[0]).toContain("2 of 2 calls have a pattern");
  });
});