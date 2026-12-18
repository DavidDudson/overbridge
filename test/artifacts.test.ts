import { afterEach, beforeEach, describe, expect, test } from "bun:test";
import { mkdirSync, mkdtempSync, rmSync, utimesSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { type ArtifactDeps, ArtifactKind, artifactText, findArtifact, kindOfName, kindOfRegistered, registerArtifact, scanWorkspace, titleOf } from "../src/artifacts";
import { lsLines } from "../src/artifacts-cmd";
import { renderMarkdown, viewStep, wrapText } from "../src/artifacts-view";
import type { CheckRecord } from "../src/history";

let dir: string;

const deps = (checks: CheckRecord[] = []): ArtifactDeps => ({
  handoffDir: () => join(dir, "handoffs"),
  planDirs: () => [join(dir, "plans")],
  tmpDir: () => join(dir, "tmp"),
  registeredDir: () => join(dir, "reg"),
  checks: () => checks,
  workspaces: () => ["w"],
});

const put = (rel: string, text: string, at: number) => {
  const file = join(dir, rel);
  mkdirSync(join(file, ".."), { recursive: true });
  writeFileSync(file, text);
  utimesSync(file, at / 1000, at / 1000);
};

beforeEach(() => {
  dir = mkdtempSync(join(tmpdir(), "artifacts-"));
});

afterEach(() => rmSync(dir, { recursive: true, force: true }));

describe("titleOf", () => {
  test("first heading, else first line, else fallback", () => {
    expect(titleOf("intro\n# The plan\n", "f")).toBe("The plan");
    expect(titleOf("\n\nplain words\nmore", "f")).toBe("plain words");
    expect(titleOf("", "f.md")).toBe("f.md");
  });
});

describe("kinds", () => {
  test("names map to kinds", () => {
    expect(kindOfName("my-test-plan.md")).toBe(ArtifactKind.TestPlan);
    expect(kindOfName("handoff-x.md")).toBe(ArtifactKind.Handoff);
    expect(kindOfName("notes.md")).toBe(ArtifactKind.Scratch);
    expect(kindOfRegistered("123~test-plan-foo.md")).toBe(ArtifactKind.TestPlan);
    expect(kindOfRegistered("123~plan-foo.md")).toBe(ArtifactKind.Plan);
    expect(kindOfRegistered("123~pr-body-x.md")).toBe(ArtifactKind.PrBody);
  });
});

describe("scanWorkspace", () => {
  test("collects every source, newest first, with kind, title and source", () => {
    put("handoffs/20261101-1000-manual.md", "# Handoff one\n", 1000);
    put("plans/steady-plan.md", "# Add widgets\n\nsteps", 3000);
    put("tmp/notes.md", "scratch notes", 2000);
    put("tmp/ignored.json", "{}", 2500);
    put("tmp/review-abc/plan.json", "{}", 100);
    put("tmp/review-abc/aggregate.json", JSON.stringify({ findings: [{}, {}], table: "t", notes: [] }), 4000);
    const check: CheckRecord = { kind: "check", at: 5000, repo: "r", command: "vitest run", cls: "test", queuedMs: 1000, runMs: 2000, exit: 1 };
    const list = scanWorkspace("w", deps([check]));

    expect(list.map((a) => [a.kind, a.source, a.title])).toEqual([
      ["check", "check", "vitest run · failed (exit 1)"],
      ["review", "mob-review", "mob-review report · 2 findings"],
      ["plan", "plan mode", "Add widgets"],
      ["scratch", "tmp", "scratch notes"],
      ["handoff", "handoff", "Handoff one"],
    ]);
  });

  test("a missing folder is empty, not an error", () => {
    expect(scanWorkspace("w", deps())).toEqual([]);
  });

  test("a tmp folder without plan.json is not a review", () => {
    put("tmp/other/aggregate.json", "{}", 1000);
    expect(scanWorkspace("w", deps())).toEqual([]);
  });
});

describe("review and checks", () => {
  test("a review artifact reads as a report; a broken one falls back to raw text", () => {
    put("tmp/r1/plan.json", "{}", 100);
    put("tmp/r1/aggregate.json", JSON.stringify({ findings: [{ severity: "nit", summary: "S", file: "a.ts", line: 3, persona: "p", category: "c", detail: "D", suggestion: "fix" }], table: "TABLE", notes: ["n1"] }), 2000);
    put("tmp/r2/plan.json", "{}", 100);
    put("tmp/r2/aggregate.json", "not json", 1000);
    const [one, two] = scanWorkspace("w", deps());

    expect(one!.title).toBe("mob-review report · 1 finding");
    expect(artifactText(one!)).toContain("## [nit] S\na.ts:3 · p · c\n\nD\n\nSuggestion: fix");
    expect(two!.title).toBe("mob-review report");
    expect(artifactText(two!)).toBe("not json");
  });

  test("only the newest ten check runs list, with passed, stopped and failed titles", () => {
    const run = (at: number, exit: number, killed?: true): CheckRecord => {
      const record: CheckRecord = { kind: "check", at, repo: "r", command: "lint", cls: "lint", queuedMs: 0, runMs: 1000, exit };

      if (killed) record.killed = killed;

      return record;
    };

    const checks = [...Array.from({ length: 11 }, (_, i) => run(1000 + i, 0)), run(9000, 1), run(9001, 0, true)];
    const list = scanWorkspace("w", deps(checks));

    expect(list).toHaveLength(10);
    expect(list.map((a) => a.title).slice(0, 3)).toEqual(["lint · stopped", "lint · failed (exit 1)", "lint · passed"]);
  });
});

describe("terminal safety", () => {
  test("escape sequences in text never reach the rendered lines or the title", () => {
    const evil = "# T\x1b]52;c;abc\x07itle\nbody \x1b[2J here";

    expect(titleOf(evil, "f")).toBe("T]52;c;abcitle");
    expect(renderMarkdown(evil, 40).join("\n")).not.toContain("\x1b[2J");
    expect(renderMarkdown(evil, 40).join("\n")).not.toContain("\x1b]");
  });
});

describe("registerArtifact", () => {
  test("registered content shows up with its kind and a heading from the title", () => {
    const file = registerArtifact("w", { kind: ArtifactKind.PrBody, title: "feat: widgets", text: "body text" }, 7000, deps());
    const [a] = scanWorkspace("w", deps());

    expect(a).toMatchObject({ kind: "pr-body", source: "registered", title: "feat: widgets", path: file });
    expect(artifactText(a!)).toBe("# feat: widgets\n\nbody text\n");
  });

  test("keeps an existing heading", () => {
    registerArtifact("w", { kind: ArtifactKind.TestPlan, title: "x", text: "# Mine\n- a" }, 7000, deps());
    expect(scanWorkspace("w", deps())[0]?.title).toBe("Mine");
  });
});

describe("findArtifact", () => {
  test("by ws:id, bare id or id prefix; ambiguity finds nothing", () => {
    put("tmp/a.md", "a", 1000);
    const [a] = scanWorkspace("w", deps());

    expect(findArtifact(`w:${a!.id}`, [a!])).toBe(a);
    expect(findArtifact(a!.id.slice(0, 4), [a!])).toBe(a);
    expect(findArtifact(a!.id.slice(0, 4), [a!, { ...a!, ws: "x" }])).toBeUndefined();
  });
});

describe("ls", () => {
  test("rows carry the id, age, kind, source and title", () => {
    put("tmp/a.md", "# T", 1000);
    const [row] = lsLines(scanWorkspace("w", deps()), false, 61_000);

    expect(row).toMatch(/^[0-9a-f]{8}\s+1m\s+scratch\s+tmp\s+T$/);
  });
});

describe("renderMarkdown", () => {
  const plain = (s: string) => s.replace(/\x1b\[[0-9;]*m/g, "");

  test("wraps words, bullets get a hanging indent, code is kept", () => {
    expect(wrapText("x".repeat(20), 8)).toEqual(["xxxxxxxx", "xxxxxxxx", "xxxx"]);
    expect(wrapText("aaa bbb ccc", 7)).toEqual(["aaa bbb", "ccc"]);
    const out = renderMarkdown("- one two three four\n```\nlong code   line\n```", 12).map(plain);

    expect(out).toEqual(["• one two", "  three four", "```", "long code   line", "```"]);
  });

  test("headings are styled and set off", () => {
    const out = renderMarkdown("text\n# Head", 40);

    expect(out.map(plain)).toEqual(["text", "", "Head"]);
    expect(out[2]).not.toBe("Head");
  });
});

describe("viewStep", () => {
  const ctx = { count: 3, docLines: 50, height: 10 };
  const state = { sel: 0, top: 0, all: false };
  const key = (k: string) => ({ kind: "key" as const, key: k });

  test("scrolls within bounds, picks artifacts, flips scope", () => {
    expect(viewStep(state, key("j"), ctx).state.top).toBe(1);
    expect(viewStep(state, key("k"), ctx).state.top).toBe(0);
    expect(viewStep(state, key("G"), ctx).state.top).toBe(40);
    expect(viewStep({ ...state, top: 5 }, key("n"), ctx).state).toEqual({ sel: 1, top: 0, all: false });
    expect(viewStep({ ...state, sel: 2 }, key("n"), ctx).state.sel).toBe(2);
    expect(viewStep(state, key("w"), ctx)).toEqual({ state: { sel: 0, top: 0, all: true }, action: "scope" });
    expect(viewStep(state, key("q"), ctx).action).toBe("quit");
    expect(viewStep(state, { kind: "wheel", lines: 3 }, ctx).state.top).toBe(3);
  });
});
