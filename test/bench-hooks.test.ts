import { describe, expect, test } from "bun:test";
import { CORPUS, percentile, renderTable, schedule, summarize, type Row } from "../tools/bench-hooks-lib";

describe("percentile and summarize", () => {
  test.each([
    [[1, 2, 3, 4, 5, 6, 7, 8, 9, 10], 50, 5],
    [[1, 2, 3, 4, 5, 6, 7, 8, 9, 10], 95, 10],
    [[1, 2, 3, 4, 5, 6, 7, 8, 9, 10], 100, 10],
    [[7], 50, 7],
    [[7], 95, 7],
  ])("nearest rank of %j at p%d is %d", (sorted, p, want) => {
    expect(percentile(sorted, p)).toBe(want);
  });

  test("an empty sample has no percentile", () => {
    expect(percentile([], 50)).toBeNaN();
  });

  test("summarize sorts first", () => {
    expect(summarize([9, 1, 5, 3, 7])).toEqual({ n: 5, p50: 5, p95: 9, max: 9 });
  });
});

describe("schedule", () => {
  test("alternates a and b, n of each", () => {
    expect(schedule(3)).toEqual(["a", "b", "a", "b", "a", "b"]);
    expect(schedule(500).filter((arm) => arm === "a")).toHaveLength(500);
  });
});

describe("corpus", () => {
  test("covers every tool and the turn events, with unique ids", () => {
    const ids = CORPUS.map((p) => p.id);

    expect(new Set(ids).size).toBe(ids.length);
    expect(ids).toEqual(["pre-bash", "pre-read", "pre-edit", "pre-write", "pre-repl", "pre-agent", "post-bash", "user-prompt-submit", "stop", "session-start", "agent-gate"]);
  });

  test("guard payloads are PreToolUse and the rest go to the recorder, except the agent gate", () => {
    for (const p of CORPUS.filter((c) => c.command !== "agent-gate")) expect(p.command === "guard").toBe(p.input.hook_event_name === "PreToolUse");

    const gate = CORPUS.find((c) => c.command === "agent-gate");

    expect(gate?.input).toMatchObject({ hook_event_name: "PreToolUse", tool_name: "Agent" });
    expect(gate?.input.agent_id).toBeUndefined();
  });
});

describe("renderTable", () => {
  test("one row per scenario with the b-a gap", () => {
    const row: Row = { id: "stop", temp: "cold", a: { n: 500, p50: 60.04, p95: 80, max: 120.5 }, b: { n: 500, p50: 61.04, p95: 81, max: 130 } };

    expect(renderTable([row])).toBe(
      [
        "| payload | temp | n | a p50 | a p95 | a max | b p50 | b p95 | b max | b-a p50 |",
        "| --- | --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |",
        "| stop | cold | 500 | 60.0 | 80.0 | 120.5 | 61.0 | 81.0 | 130.0 | 1.0 |",
        "",
      ].join("\n"),
    );
  });
});
