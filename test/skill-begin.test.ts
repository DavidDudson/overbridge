import { describe, expect, test } from "bun:test";
import { skillBeginCommand } from "../src/skill-begin-cmd";
import { type BeginDeps, beginSkill, splitList } from "../src/skill-begin";

const deps = (over: Partial<BeginDeps> = {}): BeginDeps => ({
  prereqs: () => [],
  workspace: () => "ws1",
  claims: () => [{ repo: "r", branch: "b", pr: 3 }],
  ext: () => "",
  config: (k) => (k === "project-management.name" ? "github" : undefined),
  ...over,
});

describe("beginSkill", () => {
  test("ok: workspace, claims, only non-empty ext, config", () => {
    const r = beginSkill(deps({ ext: (_s, p) => (p === "plan" ? "text" : "") }), { skill: "start-item", phases: ["read-item", "plan"] });
    expect(r).toEqual({ ok: true, workspace: "ws1", claim: [{ repo: "r", branch: "b", pr: 3 }], ext: { plan: "text" }, config: { "project-management.name": "github" } });
  });

  test("unset config key is null; extra keys are read", () => {
    const r = beginSkill(deps(), { skill: "s", configKeys: ["commands.test", "project-management.name"] });
    expect(r.ok && r.config).toEqual({ "project-management.name": "github", "commands.test": null });
  });

  test("no phases gives empty ext", () => {
    const r = beginSkill(deps({ ext: () => "x" }), { skill: "s" });
    expect(r.ok && r.ext).toEqual({});
  });

  test("prereq problems stop first, with the command to rerun", () => {
    const r = beginSkill(deps({ prereqs: () => ["gh-stack missing"] }), { skill: "s" });
    expect(r).toEqual({ ok: false, step: "prereqs", error: "gh-stack missing", done: [], next: "overbridge prereqs" });
  });

  test("no workspace fails at whoami", () => {
    const r = beginSkill(deps({ workspace: () => undefined }), { skill: "s" });
    expect(r).toMatchObject({ ok: false, step: "whoami", done: ["prereqs"], next: "overbridge whoami" });
  });

  test("a throwing ext names the phase's command and what passed", () => {
    const r = beginSkill(deps({ ext: () => { throw new Error("bad phase"); } }), { skill: "start-item", phases: ["plan"] });
    expect(r).toEqual({ ok: false, step: "ext", error: "bad phase", done: ["prereqs", "whoami", "claim"], next: "overbridge ext start-item plan" });
  });

  test("a throwing config names the key", () => {
    const r = beginSkill(deps({ config: () => { throw new Error("bad yml"); } }), { skill: "s" });
    expect(r).toMatchObject({ ok: false, step: "config", next: "overbridge config get project-management.name" });
  });

  test.each([
    ["prereqs", { prereqs: () => { throw new Error("x"); } }, [], "overbridge prereqs"],
    ["whoami", { workspace: () => { throw new Error("x"); } }, ["prereqs"], "overbridge whoami"],
    ["claim", { claims: () => { throw new Error("x"); } }, ["prereqs", "whoami"], "overbridge status"],
  ] as const)("a throwing %s step names itself, what passed and the command to run", (step, over, done, next) => {
    expect(beginSkill(deps(over), { skill: "s" })).toEqual({ ok: false, step, error: "x", done: [...done], next });
  });

  test("a repeated phase is read once", () => {
    let calls = 0;

    beginSkill(
      deps({
        ext: () => {
          calls++;

          return "";
        },
      }),
      { skill: "s", phases: ["plan", "plan"] },
    );
    expect(calls).toBe(1);
  });

  test("a repeated config key is read once", () => {
    const seen: string[] = [];

    beginSkill(
      deps({
        config: (k) => {
          seen.push(k);

          return undefined;
        },
      }),
      { skill: "s", configKeys: ["project-management.name", "a", "a"] },
    );
    expect(seen).toEqual(["project-management.name", "a"]);
  });

  test("idempotent: same deps, same answer", () => {
    expect(beginSkill(deps(), { skill: "s", phases: ["a"] })).toEqual(beginSkill(deps(), { skill: "s", phases: ["a"] }));
  });
});

describe("skillBeginCommand", () => {
  test("prints one JSON line", () => {
    const lines: string[] = [];
    const orig = console.log;
    console.log = (s: string) => void lines.push(s);

    try {
      skillBeginCommand("s", ["a"], [], deps({ ext: () => "t" }));
    } finally {
      console.log = orig;
    }

    expect(JSON.parse(lines[0]!)).toMatchObject({ ok: true, workspace: "ws1", ext: { a: "t" } });
  });

  test("no skill is a usage error", () => {
    expect(() => skillBeginCommand(undefined, [], [], deps())).toThrow(/usage/);
  });
});

describe("splitList", () => {
  test("splits commas, trims, drops empties", () => {
    expect(splitList(["a, b", "c", ""])).toEqual(["a", "b", "c"]);
  });
});
